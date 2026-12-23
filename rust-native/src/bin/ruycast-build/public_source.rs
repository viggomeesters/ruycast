//! Post-build public-source binding. The clean archive verifier runs before
//! compilation; this guard permits build outputs while binding every source.
use super::*;
use super::source_policy as policy;
use std::io::Write;
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Manifest {
    schema: String,
    version: String,
    version_authority: String,
    files: BTreeMap<String, String>,
    modes: BTreeMap<String, u32>,
    roles: BTreeMap<String, String>,
    historical_references: Vec<String>,
    publication: String,
}
fn safe(name: &str) -> bool {
    !name.is_empty()
        && !name.contains(['\0', '\n', '\r', '\\'])
        && !Path::new(name).is_absolute()
        && name.split('/').all(|part| {
            !part.is_empty()
                && ![
                    ".",
                    "..",
                    ".go",
                    ".git",
                    ".go-workflow",
                    "target",
                    ".build",
                    ".dist",
                    "__pycache__",
                    "profiles",
                    "private",
                    "adapters",
                    "workflows",
                ]
                .contains(&part)
        })
}
pub(super) fn bind(root: &Path) -> Result<String> {
    bind_policy(root, policy::PATHS.lines().map(str::to_owned).collect())
}
fn bind_policy(root: &Path, allowlist: std::collections::BTreeSet<String>) -> Result<String> {
    if fs::symlink_metadata(root.join(".go")).is_ok() {
        return Err("Package from a reviewed public source export, not a private checkout.".into());
    }
    let path = root.join("PUBLIC-SOURCE.json");
    let file = regular_file(&path)?;
    let metadata = file.metadata().map_err(error)?;
    if metadata.nlink() != 1 || metadata.mode() & 0o7777 != 0o644 {
        return Err("Public source manifest mode or link count changed.".into());
    }
    if file.metadata().map_err(error)?.len() > 16 * 1024 * 1024 {
        return Err("Public source manifest exceeds its bound.".into());
    }
    let bytes = regular_bytes(&path)?;
    let manifest: Manifest = serde_json::from_slice(&bytes).map_err(error)?;
    let mut canonical = serde_json::to_vec_pretty(&manifest).map_err(error)?;
    canonical.push(b'\n');
    let keys = manifest
        .files
        .keys()
        .cloned()
        .collect::<std::collections::BTreeSet<_>>();
    if allowlist.is_empty()
        || allowlist.iter().any(|name| !safe(name))
        || keys != allowlist
        || manifest
            .modes
            .keys()
            .cloned()
            .collect::<std::collections::BTreeSet<_>>()
            != keys
        || manifest
            .roles
            .keys()
            .cloned()
            .collect::<std::collections::BTreeSet<_>>()
            != keys
        || manifest.schema != "ruycast.public-source.v2"
        || manifest.version != rustcast_core::product_version::CURRENT
        || manifest.version != version::read(root)?
        || manifest.version_authority != "rust/src/product_version.rs"
        || manifest.historical_references
            != [policy::HISTORICAL_REFERENCE]
        || manifest.publication != "export-only; not published, installed or production-accepted"
        || bytes != canonical
    {
        return Err(
            "Public source manifest is invalid, noncanonical or not the explicit export policy."
                .into(),
        );
    }
    for (name, expected) in &manifest.files {
        if !safe(name) {
            return Err("Private or unsafe public-source path.".into());
        }
        let source = root.join(name);
        let meta = regular_file(&source)?.metadata().map_err(error)?;
        if meta.nlink() != 1
            || meta.len() > 32 * 1024 * 1024
            || !matches!(manifest.modes[name], 0o644 | 0o755)
            || meta.mode() & 0o7777 != manifest.modes[name]
            || digest(&source)? != *expected
        {
            return Err(format!("Public source content or mode changed: {name}"));
        }
    }
    for name in inventory(root)?.keys() {
        if !keys.contains(name) {
            return Err(format!("Unreviewed new production source: {name}"));
        }
    }
    if digest(&path)? != format!("{:x}", Sha256::digest(&bytes)) {
        return Err("Public source manifest changed while binding.".into());
    }
    Ok(format!("{:x}", Sha256::digest(bytes)))
}

