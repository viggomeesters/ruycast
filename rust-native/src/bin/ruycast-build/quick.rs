//! Quick targeted check: the matrix steps that cover the files changed since a
//! base. It never replaces the full gate: changes that can reach every step
//! need it, and a quick check needs a green, recent night run of the full gate
//! on main that already contains the branch's merge base.
use super::*;
use std::collections::{BTreeMap, BTreeSet};

/// Files whose change can reach every step, so only the full gate will do.
const FULL_ONLY: &[&str] = &[
    "rust-native/Cargo.toml",
    "rust-native/Cargo.lock",
    "rust-toolchain.toml",
    "rust-native/build.rs",
    "config/default.json",
    "rust-native/src/main.rs",
    "rust-native/src/lib.rs",
    "rust-native/src/bin/rust_only_policy.rs",
    "rust-native/src/bin/parity_ast.rs",
];
/// Trees that can reach every step: the gate itself, the installer and
/// signing, the core crate linked into the host and the CLI, the SDK
/// fixtures and probes other steps load, and embedded resources.
const FULL_ONLY_PREFIXES: &[&str] = &[
    "rust-native/src/bin/ruycast-build",
    "rust-native/src/bin/ruycast-install",
    "rust-native/src/bin/ruycast-source",
    "rust/",
    "rust-native/tests/fixtures/",
    "rust-native/resources/",
    "assets/",
    "scripts/",
    "Tests/",
    ".cargo/",
];
/// The one example whose steps are selected by name; every other example is
/// an SDK or probe loaded by other steps, so it needs the full gate.
const UI_EXAMPLE: &str = "rust-native/examples/ui_completion.rs";
/// What every hidden window is drawn and checked with. A change here reaches
/// all steps that open one: the UI example and the tests that probe a window.
const SCREEN_SOURCES: &[&str] = &[
    "rust-native/src/components.rs",
    "rust-native/src/layout_parts.rs",
    "rust-native/src/layout_rules.rs",
    "rust-native/src/theme.rs",
];
/// Modules of the running host. No test imports all of them by name, so they
/// select the process test of the real host and the tests of its binary.
const HOST_MODULES: &[&str] = &["runtime", "session", "native", "control", "profile", "configuration_jobs"];
/// Run by every quick check: policy, lints and the builds that later steps load.
const ALWAYS: &[&str] = &[
    "rust-only-policy",
    "rust-only-policy-tests",
    "architecture-policy-process",
    "clippy-default",
    "clippy",
    "benchmark-driver-tools",
];
/// Steps that read what an earlier, unselected step left behind: the native
/// keyboard SDK binding, the clipboard-history compatibility dylib, and the
/// test-tools binaries every `--features test-tools --test` step builds.
fn producers(step: &str, examples: &[&str]) -> &'static [&'static str] {
    match step {
        "startup-process" | "system-search-sdk" | "item-binding-original-process" => {
            &["native-keyboard-process", "clipboard-history-host-process"]
        }
        "cli-contract-process" | "task-date-process" | "polish-original-process" => {
            &["private-results-process", "clipboard-history-host-process"]
        }
        _ if examples.contains(&"ui_completion") => &["clipboard-history-host-process"],
        _ => &[],
    }
}

pub(super) enum Plan {
    /// Why this change needs the full gate.
    Full(String),
    Quick(BTreeSet<String>),
}
/// The changed files against the merge base, and that merge base.
pub(super) struct Change {
    pub(super) merge_base: String,
    pub(super) head: String,
    pub(super) files: BTreeSet<String>,
}

