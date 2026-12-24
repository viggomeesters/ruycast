//! Continue a failed `check-native` at the steps that did not pass yet.
//! The failed run leaves a checkpoint; it counts only while every repository
//! file, the build tool, the toolchain, the build receipt, the test artifacts
//! and the evidence of the passed steps are still byte-identical.
use super::*;
use std::os::unix::fs::PermissionsExt;

const FILE: &str = ".build/check-native-checkpoint.json";
const SCHEMA: &str = "ruycast.check-native-checkpoint.v1";
/// A pass is only combined from runs close together, on the same machine state.
const MAX_AGE_SECONDS: u64 = 12 * 3600;
/// Directories whose top-level files the later steps load.
const ARTIFACT_DIRECTORIES: &[&str] = &["debug", "debug/examples", "release", "release/examples"];
const TARGET_ROOTS: &[&str] = &[
    "rust-native/.build",
    "rust-native/.build/headless-tools",
    "rust-native/.build/native-tools",
    "rust-native/.build/validation-build",
    "rust-native/.build/validation-headless",
    "rust-native/.build/validation-native",
    "rust-native/.build/validation-release",
];

/// Everything a run reads that it must not see change, taken before its first
/// step and compared again before a failure is kept or a pass is published.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Inputs {
    pub(super) repository: String,
    tool: String,
    toolchain: String,
    environment: String,
}
/// What must be identical for a passed step to still count.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct State {
    inputs: Inputs,
    pub(super) receipt: String,
    pub(super) artifacts: String,
    pub(super) evidence: String,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Failure {
    pub(super) step: String,
    pub(super) message: String,
    pub(super) epoch: u64,
}
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Checkpoint {
    schema: String,
    state: State,
    /// Every failure so far, so a resumed pass still shows them.
    pub(super) failures: Vec<Failure>,
    pub(super) steps: BTreeMap<String, serde_json::Value>,
    pub(super) copies: BTreeMap<String, serde_json::Value>,
}