const ORACLES: &str = "rust-native/src/bin/ruycast-build/oracles.rs";
/// One `("path", include_bytes!(..), "sha256")` pin in the oracle tables,
/// with the byte range of its 64-character digest.
pub(super) fn oracle_pins(text: &str) -> Result<Vec<(String, std::ops::Range<usize>)>> {
    let bytes = text.as_bytes();
    let space = |mut at: usize, forward: bool| {
        while (forward && at < bytes.len() && bytes[at].is_ascii_whitespace())
            || (!forward && at > 0 && bytes[at - 1].is_ascii_whitespace())
        {
            if forward { at += 1 } else { at -= 1 }
        }
        at
    };
    let mut pins = vec![];
    for (start, _) in text.match_indices("include_bytes!(") {
        // Backwards: `("path",` before the macro; anything else is not a pin.
        let comma = space(start, false);
        if comma == 0 || bytes[comma - 1] != b',' {
            continue;
        }
        let close = space(comma - 1, false);
        if close == 0 || bytes[close - 1] != b'"' {
            continue;
        }
        let Some(open) = text[..close - 1].rfind('"') else { continue };
        if bytes[..open].iter().rev().find(|b| !b.is_ascii_whitespace()) != Some(&b'(') {
            continue;
        }
        let path = &text[open + 1..close - 1];
        // Forwards: the macro's literal has no parentheses, then `, "digest"`.
        let Some(end) = text[start..].find(')').map(|at| start + at + 1) else { continue };
        let literal = text[start + "include_bytes!(".len()..end - 1].trim().trim_matches('"');
        if !embeds(literal, path) {
            return Err(format!("Oracle pin {path} embeds a different file: {literal}"));
        }
        let comma = space(end, true);
        if bytes.get(comma) != Some(&b',') {
            continue;
        }
        let mut quote = space(comma + 1, true);
        if bytes.get(quote).is_some_and(|b| b.is_ascii_uppercase()) {
            // A pin may name a `const NAME: &str = "digest";` shared by tables.
            let name_end = text[quote..]
                .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                .map_or(text.len(), |at| quote + at);
            let declaration = format!("const {}: &str = \"", &text[quote..name_end]);
            let mut found = text.match_indices(&declaration).map(|(at, _)| at);
            let (Some(at), None) = (found.next(), found.next()) else {
                return Err(format!("Oracle pin constant for {path} must be declared once."));
            };
            quote = at + declaration.len() - 1;
        }
        let digest = quote + 1..quote + 65;
        if bytes.get(quote) != Some(&b'"')
            || bytes.get(quote + 65) != Some(&b'"')
            || !text.get(digest.clone()).is_some_and(|value| {
                value.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            })
        {
            return Err(format!("Malformed oracle pin for {path}."));
        }
        pins.push((path.to_owned(), digest));
    }
    Ok(pins)
}
/// Whether `include_bytes!(literal)` in the oracle file embeds `path`, a
/// repository-relative path. The gate hashes the embedded bytes.
fn embeds(literal: &str, path: &str) -> bool {
    let mut parts: Vec<&str> = ORACLES.split('/').collect();
    parts.pop();
    for part in literal.split('/') {
        match part {
            ".." => {
                if parts.pop().is_none() {
                    return false;
                }
            }
            "." | "" => {}
            name => parts.push(name),
        }
    }
    parts.join("/") == path
}
/// Writes `bytes` to `path` through a 0644 sibling, renamed into place later.
fn stage(path: &Path, bytes: &[u8]) -> Result<PathBuf> {
    use std::os::unix::fs::PermissionsExt;
    let temporary = path.with_extension("pins-tmp");
    let _ = fs::remove_file(&temporary);
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open(&temporary)
        .map_err(error)?;
    file.write_all(bytes).and_then(|_| file.sync_all()).map_err(error)?;
    fs::set_permissions(&temporary, fs::Permissions::from_mode(0o644)).map_err(error)?;
    Ok(temporary)
}
/// Rewrites stale source fingerprints in the oracle pins and in
/// PUBLIC-SOURCE.json from the current files, or with `check` only lists
/// them. Nothing is written when a pinned file is missing or unsafe.
pub(super) fn pins(root: &Path, check: bool) -> Result<serde_json::Value> {
    let oracles_path = root.join(ORACLES);
    let original = String::from_utf8(regular_bytes(&oracles_path)?).map_err(error)?;
    let mut oracles = original.clone();
    let mut stale = std::collections::BTreeSet::new();
    // A digest constant shared by several pins must bind one file's bytes.
    let mut wanted: BTreeMap<usize, (String, String)> = BTreeMap::new();
    for (path, range) in oracle_pins(&original)? {
        if !safe(&path) {
            return Err(format!("Unsafe oracle pin path: {path}"));
        }
        let current = digest(&root.join(&path)).map_err(|e| format!("{path}: {e}"))?;
        if let Some((other, digest)) = wanted.get(&range.start) {
            if *digest != current {
                return Err(format!("One oracle digest pins different files: {other} and {path}"));
            }
            continue;
        }
        if oracles[range.clone()] != current {
            oracles.replace_range(range.clone(), &current);
            stale.insert(format!("{ORACLES}: {path}"));
        }
        wanted.insert(range.start, (path, current));
    }
    let manifest_path = root.join("PUBLIC-SOURCE.json");
    let bytes = regular_bytes(&manifest_path)?;
    let mut manifest: Manifest = serde_json::from_slice(&bytes).map_err(error)?;
    for (name, expected) in manifest.files.iter_mut() {
        if !safe(name) {
            return Err(format!("Unsafe public-source path: {name}"));
        }
        // The manifest binds the oracle file as it will be after this run.
        let current = if name == ORACLES {
            format!("{:x}", Sha256::digest(oracles.as_bytes()))
        } else {
            digest(&root.join(name)).map_err(|e| format!("{name}: {e}"))?
        };
        if *expected != current {
            *expected = current;
            stale.insert(format!("PUBLIC-SOURCE.json: {name}"));
        }
    }
    let mut canonical = serde_json::to_vec_pretty(&manifest).map_err(error)?;
    canonical.push(b'\n');
    if canonical != bytes && stale.is_empty() {
        stale.insert("PUBLIC-SOURCE.json: noncanonical layout".into());
    }
    if check {
        if stale.is_empty() {
            return Ok(serde_json::json!({"ok":true,"stale":[]}));
        }
        return Err(format!(
            "Stale source fingerprints (run ruycast-build pins):\n{}",
            stale.into_iter().collect::<Vec<_>>().join("\n")
        ));
    }
    // Stage both files before replacing either, so a failed write leaves both.
    let mut staged = vec![];
    if oracles != original {
        staged.push((stage(&oracles_path, oracles.as_bytes())?, oracles_path));
    }
    if canonical != bytes {
        match stage(&manifest_path, &canonical) {
            Ok(temporary) => staged.push((temporary, manifest_path)),
            Err(message) => {
                for (temporary, _) in staged {
                    let _ = fs::remove_file(temporary);
                }
                return Err(message);
            }
        }
    }
    for (temporary, path) in staged {
        fs::rename(&temporary, &path).map_err(error)?;
    }
    Ok(serde_json::json!({"ok":true,"updated":stale}))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pin_fixture() -> (super::super::tests::Fixture, Vec<u8>) {
        let f = super::super::tests::Fixture::new();
        let oracle = f.0.join(ORACLES);
        fs::create_dir_all(oracle.parent().unwrap()).unwrap();
        let lib = digest(&f.0.join("rust/src/lib.rs")).unwrap();
        let config = digest(&f.0.join("config/default.json")).unwrap();
        fs::write(&oracle, format!(
            "const A: &[(&str, &[u8], &str)] = &[(\"rust/src/lib.rs\", include_bytes!(\"../../../../rust/src/lib.rs\"), \"{lib}\")];\nconst B: &[(&str, &[u8], &str)] = &[\n    (\n        \"config/default.json\",\n        include_bytes!(\"../../../../config/default.json\"),\n        \"{config}\",\n    ),\n];\nconst C: &[u8] = include_bytes!(\"unpinned.bin\");\nconst LIB_SHA256: &str = \"{lib}\";\nconst D: &[(&str, &[u8], &str)] = &[(\n    \"rust/src/lib.rs\",\n    include_bytes!(\"../../../../rust/src/lib.rs\"),\n    LIB_SHA256,\n)];\n"
        )).unwrap();
        let mut files = BTreeMap::new();
        for name in ["rust/src/lib.rs", "config/default.json", ORACLES] {
            files.insert(name.to_owned(), digest(&f.0.join(name)).unwrap());
        }
        let manifest = Manifest {
            schema: "ruycast.public-source.v2".into(),
            version: rustcast_core::product_version::CURRENT.into(),
            version_authority: "rust/src/product_version.rs".into(),
            modes: files.keys().map(|p| (p.clone(), 0o644)).collect(),
            roles: files.keys().map(|p| (p.clone(), "owned pin fixture".into())).collect(),
            files,
            historical_references: vec![policy::HISTORICAL_REFERENCE.into()],
            publication: "export-only; not published, installed or production-accepted".into(),
        };
        let mut bytes = serde_json::to_vec_pretty(&manifest).unwrap();
        bytes.push(b'\n');
        fs::write(f.0.join("PUBLIC-SOURCE.json"), &bytes).unwrap();
        (f, bytes)
    }
    #[test]
    fn pins_rewrite_only_stale_single_and_multiline_fingerprints() {
        let (f, manifest) = pin_fixture();
        let oracle = fs::read(f.0.join(ORACLES)).unwrap();
        assert_eq!(oracle_pins(std::str::from_utf8(&oracle).unwrap()).unwrap().len(), 3);
        // An unchanged tree is clean and nothing is written.
        assert_eq!(pins(&f.0, true).unwrap()["stale"], serde_json::json!([]));
        assert_eq!(pins(&f.0, false).unwrap()["updated"], serde_json::json!([]));
        assert_eq!(fs::read(f.0.join(ORACLES)).unwrap(), oracle);
        assert_eq!(fs::read(f.0.join("PUBLIC-SOURCE.json")).unwrap(), manifest);
        // A changed file makes both pins stale; check lists and writes nothing.
        fs::write(f.0.join("config/default.json"), b"{\"changed\":true}\n").unwrap();
        let listed = pins(&f.0, true).unwrap_err();
        assert!(listed.contains(&format!("{ORACLES}: config/default.json")), "{listed}");
        assert!(listed.contains("PUBLIC-SOURCE.json: config/default.json"), "{listed}");
        assert!(listed.contains(&format!("PUBLIC-SOURCE.json: {ORACLES}")), "{listed}");
        assert!(!listed.contains("rust/src/lib.rs"), "{listed}");
        assert_eq!(fs::read(f.0.join(ORACLES)).unwrap(), oracle);
        let updated = pins(&f.0, false).unwrap();
        assert_eq!(updated["updated"].as_array().unwrap().len(), 3, "{updated}");
        assert_eq!(pins(&f.0, true).unwrap()["stale"], serde_json::json!([]));
        let text = fs::read_to_string(f.0.join(ORACLES)).unwrap();
        let config = digest(&f.0.join("config/default.json")).unwrap();
        assert!(text.contains(&format!("        \"{config}\",\n    ),")), "layout kept");
        fs::write(f.0.join("rust/src/lib.rs"), b"pub fn changed() {}\n").unwrap();
        pins(&f.0, false).unwrap();
        let lib = digest(&f.0.join("rust/src/lib.rs")).unwrap();
        let text = fs::read_to_string(f.0.join(ORACLES)).unwrap();
        assert!(text.contains(&format!("const LIB_SHA256: &str = \"{lib}\";")), "shared constant updated");
        assert_eq!(text.matches(&lib).count(), 2);
        let written: Manifest = serde_json::from_slice(&fs::read(f.0.join("PUBLIC-SOURCE.json")).unwrap()).unwrap();
        assert_eq!(written.files[ORACLES], digest(&f.0.join(ORACLES)).unwrap());
        assert_eq!(written.files["config/default.json"], config);
    }
    #[test]
    fn the_real_oracle_pins_parse_and_embed_their_declared_files() {
        let pins = oracle_pins(include_str!("oracles.rs")).unwrap();
        assert!(pins.len() > 600, "{}", pins.len());
        assert!(pins.iter().all(|(path, _)| safe(path) && path != ORACLES));
    }
    #[test]
    fn pins_refuse_conflicting_constants_and_foreign_embeds_and_keep_modes() {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        let (f, _) = pin_fixture();
        let oracle = f.0.join(ORACLES);
        let text = fs::read_to_string(&oracle).unwrap();
        let shared = text.replace("const C: &[u8]", "const E: &[(&str, &[u8], &str)] = &[(\"config/default.json\", include_bytes!(\"../../../../config/default.json\"), LIB_SHA256)];\nconst C: &[u8]");
        fs::write(&oracle, &shared).unwrap();
        assert!(pins(&f.0, false).unwrap_err().contains("different files"));
        let foreign = text.replace("include_bytes!(\"../../../../rust/src/lib.rs\"), \"", "include_bytes!(\"other.rs\"), \"");
        fs::write(&oracle, &foreign).unwrap();
        assert!(pins(&f.0, true).unwrap_err().contains("embeds a different file"));
        let twice = format!("{text}const LIB_SHA256: &str = \"{}\";\n", "0".repeat(64));
        fs::write(&oracle, &twice).unwrap();
        assert!(pins(&f.0, true).unwrap_err().contains("declared once"));
        fs::write(&oracle, &text).unwrap();
        assert_eq!(pins(&f.0, true).unwrap()["stale"], serde_json::json!([]));
        // A noncanonical manifest counts as stale, and a rewrite keeps 0644.
        let manifest = f.0.join("PUBLIC-SOURCE.json");
        let compact: serde_json::Value = serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap();
        fs::write(&manifest, serde_json::to_vec(&compact).unwrap()).unwrap();
        fs::set_permissions(&manifest, fs::Permissions::from_mode(0o644)).unwrap();
        assert!(pins(&f.0, true).unwrap_err().contains("noncanonical"));
        pins(&f.0, false).unwrap();
        let meta = fs::metadata(&manifest).unwrap();
        assert_eq!((meta.mode() & 0o7777, meta.nlink()), (0o644, 1));
        assert!(!f.0.join("PUBLIC-SOURCE.pins-tmp").exists());
    }
    #[test]
    fn pins_to_a_missing_file_fail_without_writing() {
        let (f, manifest) = pin_fixture();
        fs::write(f.0.join("config/default.json"), b"{}\n").unwrap();
        let oracle = fs::read(f.0.join(ORACLES)).unwrap();
        fs::remove_file(f.0.join("rust/src/lib.rs")).unwrap();
        assert!(pins(&f.0, false).unwrap_err().contains("rust/src/lib.rs"));
        assert_eq!(fs::read(f.0.join(ORACLES)).unwrap(), oracle);
        assert_eq!(fs::read(f.0.join("PUBLIC-SOURCE.json")).unwrap(), manifest);
    }
    #[test]
    fn owned_postbuild_binding_allows_outputs_and_rejects_tamper_new_sources_and_private_authority()
    {
        use std::os::unix::fs::PermissionsExt;
        let f = super::super::tests::Fixture::new();
        fs::write(
            f.0.join("rust/src/product_version.rs"),
            format!(
                "pub const CURRENT: &str = \"{}\";\n",
                rustcast_core::product_version::CURRENT
            ),
        )
        .unwrap();
        let files = inventory(&f.0).unwrap();
        let paths = files
            .keys()
            .cloned()
            .collect::<std::collections::BTreeSet<_>>();
        for name in &paths {
            fs::set_permissions(f.0.join(name), fs::Permissions::from_mode(0o644)).unwrap();
        }
        let manifest = Manifest {
            schema: "ruycast.public-source.v2".into(),
            version: rustcast_core::product_version::CURRENT.into(),
            version_authority: "rust/src/product_version.rs".into(),
            modes: files.keys().map(|p| (p.clone(), 0o644)).collect(),
            roles: files
                .keys()
                .map(|p| (p.clone(), "owned synthetic policy fixture".into()))
                .collect(),
            files,
            historical_references: vec![policy::HISTORICAL_REFERENCE.into()],
            publication: "export-only; not published, installed or production-accepted".into(),
        };
        let mut bytes = serde_json::to_vec_pretty(&manifest).unwrap();
        bytes.push(b'\n');
        fs::write(f.0.join("PUBLIC-SOURCE.json"), bytes).unwrap();
        fs::set_permissions(
            f.0.join("PUBLIC-SOURCE.json"),
            fs::Permissions::from_mode(0o644),
        )
        .unwrap();
        let original = bind_policy(&f.0, paths.clone()).unwrap();
        let correct = regular_bytes(&f.0.join("PUBLIC-SOURCE.json")).unwrap();
        for lookalike in [None, Some("bench/reference/0.8.26/")] {
            let mut wrong: Manifest = serde_json::from_slice(&correct).unwrap();
            let references = &mut wrong.historical_references;
            if let Some(prefix) = lookalike {
                references.push(prefix.into());
            } else {
                references.pop();
            }
            let mut bytes = serde_json::to_vec_pretty(&wrong).unwrap();
            bytes.push(b'\n');
            fs::write(f.0.join("PUBLIC-SOURCE.json"), bytes).unwrap();
            assert!(bind_policy(&f.0, paths.clone()).is_err());
        }
        fs::write(f.0.join("PUBLIC-SOURCE.json"), correct).unwrap();
        assert_eq!(bind_policy(&f.0, paths.clone()).unwrap(), original);
        fs::create_dir_all(f.0.join(".build/owned-output")).unwrap();
        fs::write(
            f.0.join(".build/owned-output/binary"),
            b"owned build output",
        )
        .unwrap();
        assert_eq!(bind_policy(&f.0, paths.clone()).unwrap(), original);
        fs::write(
            f.0.join("rust/src/new_unreviewed.rs"),
            b"pub fn owned() {}\n",
        )
        .unwrap();
        assert!(bind_policy(&f.0, paths.clone()).is_err());
        fs::remove_file(f.0.join("rust/src/new_unreviewed.rs")).unwrap();
        let source = f.0.join("rust/src/lib.rs");
        let before = fs::read(&source).unwrap();
        fs::write(&source, b"owned tamper").unwrap();
        assert!(bind_policy(&f.0, paths.clone()).is_err());
        fs::write(&source, before).unwrap();
        fs::set_permissions(&source, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(bind_policy(&f.0, paths.clone()).is_err());
        fs::set_permissions(&source, fs::Permissions::from_mode(0o644)).unwrap();
        fs::create_dir(f.0.join(".go")).unwrap();
        assert!(bind_policy(&f.0, paths.clone()).is_err());
        fs::remove_dir(f.0.join(".go")).unwrap();
        let original_source = fs::read(&source).unwrap();
        fs::remove_file(&source).unwrap();
        std::os::unix::fs::symlink(f.0.join("config/default.json"), &source).unwrap();
        assert!(bind_policy(&f.0, paths.clone()).is_err());
        fs::remove_file(&source).unwrap();
        fs::write(&source, original_source).unwrap();
        fs::set_permissions(&source, fs::Permissions::from_mode(0o644)).unwrap();
        assert_eq!(bind_policy(&f.0, paths).unwrap(), original);
        // The production guard keeps the real, compiled explicit policy;
        // the deliberately tiny owned policy is not a production bypass.
        assert!(bind(&f.0).is_err());
    }
}
