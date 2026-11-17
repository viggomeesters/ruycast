//! Explicit local certificate proof; never provisions an identity or launches a fixture.
use super::*;
use std::os::unix::fs::MetadataExt;

fn rustc_path() -> Result<PathBuf> {
    let path = std::env::var_os("PATH").ok_or("Rust compiler is unavailable.")?;
    for directory in std::env::split_paths(&path) {
        let Ok(directory) = std::fs::canonicalize(directory) else {
            continue;
        };
        let candidate = directory.join("rustc");
        if candidate.is_file() {
            // Preserve rustup's `rustc` argv[0]; canonicalizing its shim
            // changes argv[0] to `rustup` and selects the wrong command.
            return Ok(candidate);
        }
    }
    Err("Rust compiler is unavailable on PATH.".into())
}

fn rustc_call(
    rustc: PathBuf,
    source: &Path,
    executable: &Path,
    home: &Path,
) -> Result<tools::Call> {
    let mut call = tools::Call::new(
        rustc,
        [
            source.display().to_string(),
            "-o".into(),
            executable.display().to_string(),
        ],
    )
    .env(home, None, None);
    let rustup_home = std::env::var_os("RUSTUP_HOME").or_else(|| {
        std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".rustup").into_os_string())
    });
    if let Some(value) = rustup_home {
        let value = value
            .into_string()
            .map_err(|_| "Rustup home must be valid UTF-8.")?;
        call.env.insert("RUSTUP_HOME".into(), value);
    }
    if let Some(value) = std::env::var_os("RUSTUP_TOOLCHAIN") {
        let value = value
            .into_string()
            .map_err(|_| "Rustup toolchain must be valid UTF-8.")?;
        call.env.insert("RUSTUP_TOOLCHAIN".into(), value);
    }
    Ok(call)
}

pub fn check(
    root: &Path,
    repo: &Path,
    home: &Path,
    work_root: Option<&Path>,
    runner: &mut dyn tools::Runner,
) -> Result<Value> {
    // Refuse missing/unsafe state before creating fixtures or running any tool.
    let identity = signing::load(root, repo)?;
    let automatic = match work_root {
        Some(_) => None,
        None => {
            let parent = std::fs::canonicalize(std::env::temp_dir()).map_err(err)?;
            Some(fs::fresh(&parent, "ruycast-signing-proof-")?)
        }
    };
    let result = check_at(
        &identity,
        root,
        repo,
        home,
        work_root.or(automatic.as_deref()).unwrap(),
        runner,
    );
    if let Some(path) = automatic {
        let cleanup = std::fs::remove_dir(&path)
            .map_err(|_| "Could not remove owned signing proof parent.".to_owned());
        if result.is_ok() {
            cleanup?;
        }
    }
    result
}

fn check_at(
    identity: &Value,
    root: &Path,
    repo: &Path,
    home: &Path,
    work_root: &Path,
    runner: &mut dyn tools::Runner,
) -> Result<Value> {
    fs::no_links(work_root)?;
    let metadata = std::fs::symlink_metadata(work_root).map_err(err)?;
    if !metadata.is_dir()
        || metadata.mode() & 0o077 != 0
        || metadata.uid() != unsafe { libc::getuid() }
        || work_root.starts_with(root)
        || work_root.starts_with(repo)
    {
        return Err(
            "Choose a private owned proof directory outside signer state and repository.".into(),
        );
    }
    let work = fs::fresh(work_root, "signing-proof-")?;
    let result = check_in(identity, root, repo, home, &work, runner);
    let cleanup = std::fs::remove_dir_all(&work)
        .map_err(|_| "Could not remove owned signing proof directory.".to_owned());
    match result {
        Ok(value) => cleanup.map(|_| value),
        Err(error) => Err(error),
    }
}

fn check_in(
    identity: &Value,
    root: &Path,
    repo: &Path,
    home: &Path,
    work: &Path,
    runner: &mut dyn tools::Runner,
) -> Result<Value> {
    let fingerprint = identity["certificate_sha1"]
        .as_str()
        .ok_or("Missing pinned fingerprint.")?;
    let expected = format!(
        "designated => {}",
        identity["requirement"]
            .as_str()
            .ok_or("Missing pinned requirement.")?
            .replace(fingerprint, &fingerprint.to_ascii_lowercase())
    );
    let rustc = rustc_path()?;
    let mut signatures = vec![];
    let mut hashes = vec![];
    for variant in [1, 2] {
        let app = work.join(format!("Variant{variant}.app"));
        let mac = app.join("Contents/MacOS");
        fs::directory(&mac, 0o700)?;
        let source = work.join(format!("variant{variant}.rs"));
        let executable = mac.join("Proof");
        fs::create(
            &source,
            format!("fn main() {{ std::process::exit({variant}); }}\n").as_bytes(),
            0o600,
        )?;
        tools::checked(
            runner,
            rustc_call(rustc.clone(), &source, &executable, home)?,
        )?;
        fs::create(
            &app.join("Contents/Info.plist"),
            &tools::plist_bytes(&json!({
                "CFBundleIdentifier": NEW_ID,
                "CFBundleExecutable": "Proof",
                "CFBundlePackageType": "APPL",
                "CFBundleVersion": variant.to_string()
            }))?,
            0o600,
        )?;
        let signed = signing::sign(&app, root, repo, home, runner)?;
        if signed != *identity {
            return Err("Pinned signer changed during local signing proof.".into());
        }
        let output = tools::checked(
            runner,
            tools::Call::new(
                "/usr/bin/codesign",
                [
                    "--display",
                    "--requirements",
                    "-",
                    &app.display().to_string(),
                ],
            )
            .env(home, None, None),
        )?;
        let text = format!(
            "{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        let designated: Vec<_> = text
            .lines()
            .map(|line| line.strip_prefix("# ").unwrap_or(line).trim())
            .filter(|line| line.contains("designated =>"))
            .collect();
        if designated.as_slice() != [expected.as_str()] {
            return Err("Signed app does not carry the exact pinned requirement.".into());
        }
        signatures.push(designated[0].to_owned());
        hashes.push(fs::hash(&executable)?);
    }
    if hashes[0] == hashes[1] || signatures[0] != signatures[1] {
        return Err("Changed native builds did not retain the same identity.".into());
    }
    Ok(json!({
        "ok": true,
        "differentNativeBinaries": true,
        "sameDesignatedRequirement": true,
        "bothVerifyAgainstPinnedCertificate": true,
        "certificate_sha1": identity["certificate_sha1"],
        "requirement": identity["requirement"],
        "privacySettingsChanged": false,
        "fixturesLaunched": false
    }))
}