pub(super) fn now() -> Result<u64> {
    Ok(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_err(error)?.as_secs())
}
fn hash(rows: &BTreeMap<String, String>) -> Result<String> {
    Ok(format!("{:x}", Sha256::digest(serde_json::to_vec(rows).map_err(error)?)))
}
fn row(path: &Path, meta: &fs::Metadata) -> Result<String> {
    Ok(format!("{:o} {}", meta.permissions().mode() & 0o7777, digest(path)?))
}
/// Every tracked and untracked file that Git does not ignore.
fn repository(root: &Path) -> Result<String> {
    let listed = quick::git(root, &["ls-files", "-z", "--cached", "--others", "--exclude-standard"])?;
    let mut rows = BTreeMap::new();
    for name in listed.split(|byte| *byte == 0).filter(|name| !name.is_empty()) {
        let name = std::str::from_utf8(name).map_err(error)?;
        let path = root.join(name);
        let value = match fs::symlink_metadata(&path) {
            Ok(meta) if meta.is_file() => row(&path, &meta)?,
            Ok(meta) if meta.file_type().is_symlink() => format!("link {}", fs::read_link(&path).map_err(error)?.display()),
            Ok(_) => "other".into(),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => "missing".into(),
            Err(e) => return Err(error(e)),
        };
        rows.insert(name.to_owned(), value);
    }
    hash(&rows)
}
fn tree(root: &Path, directory: &Path, deep: bool, rows: &mut BTreeMap<String, String>) -> Result<()> {
    let entries = match fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(error(e)),
    };
    for entry in entries {
        let path = entry.map_err(error)?.path();
        let meta = fs::symlink_metadata(&path).map_err(error)?;
        if meta.is_dir() {
            if deep {
                tree(root, &path, deep, rows)?;
            }
        } else if meta.is_file() {
            let name = path.strip_prefix(root).map_err(error)?.to_str().ok_or("Invalid evidence path.")?;
            rows.insert(name.to_owned(), row(&path, &meta)?);
        } else {
            return Err(format!("Unexpected file type in validation output: {}", path.display()));
        }
    }
    Ok(())
}
/// The Rust toolchain, the macOS build and the active Apple SDK.
fn toolchain(root: &Path) -> Result<String> {
    let mut text = String::new();
    for (name, arguments) in [
        ("rustc", &["-vV"][..]),
        ("cargo", &["-vV"]),
        ("/usr/bin/sw_vers", &[]),
        // xcrun answers only the last question when asked several at once.
        ("/usr/bin/xcrun", &["--show-sdk-path"]),
        ("/usr/bin/xcrun", &["--show-sdk-build-version"]),
    ] {
        let mut command = Command::new(name);
        command.args(arguments).current_dir(root);
        let output = process::capture(command, Duration::from_secs(60), 64 * 1024)?;
        if !output.status.success() {
            return Err(format!("Cannot read the {name} version."));
        }
        text.push_str(&String::from_utf8(output.stdout).map_err(error)?);
    }
    Ok(text)
}
/// Whether a variable can change what Cargo builds or how a tool is found.
fn build_variable(name: &str) -> bool {
    ["CARGO", "RUST", "CC", "CXX", "AR_", "CFLAGS", "CXXFLAGS", "LDFLAGS", "MACOSX_", "SDK", "DEVELOPER_", "TOOLCHAINS"]
        .iter()
        .any(|prefix| name.starts_with(prefix))
        || matches!(name, "AR" | "PATH" | "LIBRARY_PATH" | "CPATH" | "LANG" | "LC_ALL" | "TZ")
}
/// The build variables and Cargo's own configuration files, as a digest: a
/// value can hold a credential, so none is stored.
fn environment() -> Result<String> {
    let mut rows = BTreeMap::new();
    for (name, value) in std::env::vars_os() {
        let name = name.to_string_lossy().into_owned();
        // The lease descriptor and jobserver differ for every run.
        if build_variable(&name) && name != "CARGO_MAKEFLAGS" {
            rows.insert(name, value.to_string_lossy().into_owned());
        }
    }
    let home = PathBuf::from(std::env::var_os("HOME").ok_or("HOME is not set.")?);
    let cargo = std::env::var_os("CARGO_HOME").map_or_else(|| home.join(".cargo"), PathBuf::from);
    for name in ["config.toml", "config"] {
        if let Ok(bytes) = fs::read(cargo.join(name)) {
            rows.insert(format!("cargo {name}"), format!("{:x}", Sha256::digest(bytes)));
        }
    }
    hash(&rows)
}
pub(super) fn inputs(root: &Path) -> Result<Inputs> {
    Ok(Inputs {
        repository: repository(root)?,
        tool: digest(&std::env::current_exe().map_err(error)?.canonicalize().map_err(error)?)?,
        toolchain: toolchain(root)?,
        environment: environment()?,
    })
}
pub(super) fn state(root: &Path, target: &str, inputs: Inputs) -> Result<State> {
    let mut artifacts = BTreeMap::new();
    for base in TARGET_ROOTS {
        for directory in ARTIFACT_DIRECTORIES {
            tree(root, &root.join(base).join(directory), false, &mut artifacts)?;
            tree(root, &root.join(base).join(target).join(directory), false, &mut artifacts)?;
        }
    }
    let mut evidence = BTreeMap::new();
    tree(root, &root.join(DIRECTORY), true, &mut evidence)?;
    Ok(State {
        inputs,
        receipt: digest(&root.join(OUTPUT).join("development-build.json"))?,
        artifacts: hash(&artifacts)?,
        evidence: hash(&evidence)?,
    })
}
pub(super) fn discard(root: &Path) -> Result<()> {
    match fs::remove_file(root.join(FILE)) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(error(e)),
    }
}
pub(super) fn save(
    root: &Path,
    state: State,
    failures: &[Failure],
    steps: &BTreeMap<String, serde_json::Value>,
    copies: &BTreeMap<String, serde_json::Value>,
) -> Result<()> {
    let value = Checkpoint {
        schema: SCHEMA.into(),
        state,
        failures: failures.to_vec(),
        steps: steps.clone(),
        copies: copies.clone(),
    };
    ruycast_native::private_storage::write(&root.join(FILE), &serde_json::to_vec_pretty(&value).map_err(error)?, true)
}
/// The checkpoint, if it still describes exactly this checkout and output.
pub(super) fn load(root: &Path, current: &State, now: u64, known: &[Step]) -> Result<Checkpoint> {
    let path = root.join(FILE);
    if !path.is_file() {
        return Err("No failed check-native to resume; run it without --resume.".into());
    }
    let value: Checkpoint = serde_json::from_slice(&regular_bytes(&path)?)
        .map_err(|e| format!("The checkpoint is unreadable ({e}); run check-native without --resume."))?;
    let saved = &value.state;
    let differs = [
        ("schema", value.schema != SCHEMA),
        ("repository files", saved.inputs.repository != current.inputs.repository),
        ("build tool", saved.inputs.tool != current.inputs.tool),
        ("toolchain or SDK", saved.inputs.toolchain != current.inputs.toolchain),
        ("build environment", saved.inputs.environment != current.inputs.environment),
        ("build receipt", saved.receipt != current.receipt),
        ("test artifacts", saved.artifacts != current.artifacts),
        ("step evidence", saved.evidence != current.evidence),
    ]
    .into_iter()
    .filter_map(|(name, changed)| changed.then_some(name))
    .collect::<Vec<_>>();
    if !differs.is_empty() {
        return Err(format!("Cannot resume: {} changed since the failed run; run check-native without --resume.", differs.join(", ")));
    }
    let first = value.failures.first().ok_or("The checkpoint names no failure; run check-native without --resume.")?;
    if now < first.epoch || now - first.epoch > MAX_AGE_SECONDS {
        return Err("Cannot resume: the first failure is older than 12 hours; run check-native without --resume.".into());
    }
    for (name, step) in &value.steps {
        if step["name"].as_str() != Some(name) || step["exitCode"] != 0 || !known.iter().any(|step| step.name == *name) {
            return Err("The checkpoint holds a step that did not pass; run check-native without --resume.".into());
        }
    }
    for (alias, copy) in &value.copies {
        if copy["sha256"].as_str() != Some(digest(&root.join(alias))?.as_str()) {
            return Err(format!("Cannot resume: {alias} changed; run check-native without --resume."));
        }
    }
    Ok(value)
}