pub(super) fn git(root: &Path, args: &[&str]) -> Result<Vec<u8>> {
    let output = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(args)
        .output()
        .map_err(error)?;
    if !output.status.success() {
        return Err(format!(
            "git {} failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(output.stdout)
}
fn git_text(root: &Path, args: &[&str]) -> Result<String> {
    Ok(String::from_utf8(git(root, args)?).map_err(error)?.trim().to_owned())
}

/// Files changed since the merge base with `base`: committed, staged,
/// unstaged and untracked.
pub(super) fn change(root: &Path, base: &str) -> Result<Change> {
    let top = git_text(root, &["rev-parse", "--show-toplevel"])?;
    if Path::new(&top).canonicalize().map_err(error)? != root.canonicalize().map_err(error)? {
        return Err("Run check-quick on the repository root.".into());
    }
    let base = git_text(root, &["rev-parse", "--verify", "--end-of-options", &format!("{base}^{{commit}}")])?;
    let merge_base = git_text(root, &["merge-base", &base, "HEAD"])?;
    let head = git_text(root, &["rev-parse", "HEAD"])?;
    let mut files = BTreeSet::new();
    for args in [
        vec!["diff", "--name-only", "--no-renames", merge_base.as_str()],
        vec!["ls-files", "--others", "--exclude-standard"],
    ] {
        files.extend(git_text(root, &args)?.lines().filter(|line| !line.is_empty()).map(str::to_owned));
    }
    Ok(Change { merge_base, head, files })
}

/// Whether the public-source manifest only gained entries or new digests.
fn manifest_only_grew(before: &str, after: &str) -> bool {
    let (Ok(before), Ok(after)) = (
        serde_json::from_str::<serde_json::Value>(before),
        serde_json::from_str::<serde_json::Value>(after),
    ) else {
        return false;
    };
    let (Some(old), Some(new)) = (before.as_object(), after.as_object()) else {
        return false;
    };
    old.keys().eq(new.keys())
        && old.iter().all(|(key, value)| match key.as_str() {
            "files" => value
                .as_object()
                .zip(new[key].as_object())
                .is_some_and(|(old, new)| old.keys().all(|name| new.contains_key(name))),
            "modes" | "roles" => value
                .as_object()
                .zip(new[key].as_object())
                .is_some_and(|(old, new)| old.iter().all(|(name, value)| new.get(name) == Some(value))),
            _ => new[key] == *value,
        })
}

/// Why `path` needs the full gate, given its text before and after. The
/// manifest may only grow or change digests, which `pins --check` then proves.
fn needs_full(path: &str, before: Option<&str>, after: Option<&str>) -> Option<String> {
    if path == "PUBLIC-SOURCE.json" {
        let grew = before
            .zip(after)
            .is_some_and(|(before, after)| manifest_only_grew(before, after));
        return (!grew).then(|| format!("{path} changed modes, roles or removed files"));
    }
    if FULL_ONLY.contains(&path) || FULL_ONLY_PREFIXES.iter().any(|prefix| path.starts_with(prefix)) {
        return Some(format!("{path} can reach every step"));
    }
    if path.starts_with("rust-native/examples/") && path != UI_EXAMPLE {
        return Some(format!("{path} is an SDK or probe that other steps load"));
    }
    None
}

/// Every repository file a test target compiles, following `#[path]`
/// includes from its crate root through the support files.
fn test_closures(root: &Path) -> Result<BTreeMap<String, (BTreeSet<String>, String)>> {
    let mut closures = BTreeMap::new();
    for entry in fs::read_dir(root.join("rust-native/tests")).map_err(error)? {
        let path = entry.map_err(error)?.path();
        let main = if path.is_dir() { path.join("main.rs") } else { path.clone() };
        if !(main.is_file() && main.extension().is_some_and(|ext| ext == "rs")) {
            continue;
        }
        let stem = path.file_stem().and_then(|stem| stem.to_str()).unwrap_or_default().to_owned();
        let mut files = BTreeSet::new();
        let mut text = String::new();
        let mut queue = vec![main];
        while let Some(file) = queue.pop() {
            let Ok(relative) = file.strip_prefix(root) else { continue };
            if !files.insert(relative.to_string_lossy().into_owned()) {
                continue;
            }
            let source = fs::read_to_string(&file).unwrap_or_default();
            for line in source.lines() {
                let compact: String = line.chars().filter(|c| !c.is_whitespace()).collect();
                if let Some(rest) = compact.strip_prefix("#[path=\"") {
                    if let Some(target) = rest.split('"').next() {
                        let joined = file.parent().unwrap_or(root).join(target);
                        let mut normal = PathBuf::new();
                        for part in joined.components() {
                            match part {
                                std::path::Component::ParentDir => { normal.pop(); }
                                std::path::Component::CurDir => {}
                                other => normal.push(other),
                            }
                        }
                        queue.push(normal);
                    }
                }
            }
            text.push_str(&source);
        }
        closures.insert(stem, (files, text));
    }
    Ok(closures)
}

/// The binary name Cargo gives a file under `rust-native/src/bin`.
fn binary_name(root: &Path, path: &str) -> Option<String> {
    let relative = path.strip_prefix("rust-native/")?;
    let cargo = fs::read_to_string(root.join("rust-native/Cargo.toml")).ok()?;
    for section in cargo.split("\n[").filter(|section| section.starts_with("[bin]]")) {
        let value = |key: &str| {
            section.lines().find_map(|line| {
                let (name, value) = line.split_once('=')?;
                (name.trim() == key).then(|| value.trim().trim_matches('"').to_owned())
            })
        };
        if value("path").as_deref() == Some(relative) {
            return value("name");
        }
    }
    let file = relative.strip_prefix("src/bin/")?;
    Some(file.split('/').next()?.trim_end_matches(".rs").to_owned())
}

/// The integration test targets and examples a matrix step runs.
fn targets(step: &Step) -> (Vec<&str>, Vec<&str>) {
    let mut tests = vec![];
    let mut examples = vec![];
    for pair in step.arguments.windows(2) {
        match pair[0].as_str() {
            "--test" => tests.push(pair[1].as_str()),
            "--example" => examples.push(pair[1].as_str()),
            _ => {}
        }
    }
    (tests, examples)
}

/// Whether the host's `main.rs` declares `module`, so only its binary tests it.
fn host_module(root: &Path, module: &str) -> Result<bool> {
    let main = fs::read_to_string(root.join("rust-native/src/main.rs")).map_err(error)?;
    Ok(main.lines().any(|line| line.trim() == format!("mod {module};")))
}

/// The steps that cover `changed`, from the repository's own mapping: the
/// settings gates' bound sources, the tests whose compiled files or spawned
/// binaries changed, the UI example's steps, and the producers they read.
fn select(root: &Path, changed: &BTreeSet<String>, steps: &[Step]) -> Result<BTreeSet<String>> {
    let mut wanted: BTreeSet<String> = ALWAYS.iter().map(|name| (*name).to_owned()).collect();
    wanted.extend(crate::oracles::steps_covering(changed).into_iter().map(str::to_owned));
    let closures = test_closures(root)?;
    let mut tests: BTreeSet<&str> = BTreeSet::new();
    let mut ui = false;
    for path in changed {
        if path == UI_EXAMPLE {
            ui = true;
        } else if path.starts_with("rust-native/src/bin/") {
            wanted.insert("bins-test-tools".into());
            if let Some(name) = binary_name(root, path) {
                let spawned = format!("CARGO_BIN_EXE_{name}");
                tests.extend(closures.iter().filter(|(_, (_, text))| text.contains(&spawned)).map(|(stem, _)| stem.as_str()));
            }
        } else if let Some(rest) = path.strip_prefix("rust-native/src/") {
            wanted.insert("lib-test-tools".into());
            if SCREEN_SOURCES.contains(&path.as_str()) {
                ui = true;
                tests.extend(
                    closures
                        .iter()
                        .filter(|(_, (_, text))| text.contains("\"native.test\"") || text.contains("layout_rules"))
                        .map(|(stem, _)| stem.as_str()),
                );
            }
            let module = rest.split('/').next().unwrap_or(rest).trim_end_matches(".rs");
            let host = HOST_MODULES.iter().any(|name| module == *name || module.starts_with(&format!("{name}_")));
            if host || host_module(root, module)? {
                wanted.extend(["runtime-process", "bins-test-tools"].map(str::to_owned));
            }
            // Process tests drive the host binary instead of importing the
            // module; many list the sources they exercise by path.
            let named = format!("ruycast_native::{module}");
            let listed = format!("\"src/{rest}\"");
            tests.extend(
                closures
                    .iter()
                    .filter(|(_, (_, text))| text.contains(&named) || text.contains(&listed))
                    .map(|(stem, _)| stem.as_str()),
            );
        } else if path.starts_with("rust-native/tests/") {
            tests.extend(closures.iter().filter(|(_, (files, _))| files.contains(path)).map(|(stem, _)| stem.as_str()));
        }
    }
    for step in steps {
        let (step_tests, step_examples) = targets(step);
        if step.name.ends_with("-build")
            || step_tests.iter().any(|name| tests.contains(name))
            || (ui && step_examples.contains(&"ui_completion"))
        {
            wanted.insert(step.name.clone());
        }
    }
    for step in steps {
        if wanted.contains(&step.name) {
            let (_, examples) = targets(step);
            wanted.extend(producers(&step.name, &examples).iter().map(|name| (*name).to_owned()));
        }
    }
    let known: BTreeSet<&str> = steps.iter().map(|step| step.name.as_str()).collect();
    Ok(wanted.into_iter().filter(|name| known.contains(name.as_str())).collect())
}

/// What a quick check against `base` would run, or why it needs the full gate.
pub(super) fn plan(root: &Path, base: &str, steps: &[Step]) -> Result<(Change, Plan)> {
    let change = change(root, base)?;
    for path in &change.files {
        let before = git(root, &["show", &format!("{}:{path}", change.merge_base)])
            .ok()
            .and_then(|bytes| String::from_utf8(bytes).ok());
        let after = fs::read_to_string(root.join(path)).ok();
        if let Some(reason) = needs_full(path, before.as_deref(), after.as_deref()) {
            return Ok((change, Plan::Full(reason)));
        }
    }
    let selected = select(root, &change.files, steps)?;
    Ok((change, Plan::Quick(selected)))
}

/// Refuses unless the night job's last full gate on main passed, is at most
/// 36 hours old, and its commit already contains `merge_base`.
pub(super) fn require_green_night(root: &Path, merge_base: &str) -> Result<()> {
    let home = std::env::var_os("HOME").ok_or("HOME is not set.")?;
    let path = PathBuf::from(home).join(".cache/ruycast/nightly/latest.json");
    let night: serde_json::Value = fs::read(&path)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .ok_or("No night run of the full gate yet; use check-native.")?;
    let log = night["log"].as_str().unwrap_or("~/.cache/ruycast/nightly");
    if night["ok"] != true {
        return Err(format!("Last night's full gate on main failed; fix main with check-native first. Log: {log}"));
    }
    let finished = night["epoch"].as_u64().ok_or("Night run has no finish time; use check-native.")?;
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_err(error)?.as_secs();
    if now.saturating_sub(finished) > 36 * 3600 {
        return Err("The last green night run is older than 36 hours; use check-native.".into());
    }
    let commit = night["commit"].as_str().ok_or("Night run has no commit; use check-native.")?;
    let contained = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["merge-base", "--is-ancestor", merge_base, commit])
        .status()
        .map_err(error)?
        .success();
    if !contained {
        return Err("This branch starts after the last green night run; use check-native or wait for the next night.".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shared_inputs_need_the_full_gate() {
        for path in [
            "rust-native/Cargo.lock",
            "rust-toolchain.toml",
            "config/default.json",
            "rust/src/lib.rs",
            "rust-native/src/main.rs",
            "rust-native/src/bin/rust_only_policy.rs",
            "rust-native/src/bin/ruycast-build/validation.rs",
            "rust-native/src/bin/ruycast-build/oracles.rs",
            "rust-native/src/bin/ruycast-install/tests.rs",
            "rust-native/tests/fixtures/snippet_effects_fixture.rs",
            "rust-native/examples/snippet_effects_probe.rs",
            "assets/app-icon.png",
        ] {
            assert!(needs_full(path, Some(""), Some("x")).is_some(), "{path}");
        }
        for path in ["rust-native/src/utilities.rs", "CHANGELOG.md", "rust-native/tests/utility_process.rs", UI_EXAMPLE] {
            assert_eq!(needs_full(path, Some(""), Some("x")), None, "{path}");
        }
    }
    #[test]
    fn the_manifest_may_gain_files_and_digests_but_not_lose_or_relabel() {
        let base = r#"{"schema":"s","files":{"a":"1"},"modes":{"a":420},"roles":{"a":"r"}}"#;
        let grew = r#"{"schema":"s","files":{"a":"2","b":"3"},"modes":{"a":420,"b":420},"roles":{"a":"r","b":"r"}}"#;
        assert!(manifest_only_grew(base, grew));
        let lost = r#"{"schema":"s","files":{"b":"3"},"modes":{"b":420},"roles":{"b":"r"}}"#;
        let relabelled = r#"{"schema":"s","files":{"a":"1"},"modes":{"a":493},"roles":{"a":"r"}}"#;
        let schema = r#"{"schema":"t","files":{"a":"1"},"modes":{"a":420},"roles":{"a":"r"}}"#;
        for after in [lost, relabelled, schema, "not json"] {
            assert!(!manifest_only_grew(base, after), "{after}");
        }
    }
    #[test]
    fn changed_files_select_their_steps_and_producers_from_the_real_matrix() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        let steps = super::super::matrix("aarch64-apple-darwin").unwrap();
        let pick = |paths: &[&str]| {
            let changed = paths.iter().map(|path| (*path).to_owned()).collect();
            select(root, &changed, &steps).unwrap()
        };
        let docs = pick(&["CHANGELOG.md"]);
        assert!(ALWAYS.iter().all(|name| docs.contains(*name)));
        assert!(docs.contains("host-build") && !docs.contains("utility-process") && !docs.contains("lib-test-tools"));
        let test = pick(&["rust-native/tests/utility_process.rs"]);
        assert!(test.contains("utility-process") && !test.contains("editor-process"));
        let module = pick(&["rust-native/src/utilities.rs"]);
        assert!(module.contains("lib-test-tools") && module.contains("utility-process"), "utility_process lists src/utilities.rs");
        for host in ["runtime.rs", "runtime_requests.rs", "runtime_system.rs", "session.rs", "native.rs", "native_keys.rs", "native_settings.rs"] {
            let picked = pick(&[&format!("rust-native/src/{host}")]);
            for step in ["runtime-process", "bins-test-tools", "lib-test-tools"] {
                assert!(picked.contains(step), "{host} misses {step}");
            }
        }
        assert!(pick(&["rust-native/src/main_loop.rs"]).contains("bins-test-tools"), "a module of main.rs");
        assert!(!module.contains("runtime-process"), "a library module keeps its own tests");
        for screen in SCREEN_SOURCES {
            let picked = pick(&[screen]);
            for step in ["render-updates-process", "snippet-hotkey-process", "native-open-basic-process", "native-snippet-choice-process-rust", "snippet-effects-host-process", "input-process-rust"] {
                assert!(picked.contains(step), "{screen} misses {step}");
            }
        }
        let support = pick(&["rust-native/tests/support/child_output.rs"]);
        assert!(support.len() > test.len(), "support files reach tests through #[path] chains");
        let probe = pick(&["rust-native/src/bin/keyword_probe.rs"]);
        assert!(probe.contains("keyword-process") && probe.contains("bins-test-tools"));
        let ui = pick(&[UI_EXAMPLE]);
        assert!(ui.contains("settings-ui-process") && ui.contains("clipboard-history-host-process"), "producer");
        let startup = pick(&["rust-native/tests/startup_process.rs"]);
        assert!(startup.contains("native-keyboard-process") && startup.contains("benchmark-contract-1"));
        assert!(steps.len() > ui.len(), "one file never selects the whole matrix");
    }
}
