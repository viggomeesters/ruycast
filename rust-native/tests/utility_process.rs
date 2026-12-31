//! Actual host/CLI/native responder routes with fully owned Security/AppKit
//! substitutes. No personal profile, Keychain, pasteboard, app focus or input.
#![cfg(feature = "test-tools")]
#[path = "support/native_probe.rs"]
mod native_probe;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    os::unix::{
        fs::{DirBuilderExt, PermissionsExt},
        net::UnixStream,
    },
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        atomic::{AtomicU64, Ordering},
        OnceLock,
    },
    time::{Duration, Instant},
};
fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}
/// Use the core CLI named by RUYCAST_TEST_CLI, like the other process tests,
/// so a direct run needs no copy at the legacy debug path.
fn core_cli() -> PathBuf {
    match std::env::var_os("RUYCAST_TEST_CLI") {
        Some(path) => {
            let path = PathBuf::from(path);
            assert!(path.is_absolute() && path.is_file(), "RUYCAST_TEST_CLI must name the built core CLI");
            path
        }
        None => root().parent().unwrap().join("rust/.build/debug/ruycast"),
    }
}
fn build_fixtures() -> &'static (PathBuf, PathBuf) {
    static BUILT: OnceLock<(PathBuf, PathBuf)> = OnceLock::new();
    BUILT.get_or_init(|| {
        let out = root().join(".build/utility-evidence");
        fs::create_dir_all(&out).unwrap();
        let security = out.join("utility-security.dylib");
        let result = Command::new("rustc")
            .args(["--edition=2021", "--crate-type=cdylib", "-Dwarnings"])
            .arg(root().join("tests/fixtures/utility_security_fixture.rs"))
            .arg("-o")
            .arg(&security)
            .output()
            .unwrap();
        fs::write(out.join("security-build.log"), &result.stderr).unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        let effects = out.join("utility-effects.dylib");
        let source = std::env::var_os("RUYCAST_TEST_HISTORY_SDK").map(PathBuf::from)
            .unwrap_or_else(|| {
                PathBuf::from(env!("CARGO_BIN_EXE_ruycast-native"))
                    .parent()
                    .expect("test binary must have a parent directory")
                    .join("examples/libclipboard_history_fixture.dylib")
            });
        assert!(source.is_absolute() && source.is_file(), "Build the clipboard-history-fixture Rust example first");
        fs::copy(&source, &effects).unwrap();
        let sha = |path: &Path| format!("{:x}", Sha256::digest(fs::read(path).unwrap()));
        assert_eq!(sha(&source), sha(&effects));
        fs::write(out.join("effects-artifact.json"), serde_json::to_vec_pretty(&json!({"source":source,"artifact":effects,"sha256":sha(&effects),"compilerInvoked":false})).unwrap()).unwrap();
        (security, effects)
    })
}
fn rpc(socket: &Path, value: Value) -> Result<Value, String> {
    let mut stream = UnixStream::connect(socket).map_err(|e| e.to_string())?;
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    serde_json::to_writer(&mut stream, &value).unwrap();
    stream.write_all(b"\n").unwrap();
    let mut line = String::new();
    BufReader::new(stream)
        .read_line(&mut line)
        .map_err(|e| e.to_string())?;
    serde_json::from_str(&line).map_err(|e| format!("{e}: {line}"))
}
struct Host {
    child: Child,
    command: Command,
    base: PathBuf,
    profile: PathBuf,
    out: PathBuf,
    security: bool,
}
impl Host {
    fn new(
        name: &str,
        gui: bool,
        width: usize,
        dark: bool,
        security: bool,
        short_deadline: bool,
    ) -> Self {
        Self::configured(name, gui, width, dark, security, short_deadline, |_| {})
    }
    fn configured(
        name: &str,
        gui: bool,
        width: usize,
        dark: bool,
        security: bool,
        short_deadline: bool,
        configure: impl FnOnce(&mut Value),
    ) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let parent = std::env::var_os("RUYCAST_NATIVE_TEST_FIXTURE_DIR")
            .map(PathBuf::from)
            .expect("Set RUYCAST_NATIVE_TEST_FIXTURE_DIR to an owned absolute fixture directory");
        assert!(parent.is_absolute());
        let (sec, effects) = build_fixtures();
        fs::create_dir_all(&parent).unwrap();
        let suffix = format!(
            "{name}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        );
        let base = parent.join(&suffix);
        fs::DirBuilder::new().mode(0o700).create(&base).unwrap();
        let profile = base.join("p");
        fs::create_dir(&profile).unwrap();
        let apps = base.join("Applications");
        fs::create_dir(&apps).unwrap();
        fs::write(
            base.join(".ruycast-test-fixture"),
            b"own-disposable-fixture-v1",
        )
        .unwrap();
        let mut config: Value = serde_json::from_slice(
            &fs::read(root().parent().unwrap().join("config/default.json")).unwrap(),
        )
        .unwrap();
        config["theme"] = json!(if dark { "dark" } else { "light" });
        for (name, target, title) in [
            ("set", "utility-set-text", "Set Text"),
            ("paste", "utility-paste-text", "Paste Text"),
            ("texts", "utility-text-history", "Text History"),
            ("password", "utility-password", "Generate Password"),
            ("username", "utility-username", "Generate Username"),
            ("passwords", "utility-password-history", "Password History"),
            ("usernames", "utility-username-history", "Username History"),
            ("credentials", "utility-generate-credentials", "Generate Username + Password"),
        ] {
            let mut command = json!({"id":format!("utility.fixture.{name}"),"title":title,"kind":"builtin","target":target,"aliases":[format!("u{name}")]});
            if name == "set" {
                command["inputPrompt"] = json!("Text");
            }
            config["commands"].as_array_mut().unwrap().push(command);
        }
        configure(&mut config);
        fs::write(
            profile.join("config.json"),
            serde_json::to_vec(&config).unwrap(),
        )
        .unwrap();
        let binary = env!("CARGO_BIN_EXE_ruycast-native");
        let libraries = if security {
            format!("{}:{}", effects.display(), sec.display())
        } else {
            effects.display().to_string()
        };
        let out = root().join(".build/utility-evidence").join(suffix);
        fs::create_dir(&out).unwrap();
        let mut source_hashes = serde_json::Map::new();
        for relative in [
            "src/utilities.rs",
            "src/utility_storage.rs",
            "src/utility_jobs.rs",
            "src/password_history.rs",
            "src/runtime_utilities.rs",
            "src/runtime.rs",
            "src/runtime_snippets.rs",
            "src/actions.rs",
            "src/connected.rs",
            "src/native.rs",
            "src/native_view.rs",
            "src/native_model.rs",
            "src/native_editor.rs",
            "src/native_surface.rs",
            "src/main_services.rs",
                    "src/control.rs",
            "src/management_commands.rs",
            "src/paste.rs",
            "src/snippet_clipboard.rs",
            "src/native_paste.rs",
            "tests/utility_process.rs",
            "tests/fixtures/utility_security_fixture.rs",
            "tests/fixtures/workspace_sdk.rs",
            "tests/fixtures/snippet_effects_sdk.rs",
            "tests/fixtures/clipboard_history_sdk.rs",
            "tests/fixtures/clipboard_history_fixture.rs",
            "Cargo.toml",
            "Cargo.lock",
        ] {
            source_hashes.insert(
                relative.into(),
                json!(format!(
                    "{:x}",
                    Sha256::digest(fs::read(root().join(relative)).unwrap())
                )),
            );
        }
        fs::write(root().join(".build/utility-evidence/last-run.json"),json!({"processId":std::process::id(),"nativeBinary":binary,"nativeBinarySHA256":format!("{:x}",Sha256::digest(fs::read(binary).unwrap())),"securitySHA256":format!("{:x}",Sha256::digest(fs::read(sec).unwrap())),"effectsSHA256":format!("{:x}",Sha256::digest(fs::read(effects).unwrap())),"sources":source_hashes}).to_string()).unwrap();
        let mut command = Command::new(binary);
        command
            .arg(if gui {
                "--native-hidden"
            } else {
                "--headless-test"
            })
            .env_clear()
            .env("PATH", "/usr/bin:/bin:/opt/homebrew/bin")
            .env("HOME", &base)
            .env("RUYCAST_HOME", &profile)
            .env("RUYCAST_APP_BINARY", binary)
            .env(
                "RUYCAST_NATIVE_TEST_APP_ROOTS",
                serde_json::to_string(&[apps]).unwrap(),
            )
            .env("RUYCAST_WORKSPACE_FIXTURE_HOME", &base)
            .env("RUYCAST_UTILITY_FIXTURE_HOME", &base)
            .env("RUYCAST_NATIVE_TEST_SNIPPET", "1")
            .env("RUYCAST_NATIVE_TEST_CLIPBOARD", "named")
            .env("RUYCAST_NATIVE_TEST_CLIPBOARD_GUARD", "1")
            .env("RUYCAST_NATIVE_TEST_WIDTH", width.to_string())
            .env("DYLD_INSERT_LIBRARIES", libraries)
            .stdout(Stdio::from(
                fs::File::create(out.join("stdout.log")).unwrap(),
            ))
            .stderr(Stdio::from(
                fs::File::create(out.join("stderr.log")).unwrap(),
            ));
        if short_deadline {
            command.env("RUYCAST_NATIVE_TEST_DISPATCH_MS", "1500");
        }
        let child = command.spawn().unwrap();
        let mut host = Self {
            child,
            command,
            base,
            profile,
            out,
            security,
        };
        host.ready();
        if gui {
            host.settled();
        }
        host
    }
    fn ready(&mut self) {
        let end = Instant::now() + Duration::from_secs(8);
        loop {
            if self.try_rpc(json!({"op":"status"})).is_ok() {
                break;
            }
            assert!(
                self.child.try_wait().unwrap().is_none(),
                "{}",
                fs::read_to_string(self.out.join("stderr.log")).unwrap()
            );
            assert!(
                Instant::now() < end,
                "Host readiness expired: {}",
                self.out.display()
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    /// Quits, waits for the end of the process and starts the same profile.
    fn restart(&mut self) {
        assert_eq!(self.rpc(json!({"op":"quit"}))["ok"], true);
        let end = Instant::now() + Duration::from_secs(5);
        while self.child.try_wait().unwrap().is_none() {
            assert!(Instant::now() < end, "Quitting took too long");
            std::thread::sleep(Duration::from_millis(10));
        }
        self.child = self.command.spawn().unwrap();
        self.ready();
        self.settled();
    }
    fn trace(&self) -> String {
        fs::read_to_string(self.base.join("workspace-trace.jsonl")).unwrap_or_default()
    }
    /// How often the Keychain was asked for this.
    fn events(&self, name: &str) -> usize {
        fs::read_to_string(self.base.join("utility-security-events")).unwrap_or_default().lines().filter(|line| *line == name).count()
    }
    /// The stored values, once there are this many.
    fn kept(&self, count: usize) -> Vec<String> {
        let end = Instant::now() + Duration::from_secs(5);
        loop {
            let entries: Vec<Value> = fs::read(self.base.join("utility-keychain.bin")).ok().and_then(|data| serde_json::from_slice(&data).ok()).unwrap_or_default();
            if entries.len() == count {
                return entries.iter().map(|entry| entry["value"].as_str().unwrap().to_owned()).collect();
            }
            assert!(Instant::now() < end, "{} entries were kept", entries.len());
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    fn socket(&self) -> PathBuf {
        self.profile.join("control.sock")
    }
    fn try_rpc(&self, value: Value) -> Result<Value, String> {
        rpc(&self.socket(), value)
    }
    fn rpc(&self, value: Value) -> Value {
        native_probe::answered(&value, native_probe::soon(), |value| self.try_rpc(value.clone())).unwrap()
    }
    fn wait(&self, predicate: impl Fn(&Value) -> bool) -> Value {
        let end = Instant::now() + Duration::from_secs(6);
        loop {
            let status = self.rpc(json!({"op":"status"}));
            if predicate(&status["result"]) {
                return status["result"].clone();
            }
            assert!(Instant::now() < end, "Status did not settle: {status}");
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    fn settled(&self) -> Value {
        self.wait(|s| {
            s["configurationUpdating"] != true
                && s["nativeUI"]["revision"]
                    .as_u64()
                    .is_some_and(|v| v > 0 && Some(v) == s["nativeUI"]["appliedRevision"].as_u64())
                && s["nativeUI"]["utilityBusy"] != true
        })
    }
    #[track_caller]
    fn probe(&self, action: &str, fields: Value) -> Value {
        let mut request = fields;
        request["op"] = json!("native.test");
        request["action"] = json!(action);
        let response = self.rpc(request);
        assert_eq!(response["ok"], true, "{response}");
        response["result"].clone()
    }
    fn show(&self, mode: &str, query: &str) {
        let response = self.rpc(json!({"op":"show","mode":mode,"query":query}));
        assert_eq!(response["ok"], true, "{response}");
        self.settled();
    }
    fn execute(&self, id: &str, input: Option<&str>) -> Value {
        self.rpc(json!({"op":"execute","id":id,"values":input.map(|v|json!({"input":v})).unwrap_or_else(||json!({}))}))
    }
    fn search(&self, mode: &str, query: &str) -> Value {
        let response = self.rpc(json!({"op":"search","mode":mode,"query":query}));
        assert_eq!(response["ok"], true, "{response}");
        response["result"].clone()
    }
    #[track_caller]
    fn key(&self, code: u16, chars: &str, flags: u64) {
        self.probe(
            "key-event",
            json!({"code":code,"chars":chars,"flags":flags}),
        );
    }
    fn capture(&self, name: &str) -> Value {
        let value = self.probe("screenshot", json!({}));
        for key in ["windowShown", "windowKey", "windowMain"] {
            assert_eq!(value[key], false, "{value}");
        }
        fs::copy(
            self.profile.join("native-probe.png"),
            self.out.join(format!("{name}.png")),
        )
        .unwrap();
        fs::write(
            self.out.join(format!("{name}.json")),
            serde_json::to_vec_pretty(&value).unwrap(),
        )
        .unwrap();
        value
    }
    fn cli(&self, args: &[&str]) -> Value {
        let output = Command::new(core_cli())
            .args(args)
            .env_clear()
            .env("HOME", &self.base)
            .env("RUYCAST_HOME", &self.profile)
            .env("RUYCAST_APP_BINARY", env!("CARGO_BIN_EXE_ruycast-native"))
            .output()
            .unwrap();
        let value: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert!(
            output.status.success(),
            "{value} {}",
            String::from_utf8_lossy(&output.stderr)
        );
        value
    }
}
impl Drop for Host {
    fn drop(&mut self) {
        let _ = self.try_rpc(json!({"op":"quit"}));
        let end = Instant::now() + Duration::from_secs(4);
        loop {
            if self.child.try_wait().ok().flatten().is_some() {
                break;
            }
            if Instant::now() >= end {
                let _ = self.child.kill();
                let _ = self.child.wait();
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        for name in [
            "utility-security-events",
            "utility-keychain.bin",
            "workspace-trace.jsonl",
            "snippet-status.json",
        ] {
            if self.base.join(name).exists() {
                let _ = fs::copy(self.base.join(name), self.out.join(name));
            }
        }
        for name in [
            "utilities.json",
            "command-log.json",
            "analytics.json",
            "usage.json",
        ] {
            if self.profile.join(name).exists() {
                let _ = fs::copy(self.profile.join(name), self.out.join(name));
            }
        }
        let _=fs::write(self.out.join("ownership.json"),json!({"securityTable":self.security,"personalData":false,"generalBoard":false,"physicalInput":false}).to_string());
        let _ = fs::remove_dir_all(&self.base);
    }
}

#[test]
fn cli_text_histories_import_and_real_storage_reopen() {
    let host = Host::new("cli", false, 760, false, true, false);
    assert_ne!(host.execute("utility.fixture.paste", None)["ok"], true);
    assert_eq!(
        host.cli(&["run", "uset", "--input", "first\nline"])["ok"],
        true
    );
    assert_eq!(
        host.execute("utility.fixture.set", Some("second"))["ok"],
        true
    );
    assert_eq!(
        host.execute("utility.fixture.set", Some("first\nline"))["ok"],
        true
    );
    let rows = host.cli(&["search", "", "--mode", "text-history"])["result"].clone();
    assert_eq!(rows.as_array().unwrap().len(), 2);
    assert_eq!(rows[0]["title"], "first line");
    assert_eq!(
        host.execute(rows[1]["id"].as_str().unwrap(), None)["ok"],
        true
    );
    let disk: Value =
        serde_json::from_slice(&fs::read(host.profile.join("utilities.json")).unwrap()).unwrap();
    assert_eq!(disk["savedText"], "second");
    assert_eq!(
        fs::metadata(host.profile.join("utilities.json"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o600
    );
    let file = host.base.join("import.json");
    fs::write(&file,json!({"savedText":"must not replace","textHistory":[{"value":"older import","created":"2026-10-25T00:00:00Z"}],"usernameHistory":[]}).to_string()).unwrap();
    assert_eq!(
        host.cli(&["utilities", "import", &format!("@{}", file.display())])["result"]["added"],
        1
    );
    assert_eq!(
        host.cli(&["utilities", "import", &format!("@{}", file.display())])["result"]["added"],
        0
    );
    assert_eq!(
        host.search("utility-text-history", "older")
            .as_array()
            .unwrap()
            .len(),
        1
    );
    let before = fs::read(host.profile.join("utilities.json")).unwrap();
    let reopened = Host::new("retained", false, 760, false, true, false);
    fs::write(reopened.profile.join("utilities.json"), &before).unwrap();
    assert_eq!(
        reopened
            .search("utility-text-history", "")
            .as_array()
            .unwrap()
            .len(),
        3
    );
    assert_ne!(
        host.rpc(json!({"op":"utilities.import","profile":{"passwordHistory":[]}}))["ok"],
        true
    );
    assert_eq!(
        fs::read(host.profile.join("utilities.json")).unwrap(),
        before
    );
    fs::write(
        host.profile.join("utilities.json"),
        b"malformed owned profile",
    )
    .unwrap();
    assert_ne!(
        host.execute("utility.fixture.set", Some("must preserve"))["ok"],
        true
    );
    assert_eq!(
        fs::read(host.profile.join("utilities.json")).unwrap(),
        b"malformed owned profile"
    );
    let oversized = host.base.join("oversized-import.json");
    fs::write(&oversized, vec![b' '; 1_048_577]).unwrap();
    let output = Command::new(core_cli())
        .args(["utilities", "import", &format!("@{}", oversized.display())])
        .env("RUYCAST_HOME", &host.profile)
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stdout).contains("1 MiB"));
}
#[test]
fn native_copy_is_concealed_and_metadata_logs_do_not_expose_password() {
    let host = Host::new("secret", true, 760, true, true, false);
    let old = "old-owned-password";
    fs::write(
        host.base.join("utility-keychain.bin"),
        json!([{"value":old,"created":"2000-01-01T00:00:00Z"}]).to_string(),
    )
    .unwrap();
    assert_eq!(host.cli(&["run", "upassword"])["ok"], true);
    let board = host.probe("utility-board", json!({}));
    assert_eq!(board["privateNamedBoard"], true);
    assert_eq!(board["concealed"], true);
    assert_eq!(board["textLength"], 32);
    assert_eq!(
        board["textSHA256"],
        format!("{:x}", Sha256::digest(b"AAECAwQFBgcICQoLDA0ODxAREhMUFRYX"))
    );
    let rows = host.search("password-history", "");
    assert_eq!(rows.as_array().unwrap().len(), 2);
    let metadata = serde_json::to_string(&rows).unwrap();
    assert!(!metadata.contains(old));
    assert!(!metadata.contains("AAECAwQFBgcICQoLDA0ODxAREhMUFRYX"));
    host.show("utility-password-history", "");
    let screen = host.capture("password-history");
    assert!(screen["accessibilityText"]
        .as_array()
        .unwrap()
        .iter()
        .any(|s| s.as_str() == Some("Search password history…")));
    assert!(!screen.to_string().contains(old));
    let id = rows[1]["id"].as_str().unwrap();
    // No caller can answer for the user, also not with `--confirm`.
    for allowed in [false, true] {
        let (socket, request) = (host.socket(), json!({"op":"execute","id":id,"confirmed":true}));
        let caller = std::thread::spawn(move || rpc(&socket, request).unwrap());
        let end = Instant::now() + Duration::from_secs(4);
        let asked = loop {
            let asked = host.rpc(json!({"op":"outside.fixture"}))["result"].clone();
            if !asked.is_null() {
                break asked;
            }
            assert!(Instant::now() < end && !caller.is_finished(), "nothing was asked");
            std::thread::sleep(Duration::from_millis(15));
        };
        assert_eq!(asked["button"], "Copy ⌘↩");
        assert!(asked["title"].as_str().unwrap().contains("2000-01-01") && !asked.to_string().contains(old));
        let before = host.probe("utility-board", json!({}))["textSHA256"].clone();
        assert_ne!(before, format!("{:x}", Sha256::digest(old.as_bytes())));
        host.rpc(json!({"op":"outside.fixture","allowed":allowed}));
        assert_eq!(caller.join().unwrap()["ok"], allowed);
    }
    assert_eq!(
        host.probe("utility-board", json!({}))["textSHA256"],
        format!("{:x}", Sha256::digest(old.as_bytes()))
    );
    assert_eq!(host.execute("utility.fixture.username", None)["ok"], true);
    assert_eq!(host.probe("utility-board", json!({}))["concealed"], false);
    assert_eq!(
        host.search("username-history", "amber")[0]["title"],
        "amber-atlas-0203"
    );
    for op in ["logs", "analytics.export", "usage"] {
        let value = host.rpc(json!({"op":op})).to_string();
        assert!(!value.contains(old));
        assert!(!value.contains("AAECAwQFBgcICQoLDA0ODxAREhMUFRYX"));
    }
    let state: Value =
        serde_json::from_slice(&fs::read(host.base.join("snippet-status.json")).unwrap()).unwrap();
    assert!(state["ownChangeCount"].is_number());
    let events = fs::read_to_string(host.base.join("utility-security-events")).unwrap();
    assert!(!events.contains("invalid-query"));
}
#[test]
fn native_multiline_capture_return_shift_return_and_paste_use_real_responders() {
    let host = Host::new("capture", true, 600, false, true, false);
    host.show("commands", "uset");
    host.key(36, "\r", 0);
    host.wait(|s| s["nativeUI"]["editorOpen"] == true);
    host.settled();
    assert_eq!(host.probe("read", json!({}))["runInputInline"], true);
    host.key(36, "\r", 1 << 20);
    host.settled();
    let view = host.probe("read", json!({}));
    assert_eq!(view["formVisible"], true, "{view}");
    assert_eq!(view["runInputInline"], false);
    host.probe("run-input-type", json!({"text":"first"}));
    host.key(36, "\r", 1 << 17);
    host.probe("run-input-type", json!({"text":"second"}));
    let text = host.probe("run-input-read", json!({}));
    assert_eq!(text["text"], "first\nsecond");
    host.capture("set-text-capture");
    host.key(36, "\r", 0);
    host.wait(|s| s["nativeUI"]["editorOpen"] != true && s["snippetRequestsRunning"] == 0);
    let disk: Value =
        serde_json::from_slice(&fs::read(host.profile.join("utilities.json")).unwrap()).unwrap();
    assert_eq!(disk["savedText"], "first\nsecond");
    host.show("commands", "upaste");
    assert_eq!(host.cli(&["run", "upaste"])["ok"], true);
    let trace = fs::read_to_string(host.base.join("workspace-trace.jsonl")).unwrap();
    assert!(!trace.contains("unexpected-general"));
    // Paste Text types: one key press per character, no ⌘V, no clipboard.
    let posts: Vec<Value> = trace
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter(|event| event["phase"] == "snippet-post")
        .collect();
    assert!(posts.iter().all(|e| e["key"] != 9 && e["flags"] == 0), "{posts:?}");
    // Every event is tagged as Ruycast's own and goes to the same target app.
    assert!(posts.iter().all(|e| e["tag"] == posts[0]["tag"] && e["pid"] == posts[0]["pid"]));
    assert_ne!(posts[0]["tag"], 0);
    let typed: String = posts
        .iter()
        .filter(|e| e["down"] == true)
        .map(|e| match e["key"].as_u64() {
            Some(36) => "\n".to_owned(),
            _ => e["text"].as_str().unwrap_or("?").to_owned(),
        })
        .collect();
    assert_eq!(typed, "first\nsecond");
    assert_eq!(posts.len(), 2 * "first\nsecond".chars().count());
    assert!(
        !trace.contains("\"snippet-write\"") && !trace.contains("\"snippet-clear\""),
        "Paste Text must leave the clipboard alone"
    );
}

#[test]
fn history_surfaces_keep_latest_query_and_render_empty_busy_error_light_dark() {
    for (width, dark) in [(600, false), (760, true)] {
        let host = Host::new(
            if dark {
                "surface-dark"
            } else {
                "surface-light"
            },
            true,
            width,
            dark,
            true,
            false,
        );
        host.show("utility-text-history", "");
        host.capture("empty-text-history");
        assert_eq!(
            host.execute(
                "utility.fixture.set",
                Some("Owned multiline history Å\nSecond line")
            )["ok"],
            true
        );
        host.show("utility-text-history", "");
        host.capture("text-history");
        assert_eq!(host.execute("utility.fixture.username", None)["ok"], true);
        host.show("utility-username-history", "");
        host.capture("username-history");
        fs::write(host.base.join("utility-hold-read"), b"own hold").unwrap();
        assert_eq!(
            host.rpc(json!({"op":"show","mode":"utility-password-history"}))["ok"],
            true
        );
        host.wait(|s| {
            s["nativeUI"]["utilityBusy"] == true
                && s["nativeUI"]["revision"] == s["nativeUI"]["appliedRevision"]
        });
        let busy = host.capture("busy-password-history");
        assert!(busy["screenText"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s.as_str() == Some("Loading…")));
        assert!(!busy["screenText"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s.as_str() == Some("No passwords yet")));
        host.probe("query", json!({"query":"latest no-match"}));
        fs::write(host.base.join("utility-release"), b"release").unwrap();
        host.settled();
        let view = host.probe("read", json!({}));
        assert_eq!(view["input"], "latest no-match");
        assert_eq!(view["rows"], 0);
        host.capture("latest-empty-password-history");
        fs::write(
            host.profile.join("utilities.json"),
            b"owned invalid profile",
        )
        .unwrap();
        host.show("utility-text-history", "");
        let error = host.capture("invalid-text-history");
        assert!(!error["screenText"].as_array().unwrap().iter().any(|s| s.as_str()==Some("No texts yet")));
        assert!(error["screenText"].as_array().unwrap().iter().any(|s| s
            .as_str()
            .is_some_and(|s| s.contains("restore a valid copy"))));
    }
}
#[test]
fn invalid_keychain_and_missing_complete_fixture_are_preserved() {
    let host = Host::new("denied", true, 760, false, true, false);
    let original = b"invalid owned Keychain entry";
    fs::write(host.base.join("utility-keychain.bin"), original).unwrap();
    let result = host.execute("utility.fixture.password", None);
    assert!(result["ok"] == false && result["actionCompleted"] == true && result["error"].as_str().unwrap().contains("preserved"), "{result}");
    assert_eq!(
        fs::read(host.base.join("utility-keychain.bin")).unwrap(),
        original
    );
    fs::write(host.base.join("utility-denied"), b"owned denial").unwrap();
    assert_ne!(
        host.rpc(json!({"op":"search","mode":"password-history","query":""}))["ok"],
        true
    );
    let unavailable = Host::new("no-security", false, 760, false, false, false);
    let result = unavailable.execute("utility.fixture.password", None);
    assert_ne!(result["ok"], true);
    assert!(result["error"].as_str().unwrap().contains("secure random"));
    assert!(!unavailable.base.join("utility-keychain.bin").exists());
}
#[test]
fn a_request_cancelled_before_the_copy_stops_without_copy_or_history() {
    for same_show in [false, true] {
        let host = Host::new("cancel", true, 760, false, true, !same_show);
        fs::write(host.base.join("utility-hold-random"), b"hold").unwrap();
        host.show("commands", "upassword");
        let socket = host.socket();
        let run = std::thread::spawn(move || {
            rpc(&socket, json!({"op":"execute","id":"utility.fixture.password","values":{}})).unwrap()
        });
        wait_owned_file(&host.base.join("utility-entered-random"));
        let started = Instant::now();
        assert_eq!(host.rpc(json!({"op":"status"}))["ok"], true);
        assert!(started.elapsed() < Duration::from_millis(250));
        if same_show {
            host.show("commands", "upassword");
        }
        let result = run.join().unwrap();
        assert_ne!(result["ok"], true, "{result}");
        assert_eq!(result["utilitiesStorageOutcome"], "unchanged", "{result}");
        fs::write(host.base.join("utility-release"), b"release").unwrap();
        std::thread::sleep(Duration::from_millis(150));
        assert!(!host.base.join("utility-keychain.bin").exists());
        assert!(!host.trace().contains("snippet-write") && !host.trace().contains("snippet-post"));
        assert_eq!(host.events("read"), 0);
    }
}

#[test]
fn the_command_line_says_when_a_copied_value_still_waits_or_was_not_kept() {
    for existing in [false, true] {
        let host = Host::new("held-write", true, 760, false, true, true);
        if existing { fs::write(host.base.join("utility-keychain.bin"), b"[]").unwrap(); }
        fs::write(host.base.join("utility-hold-write"), b"hold").unwrap();
        host.show("commands", "upassword");
        let response = host.execute("utility.fixture.password", None);
        assert_eq!(response["ok"], true, "{response}");
        assert_eq!(response["utilitiesStorageOutcome"], "unknown", "{response}");
        assert_eq!(response["utilitiesReconciliationRequired"], true);
        assert!(response["durabilityWarning"].as_str().unwrap().contains("still waits"), "{response}");
        assert!(host.trace().contains("snippet-write"));
        fs::write(host.base.join("utility-release"), b"release").unwrap();
        assert_eq!(host.kept(1).len(), 1);
        let response = host.execute("utility.fixture.credentials", None);
        assert_eq!((&response["ok"], &response["utilitiesStorageOutcome"]), (&json!(true), &json!("published")), "{response}");
        fs::write(host.base.join("utility-denied"), b"owned denial").unwrap();
        let response = host.execute("utility.fixture.password", None);
        assert_eq!((&response["ok"], &response["actionCompleted"], &response["utilitiesStorageOutcome"]), (&json!(false), &json!(true), &json!("unchanged")), "{response}");
        assert!(response["error"].as_str().unwrap().starts_with("Copied, but not kept in Password History."), "{response}");
        assert_eq!(host.kept(2).len(), 2);
    }
}

fn wait_owned_file(path: &Path) {
    let end = Instant::now() + Duration::from_secs(3);
    while !path.exists() {
        assert!(Instant::now() < end, "Missing owned witness {}", path.display());
        std::thread::sleep(Duration::from_millis(5));
    }
}
fn required_utilities(config: &mut Value) {
    for command in config["commands"].as_array_mut().unwrap() {
        if command["id"].as_str().is_some_and(|s| s.starts_with("utility.fixture.")) {
            command["inputPrompt"] = json!("Owned required");
        }
    }
    config["commands"].as_array_mut().unwrap().push(json!({"id":"utility.fixture.disabled","title":"Disabled Utility","kind":"builtin","target":"utility-set-text","inputPrompt":"Owned required","aliases":["udisabled"],"enabled":false}));
}
#[test]
fn repair_same_show_and_distinct_query_preserve_new_loading_while_old_read_is_held() {
    for same in [true, false] {
        let host = Host::new(if same {"repair-same"} else {"repair-distinct"}, true, 760, true, true, false);
        fs::write(host.base.join("utility-hold-read"), b"hold").unwrap();
        assert_eq!(host.rpc(json!({"op":"show","mode":"utility-password-history","query":""}))["ok"],true);
        wait_owned_file(&host.base.join("utility-entered-read"));
        host.wait(|s|s["nativeUI"]["utilityBusy"]==true);
        let query = if same {""} else {"new distinct query"};
        assert_eq!(host.rpc(json!({"op":"show","mode":"utility-password-history","query":query}))["ok"],true);
        // Observe multiple real owner polls while the first uninterruptible SDK read remains held.
        let until=Instant::now()+Duration::from_millis(220);
        let mut observations=vec![];
        while Instant::now()<until {
            let status=host.rpc(json!({"op":"status"}));
            assert_eq!(status["result"]["nativeUI"]["utilityBusy"],true,"{status}");
            observations.push(status);
            std::thread::sleep(Duration::from_millis(15));
        }
        let screen=host.capture("replacement-still-loading");
        assert!(screen["screenText"].as_array().unwrap().iter().any(|s|s=="Loading…"));
        assert!(!screen.to_string().contains("expired or was cancelled"));
        assert_eq!(host.probe("read",json!({}))["input"],query);
        fs::write(host.out.join("held-observations.json"),serde_json::to_vec_pretty(&observations).unwrap()).unwrap();
        fs::write(host.base.join("utility-release"),b"release").unwrap();
        host.settled();
        host.capture("replacement-completed");
    }
}
#[test]
fn repair_required_input_validation_precedes_all_utility_admission_and_preserves_dryrun_disabled() {
    let host=Host::configured("repair-validation",true,760,false,true,false,required_utilities);
    let original=json!({"savedText":"Owned original","textHistory":[],"usernameHistory":[]}).to_string();
    fs::write(host.profile.join("utilities.json"),&original).unwrap();
    let before_log=host.rpc(json!({"op":"logs"}));
    let invalid=[
        (json!({}),"Enter Owned required."),
        (json!({"input":""}),"Enter Owned required."),
        (json!({"input":" \t\r\n"}),"Enter Owned required."),
        (json!({"input":"\u{2003}"}),"Enter Owned required."),
        (json!({"input":"\u{0085}\u{00a0}\u{2009}\u{2028}\u{2029}\u{3000}"}),"Enter Owned required."),
        (Value::Null,"Input values must be strings."),
        (json!({"input":null}),"Input values must be strings."),
        (json!({"input":42}),"Input values must be strings."),
        (json!([]),"Input values must be strings."),
        (json!({"input":"valid","extra":{}}),"Input values must be strings."),
    ];
    let mut evidence=vec![];
    for name in ["set","paste","password","username","texts","passwords","usernames"] {
        for (values,error) in &invalid {
            let response=host.rpc(json!({"op":"execute","id":format!("utility.fixture.{name}"),"values":values}));
            assert_eq!(response["ok"],false,"{response}");
            assert_eq!(response["error"],*error,"{response}");
            evidence.push(json!({"command":name,"values":values,"response":response}));
        }
    }
    let absent=host.rpc(json!({"op":"execute","id":"utility.fixture.set"}));
    assert_eq!(absent["error"],"Enter Owned required.");
    let disabled=host.rpc(json!({"op":"execute","id":"utility.fixture.disabled","values":{"input":"valid"}}));
    assert_eq!(disabled["error"],"Command is disabled.");
    let dry=host.rpc(json!({"op":"execute","id":"utility.fixture.set","values":null,"dryRun":true}));
    assert_eq!(dry["ok"],true);assert_eq!(dry["dryRun"],true);
    assert_eq!(host.rpc(json!({"op":"execute","id":"utility.fixture.disabled","dryRun":true}))["error"],"Command is disabled.");
    assert_eq!(fs::read_to_string(host.profile.join("utilities.json")).unwrap(),original);
    assert!(!host.base.join("utility-keychain.bin").exists());
    assert!(!host.base.join("utility-security-events").exists());
    assert_eq!(host.rpc(json!({"op":"logs"})),before_log);
    let valid=host.rpc(json!({"op":"execute","id":"utility.fixture.set","values":{"input":"  Owned valid Ω  ","extra":"accepted string"}}));
    assert_eq!(valid["ok"],true,"{valid}");
    let profile:Value=serde_json::from_slice(&fs::read(host.profile.join("utilities.json")).unwrap()).unwrap();
    assert_eq!(profile["savedText"],"  Owned valid Ω  ");
    let zero_width=host.execute("utility.fixture.set",Some("\u{200b}"));
    assert_eq!(zero_width["error"],"Enter Owned required.","{zero_width}");
    for name in ["texts","passwords","usernames"] {
        let response=host.execute(&format!("utility.fixture.{name}"),Some("valid"));
        assert_eq!(response["ok"],true,"{response}");host.settled();
    }
    fs::write(host.out.join("input-validation.json"),serde_json::to_vec_pretty(&evidence).unwrap()).unwrap();
}
#[test]
fn repair_native_prompted_history_uses_inline_and_expanded_return_and_cancellation() {
    let host=Host::configured("repair-native-prompt",true,600,false,true,false,required_utilities);
    for expanded in [false,true] {
        host.show("commands","utexts");host.key(36,"\r",0);
        host.wait(|s|s["nativeUI"]["editorOpen"]==true);
        assert_eq!(host.probe("read",json!({}))["runInputInline"],true);
        if expanded {host.key(36,"\r",1<<20);host.settled();}
        let type_action=if expanded {"run-input-type"} else {"run-inline-type"};
        host.probe(type_action,json!({"text":"\u{2003}"}));host.key(36,"\r",if expanded {1<<20} else {0});
        host.wait(|s|s["nativeUI"]["editorOpen"]==true);
        let until=Instant::now()+Duration::from_millis(80);while Instant::now()<until {std::thread::sleep(Duration::from_millis(5));}
        let rejected=host.capture(if expanded {"expanded-required"} else {"inline-required"});
        assert!(rejected.to_string().contains("Enter Owned required."),"{rejected}");
        assert!(host.rpc(json!({"op":"status"}))["result"]["nativeUI"]["utilityMode"].is_null());
        host.probe(type_action,json!({"text":"valid"}));host.key(36,"\r",if expanded {1<<20} else {0});
        host.wait(|s|s["nativeUI"]["utilityMode"]=="utility-text-history"&&s["nativeUI"]["editorOpen"]==false);
        host.settled();host.capture(if expanded {"expanded-opened-history"} else {"inline-opened-history"});
    }
    for expanded in [false,true] {
        host.show("commands","utexts");host.key(36,"\r",0);host.wait(|s|s["nativeUI"]["editorOpen"]==true);
        if expanded {host.key(36,"\r",1<<20);host.settled();}
        host.probe(if expanded {"run-input-type"} else {"run-inline-type"},json!({"text":"valid stale submission"}));
        host.probe("schedule-input-submit",json!({}));
        let socket=host.socket();
        let hold=std::thread::spawn(move||rpc(&socket,json!({"op":"native.delay","executionBarrier":true,"holdOwner":true})).unwrap());
        wait_owned_file(&host.profile.join("owner-delay-started"));
        wait_owned_file(&host.profile.join("input-submit-fired"));
        fs::write(host.profile.join("owner-delay-release"),b"release after actual cancellation").unwrap();
        assert_eq!(hold.join().unwrap()["ok"],true);
        host.wait(|s|s["nativeUI"]["editorOpen"]==false);
        std::thread::sleep(Duration::from_millis(60));
        assert!(host.rpc(json!({"op":"status"}))["result"]["nativeUI"]["utilityMode"].is_null());
        fs::remove_file(host.profile.join("input-submit-fired")).unwrap();
        fs::remove_file(host.profile.join("owner-delay-started")).unwrap();
        fs::remove_file(host.profile.join("owner-delay-release")).unwrap();
        fs::remove_file(host.profile.join("owner-delay-finished")).unwrap();
    }
    host.show("commands","udisabled valid");
    assert_ne!(host.rpc(json!({"op":"status"}))["result"]["nativeUI"]["editorOpen"],true);
    assert!(!host.profile.join("utilities.json").exists());
    assert!(!host.base.join("utility-keychain.bin").exists());
}

#[test]
fn quick_capture_ids_use_native_return_shift_return_ime_and_single_submission_in_both_entries() {
    let parent = PathBuf::from(std::env::var_os("RUYCAST_NATIVE_TEST_FIXTURE_DIR").unwrap());
    let markers = parent.join(format!("q{:x}", std::process::id()));
    fs::DirBuilder::new().mode(0o700).create(&markers).unwrap();
    for (index, id) in ["capture.quick-note", "capture.quick-task"].into_iter().enumerate() {
        for alias_entry in [false, true] {
            let marker = markers.join(format!("{index}-{alias_entry}"));
            let host = Host::configured("qc", true, 760, false, false, false, |config| {
                // This is an ordinary script target override, as supported by the
                // original ID-based editor classification. It touches only marker.
                config["commands"] = json!([{"id":id,"title":"Owned quick capture","kind":"script","target":env!("CARGO_BIN_EXE_private-results-fixture"),"arguments":["fake","wait",marker,"{\"ok\":true}","{input}"],"inputPrompt":"Owned input","aliases":["qcapture"],"timeout":8}]);
            });
            host.show("commands", if alias_entry {"qcapture First line"} else {"qcapture"});
            if !alias_entry {
                host.key(36, "\r", 0);
            }
            host.wait(|status| status["nativeUI"]["editorOpen"] == true);
            host.settled();
            assert_eq!(host.probe("read", json!({}))["runInputInline"], true);
            host.key(36, "\r", 1 << 20);
            host.settled();
            let view = host.probe("read", json!({}));
            assert_eq!(view["formVisible"], true, "{view}");
            assert_eq!(view["runInputInline"], false);
            if !alias_entry {
                host.probe("run-input-type", json!({"text":"First line"}));
            }
            host.key(36, "\r", 1 << 17);
            host.probe("run-input-type", json!({"text":"Second line Ω"}));
            let input = host.probe("run-input-read", json!({}));
            assert_eq!(input["text"], "First line\nSecond line Ω");
            assert_eq!(input["focused"], true);
            host.probe("editor-mark", json!({}));
            host.key(36, "\r", 0);
            assert!(!marker.exists(), "IME confirmation must not execute {id}");
            assert_eq!(host.probe("run-input-read", json!({}))["pending"], false);
            host.probe("editor-unmark", json!({}));
            host.key(36, "\r", if alias_entry { 1 << 20 } else { 0 });
            wait_owned_file(&marker);
            // The already existing fake holds its one actual execution for four
            // seconds. A second genuine Return must not admit a second job.
            host.key(36, "\r", 0);
            host.wait(|status| status["nativeUI"]["editorOpen"] != true);
            assert_eq!(fs::read_to_string(&marker).unwrap(), "run\n");
            let capture = host.capture(&format!("capture-{index}-{alias_entry}"));
            assert_eq!(capture["windowShown"], false);
            let log = host.rpc(json!({"op":"logs"}));
            assert!(!log.to_string().contains("First line"));
            assert!(!log.to_string().contains("Second line Ω"));
        }
    }
    let ordinary_marker = markers.join("ordinary");
    let host = Host::configured("qordinary", true, 760, false, false, false, |config| {
        config["commands"] = json!([{"id":"ordinary.input","title":"Owned ordinary input","kind":"script","target":env!("CARGO_BIN_EXE_private-results-fixture"),"arguments":["fake","write",ordinary_marker,"{\"ok\":true}","{input}"],"inputPrompt":"Owned input","aliases":["qordinary"]}]);
    });
    host.show("commands", "qordinary");
    host.key(36, "\r", 0);
    host.wait(|status| status["nativeUI"]["editorOpen"] == true);
    host.key(36, "\r", 1 << 20);
    host.settled();
    host.probe("run-input-type", json!({"text":"Ordinary"}));
    host.key(36, "\r", 0);
    host.probe("run-input-type", json!({"text":"multiline"}));
    assert_eq!(host.probe("run-input-read", json!({}))["text"], "Ordinary\nmultiline");
    assert!(!ordinary_marker.exists());
    host.probe("cancel-editor", json!({}));
    assert!(!ordinary_marker.exists());
    drop(host);
    fs::remove_dir_all(markers).unwrap();
}
#[test]
fn paste_text_menu_adds_and_opens_set_text_when_it_is_missing() {
    // An imported configuration may have Paste Text without Set Text.
    let host = Host::configured("paste-set-text", true, 600, false, true, false, |config: &mut Value| {
        config["commands"].as_array_mut().unwrap().retain(|c| c["target"] != "utility-set-text");
    });
    let set_text_count = || {
        let config: Value = serde_json::from_slice(&fs::read(host.profile.join("config.json")).unwrap()).unwrap();
        config["commands"].as_array().unwrap().iter().filter(|c| c["target"] == "utility-set-text").count()
    };
    assert_eq!(set_text_count(), 0);
    for (round, text) in ["Owned first text", "Owned second text"].into_iter().enumerate() {
        host.show("commands", "upaste");
        host.key(40, "k", 1 << 20);
        let end = Instant::now() + Duration::from_secs(6);
        let menu = loop {
            let read = host.probe("read", json!({}));
            if read["actionsVisible"] == true {
                break read;
            }
            assert!(Instant::now() < end, "{read}");
            std::thread::sleep(Duration::from_millis(10));
        };
        let labels = menu["actionLabels"].as_array().unwrap();
        let index = labels.iter().position(|l| l == "Set Text…").unwrap_or_else(|| panic!("{labels:?}"));
        assert_eq!(menu["actionShortcuts"][index], "⌘ T", "{menu}");
        host.probe("action-button", json!({"index": index}));
        host.wait(|s| s["nativeUI"]["editorOpen"] == true);
        host.probe("run-inline-type", json!({"text": text}));
        host.key(36, "\r", 0);
        host.wait(|s| s["nativeUI"]["editorOpen"] == false);
        host.settled();
        let end = Instant::now() + Duration::from_secs(6);
        loop {
            let saved: Value = fs::read(host.profile.join("utilities.json"))
                .ok()
                .and_then(|bytes| serde_json::from_slice(&bytes).ok())
                .unwrap_or_default();
            if saved["savedText"] == text {
                break;
            }
            assert!(Instant::now() < end, "round {round}: {saved}");
            std::thread::sleep(Duration::from_millis(10));
        }
        // Added once, then reused.
        assert_eq!(set_text_count(), 1);
    }
}
#[test]
fn paste_text_types_an_older_text_from_history_and_keeps_the_saved_text() {
    for dark in [false, true] {
        let host = Host::new(if dark { "type-history-dark" } else { "type-history-light" }, true, 600, dark, true, false);
        for text in ["NL91 ABNA 0417 1643 00", "Main Street 1"] {
            assert_eq!(host.execute("utility.fixture.set", Some(text))["ok"], true);
        }
        host.show("commands", "upaste");
        host.key(40, "k", 1 << 20);
        let end = Instant::now() + Duration::from_secs(6);
        let menu = loop {
            let read = host.probe("read", json!({}));
            if read["actionsVisible"] == true {
                break read;
            }
            assert!(Instant::now() < end, "{read}");
            std::thread::sleep(Duration::from_millis(10));
        };
        let labels = menu["actionLabels"].as_array().unwrap();
        let index = labels.iter().position(|l| l == "Type from History…").unwrap_or_else(|| panic!("{labels:?}"));
        assert_eq!(menu["actionShortcuts"][index], "⌘ Y", "{menu}");
        host.capture(if dark { "paste-text-menu-dark" } else { "paste-text-menu-light" });
        // ⌘Y opens Text History from Paste Text, with the menu open too.
        host.key(16, "y", 1 << 20);
        host.wait(|s| {
            s["nativeUI"]["utilityMode"] == "utility-text-history"
                && s["nativeUI"]["rows"] == 2
                && s["nativeUI"]["revision"] == s["nativeUI"]["appliedRevision"]
        });
        host.settled();
        host.capture(if dark { "type-from-history-dark" } else { "type-from-history-light" });
        // The older entry, then ⌘Return: Type Text.
        host.probe("query", json!({"query":"NL91"}));
        host.settled();
        let view = host.probe("read", json!({}));
        assert_eq!(view["rows"], 1, "{view}");
        host.key(36, "\r", 1 << 20);
        host.wait(|s| s["snippetRequestsRunning"] == 0 && s["nativeUI"]["visible"] == false);
        let trace = fs::read_to_string(host.base.join("workspace-trace.jsonl")).unwrap();
        let posts: Vec<Value> = trace
            .lines()
            .filter_map(|line| serde_json::from_str::<Value>(line).ok())
            .filter(|event| event["phase"] == "snippet-post")
            .collect();
        let typed: String = posts
            .iter()
            .filter(|e| e["down"] == true)
            .map(|e| e["text"].as_str().unwrap_or("?").to_owned())
            .collect();
        assert_eq!(typed, "NL91 ABNA 0417 1643 00");
        assert!(posts.iter().all(|e| e["key"] != 9 && e["flags"] == 0), "{posts:?}");
        assert!(
            !trace.contains("\"snippet-write\"") && !trace.contains("\"snippet-clear\""),
            "Type Text must leave the clipboard alone"
        );
        let disk: Value =
            serde_json::from_slice(&fs::read(host.profile.join("utilities.json")).unwrap()).unwrap();
        assert_eq!(disk["savedText"], "Main Street 1", "typing does not change the saved text");
        let log = fs::read_to_string(host.profile.join("command-log.json")).unwrap_or_default();
        assert!(!log.contains("NL91"), "typed text never reaches the activity log");
    }
}

const PRIVATE: &str = "Quiet Harbour 77";
const CMD: u64 = 1 << 20;
const SHIFT: u64 = 1 << 17;
const CTRL: u64 = 1 << 18;
/// Waits until the launcher shows what the test asks for.
#[track_caller]
fn seen(host: &Host, wanted: impl Fn(&Value) -> bool) -> Value {
    let end = Instant::now() + Duration::from_secs(6);
    loop {
        let read = host.probe("read", json!({}));
        if wanted(&read) {
            return read;
        }
        assert!(Instant::now() < end, "{read}");
        std::thread::sleep(Duration::from_millis(10));
    }
}
fn says(read: &Value, text: &str) -> bool {
    read["screenText"].to_string().contains(text)
}
fn texts(host: &Host) -> Value {
    serde_json::from_slice(&fs::read(host.profile.join("utilities.json")).unwrap()).unwrap()
}
#[track_caller]
fn notice(host: &Host, text: &str) -> Value {
    let end = Instant::now() + Duration::from_secs(6);
    loop {
        let read = host.probe("notice-read", json!({}));
        if read["text"].as_str().is_some_and(|shown| shown.contains(text)) {
            return read;
        }
        assert!(Instant::now() < end, "{read}");
        std::thread::sleep(Duration::from_millis(10));
    }
}
/// Everything Ruycast shows, answers or writes, except the file of the texts.
fn nowhere(host: &Host, step: &str) {
    let read = host.probe("read", json!({})).to_string();
    let mut told = vec![("window", read), ("notice", host.probe("notice-read", json!({})).to_string())];
    for op in ["status", "logs", "analytics.export", "usage"] {
        told.push((op, host.rpc(json!({"op":op})).to_string()));
    }
    told.push(("command line", host.cli(&["search", "", "--mode", "text-history"]).to_string()));
    told.push(("status command", host.cli(&["status"]).to_string()));
    let mut open = vec![host.profile.clone()];
    while let Some(folder) = open.pop() {
        for file in fs::read_dir(folder).unwrap().flatten().map(|file| file.path()) {
            if file.is_dir() {
                open.push(file);
            } else if file.is_file() && file.file_name().is_some_and(|name| name != "utilities.json") {
                told.push(("file", format!("{} {}", file.display(), String::from_utf8_lossy(&fs::read(&file).unwrap_or_default()))));
            }
        }
    }
    for log in ["stdout.log", "stderr.log"] {
        told.push((log, fs::read_to_string(host.out.join(log)).unwrap()));
    }
    for (place, text) in told {
        assert!(!text.contains("Quiet") && !text.contains("Harbour"), "{step}: the text is in {place}");
    }
}
#[test]
fn a_text_gets_a_name_and_a_mask_and_is_deleted_and_brought_back() {
    for dark in [false, true] {
        let host = Host::new(if dark { "masked-dark" } else { "masked-light" }, true, 760, dark, true, false);
        let picture = |name: &str| drop(host.capture(&format!("{name}-{}", if dark { "dark" } else { "light" })));
        for text in [PRIVATE, "Plain words", "Last words"] {
            assert_eq!(host.execute("utility.fixture.set", Some(text))["ok"], true);
        }
        host.show("text-history", "");
        seen(&host, |read| read["rows"] == 3 && says(read, PRIVATE));
        for _ in 0..2 {
            host.key(125, "\u{f701}", 0);
        }
        seen(&host, |read| read["selectedRow"] == 2);
        host.key(46, "m", CMD | SHIFT);
        seen(&host, |read| says(read, "•••• · 16 characters"));
        nowhere(&host, "masked");
        // The form for the name has no word of the text either.
        host.key(14, "e", CMD);
        seen(&host, |read| read["formVisible"] == true && says(read, "Name Text"));
        host.probe("command-type", json!({"text":"Mooring place"}));
        picture("text-name-form");
        nowhere(&host, "naming");
        host.key(36, "\r", CMD);
        let read = seen(&host, |read| read["formVisible"] == false && says(read, "Mooring place"));
        assert_eq!((&read["selectedRow"], &read["rows"]), (&json!(2), &json!(3)), "the row stays selected");
        notice(&host, "Text named “Mooring place”.");
        host.probe("read", json!({}));
        picture("text-history-masked");
        nowhere(&host, "named");
        // The command line names it, and has no way to the text.
        let rows = host.cli(&["search", "", "--mode", "text-history"]);
        assert!(rows.to_string().contains("Mooring place") && rows.to_string().contains("Plain words"), "{rows}");
        host.key(40, "k", CMD);
        let menu = seen(&host, |read| read["actionsVisible"] == true);
        for (label, keys) in [("Name…", "⌘ E"), ("Unmask", "⇧ ⌘ M"), ("Delete", "⌃ X")] {
            let at = menu["actionLabels"].as_array().unwrap().iter().position(|own| own == label).unwrap_or_else(|| panic!("{label}: {menu}"));
            let own: Vec<_> = menu["actionShortcuts"][at].as_str().unwrap().split(' ').collect();
            assert!(keys.split(' ').all(|key| own.contains(&key)) && own.len() == keys.split(' ').count(), "{label}: {menu}");
        }
        picture("text-history-menu");
        nowhere(&host, "menu");
        host.key(53, "\u{1b}", 0);
        seen(&host, |read| read["actionsVisible"] == false);
        // Searching for what is in it finds nothing.
        for (query, rows) in [("Quiet", 0), ("77", 0), ("16", 0), ("mooring", 1)] {
            host.probe("query", json!({"query":query}));
            host.settled();
            assert_eq!(host.probe("read", json!({}))["rows"], rows, "{query}");
            assert_eq!(host.search("text-history", query).as_array().unwrap().len(), rows, "{query}");
        }
        // Use it, so that it is the text of Paste Text. Then delete it.
        let id = host.search("text-history", "mooring")[0]["id"].as_str().unwrap().to_owned();
        assert_eq!(host.cli(&["run", &id])["ok"], true);
        assert_eq!(texts(&host)["savedText"], PRIVATE);
        let before = texts(&host);
        host.show("text-history", "mooring");
        seen(&host, |read| read["rows"] == 1);
        host.key(7, "x", CTRL);
        let said = notice(&host, "“Mooring place” deleted. Paste Text has no text now.");
        assert_eq!(said["undo"], true, "{said}");
        nowhere(&host, "deleted");
        let file = fs::read_to_string(host.profile.join("utilities.json")).unwrap();
        assert!(!file.contains("Quiet") && !file.contains("Mooring"), "nothing of it is left on disk");
        seen(&host, |read| read["rows"] == 0);
        host.key(6, "z", CMD);
        notice(&host, "“Mooring place” is back.");
        seen(&host, |read| read["rows"] == 1 && says(read, "Mooring place"));
        assert_eq!(texts(&host), before);
        nowhere(&host, "back");
        // Type Text types the text itself.
        host.key(36, "\r", CMD);
        host.wait(|s| s["snippetRequestsRunning"] == 0 && s["nativeUI"]["visible"] == false);
        let typed: String = host
            .trace()
            .lines()
            .filter_map(|line| serde_json::from_str::<Value>(line).ok())
            .filter(|event| event["phase"] == "snippet-post" && event["down"] == true)
            .map(|event| event["text"].as_str().unwrap_or("?").to_owned())
            .collect();
        assert_eq!(typed, PRIVATE);
        nowhere(&host, "typed");
    }
}
/// Holds the next save of the app: `save` before it takes the lock of the
/// file, `saved` after the file was written.
struct Hold(PathBuf);
impl Hold {
    fn at(host: &Host, point: &str) -> Self {
        let file = host.profile.join(format!("test-hold-{point}"));
        fs::write(&file, b"").unwrap();
        Self(file)
    }
    #[track_caller]
    fn entered(&self) {
        wait_owned_file(&PathBuf::from(format!("{}-entered", self.0.display())));
    }
}
impl Drop for Hold {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
        let _ = fs::remove_file(format!("{}-entered", self.0.display()));
    }
}
/// Another process puts one more text in the file, which it does not lock.
fn outside(host: &Host, text: &str) {
    let mut file = texts(host);
    file["textHistory"].as_array_mut().unwrap().insert(0, json!({"value":text,"created":"2026-12-26T00:00:00Z"}));
    let copy = host.base.join("outside.json");
    fs::write(&copy, serde_json::to_vec(&file).unwrap()).unwrap();
    assert!(Command::new("/bin/cp").arg(&copy).arg(host.profile.join("utilities.json")).status().unwrap().success());
}
fn secrets(host: &Host) -> Vec<String> {
    let file = texts(host);
    let masked = file["textHistory"].as_array().unwrap().iter().filter(|entry| entry["secret"] == true);
    masked.map(|entry| entry["value"].as_str().unwrap().to_owned()).collect()
}
/// A host with three texts that shows them, with the private one selected.
fn with_texts(name: &str) -> Host {
    let host = Host::new(name, true, 760, false, true, false);
    for text in ["Last words", "Plain words", PRIVATE] {
        assert_eq!(host.execute("utility.fixture.set", Some(text))["ok"], true);
    }
    host.show("text-history", "");
    seen(&host, |read| read["rows"] == 3 && read["selectedRow"] == 0 && says(read, PRIVATE));
    host
}
fn readable(read: &Value) -> bool {
    let words = format!("{} {}", read["screenText"], read["accessibilityText"]);
    words.contains("Quiet") || words.contains("Harbour")
}
#[test]
fn a_change_does_not_undo_what_another_process_saved() {
    let host = with_texts("mask-together");
    // The app has read the file. Another process writes it before the app does.
    let hold = Hold::at(&host, "save");
    host.key(46, "m", CMD | SHIFT);
    hold.entered();
    outside(&host, "From outside");
    drop(hold);
    let said = notice(&host, "Utilities history changed");
    assert_eq!(said["success"], false, "{said}");
    let read = seen(&host, |read| read["rows"] == 4 && says(read, "From outside"));
    assert!(texts(&host).to_string().contains("From outside") && secrets(&host).is_empty(), "{read}");
    // Once more, now with nobody in between.
    host.probe("query", json!({"query":"Quiet"}));
    seen(&host, |read| read["rows"] == 1);
    host.key(46, "m", CMD | SHIFT);
    notice(&host, "Text masked.");
    assert_eq!(secrets(&host), [PRIVATE]);
    assert!(texts(&host).to_string().contains("From outside"));
    // Imports by the command line while the app masks and unmasks.
    host.probe("query", json!({"query":"Plain"}));
    seen(&host, |read| read["rows"] == 1);
    let presses = std::thread::scope(|scope| {
        let host = &host;
        let imports = scope.spawn(move || {
            for index in 0..8 {
                let path = host.base.join(format!("import-{index}.json"));
                let entry = json!({"value":format!("imported {index}"),"created":"2026-12-26T00:00:00Z"});
                fs::write(&path, serde_json::to_vec(&json!({"textHistory":[entry],"usernameHistory":[]})).unwrap()).unwrap();
                let answer = host.cli(&["utilities", "import", &format!("@{}", path.display())]);
                assert_eq!(answer["added"].as_u64().or(answer["result"]["added"].as_u64()), Some(1), "{answer}");
            }
        });
        let mut presses = 0;
        // Every press has to reach the file, masked or shown again.
        while !imports.is_finished() || presses == 0 {
            host.probe("query", json!({"query":""}));
            seen(host, |read| read["rows"].as_u64().unwrap() >= 4 && read["selectedRow"] == 0);
            let before = secrets(host).len();
            host.key(46, "m", CMD | SHIFT);
            let end = Instant::now() + Duration::from_secs(5);
            while secrets(host).len() == before {
                assert!(Instant::now() < end, "press {presses} was not saved");
                std::thread::sleep(Duration::from_millis(5));
            }
            let next = if secrets(host).len() > before { "Unmask" } else { "Mask" };
            seen(host, |read| read["availableActions"].as_array().unwrap().iter().any(|action| action == next));
            presses += 1;
        }
        imports.join().unwrap();
        presses
    });
    let history = texts(&host)["textHistory"].as_array().unwrap().clone();
    assert_eq!(history.len(), 12, "{history:?}");
    assert_eq!(history.iter().filter(|entry| entry["value"].as_str().unwrap().starts_with("imported ")).count(), 8);
    assert!(secrets(&host).contains(&PRIVATE.to_owned()));
    assert_eq!(secrets(&host).len(), 1 + presses % 2, "every mask and unmask is in the file");
}
#[test]
fn a_masked_text_goes_at_once_behind_a_menu_or_form_that_was_opened_early() {
    for (code, letter) in [(40, "k"), (14, "e")] {
        let host = with_texts("masked-early");
        let hold = Hold::at(&host, "save");
        host.key(46, "m", CMD | SHIFT);
        hold.entered();
        host.key(code, letter, CMD);
        let open = move |read: &Value| read["actionsVisible"] == (letter == "k") && read["formVisible"] == (letter == "e");
        let read = seen(&host, open);
        assert!(letter == "e" || readable(&read), "it is not saved yet: {read}");
        drop(hold);
        let end = Instant::now() + Duration::from_secs(6);
        while secrets(&host).is_empty() {
            assert!(Instant::now() < end, "not saved");
            std::thread::sleep(Duration::from_millis(5));
        }
        // Without closing the menu or the form.
        let read = seen(&host, |read| open(read) && !readable(read));
        assert_eq!(read["selectedRow"], 0, "{read}");
        host.capture(&format!("masked-behind-{letter}"));
        nowhere(&host, "opened early");
        host.key(53, "\u{1b}", 0);
        let read = seen(&host, |read| read["actionsVisible"] == false && read["formVisible"] == false);
        assert!(!readable(&read) && says(&read, "•••• · 16 characters"), "{read}");
    }
}
#[test]
fn a_name_is_saved_after_a_search_by_somebody_else_and_a_refusal_shows_the_new_list() {
    let host = with_texts("name-with-company");
    host.key(14, "e", CMD);
    seen(&host, |read| read["formVisible"] == true);
    host.probe("command-type", json!({"text":"Mooring place"}));
    assert_eq!(host.search("text-history", "Plain").as_array().unwrap().len(), 1);
    assert!(host.cli(&["search", "nothing", "--mode", "text-history"])["result"].as_array().unwrap().is_empty());
    host.key(36, "\r", CMD);
    seen(&host, |read| read["formVisible"] == false && says(read, "Mooring place"));
    // The text goes while its form is open: the form says so, and behind it is
    // the list as it is now.
    host.key(14, "e", CMD);
    seen(&host, |read| read["formVisible"] == true);
    let mut file = texts(&host);
    file["textHistory"].as_array_mut().unwrap().remove(0);
    fs::write(host.profile.join("utilities.json"), serde_json::to_vec(&file).unwrap()).unwrap();
    host.key(36, "\r", CMD);
    seen(&host, |read| read["formVisible"] == true && says(read, "no longer in the history"));
    host.key(53, "\u{1b}", 0);
    // Its neighbour is selected, so the keys go on.
    let read = seen(&host, |read| read["formVisible"] == false && read["rows"] == 2 && !says(read, "Mooring place"));
    assert_eq!(read["selectedRow"], 0, "{read}");
    host.key(125, "\u{f701}", 0);
    seen(&host, |read| read["selectedRow"] == 1);
    host.key(14, "e", CMD);
    seen(&host, |read| read["formVisible"] == true);
    host.probe("command-type", json!({"text":"Pier"}));
    let hold = Hold::at(&host, "save");
    host.key(36, "\r", CMD);
    hold.entered();
    outside(&host, "From outside");
    drop(hold);
    seen(&host, |read| read["formVisible"] == true && says(read, "Utilities history changed"));
    host.key(53, "\u{1b}", 0);
    let read = seen(&host, |read| read["formVisible"] == false && read["rows"] == 3);
    assert_eq!(read["selectedRow"], 2, "the same text: {read}");
    // With the menu open it stays the menu of this text.
    let refused = |change: &dyn Fn()| {
        let hold = Hold::at(&host, "save");
        host.key(46, "m", CMD | SHIFT);
        hold.entered();
        host.key(40, "k", CMD);
        seen(&host, |read| read["actionsVisible"] == true);
        change();
        drop(hold);
        notice(&host, "Utilities history changed");
    };
    refused(&|| outside(&host, "Once more"));
    let read = seen(&host, |read| read["rows"] == 4);
    assert_eq!((&read["selectedRow"], &read["actionsVisible"]), (&json!(3), &json!(true)), "{read}");
    for action in ["Name…", "Mask", "Delete"] {
        assert!(read["actionLabels"].as_array().unwrap().iter().any(|label| label == action), "{action}: {read}");
    }
    host.key(53, "\u{1b}", 0);
    seen(&host, |read| read["actionsVisible"] == false && read["selectedRow"] == 3);
    // When the text itself is gone, its menu goes too.
    refused(&|| {
        let mut file = texts(&host);
        file["textHistory"].as_array_mut().unwrap().retain(|entry| entry["value"] != "Last words");
        fs::write(host.profile.join("utilities.json"), serde_json::to_vec(&file).unwrap()).unwrap();
    });
    let read = seen(&host, |read| read["rows"] == 3 && read["actionsVisible"] == false);
    assert_eq!(read["selectedRow"], 2, "{read}");
    host.key(14, "e", CMD);
    seen(&host, |read| read["formVisible"] == true);
}
#[test]
fn a_deleted_text_cannot_be_used_through_a_row_of_the_command_line() {
    let host = with_texts("deleted-elsewhere");
    let id = host.search("text-history", "Quiet")[0]["id"].as_str().unwrap().to_owned();
    let run = || host.execute(&id, None);
    host.key(7, "x", CTRL);
    notice(&host, "Text deleted.");
    let said = run();
    assert!(said["ok"] == false && said["error"].as_str().unwrap().contains("expired"), "{said}");
    fn holding(folder: &Path, found: &mut Vec<PathBuf>) {
        for entry in fs::read_dir(folder).unwrap().flatten() {
            let path = entry.path();
            if path.is_dir() {
                holding(&path, found);
            } else if fs::read(&path).is_ok_and(|bytes| String::from_utf8_lossy(&bytes).contains(PRIVATE)) {
                found.push(path);
            }
        }
    }
    let mut found = vec![];
    holding(&host.profile, &mut found);
    assert!(found.is_empty(), "{found:?}");
    // Undo brings it back under the same ID.
    host.key(6, "z", CMD);
    notice(&host, "Text is back.");
    assert_eq!(host.search("text-history", "Quiet")[0]["id"], id);
    assert_eq!(run()["ok"], true);
    assert_eq!(texts(&host)["savedText"], PRIVATE);
    // Another process takes it out of the file.
    let mut file = texts(&host);
    file["textHistory"].as_array_mut().unwrap().remove(0);
    file["savedText"] = Value::Null;
    fs::write(host.profile.join("utilities.json"), serde_json::to_vec(&file).unwrap()).unwrap();
    let said = run();
    assert!(said["ok"] == false && said["error"].as_str().unwrap().contains("expired"), "{said}");
    assert!(!texts(&host).to_string().contains(PRIVATE));
}
#[test]
fn what_became_of_a_change_is_told_when_it_is_late_or_the_launcher_is_closed() {
    let host = with_texts("late-change");
    // Written, but the answer comes after the time for a change has passed.
    let hold = Hold::at(&host, "saved");
    host.key(7, "x", CTRL);
    hold.entered();
    std::thread::sleep(Duration::from_millis(5500));
    assert!(!texts(&host).to_string().contains("Quiet"));
    drop(hold);
    let said = notice(&host, "Text deleted. Paste Text has no text now.");
    assert_eq!((&said["undo"], &said["success"]), (&json!(true), &json!(true)), "{said}");
    seen(&host, |read| read["rows"] == 2);
    host.key(6, "z", CMD);
    notice(&host, "Text is back.");
    seen(&host, |read| read["rows"] == 3 && says(read, PRIVATE));
    assert_eq!(texts(&host)["savedText"], PRIVATE);
    // Refused after the launcher closed.
    let hold = Hold::at(&host, "save");
    host.key(46, "m", CMD | SHIFT);
    hold.entered();
    host.key(53, "\u{1b}", 0);
    host.wait(|status| status["nativeUI"]["visible"] == false);
    outside(&host, "From outside");
    drop(hold);
    let said = notice(&host, "Utilities history changed");
    assert_eq!(said["success"], false, "{said}");
    // An undo that is started in Settings and refused, and then not refused.
    host.show("text-history", "Plain");
    seen(&host, |read| read["rows"] == 1);
    host.key(7, "x", CTRL);
    notice(&host, "Text deleted.");
    assert_eq!(host.rpc(json!({"op":"show","mode":"settings","query":"documents"}))["ok"], true);
    let settings = |action: &str, fields: Value| {
        let mut request = fields;
        (request["op"], request["surface"], request["action"]) = (json!("native.test"), json!("settings"), json!(action));
        let answer = host.rpc(request);
        assert_eq!(answer["ok"], true, "{answer}");
        answer["result"].clone()
    };
    let undo = || {
        let end = Instant::now() + Duration::from_secs(6);
        while !settings("read", json!({}))["availableActions"].to_string().contains("Undo Delete Text") {
            assert!(Instant::now() < end, "{}", settings("read", json!({})));
            std::thread::sleep(Duration::from_millis(10));
        }
        settings("key-event", json!({"code":6,"chars":"z","flags":CMD}));
    };
    let hold = Hold::at(&host, "save");
    undo();
    hold.entered();
    outside(&host, "From outside too");
    drop(hold);
    let said = notice(&host, "Utilities history changed");
    assert_eq!(said["success"], false, "{said}");
    undo();
    notice(&host, "Text is back.");
    let values = texts(&host)["textHistory"].to_string();
    for text in ["From outside", "From outside too", "Plain words", PRIVATE] {
        assert!(values.contains(text), "{text}");
    }
}

#[test]
fn generated_credentials_copy_concealed_on_two_lines_and_keep_the_password_history() {
    let host = Host::new("credentials", true, 600, false, true, false);
    assert_eq!(host.cli(&["run", "ucredentials"])["ok"], true);
    let expected = "LunarGladiator10\nBerry-Beaver-Bean-Beacon-54";
    let board = host.probe("utility-board", json!({}));
    assert_eq!(board["concealed"], true, "{board}");
    assert_eq!(board["textSHA256"], format!("{:x}", Sha256::digest(expected.as_bytes())));
    assert!(host.search("username-history", "lunar").as_array().unwrap().is_empty(), "one write per operation");
    let passwords = host.search("password-history", "");
    assert_eq!(passwords.as_array().unwrap().len(), 1);
    for op in ["logs", "analytics.export", "usage"] {
        let value = host.rpc(json!({"op":op})).to_string();
        assert!(!value.contains("Bean-Beacon") && !value.contains("LunarGladiator"), "{op}");
    }
}
/// macOS asks before it gives the password history to a new build. The person
/// answers with the keyboard, after the question took the focus, or with a
/// click, which is a click outside the launcher.
#[test]
fn any_answer_to_the_keychain_question_leaves_the_generated_value_copied_and_kept() {
    let mut failures = vec![];
    for id in ["password", "credentials"] {
        for answer in ["keyboard", "focus", "click"] {
            let host = Host::new("keychain-answer", true, 760, false, true, false);
            fs::write(host.base.join("utility-hold-read"), b"hold").unwrap();
            host.show("commands", &format!("u{id}"));
            host.key(36, "\r", 0);
            wait_owned_file(&host.base.join("utility-entered-read"));
            // At once: nothing may still depend on the focus or the window.
            if answer == "focus" {
                host.probe("resign-window", json!({}));
                host.probe("resign-app", json!({}));
            }
            if answer == "click" {
                let click = host.rpc(json!({"op":"native.test","action":"outside-click","route":"global-left"}));
                // The launcher went before the question came, and so did what
                // listens for clicks outside it.
                assert_eq!(click, json!({"ok":false,"error":"Owned outside-click lease is not armed"}));
            }
            fs::write(host.base.join("utility-release"), b"release").unwrap();
            let end = Instant::now() + Duration::from_secs(5);
            let mut log;
            loop {
                log = host.rpc(json!({"op":"logs"}));
                let finished = log.to_string().contains("command.finish");
                if finished && (host.base.join("utility-keychain.bin").exists() || Instant::now() >= end) { break; }
                assert!(Instant::now() < end + Duration::from_secs(5), "{log}");
                std::thread::sleep(Duration::from_millis(20));
            }
            if !host.base.join("utility-asked-after-hide").exists() {
                failures.push(format!("{id} answered by {answer}: asked before the launcher was gone"));
            }
            if !log.to_string().contains("\"ok\":true") || host.probe("notice-read", json!({}))["text"] != "Copied" {
                failures.push(format!("{id} answered by {answer}: {} {}", log["result"], host.probe("notice-read", json!({}))));
            }
            let kept = host.base.join("utility-keychain.bin").exists();
            let copied = host.trace().contains("snippet-write");
            if !kept || !copied || log.to_string().contains("expired or was cancelled") {
                failures.push(format!("{id} answered by {answer}: kept={kept} copied={copied} {}", log["result"]));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
/// Return on the best match, and the launcher is closed again.
fn generate(host: &Host, alias: &str) {
    let before = host.trace().matches("snippet-write").count();
    host.show("commands", alias);
    host.key(36, "\r", 0);
    host.wait(|s| s["nativeUI"]["visible"] == false && s["snippetRequestsRunning"] == 0);
    assert_eq!(host.trace().matches("snippet-write").count(), before + 1);
}
#[test]
fn an_open_keychain_question_holds_up_nothing_and_keeps_every_value_in_order() {
    let host = Host::new("question-open", true, 760, false, true, false);
    fs::write(host.base.join("utility-keychain.bin"), json!([{"value":"owned earlier","created":"2000-01-01T00:00:00Z"}]).to_string()).unwrap();
    fs::write(host.base.join("utility-hold-read"), b"hold").unwrap();
    generate(&host, "upassword");
    wait_owned_file(&host.base.join("utility-entered-read"));
    // The question is open. The next value and everything else goes on.
    generate(&host, "ucredentials");
    assert!(host.profile.join("password-unsaved").exists());
    assert_eq!(host.execute("utility.fixture.set", Some("meanwhile"))["ok"], true);
    assert_eq!(host.execute("utility.fixture.username", None)["ok"], true);
    assert_eq!(host.search("text-history", "").as_array().unwrap().len(), 1);
    // The view says what it waits for, and stays past the time of other lists.
    assert_eq!(host.rpc(json!({"op":"show","mode":"utility-password-history","query":""}))["ok"], true);
    host.wait(|s| s["nativeUI"]["utilityBusy"] == true && s["nativeUI"]["revision"] == s["nativeUI"]["appliedRevision"]);
    std::thread::sleep(Duration::from_millis(2600));
    let screen = host.capture("waiting-for-keychain");
    assert!(screen["screenText"].as_array().unwrap().iter().any(|s| s == "Waiting for the Keychain"), "{}", screen["screenText"]);
    for query in ["pass", "passw", "password"] { host.probe("query", json!({"query":query})); }
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(host.search("username-history", "").as_array().unwrap().len(), 1);
    host.show("utility-text-history", "");
    assert_eq!(host.rpc(json!({"op":"show","mode":"utility-password-history","query":""}))["ok"], true);
    assert_eq!(host.events("read"), 1, "one question for all of it");
    fs::write(host.base.join("utility-release"), b"release").unwrap();
    host.settled();
    assert_eq!(host.probe("read", json!({}))["rows"], 3);
    let kept = host.kept(3);
    assert!(kept[0].contains('-') && kept[1] == "AAECAwQFBgcICQoLDA0ODxAREhMUFRYX" && kept[2] == "owned earlier");
    assert!(!host.profile.join("password-unsaved").exists());
    let reads = host.events("read");
    host.probe("query", json!({"query":"no such entry"}));
    host.settled();
    assert_eq!(host.events("read"), reads, "typing does not ask the Keychain again");
}
#[test]
fn a_refused_question_says_what_was_not_kept_and_does_not_come_back() {
    let host = Host::new("question-refused", true, 760, false, true, false);
    let original = json!([{"value":"owned earlier","created":"2000-01-01T00:00:00Z"}]).to_string();
    fs::write(host.base.join("utility-keychain.bin"), &original).unwrap();
    fs::write(host.base.join("utility-hold-read"), b"hold").unwrap();
    generate(&host, "upassword");
    wait_owned_file(&host.base.join("utility-entered-read"));
    generate(&host, "ucredentials");
    fs::write(host.base.join("utility-denied"), b"owned denial").unwrap();
    // Somebody types at the moment that the notice comes. "Copied" has its time.
    host.show("commands", "u");
    fs::write(host.base.join("utility-release"), b"release").unwrap();
    for query in ["ut", "uti", "util"] { host.probe("query", json!({"query":query})); }
    let end = Instant::now() + Duration::from_secs(12);
    let notice = loop {
        let notice = host.probe("notice-read", json!({}));
        if notice.to_string().contains("not kept") { break notice; }
        assert!(Instant::now() < end, "{notice}");
        std::thread::sleep(Duration::from_millis(20));
    };
    assert!(notice.to_string().contains("2 passwords were copied, but not kept in Password History."), "{notice}");
    host.capture("refused");
    host.probe("notice-screenshot", json!({}));
    let _ = fs::copy(host.profile.join("native-notice-probe.png"), host.out.join("refused-notice.png"));
    host.wait(|_| !host.profile.join("password-unsaved").exists());
    let log = host.rpc(json!({"op":"logs"})).to_string();
    assert!(log.contains("not kept in Password History") && !log.contains("AAECAwQFBgcICQoLDA0ODxAREhMUFRYX"));
    assert_eq!(fs::read_to_string(host.base.join("utility-keychain.bin")).unwrap(), original);
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!((host.events("read"), host.events("update")), (1, 0));
    // The view asks once too, however much is typed in it.
    assert_eq!(host.rpc(json!({"op":"show","mode":"utility-password-history","query":""}))["ok"], true);
    host.settled();
    // It says it once more, below the list, until it was opened.
    fs::remove_file(host.base.join("utility-denied")).unwrap();
    let unsaved = |host: &Host, name: &str| host.capture(name)["screenText"].to_string().contains("2 passwords were copied, but not kept");
    assert!(!unsaved(&host, "unsaved-refused"), "the list itself could not be shown");
    assert_eq!(host.rpc(json!({"op":"show","mode":"utility-password-history","query":""}))["ok"], true);
    host.settled();
    assert!(unsaved(&host, "unsaved-list"));
    host.probe("query", json!({"query":"pass"}));
    host.settled();
    assert!(unsaved(&host, "unsaved-search"));
    host.show("commands", "");
    host.show("utility-password-history", "");
    assert!(!unsaved(&host, "unsaved-told"));
    let reads = host.events("read");
    for query in ["a", "ab", "abc"] { host.probe("query", json!({"query":query})); host.settled(); }
    assert_eq!(host.events("read"), reads);
    // With access the next value is kept beside the old one.
    generate(&host, "upassword");
    assert_eq!(host.kept(2)[1], "owned earlier");
}
#[test]
fn quitting_with_an_open_question_is_quick_and_the_next_start_says_what_was_lost() {
    let mut host = Host::new("question-quit", true, 760, false, true, false);
    fs::write(host.base.join("utility-hold-read"), b"hold").unwrap();
    generate(&host, "upassword");
    wait_owned_file(&host.base.join("utility-entered-read"));
    let started = Instant::now();
    host.restart();
    assert!(started.elapsed() < Duration::from_secs(6), "the fixture holds the read for 8 seconds");
    assert!(!host.base.join("utility-keychain.bin").exists());
    let end = Instant::now() + Duration::from_secs(8);
    while !host.probe("notice-read", json!({})).to_string().contains("may be missing in Password History") {
        assert!(Instant::now() < end, "{}", host.probe("notice-read", json!({})));
        std::thread::sleep(Duration::from_millis(20));
    }
    host.wait(|_| !host.profile.join("password-unsaved").exists());
}
/// The answer to a run from the command line whose question is open, and then
/// refused, after something else happened in the launcher.
#[test]
fn the_command_line_never_calls_a_refused_password_a_success() {
    for meanwhile in ["type", "show", "run", "quit"] {
        let mut host = Host::new("cli-refused", true, 760, false, true, false);
        fs::write(host.base.join("utility-hold-read"), b"hold").unwrap();
        host.show("commands", "upassword");
        let ask = |id: &'static str| {
            let socket = host.socket();
            let (answer, answered) = std::sync::mpsc::channel();
            std::thread::spawn(move || {
                let mut stream = UnixStream::connect(socket).unwrap();
                stream.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
                writeln!(stream, "{}", json!({"op":"execute","id":id,"values":{}})).unwrap();
                let mut line = String::new();
                BufReader::new(stream).read_line(&mut line).unwrap();
                let _ = answer.send(serde_json::from_str::<Value>(&line).unwrap());
            });
            answered
        };
        let mut runs = vec![ask("utility.fixture.password")];
        wait_owned_file(&host.base.join("utility-entered-read"));
        match meanwhile {
            "type" => {
                host.show("commands", "u");
                for query in ["ut", "uti"] { host.probe("query", json!({"query":query})); }
            }
            "show" => host.show("utility-text-history", ""),
            "run" => {
                runs.push(ask("utility.fixture.credentials"));
                let end = Instant::now() + Duration::from_secs(5);
                while host.trace().matches("snippet-write").count() < 2 {
                    assert!(Instant::now() < end);
                    std::thread::sleep(Duration::from_millis(10));
                }
            }
            _ => assert_eq!(host.rpc(json!({"op":"quit"}))["ok"], true),
        }
        let release = || {
            fs::write(host.base.join("utility-denied"), b"owned denial").unwrap();
            fs::write(host.base.join("utility-release"), b"release").unwrap();
        };
        // Quitting answers while the question is open, everything else after it.
        if meanwhile != "quit" { release(); }
        for run in runs {
            let response = run.recv_timeout(Duration::from_secs(5)).unwrap();
            if meanwhile == "quit" {
                // The question was still open, and the answer says so.
                assert_eq!((&response["ok"], &response["utilitiesStorageOutcome"]), (&json!(true), &json!("unknown")), "{response}");
                assert!(response["durabilityWarning"].as_str().unwrap().contains("Password History"), "{response}");
            } else {
                assert_eq!((&response["ok"], &response["actionCompleted"], &response["utilitiesStorageOutcome"]), (&json!(false), &json!(true), &json!("unchanged")), "{meanwhile}: {response}");
                assert!(response["error"].as_str().unwrap().starts_with("Copied, but not kept in Password History."), "{response}");
            }
        }
        if meanwhile == "quit" {
            release();
            let end = Instant::now() + Duration::from_secs(5);
            while host.child.try_wait().unwrap().is_none() { assert!(Instant::now() < end); std::thread::sleep(Duration::from_millis(10)); }
        }
    }
}
#[test]
fn a_loss_waits_for_the_undo_of_another_notice_and_for_an_unlocked_screen() {
    let host = Host::configured("loss-later", true, 760, false, true, false, |config| {
        config["commands"].as_array_mut().unwrap().push(json!({"id":"owned.removed","title":"Owned removed","kind":"url","target":"https://example.invalid","aliases":["ownedgone"]}));
    });
    fs::write(host.base.join("utility-hold-read"), b"hold").unwrap();
    generate(&host, "upassword");
    wait_owned_file(&host.base.join("utility-entered-read"));
    let locked = host.profile.join("test-screen-locked");
    fs::write(&locked, b"").unwrap();
    let notice = || host.probe("notice-read", json!({}));
    fs::write(host.base.join("utility-denied"), b"owned denial").unwrap();
    fs::write(host.base.join("utility-release"), b"release").unwrap();
    std::thread::sleep(Duration::from_millis(6500));
    assert_eq!(notice()["text"], "Copied", "nobody can see it");
    assert!(host.profile.join("password-unsaved").exists());
    // A removal meanwhile, with its Undo.
    host.show("commands", "ownedgone");
    host.key(7, "x", 1 << 18);
    let end = Instant::now() + Duration::from_secs(5);
    while host.probe("read", json!({}))["formVisible"] != true { assert!(Instant::now() < end, "no confirmation"); std::thread::sleep(Duration::from_millis(20)); }
    host.probe("save-editor", json!({}));
    while notice()["undo"] != true { assert!(Instant::now() < end, "{}", notice()); std::thread::sleep(Duration::from_millis(20)); }
    let undo = Instant::now();
    fs::remove_file(&locked).unwrap();
    host.show("commands", "u");
    while !notice().to_string().contains("not kept in Password History") {
        assert!(undo.elapsed() < Duration::from_secs(20), "{}", notice());
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(undo.elapsed() > Duration::from_secs(9), "Undo had {:?}", undo.elapsed());
    host.wait(|_| !host.profile.join("password-unsaved").exists());
}
#[test]
fn a_history_that_turns_up_during_the_write_is_added_to() {
    let host = Host::new("turns-up", true, 760, false, true, false);
    fs::write(host.base.join("utility-hold-write"), b"hold").unwrap();
    generate(&host, "upassword");
    wait_owned_file(&host.base.join("utility-entered-write"));
    fs::write(host.base.join("utility-keychain.bin"), json!([{"value":"owned other","created":"2000-01-01T00:00:00Z"}]).to_string()).unwrap();
    fs::write(host.base.join("utility-release"), b"release").unwrap();
    assert_eq!(host.kept(2), ["AAECAwQFBgcICQoLDA0ODxAREhMUFRYX", "owned other"]);
    assert_eq!((host.events("read"), host.events("add"), host.events("update")), (2, 1, 1));
}