/// The progress of one `check-native` or `check-quick`.
pub(super) struct Run {
    pub(super) inputs: Inputs,
    pub(super) failures: Vec<Failure>,
    pub(super) passed: BTreeMap<String, serde_json::Value>,
    /// Whether a failure leaves a checkpoint; a quick check does not.
    pub(super) keep: bool,
}
impl Run {
    pub(super) fn unchanged(&self, root: &Path) -> Result<()> {
        if inputs(root)? != self.inputs {
            return Err("Repository files, the build tool, the toolchain or the environment changed during the run.".into());
        }
        Ok(())
    }
    /// Notes failed steps and keeps a checkpoint if the run can be resumed.
    /// Always returns the original messages, whatever else goes wrong.
    pub(super) fn stop(
        &mut self,
        root: &Path,
        target: &str,
        failed: Vec<(String, String)>,
        copies: &BTreeMap<String, serde_json::Value>,
    ) -> String {
        for (step, _) in &failed {
            let stdout = root.join(DIRECTORY).join(format!("{step}.stdout"));
            super::super::night::record(repository(root), false, vec![step.clone()], Some(&stdout));
        }
        let messages = failed.iter().map(|(_, message)| message.as_str()).collect::<Vec<_>>().join(" ");
        let kept = now().and_then(|epoch| {
            self.failures.extend(failed.into_iter().map(|(step, message)| Failure { step, message, epoch }));
            if !self.keep {
                return Ok(());
            }
            self.unchanged(root)?;
            save(root, state(root, target, self.inputs.clone())?, &self.failures, &self.passed, copies)
        });
        match kept {
            Ok(()) if self.keep => format!("{messages} Continue from here with check-native --resume while nothing changes."),
            Ok(()) => messages,
            Err(reason) => format!("{messages} This run cannot be resumed: {reason}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sample() -> State {
        State {
            inputs: Inputs { repository: "r".into(), tool: "t".into(), toolchain: "c".into(), environment: "v".into() },
            receipt: "b".into(),
            artifacts: "a".into(),
            evidence: "e".into(),
        }
    }
    fn known() -> Vec<Step> {
        ["one", "two"].map(|name| Step { name: name.into(), arguments: vec![], copies: vec![] }).into()
    }
    fn failure(epoch: u64) -> Failure {
        Failure { step: "two".into(), message: "failed".into(), epoch }
    }
    #[test]
    fn a_checkpoint_resumes_only_an_identical_recent_run() {
        let fixture = super::super::super::tests::Fixture::new();
        let root = &fixture.0;
        fs::create_dir_all(root.join(".build")).unwrap();
        fs::set_permissions(root.join(".build"), fs::Permissions::from_mode(0o700)).unwrap();
        assert!(load(root, &sample(), 100, &known()).err().unwrap().contains("No failed"));
        let steps = BTreeMap::from([("one".to_owned(), serde_json::json!({"name":"one","exitCode":0}))]);
        fs::write(root.join("alias"), b"tool").unwrap();
        let copies = BTreeMap::from([("alias".to_owned(), serde_json::json!({"sha256":digest(&root.join("alias")).unwrap()}))]);
        save(root, sample(), &[failure(100)], &steps, &copies).unwrap();
        let loaded = load(root, &sample(), 200, &known()).unwrap();
        assert_eq!(loaded.steps, steps);
        assert_eq!(loaded.failures[0].step, "two");
        type Change = fn(&mut State);
        let changes: [(&str, Change); 7] = [
            ("repository files", |s| s.inputs.repository.push('x')),
            ("build tool", |s| s.inputs.tool.push('x')),
            ("toolchain or SDK", |s| s.inputs.toolchain.push('x')),
            ("build environment", |s| s.inputs.environment.push('x')),
            ("build receipt", |s| s.receipt.push('x')),
            ("test artifacts", |s| s.artifacts.push('x')),
            ("step evidence", |s| s.evidence.push('x')),
        ];
        for (name, change) in changes {
            let mut state = sample();
            change(&mut state);
            assert!(load(root, &state, 200, &known()).err().unwrap().contains(name));
        }
        assert!(load(root, &sample(), 100 + MAX_AGE_SECONDS + 1, &known()).err().unwrap().contains("12 hours"));
        assert!(load(root, &sample(), 99, &known()).is_err());
        assert!(load(root, &sample(), 200, &known()[1..]).is_err(), "a step the matrix no longer has");
        fs::write(root.join("alias"), b"other").unwrap();
        assert!(load(root, &sample(), 200, &known()).err().unwrap().contains("alias"));
        discard(root).unwrap();
        discard(root).unwrap();
        assert!(load(root, &sample(), 200, &known()).is_err());
    }
    #[test]
    fn an_edit_during_the_run_makes_a_failure_final() {
        let mut run = Run { inputs: sample().inputs, failures: vec![], passed: BTreeMap::new(), keep: true };
        run.inputs.repository = "before the edit".into();
        let fixture = super::super::super::tests::Fixture::new();
        let message = run.stop(&fixture.0, "aarch64-apple-darwin", vec![("two".into(), "two failed.".into())], &BTreeMap::new());
        assert!(message.starts_with("two failed. This run cannot be resumed"), "{message}");
        assert!(!fixture.0.join(FILE).exists());
        assert_eq!(run.failures.len(), 1);
    }
    #[test]
    fn build_variables_are_bound_and_run_variables_are_not() {
        for name in ["RUSTFLAGS", "CARGO_PROFILE_DEV_DEBUG", "SDKROOT", "DEVELOPER_DIR", "PATH", "MACOSX_DEPLOYMENT_TARGET"] {
            assert!(build_variable(name), "{name}");
        }
        for name in ["RUYCAST_ARTIFACT_LEASE_FD", "TERM", "SHLVL", "PWD"] {
            assert!(!build_variable(name), "{name}");
        }
    }
    #[test]
    fn a_failed_step_never_counts_as_passed() {
        let fixture = super::super::super::tests::Fixture::new();
        let root = &fixture.0;
        fs::create_dir_all(root.join(".build")).unwrap();
        fs::set_permissions(root.join(".build"), fs::Permissions::from_mode(0o700)).unwrap();
        let steps = BTreeMap::from([("one".to_owned(), serde_json::json!({"name":"one","exitCode":101}))]);
        save(root, sample(), &[failure(100)], &steps, &BTreeMap::new()).unwrap();
        assert!(load(root, &sample(), 200, &known()).is_err());
    }
    #[test]
    fn output_trees_see_content_mode_and_new_files() {
        let fixture = super::super::super::tests::Fixture::new();
        let root = &fixture.0;
        fs::create_dir_all(root.join("out/deep")).unwrap();
        fs::write(root.join("out/deep/file"), b"1").unwrap();
        let read = |deep| {
            let mut rows = BTreeMap::new();
            tree(root, &root.join("out"), deep, &mut rows).unwrap();
            rows
        };
        assert!(read(false).is_empty());
        let first = read(true);
        fs::set_permissions(root.join("out/deep/file"), fs::Permissions::from_mode(0o700)).unwrap();
        assert_ne!(first, read(true));
        fs::write(root.join("out/new"), b"2").unwrap();
        assert_eq!(read(false).len(), 1);
        std::os::unix::fs::symlink("new", root.join("out/link")).unwrap();
        assert!(tree(root, &root.join("out"), true, &mut BTreeMap::new()).is_err());
    }
}
