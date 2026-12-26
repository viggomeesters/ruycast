//! Real headless/hidden host callers with private Rust SDK and named clipboard fixtures.
#![cfg(feature = "test-tools")]
#[allow(dead_code)]
#[path = "support/native_bridge.rs"]
mod native_bridge;
use native_bridge::{runtime_host, Bridge};
use runtime_host::{default_config, Config, Entry, Host};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::Write,
    path::PathBuf,
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

// Preserve original unittest/matrix sequencing; the three callers inside one scenario remain concurrent.
static HOST_SCENARIOS: std::sync::Mutex<()> = std::sync::Mutex::new(());

// Own the worker and release the synthetic SDK barrier before joining during unwinding.
// Each worker's real socket operation retains the original three-second RPC deadline.
struct HeldRequest {
    release_path: PathBuf,
    response: mpsc::Receiver<Result<Value, String>>,
    worker: Option<thread::JoinHandle<()>>,
}
impl HeldRequest {
    fn new(host: &Bridge, request: Value) -> Self {
        let socket = host.socket();
        let release_path = host.base.join("snippet-release");
        let (sender, response) = mpsc::channel();
        let worker = thread::spawn(move || {
            let result = runtime_host::status_rpc::request(
                &socket,
                &request,
                Instant::now() + Duration::from_secs(3),
            )
            .map_err(|error| error.to_string());
            let _ = sender.send(result);
        });
        Self {
            release_path,
            response,
            worker: Some(worker),
        }
    }
    fn release(&self) {
        fs::write(&self.release_path, "Own release").unwrap();
    }
    fn response(&mut self, timeout: Duration) -> Value {
        let deadline = Instant::now() + timeout;
        let result = self
            .response
            .recv_timeout(timeout)
            .expect("Own snippet caller did not finish");
        self.worker.take().unwrap().join().unwrap();
        assert!(
            Instant::now() < deadline,
            "Own snippet worker did not retire before deadline"
        );
        result.expect("Own snippet RPC failed")
    }
}
impl Drop for HeldRequest {
    fn drop(&mut self) {
        let _ = fs::write(&self.release_path, "Own release");
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

fn wait_file(host: &Bridge, name: &str) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !host.base.join(name).exists() {
        assert!(Instant::now() < deadline, "Own barrier absent: {name}");
        thread::sleep(Duration::from_millis(5));
    }
}

fn host(target: &str, flags: &[&str], clipboard: Option<&str>) -> Host {
    configured_host(
        command(target),
        flags,
        clipboard,
        Entry::HeadlessTest,
        true,
        None,
    )
}
fn command(target: &str) -> Value {
    json!({"id":"snippet.fixture", "title":"Snippet Fixture", "kind":"snippet", "target":target, "aliases":["snipfixture"]})
}
fn hidden_host(target: &str) -> Bridge {
    hidden_host_options(target, &[], true)
}
fn hidden_host_options(target: &str, flags: &[&str], complete: bool) -> Bridge {
    hidden_command_host(command(target), flags, complete)
}
fn hidden_command_host(command: Value, flags: &[&str], complete: bool) -> Bridge {
    let host = Bridge {
        host: configured_host(command, flags, None, Entry::HiddenTest, complete, None),
    };
    host.settled(|_| true);
    host
}
fn hidden_host_dispatch(target: &str, flags: &[&str], dispatch_ms: u64) -> Bridge {
    let host = Bridge {
        host: configured_host(
            command(target),
            flags,
            None,
            Entry::HiddenTest,
            true,
            Some(dispatch_ms),
        ),
    };
    host.settled(|_| true);
    host
}
fn configured_host(
    command: Value,
    flags: &[&str],
    clipboard: Option<&str>,
    entry: Entry,
    complete: bool,
    dispatch_ms: Option<u64>,
) -> Host {
    let mut host = Host::new(Config::current(), false);
    let original = std::env::var_os("RUYCAST_TEST_SNIPPET_EFFECTS_SDK")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            host.settings
                .host
                .parent()
                .unwrap()
                .join("examples/libsnippet_effects_fixture.dylib")
        });
    assert!(
        original.is_absolute() && original.is_file(),
        "Build snippet-effects-fixture first"
    );
    let copy = host.base.join("snippet-effects.dylib");
    fs::copy(&original, &copy).unwrap();
    assert_eq!(
        Sha256::digest(fs::read(&original).unwrap()),
        Sha256::digest(fs::read(&copy).unwrap())
    );
    let loaded_sdk_hash = format!("{:x}", Sha256::digest(fs::read(&copy).unwrap()));
    let mut config = default_config();
    config["commands"].as_array_mut().unwrap().push(command);
    host.replace(&config, None);
    for (key, value) in [
        ("DYLD_INSERT_LIBRARIES", copy.into_os_string()),
        (
            "RUYCAST_WORKSPACE_FIXTURE_HOME",
            host.base.as_os_str().to_owned(),
        ),
        (
            "RUYCAST_NATIVE_TEST_CLIPBOARD_GUARD",
            match entry {
                Entry::HeadlessTest => "1",
                Entry::HiddenTest => "trace",
            }
            .into(),
        ),
    ] {
        host.env.insert(key.into(), value);
    }
    if complete {
        host.env
            .insert("RUYCAST_NATIVE_TEST_SNIPPET".into(), "1".into());
    }
    if let Some(dispatch_ms) = dispatch_ms {
        host.env.insert(
            "RUYCAST_NATIVE_TEST_DISPATCH_MS".into(),
            dispatch_ms.to_string().into(),
        );
    }
    if matches!(entry, Entry::HiddenTest) {
        host.env
            .insert("RUYCAST_NATIVE_TEST_REQUIRE_HIDE".into(), "1".into());
    }
    if let Some(text) = clipboard {
        host.env
            .insert("RUYCAST_NATIVE_TEST_CLIPBOARD".into(), "named".into());
        host.env
            .insert("RUYCAST_NATIVE_TEST_CLIPBOARD_TEXT".into(), text.into());
    }
    if flags.contains(&"selected-text") {
        host.env.insert("RUYCAST_NATIVE_TEST_SYSTEM_SEARCH".into(), "owned".into());
    }
    for flag in flags {
        fs::write(host.base.join(flag), "own fault").unwrap();
    }
    if let Some(directory) = std::env::var_os("RUYCAST_NATIVE_EVIDENCE_DIR") {
        fs::create_dir_all(&directory).unwrap();
        let sources = [
            "rust-native/tests/snippet_effects_host_process.rs",
            "rust-native/tests/support/runtime_host.rs",
            "rust-native/tests/support/native_bridge.rs",
            "rust-native/tests/support/status_rpc.rs",
            "rust-native/tests/support/native_probe.rs",
            "rust-native/tests/support/child_output.rs",
            "rust-native/tests/fixtures/workspace_sdk.rs",
            "rust-native/tests/fixtures/snippet_effects_sdk.rs",
            "rust-native/tests/fixtures/snippet_effects_fixture.rs",
            "rust-native/Cargo.toml",
            "rust-native/Cargo.lock",
            "rust/Cargo.toml",
            "rust/Cargo.lock",
            "rust-toolchain.toml",
            "rust-native/src/runtime.rs",
            "rust-native/src/runtime_snippets.rs",
        ]
        .into_iter()
        .map(|path| {
            (
                path,
                format!(
                    "{:x}",
                    Sha256::digest(fs::read(runtime_host::root().join(path)).unwrap())
                ),
            )
        })
        .collect::<BTreeMap<_, _>>();
        let mut artifacts = BTreeMap::new();
        let mut artifact_roles = BTreeMap::new();
        for (role, path) in [
            ("host", &host.settings.host),
            ("cli", &host.settings.cli),
            ("sdk", &original),
        ] {
            let (bound_path, digest) = runtime_host::bind_artifact(path, role);
            if role == "sdk" {
                assert_eq!(digest, loaded_sdk_hash);
            }
            artifact_roles.insert(role, bound_path.clone());
            artifacts.insert(bound_path, digest);
        }
        fs::write(PathBuf::from(directory).join("snippet-effects-bindings.json"),serde_json::to_vec_pretty(&json!({"schema":"ruycast.snippet-effects-bindings.v1","sources":sources,"artifacts":artifacts,"artifactRoles":artifact_roles,"sdkCopyHashChecked":true,"scope":"Owned headless and prohibited/offscreen hidden hosts, named clipboard and synthetic target processes; no desktop effects"})).unwrap()).unwrap();
    }
    host.start_entry(entry);
    host.env
        .remove(std::ffi::OsStr::new("DYLD_INSERT_LIBRARIES"));
    host.env
        .remove(std::ffi::OsStr::new("RUYCAST_WORKSPACE_FIXTURE_HOME"));
    host
}

fn show(host: &Bridge) {
    show_query(host, "snipfixture");
}
fn show_query(host: &Bridge, query: &str) {
    assert_eq!(host.rpc(&json!({"op":"show","query":query}))["ok"], true);
    host.settled(|status| status["nativeUI"]["visible"] == true);
}

fn run_native(host: &Bridge) {
    host.probe("key-event", json!({"code":36,"chars":"\r","flags":0}));
}

fn wait_event(host: &mut Bridge, phase: &str, predicate: impl Fn(&Value) -> bool) -> Value {
    let deadline = Instant::now() + Duration::from_secs(8);
    while Instant::now() < deadline {
        if let Some(event) = trace(host)
            .into_iter()
            .rev()
            .find(|event| event["phase"] == phase && predicate(event))
        {
            return event;
        }
        assert!(
            host.process.as_mut().unwrap().try_wait().unwrap().is_none(),
            "Own snippet host exited"
        );
        thread::sleep(Duration::from_millis(5));
    }
    panic!("Own snippet phase absent: {phase}");
}

fn done(host: &Bridge) -> Value {
    host.wait(|status| status["snippetRequestsRunning"] == 0 && status["openRequestsRunning"] == 0)
}

fn capture(host: &Bridge, name: &str) -> Value {
    let value = host.probe("screenshot", json!({}));
    let image = host.profile.join("native-probe.png");
    assert!(fs::read(&image).unwrap().starts_with(b"\x89PNG\r\n\x1a\n"));
    if let Some(directory) = std::env::var_os("RUYCAST_NATIVE_EVIDENCE_DIR") {
        let output = PathBuf::from(directory)
            .parent()
            .unwrap()
            .join("native-snippets");
        fs::create_dir_all(&output).unwrap();
        fs::copy(image, output.join(format!("{name}.png"))).unwrap();
        fs::write(
            output.join(format!("{name}.json")),
            serde_json::to_vec_pretty(&value).unwrap(),
        )
        .unwrap();
    }
    value
}

fn notice(host: &Bridge, name: &str) -> Value {
    let value = host.probe("notice-screenshot", json!({}));
    let image = host.profile.join("native-notice-probe.png");
    assert!(fs::read(&image).unwrap().starts_with(b"\x89PNG\r\n\x1a\n"));
    if let Some(directory) = std::env::var_os("RUYCAST_NATIVE_EVIDENCE_DIR") {
        let output = PathBuf::from(directory)
            .parent()
            .unwrap()
            .join("native-snippets");
        fs::create_dir_all(&output).unwrap();
        fs::copy(image, output.join(format!("{name}.png"))).unwrap();
        fs::write(
            output.join(format!("{name}.json")),
            serde_json::to_vec_pretty(&value).unwrap(),
        )
        .unwrap();
    }
    assert_eq!(value["present"], true);
    assert_eq!(value["windowShown"], false);
    assert_eq!(value["canBecomeKey"], false);
    assert_eq!(value["nonactivating"], true);
    assert_eq!(value["ignoresMouse"], true);
    value
}

fn assert_keys(posts: &[&Value], keys: &[u64]) {
    assert_eq!(
        posts
            .iter()
            .map(|event| event["key"].as_u64().unwrap())
            .collect::<Vec<_>>(),
        keys
    );
    assert!(posts.iter().all(|event| event["mainThread"] == true
        && event["pid"] == 4260
        && event["tag"] == 0x52554859504552_u64));
    assert_eq!(
        posts
            .iter()
            .map(|event| event["down"].as_bool().unwrap())
            .collect::<Vec<_>>(),
        (0..posts.len())
            .map(|index| index % 2 == 0)
            .collect::<Vec<_>>()
    );
    assert_eq!(
        posts
            .iter()
            .map(|event| event["flags"].as_u64().unwrap())
            .collect::<Vec<_>>(),
        keys.iter()
            .map(|key| if *key == 9 { 1 << 20 } else { 0 })
            .collect::<Vec<_>>()
    );
}

#[test]
fn transport_expiry_preserves_snippet_commit_truth_when_owner_is_busy() {
    let _scenario = HOST_SCENARIOS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    for (phase, committed) in [("prepare", false), ("write", true)] {
        let flag = format!("hold-{phase}");
        let host = hidden_host_dispatch("Owned", &[&flag], 350);
        let mut request = HeldRequest::new(&host, json!({"op":"execute","id":"snipfixture"}));
        wait_file(&host, &format!("{phase}-entered"));
        let mut owner = HeldRequest::new(&host, json!({"op":"workspace.fixture.delay"}));
        wait_file(&host, "owner-open-delay-started");
        let result = request.response(Duration::from_secs(2));
        let owner_result = owner.response(Duration::from_secs(2));
        assert_eq!(result["transportExpired"], true);
        assert_eq!(result["ok"], false);
        assert_eq!(
            result
                .get("actionCompleted")
                .cloned()
                .unwrap_or(json!(false)),
            json!(committed)
        );
        if committed {
            assert_eq!(result["code"], "snippet-outcome-unknown");
        }
        request.release();
        let retired = host.wait(|status| status["snippetTransactionsPending"] == 0);
        let trace = trace(&host);
        assert!(!trace.iter().any(|event| event["phase"] == "snippet-post"));
        save(
            &format!("busy-owner-{phase}"),
            &json!({"result":result,"ownerResult":owner_result,"retired":retired}),
            &trace,
        );
    }
}

#[test]
fn blocked_main_sdk_retains_ticket_capacity_after_worker_expiry() {
    let _scenario = HOST_SCENARIOS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    for (phase, committed) in [("prepare", false), ("write", true)] {
        let flag = format!("hold-{phase}");
        let host = hidden_host_dispatch("Owned", &[&flag], 350);
        let mut request = HeldRequest::new(&host, json!({"op":"execute","id":"snipfixture"}));
        wait_file(&host, &format!("{phase}-entered"));
        assert_eq!(host.rpc(&json!({"op":"status"}))["ok"], true);
        let result = request.response(Duration::from_secs(2));
        assert_eq!(result["ok"], false);
        assert_eq!(
            result
                .get("actionCompleted")
                .cloned()
                .unwrap_or(json!(false)),
            json!(committed)
        );
        let pending = host.wait(|status| status["snippetRequestsRunning"] == 0);
        assert_eq!(pending["snippetTransactionsPending"], 1);
        request.release();
        let retired = host.wait(|status| status["snippetTransactionsPending"] == 0);
        let trace = trace(&host);
        assert!(!trace.iter().any(|event| event["phase"] == "snippet-post"));
        if !committed {
            assert!(!trace.iter().any(|event| event["phase"] == "snippet-write"));
        }
        let usage = host.cli(&["usage"]);
        assert!(!usage["result"]
            .as_object()
            .unwrap()
            .contains_key("snippet.fixture"));
        save(
            &format!("held-ticket-{phase}"),
            &json!({"result":result,"pending":pending,"retired":retired,"usage":usage}),
            &trace,
        );
    }
}

#[test]
fn held_request_unwind_releases_owned_barrier_and_retires_worker() {
    let _scenario = HOST_SCENARIOS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let host = hidden_host_options("Owned", &["hold-prepare"], true);
    let mut cleanup_started = None;
    let failure = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _request = HeldRequest::new(&host, json!({"op":"execute","id":"snipfixture"}));
        wait_file(&host, "prepare-entered");
        cleanup_started = Some(Instant::now());
        panic!("Own held-request unwind probe");
    }))
    .unwrap_err();
    assert_eq!(
        failure.downcast_ref::<&str>().copied(),
        Some("Own held-request unwind probe")
    );
    let cleanup_elapsed = cleanup_started.unwrap().elapsed();
    assert!(cleanup_elapsed < Duration::from_secs(3));
    assert!(host.base.join("snippet-release").is_file());
    let status = host.wait(|status| {
        status["snippetTransactionsPending"] == 0 && status["snippetRequestsRunning"] == 0
    });
    save(
        "held-request-unwind",
        &json!({"status":status,"cleanupElapsedMs":cleanup_elapsed.as_millis(),"ownBarrierReleased":true}),
        &trace(&host),
    );
}

#[test]
fn target_terminated_or_relaunched_after_preflight_never_clears_clipboard() {
    let _scenario = HOST_SCENARIOS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    for flag in ["target-terminated", "target-new-generation"] {
        let host = hidden_host_options("Owned", &["hold-prepare"], true);
        let mut request = HeldRequest::new(&host, json!({"op":"execute","id":"snipfixture"}));
        wait_file(&host, "prepare-entered");
        fs::write(host.base.join(flag), "Own changed process").unwrap();
        request.release();
        let result = request.response(Duration::from_secs(3));
        assert_eq!(result["ok"], false);
        assert!(!result.as_object().unwrap().contains_key("actionCompleted"));
        assert!(result["error"].as_str().unwrap().contains("Choose an app"));
        let trace = trace(&host);
        for phase in ["snippet-write", "snippet-post", "snippet-clear"] {
            assert!(!trace.iter().any(|event| event["phase"] == phase));
        }
        save(&format!("preflight-{flag}"), &result, &trace);
    }
}

#[test]
fn cursor_cap_is_exact_and_target_change_after_paste_prevents_cursor_events() {
    let _scenario = HOST_SCENARIOS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let first_host = hidden_host(&format!("{{cursor}}{}", "x".repeat(10_001)));
    let result = first_host.rpc_timeout(
        &json!({"op":"execute","id":"snipfixture"}),
        Duration::from_secs(15),
    );
    assert_eq!(result["ok"], true);
    let first_trace = trace(&first_host);
    let posts: Vec<_> = first_trace
        .iter()
        .filter(|event| event["phase"] == "snippet-post")
        .collect();
    assert_eq!(posts.len(), 20_002);
    let mut keys = vec![9, 9];
    keys.resize(20_002, 123);
    assert_keys(&posts, &keys);
    let write = first_trace
        .iter()
        .find(|event| event["phase"] == "snippet-write")
        .unwrap();
    let written_length = write["text"].as_str().unwrap().chars().count();
    assert_eq!(written_length, 10_001);
    save(
        "cursor-cap",
        &json!({"result":result,"postCount":posts.len(),"writtenCharacterCount":written_length}),
        &first_trace,
    );

    let mut host = hidden_host("A{cursor}😀end");
    show(&host);
    run_native(&host);
    wait_event(&mut host, "snippet-post", |event| {
        event["key"] == 9 && event["down"] == false
    });
    host.probe("snippet-fixture-control", json!({"operation":2}));
    done(&host);
    host.settled(|_| true);
    let trace = trace(&host);
    let keys: Vec<_> = trace
        .iter()
        .filter(|event| event["phase"] == "snippet-post")
        .map(|event| event["key"].as_u64().unwrap())
        .collect();
    assert_eq!(keys, vec![9, 9]);
    let notice = notice(&host, "snippet-cursor-target-changed");
    assert_eq!(notice["success"], false);
    save("cursor-target-changed", &notice, &trace);
}

#[test]
fn disconnect_and_quit_cancel_owned_timers_and_never_post_late() {
    let _scenario = HOST_SCENARIOS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    for action in ["disconnect", "quit"] {
        let mut host = hidden_host("Owned");
        let mut stream = host.connect(Duration::from_secs(3));
        stream
            .write_all(b"{\"op\":\"execute\",\"id\":\"snipfixture\"}\n")
            .unwrap();
        wait_event(&mut host, "snippet-activate", |_| true);
        if action == "disconnect" {
            drop(stream);
            done(&host);
            thread::sleep(Duration::from_millis(200));
            let trace = trace(&host);
            assert!(!trace.iter().any(|event| event["phase"] == "snippet-post"));
            let status = host.rpc(&json!({"op":"status"}));
            assert_eq!(status["result"]["snippetTransactionsPending"], 0);
            save("disconnected-caller", &status, &trace);
        } else {
            let response = host.rpc(&json!({"op":"quit"}));
            assert_eq!(response["ok"], true);
            let quit_start = Instant::now();
            let output = host.wait_exit(Duration::from_secs(3), false);
            let quit_elapsed = quit_start.elapsed();
            assert!(quit_elapsed < Duration::from_secs(3));
            drop(stream);
            assert_eq!(
                output.status.code(),
                Some(0),
                "{}{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            let trace = trace(&host);
            assert!(!trace.iter().any(|event| event["phase"] == "snippet-post"));
            save(
                "quit-owner",
                &json!({"response":response,"exitCode":output.status.code(),"killFallback":false,"quitElapsedMs":quit_elapsed.as_millis()}),
                &trace,
            );
        }
    }
}

#[test]
fn management_run_preserves_management_and_hides_only_palette_peer() {
    let _scenario = HOST_SCENARIOS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut host = hidden_host("Settings");
    show_query(&host, "safari");
    let shown = host.cli(&["show", "settings"]);
    host.wait(|status| {
        status["managementUI"]["revision"] == status["managementUI"]["appliedRevision"]
            && status["managementUI"]["visible"] == true
    });
    host.probe("query", json!({"surface":"settings","query":"snipfixture"}));
    host.wait(|status| {
        status["managementUI"]["revision"] == status["managementUI"]["appliedRevision"]
    });
    host.probe(
        "key-event",
        json!({"surface":"settings","code":40,"chars":"k","flags":1_u64 << 20}),
    );
    host.wait(|status| {
        status["managementUI"]["revision"] == status["managementUI"]["appliedRevision"]
    });
    let actions = host.probe("read", json!({"surface":"settings"}));
    let index = actions["actionLabels"]
        .as_array()
        .unwrap()
        .iter()
        .position(|label| label == "Insert Snippet")
        .unwrap();
    // Return edits in the Library, so running answers to ⌘O there.
    assert_eq!(actions["actionShortcuts"][index], "⌘ O");
    let edit = actions["actionLabels"].as_array().unwrap().iter().position(|label| label == "Edit").unwrap();
    assert_eq!(actions["actionShortcuts"][edit], "⌘ E");
    host.probe("action-button", json!({"surface":"settings","index":index}));
    wait_event(&mut host, "snippet-post", |_| true);
    done(&host);
    host.settled(|_| true);
    let status = host.rpc(&json!({"op":"status"}));
    assert_eq!(status["result"]["managementUI"]["visible"], true);
    assert_eq!(status["result"]["nativeUI"]["visible"], false);
    let trace = trace(&host);
    let write = trace
        .iter()
        .find(|event| event["phase"] == "snippet-write")
        .unwrap();
    assert_eq!(write["text"], "Settings");
    let view = host.probe("read", json!({"surface":"settings"}));
    assert_eq!(view["windowShown"], false);
    save(
        "management-run",
        &json!({"shown":shown,"actions":actions,"status":status,"view":view}),
        &trace,
    );
}

#[test]
fn real_multiple_field_choices_and_marked_text_use_same_snippet_pipeline() {
    let _scenario = HOST_SCENARIOS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut host = hidden_host("{a name=\"Message\"}/{b name=\"Place\" options=\"One,Two\"}");
    show(&host);
    run_native(&host);
    host.settled(|_| true);
    // The values are asked in the search row; ⌘Return gives them a form.
    host.probe("key-event", json!({"code":36,"flags":1u64 << 20,"chars":"\r"}));
    host.settled(|_| true);
    let initial = host.probe("template-read", json!({}));
    assert_eq!(initial["values"], json!(["", ""]));
    host.probe("template-mark", json!({"index":0,"text":"日本語"}));
    host.probe("save-editor", json!({}));
    host.settled(|_| true);
    let marked_trace = trace(&host);
    assert!(!marked_trace
        .iter()
        .any(|event| event["phase"] == "snippet-write"));
    host.probe("template-unmark", json!({}));
    host.probe("template-type", json!({"index":0,"text":"日本語"}));
    host.probe("template-choose", json!({"index":1,"selected":1}));
    let screenshot = capture(&host, "snippet-fields");
    host.probe("save-editor", json!({}));
    wait_event(&mut host, "snippet-post", |_| true);
    done(&host);
    host.settled(|_| true);
    let trace = trace(&host);
    let write = trace
        .iter()
        .find(|event| event["phase"] == "snippet-write")
        .unwrap();
    assert_eq!(write["text"], "日本語/Two");
    let view = host.probe("read", json!({}));
    assert_eq!(view["formVisible"], false);
    save(
        "multiple-field-input",
        &json!({"initial":initial,"markedTrace":marked_trace,"screenshot":screenshot,"view":view}),
        &trace,
    );
}

#[test]
fn notice_expires_without_focus_and_replacement_keeps_single_timer() {
    let _scenario = HOST_SCENARIOS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut host = hidden_host("Owned");
    show(&host);
    run_native(&host);
    wait_event(&mut host, "snippet-post", |_| true);
    done(&host);
    host.settled(|_| true);
    let first = notice(&host, "snippet-notice-first");
    let first_posts: Vec<_> = trace(&host)
        .into_iter()
        .filter(|event| event["phase"] == "snippet-post")
        .collect();
    let first_paste_end_ns = first_posts[1]["atNs"].as_u64().unwrap();
    show(&host);
    run_native(&host);
    wait_event(&mut host, "snippet-post", |event| {
        event["atNs"].as_u64().unwrap() > first_paste_end_ns
    });
    done(&host);
    host.settled(|_| true);
    let second = host.probe("notice-read", json!({}));
    assert_eq!(
        second["serial"].as_u64().unwrap(),
        first["serial"].as_u64().unwrap() + 1
    );
    assert_eq!(second["timer"], true);
    let expiry_start = Instant::now();
    let deadline = expiry_start + Duration::from_secs(6);
    while host.probe("notice-read", json!({}))["timer"]
        .as_bool()
        .unwrap()
    {
        assert!(Instant::now() < deadline);
        thread::sleep(Duration::from_millis(50));
    }
    let view = host.probe("read", json!({}));
    assert_eq!(view["windowShown"], false);
    let expired = host.probe("notice-read", json!({}));
    assert_eq!(expired["windowShown"], false);
    save(
        "notice-lifecycle",
        &json!({"first":first,"second":second,"expired":expired,"view":view,"expiryObservedMs":expiry_start.elapsed().as_millis()}),
        &trace(&host),
    );
}

#[test]
fn new_show_and_configuration_replacement_retire_delayed_effect_without_old_notice() {
    let _scenario = HOST_SCENARIOS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    for change in ["show", "replace"] {
        let mut host = hidden_host("Owned");
        show(&host);
        run_native(&host);
        wait_event(&mut host, "snippet-activate", |_| true);
        let mut snapshots = json!({});
        if change == "show" {
            show_query(&host, "safari");
        } else {
            let mut config: Value =
                serde_json::from_slice(&fs::read(&host.config).unwrap()).unwrap();
            config["commands"]
                .as_array_mut()
                .unwrap()
                .last_mut()
                .unwrap()["target"] = json!("Replacement");
            host.replace(&config, None);
            snapshots["reload"] = host.cli(&["reload"]);
        }
        done(&host);
        host.settled(|_| true);
        thread::sleep(Duration::from_millis(200));
        let trace = trace(&host);
        assert!(!trace.iter().any(|event| event["phase"] == "snippet-post"));
        if change == "show" {
            let status = host.rpc(&json!({"op":"status"}));
            assert_eq!(status["result"]["nativeUI"]["visible"], true);
            let view = host.probe("read", json!({}));
            assert_eq!(view["input"], "safari");
            let notice = host.probe("notice-read", json!({}));
            assert_eq!(notice["present"], false);
            snapshots = json!({"status":status,"view":view,"notice":notice});
        }
        save(&format!("retired-effect-{change}"), &snapshots, &trace);
    }
}

#[test]
fn external_clipboard_target_relaunch_and_termination_cancel_delayed_paste() {
    let _scenario = HOST_SCENARIOS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    for (name, operation) in [
        ("1", Some(1)),
        ("2", Some(2)),
        ("3", Some(3)),
        ("terminated", None),
    ] {
        let mut host = hidden_host("Owned");
        show(&host);
        run_native(&host);
        wait_event(&mut host, "snippet-activate", |_| true);
        if let Some(operation) = operation {
            host.probe("snippet-fixture-control", json!({"operation":operation}));
        } else {
            fs::write(host.base.join("target-terminated"), "Own terminated target").unwrap();
        }
        done(&host);
        host.settled(|_| true);
        let trace = trace(&host);
        assert!(!trace.iter().any(|event| event["phase"] == "snippet-post"));
        let notice = notice(&host, &format!("snippet-change-{name}"));
        assert_eq!(notice["success"], false);
        let status = host.rpc(&json!({"op":"status"}));
        assert_eq!(status["result"]["nativeUI"]["visible"], false);
        save(
            &format!("target-change-{name}"),
            &json!({"notice":notice,"status":status}),
            &trace,
        );
    }
}

#[test]
fn postcommit_failures_retire_input_and_use_passive_notice() {
    let _scenario = HOST_SCENARIOS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    for (fault, needle) in [
        ("fail-write", "clipboard may have changed"),
        ("activation-noop", "target app did not activate"),
        ("fail-event", "input events"),
    ] {
        let mut host = hidden_command_host(command("{message}"), &[fault], true);
        show(&host);
        run_native(&host);
        host.settled(|_| true);
        host.probe("run-inline-type", json!({"text":"Owned text"}));
        run_native(&host);
        wait_event(&mut host, "snippet-clear", |_| true);
        done(&host);
        host.settled(|_| true);
        let notice = notice(&host, &format!("snippet-{fault}"));
        assert_eq!(notice["success"], false);
        assert!(notice["text"].as_str().unwrap().contains(needle));
        assert_eq!(host.probe("read", json!({}))["runInputInline"], false);
        assert_eq!(host.probe("read", json!({}))["formVisible"], false);
        let trace = trace(&host);
        assert!(!trace.iter().any(|event| event["phase"] == "snippet-post"));
        if fault != "fail-write" {
            assert_eq!(
                host.rpc(&json!({"op":"status"}))["result"]["nativeUI"]["visible"],
                false
            );
        }
        let usage = host.cli(&["usage"]);
        assert!(!usage["result"]
            .as_object()
            .unwrap()
            .contains_key("snippet.fixture"));
        save(
            &format!("postcommit-{fault}"),
            &json!({"notice":notice,"usage":usage}),
            &trace,
        );
    }
}

#[test]
fn preparation_failures_keep_the_input_draft_and_never_clear() {
    let _scenario = HOST_SCENARIOS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    for fault in ["fail-string", "fail-html"] {
        let mut command = command("{message}");
        command["snippetOutput"] = json!("html");
        let mut host = hidden_command_host(command, &[fault], true);
        show(&host);
        run_native(&host);
        host.settled(|_| true);
        assert_eq!(host.probe("read", json!({}))["runInputInline"], true);
        host.probe("run-inline-type", json!({"text":"Own draft"}));
        run_native(&host);
        wait_event(&mut host, "snippet-item-failed", |_| true);
        done(&host);
        host.settled(|_| true);
        let view = host.probe("read", json!({}));
        assert_eq!(view["runInputInline"], true);
        let screen_text = view["screenText"]
            .as_array()
            .unwrap()
            .iter()
            .map(|text| text.as_str().unwrap())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(screen_text.contains("Could not copy text"));
        let failed_trace = trace(&host);
        for phase in ["snippet-write", "snippet-post", "snippet-clear"] {
            assert!(!failed_trace.iter().any(|event| event["phase"] == phase));
        }
        fs::remove_file(host.base.join(fault)).unwrap();
        run_native(&host);
        wait_event(&mut host, "snippet-post", |_| true);
        done(&host);
        let trace = trace(&host);
        let write = trace
            .iter()
            .find(|event| event["phase"] == "snippet-write")
            .unwrap();
        assert_eq!(write["text"], "Own draft");
        save(
            &format!("preparation-{fault}"),
            &json!({"failedView":view,"failedTrace":failed_trace,"draftRetried":true}),
            &trace,
        );
    }
}

#[test]
fn real_palette_run_has_complete_copy_hide_activate_paste_and_cursor_sequence() {
    let _scenario = HOST_SCENARIOS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut command = command("A{cursor}😀end");
    command["snippetOutput"] = json!("html");
    command["timeout"] = json!(0.1);
    let mut host = hidden_command_host(command, &[], true);
    let before = fs::read(&host.config).unwrap();
    show(&host);
    run_native(&host);
    wait_event(&mut host, "snippet-post", |event| {
        event["key"] == 123 && event["down"] == false
    });
    done(&host);
    host.settled(|_| true);
    let usage = host.cli(&["usage"]);
    assert_eq!(usage["result"]["snippet.fixture"], 1);
    assert_eq!(fs::read(&host.config).unwrap(), before);
    let trace = trace(&host);
    let writes: Vec<_> = trace
        .iter()
        .filter(|event| event["phase"] == "snippet-write")
        .collect();
    assert_eq!(writes[0]["text"], "A😀end");
    assert!(writes[0]["html"]
        .as_str()
        .unwrap()
        .contains("<div>A😀end</div>"));
    let posts: Vec<_> = trace
        .iter()
        .filter(|event| event["phase"] == "snippet-post")
        .collect();
    assert_keys(&posts, &[9, 9, 123, 123, 123, 123, 123, 123, 123, 123]);
    let activate = trace
        .iter()
        .find(|event| event["phase"] == "snippet-activate")
        .unwrap();
    let activation_delay = posts[0]["atNs"]
        .as_u64()
        .unwrap()
        .checked_sub(activate["atNs"].as_u64().unwrap())
        .unwrap();
    let cursor_delay = posts[2]["atNs"]
        .as_u64()
        .unwrap()
        .checked_sub(posts[1]["atNs"].as_u64().unwrap())
        .unwrap();
    assert!(activation_delay >= 149_000_000);
    assert!(cursor_delay >= 79_000_000);
    assert_eq!(host.probe("read", json!({}))["formVisible"], false);
    let state: Value =
        serde_json::from_slice(&fs::read(host.base.join("snippet-status.json")).unwrap()).unwrap();
    assert_eq!(state["active"], false);
    assert_eq!(state["timer"], false);
    assert_eq!(state["pending"], 0);
    assert_eq!(state["ownChangeCount"], writes[0]["changeCount"]);
    let notice = notice(&host, "snippet-done");
    assert_eq!(notice["success"], true);
    assert_eq!(notice["text"], "Done");
    ruycast_native::layout_rules::check(&notice["layout"], &["Done"]);
    save(
        "palette-success",
        &json!({"usage":usage,"state":state,"notice":notice,"activationDelayNs":activation_delay,"cursorDelayNs":cursor_delay}),
        &trace,
    );
}

#[test]
fn a_snippet_with_the_selected_text_and_another_snippet_is_pasted_as_one_text() {
    let _scenario = HOST_SCENARIOS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut host = hidden_host_options("Re: {selection | uppercase}\n{snippet name=\"Sign off\"}", &["selected-text"], true);
    let mut config: Value = serde_json::from_slice(&fs::read(&host.config).unwrap()).unwrap();
    config["commands"].as_array_mut().unwrap().push(json!({"id":"snippet.sign","title":"Sign off","kind":"snippet","target":"Regards,\nAda","aliases":[]}));
    host.replace(&config, None);
    assert_eq!(host.rpc(&json!({"op":"reload"}))["ok"], true);
    let select = |text: &str| assert_eq!(host.rpc(&json!({"op":"system.fixture","action":"select-text","text":text}))["ok"], true);
    // What was selected is text, also when it looks like a placeholder.
    select("own {uuid} Ω");
    show(&host);
    run_native(&host);
    wait_event(&mut host, "snippet-post", |event| event["down"] == false);
    done(&host);
    let written = |host: &Host| trace(host).into_iter().filter(|event| event["phase"] == "snippet-write").map(|event| event["text"].clone()).collect::<Vec<_>>();
    assert_eq!(written(&host), [json!("Re: OWN {UUID} Ω\nRegards,\nAda")]);
    // Without a selection nothing is pasted and the launcher says why.
    assert_eq!(host.rpc(&json!({"op":"system.fixture","action":"select-text","text":""}))["ok"], true);
    show(&host);
    run_native(&host);
    done(&host);
    let said = host.settled(|_| true)["nativeUI"].clone();
    assert!(host.probe("read", json!({})).to_string().contains("Select some text first"), "{said}");
    assert_eq!(written(&host).len(), 1);
}

#[test]
fn unchanged_cli_on_gui_host_receives_original_success_shape_after_event_phase() {
    let _scenario = HOST_SCENARIOS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut command = command("PRIVATE [Guide](https://example.com)");
    command["snippetOutput"] = json!("teams");
    let host = hidden_command_host(command, &[], true);
    show(&host);
    let result = host.cli(&["run", "snipfixture"]);
    assert_eq!(result, json!({"ok":true,"result":{"state":"pasted"}}));
    let trace = trace(&host);
    let posts: Vec<_> = trace
        .iter()
        .filter(|event| event["phase"] == "snippet-post")
        .collect();
    assert_keys(&posts, &[9, 9]);
    let writes: Vec<_> = trace
        .iter()
        .filter(|event| event["phase"] == "snippet-write")
        .collect();
    assert_eq!(writes[0]["text"], "PRIVATE Guide");
    assert!(writes[0]["html"]
        .as_str()
        .unwrap()
        .contains("<p style=\"margin:0\">PRIVATE <a href="));
    let raw = fs::read_to_string(host.profile.join("command-log.json")).unwrap();
    assert!(!raw.contains("PRIVATE"));
    assert!(!raw.contains("https://example.com"));
    let usage = host.cli(&["usage"]);
    assert_eq!(usage["result"]["snippet.fixture"], 1);
    save(
        "gui-cli-private-payload",
        &json!({"result":result,"usage":usage,"payloadAbsentFromCommandLog":true}),
        &trace,
    );
}

#[test]
fn gui_missing_target_and_incomplete_fixture_never_mutate_board() {
    let _scenario = HOST_SCENARIOS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    for (name, flags, complete, error) in [
        (
            "gui-missing-target",
            &["missing-target"][..],
            true,
            "Choose an app",
        ),
        (
            "gui-incomplete-fixture",
            &[][..],
            false,
            "Complete snippet fixture",
        ),
    ] {
        let host = hidden_host_options("Plain", flags, complete);
        show(&host);
        let response = host.rpc(&json!({"op":"execute","id":"snipfixture"}));
        assert_eq!(response["ok"], false);
        assert!(response["error"].as_str().unwrap().contains(error));
        let trace = trace(&host);
        for phase in ["snippet-write", "snippet-post", "snippet-clear"] {
            assert!(!trace.iter().any(|event| event["phase"] == phase));
        }
        save(name, &response, &trace);
    }
}

#[test]
fn cli_uses_current_app_without_show_and_refreshes_after_external_switch() {
    let _scenario = HOST_SCENARIOS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let host = hidden_host("CLI");
    let first = host.cli(&["run", "snipfixture"]);
    assert_eq!(first, json!({"ok":true,"result":{"state":"pasted"}}));
    let pids = |events: &[Value]| {
        events
            .iter()
            .filter(|event| event["phase"] == "snippet-post")
            .map(|event| event["pid"].as_u64().unwrap())
            .collect::<Vec<_>>()
    };
    assert_eq!(pids(&trace(&host)), vec![4260, 4260]);
    host.probe("snippet-fixture-control", json!({"operation":2}));
    let second = host.cli(&["run", "snipfixture"]);
    assert_eq!(second["ok"], true);
    let trace = trace(&host);
    assert_eq!(pids(&trace), vec![4260, 4260, 4261, 4261]);
    save(
        "cli-current-target",
        &json!({"first":first,"second":second}),
        &trace,
    );
}

#[test]
fn three_concurrent_cli_requests_keep_payload_until_own_paste_completes() {
    let _scenario = HOST_SCENARIOS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let host = hidden_host("{x}");
    let mut workers = Vec::new();
    for value in ["First", "Second", "Third"] {
        let socket = host.socket();
        let (sender, receiver) = mpsc::channel();
        let worker = thread::spawn(move || {
            let response = runtime_host::status_rpc::request(
                &socket,
                &json!({"op":"execute","id":"snipfixture","values":{"x":value}}),
                Instant::now() + Duration::from_secs(3),
            )
            .unwrap();
            sender.send(response).unwrap();
        });
        workers.push((worker, receiver));
    }
    let mut results = Vec::new();
    for (worker, receiver) in workers {
        results.push(
            receiver
                .recv_timeout(Duration::from_secs(5))
                .expect("Own snippet caller did not finish"),
        );
        worker.join().unwrap();
    }
    assert_eq!(
        results,
        vec![json!({"ok":true,"result":{"state":"pasted"}}); 3]
    );
    let trace = trace(&host);
    let phases: Vec<_> = trace
        .iter()
        .filter_map(|event| {
            let phase = event["phase"].as_str().unwrap();
            ["snippet-write", "snippet-post"]
                .contains(&phase)
                .then_some(phase)
        })
        .collect();
    assert_eq!(
        phases,
        ["snippet-write", "snippet-post", "snippet-post"].repeat(3)
    );
    let texts: BTreeSet<_> = trace
        .iter()
        .filter(|event| event["phase"] == "snippet-write")
        .map(|event| event["text"].as_str().unwrap())
        .collect();
    assert_eq!(texts, BTreeSet::from(["First", "Second", "Third"]));
    assert_eq!(
        host.rpc(&json!({"op":"status"}))["result"]["snippetTransactionsPending"],
        0
    );
    save("concurrent-callers", &json!(results), &trace);
}

fn trace(host: &Host) -> Vec<Value> {
    let text = fs::read_to_string(host.base.join("workspace-trace.jsonl")).unwrap_or_default();
    let complete = text
        .rsplit_once('\n')
        .map(|(complete, _)| complete)
        .unwrap_or("");
    complete
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}
fn save(name: &str, response: &Value, trace: &[Value]) {
    if let Some(directory) = std::env::var_os("RUYCAST_NATIVE_EVIDENCE_DIR") {
        fs::write(
            PathBuf::from(directory).join(format!("snippet-headless-{name}.json")),
            serde_json::to_vec_pretty(&json!({"response":response,"trace":trace})).unwrap(),
        )
        .unwrap();
    }
}
#[test]
fn clipboard_demand_and_validation_error_priority_match_existing_pipeline() {
    let _scenario = HOST_SCENARIOS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let host = host("{missing} {clipboard}", &["deny-ax"], Some("Own input"));
    let response = host.rpc(&json!({"op":"execute","id":"snipfixture"}));
    assert_eq!(response["ok"], false);
    assert!(response["error"].as_str().unwrap().contains("missing"));
    assert!(host.base.join("clipboard-read").exists());
    let trace = trace(&host);
    assert!(!trace.iter().any(|event| event["phase"] == "snippet-write"));
    assert!(!trace.iter().any(|event| event["phase"] == "snippet-trust"));
    save("validation-priority", &response, &trace);
}
#[test]
fn headless_missing_target_and_denied_ax_never_mutate_board() {
    let _scenario = HOST_SCENARIOS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    for (name, flags, error) in [
        ("missing-target", &[][..], "Choose an app"),
        ("denied-ax", &["deny-ax"][..], "Allow Ruycast"),
    ] {
        let host = host("Plain", flags, None);
        let response = host.rpc(&json!({"op":"execute","id":"snipfixture"}));
        assert_eq!(response["ok"], false);
        assert!(response["error"].as_str().unwrap().contains(error));
        let trace = trace(&host);
        for phase in ["snippet-write", "snippet-post", "snippet-clear"] {
            assert!(!trace.iter().any(|event| event["phase"] == phase));
        }
        save(name, &response, &trace);
    }
}

fn copy_link(host: &Bridge, surface: Value) {
    let on = |mut fields: Value| {
        fields.as_object_mut().unwrap().extend(surface.as_object().unwrap().clone());
        fields
    };
    let written = || trace(host).iter().filter(|event| event["phase"] == "snippet-write").count();
    let before = written();
    host.probe("key-event", on(json!({"code":40,"chars":"k","flags":1u64 << 20})));
    let deadline = Instant::now() + Duration::from_secs(4);
    let menu = loop {
        let view = host.probe("read", on(json!({})));
        if view["actionsVisible"] == true {
            break view;
        }
        assert!(Instant::now() < deadline, "{view}");
        thread::sleep(Duration::from_millis(10));
    };
    let index = menu["actionLabels"]
        .as_array()
        .unwrap()
        .iter()
        .position(|label| label == "Copy Link")
        .unwrap();
    host.probe("action-button", on(json!({"index":index})));
    // An earlier copy also counts as done.
    while written() == before {
        assert!(
            Instant::now() < deadline,
            "nothing was copied: {} {}",
            host.probe("notice-read", json!({})),
            host.probe("read", on(json!({})))
        );
        thread::sleep(Duration::from_millis(10));
    }
    done(host);
    host.settled(|_| true);
}
#[test]
fn copy_link_copies_the_raw_quicklink_target_without_opening_it() {
    let _scenario = HOST_SCENARIOS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let target = "https://example.invalid/owned?q={query}";
    let host = hidden_command_host(
        json!({"id":"link.copy-fixture","title":"Copy Fixture","kind":"url","target":target,"aliases":["copyfixture"],"arguments":[]}),
        &[],
        true,
    );
    show_query(&host, "copyfixture");
    let usage = host.rpc(&json!({"op":"usage"}));
    copy_link(&host, json!({}));
    let view = host.probe("read", json!({}));
    let notice = host.probe("notice-read", json!({}));
    assert!(!view.to_string().contains("unavailable"), "{view}");
    assert_eq!(notice["text"], "Copied");
    assert_eq!(notice["success"], true);
    let events = trace(&host);
    let writes: Vec<_> = events
        .iter()
        .filter(|event| event["phase"] == "snippet-write")
        .collect();
    assert_eq!(writes.len(), 1, "{events:?}");
    // The raw target, placeholders included, and nothing is pasted.
    assert_eq!(writes[0]["text"], target);
    assert!(!events.iter().any(|event| event["phase"] == "snippet-post"));
    // Copying is not a run of the quicklink.
    assert_eq!(host.rpc(&json!({"op":"usage"})), usage);
    // A disabled quicklink cannot open, but its link can still be copied.
    let mut config: Value = serde_json::from_slice(&fs::read(&host.config).unwrap()).unwrap();
    for command in config["commands"].as_array_mut().unwrap() {
        if command["id"] == "link.copy-fixture" {
            command["enabled"] = json!(false);
        }
    }
    let revision = |status: &Value| status["configurationRevision"].as_u64().unwrap();
    let before = revision(&host.rpc(&json!({"op":"status"}))["result"]);
    host.replace(&config, None);
    host.settled(|status| revision(status) > before);
    show_query(&host, "copyfixture");
    assert_ne!(host.probe("read", json!({}))["selectedId"], "link.copy-fixture");
    // Only Settings still lists it.
    let settings = json!({"surface":"settings"});
    let settled = || host.wait(|status| {
        status["managementUI"]["revision"] == status["managementUI"]["appliedRevision"]
            && status["managementUI"]["visible"] == true
    });
    host.cli(&["show", "settings"]);
    settled();
    host.probe("library-tab", json!({"surface":"settings","tab":"quicklinks"}));
    settled();
    host.probe("query", json!({"surface":"settings","query":"copyfixture"}));
    settled();
    assert_eq!(host.probe("read", settings.clone())["selectedId"], "link.copy-fixture");
    copy_link(&host, settings);
    let events = trace(&host);
    let writes: Vec<_> = events
        .iter()
        .filter(|event| event["phase"] == "snippet-write")
        .collect();
    assert_eq!(writes.len(), 2, "{events:?}");
    assert_eq!(writes[1]["text"], target);
    assert_eq!(host.probe("notice-read", json!({}))["text"], "Copied");
    assert_eq!(host.rpc(&json!({"op":"usage"})), usage);
}
#[test]
fn return_after_a_script_failure_copies_an_error_report_without_rerunning() {
    let _scenario = HOST_SCENARIOS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let runs = std::env::temp_dir().join(format!("ruycast-failure-runs-{}", std::process::id()));
    let _ = fs::remove_file(&runs);
    let script = format!("echo run >> '{}'; echo 'see the dashboard log'; echo 'boom {{literal}}' >&2; exit 3", runs.display());
    let host = hidden_command_host(
        json!({"id":"script.failure-fixture","title":"Failure Fixture","kind":"script","target":"/bin/sh","arguments":["-c",script],"aliases":["failfixture"],"timeout":5}),
        &[],
        true,
    );
    show_query(&host, "failfixture");
    run_native(&host);
    let deadline = Instant::now() + Duration::from_secs(6);
    let failed = loop {
        let view = host.probe("read", json!({}));
        if view.to_string().contains("Script exited with status 3") {
            break view;
        }
        assert!(Instant::now() < deadline, "{view}");
        thread::sleep(Duration::from_millis(10));
    };
    assert!(failed.to_string().contains("Copy Error Report ↵"), "{failed}");
    assert_eq!(fs::read_to_string(&runs).unwrap(), "run\n");
    // Return now copies the report instead of running the script again.
    run_native(&host);
    done(&host);
    host.settled(|_| true);
    let events = trace(&host);
    let writes: Vec<_> = events.iter().filter(|event| event["phase"] == "snippet-write").collect();
    assert_eq!(writes.len(), 1, "{events:?}");
    let text = writes[0]["text"].as_str().unwrap();
    for expected in [
        "During my usage of Ruycast I ran into an error.",
        "when I ran this script: /bin/sh",
        "Command: Failure Fixture (script.failure-fixture)",
        "Error: Script exited with status 3: boom {literal}",
        "--- stdout ---\nsee the dashboard log",
        "--- stderr ---\nboom {literal}",
        "Can you explain what went wrong and how to fix it?",
    ] {
        assert!(text.contains(expected), "missing {expected:?} in {text}");
    }
    assert!(!events.iter().any(|event| event["phase"] == "snippet-post"));
    assert_eq!(host.probe("notice-read", json!({}))["text"], "Copied");
    assert_eq!(fs::read_to_string(&runs).unwrap(), "run\n");
    // The copy closes the launcher and uses up the report: reopened, the row
    // offers its own action again.
    show_query(&host, "failfixture");
    let deadline = Instant::now() + Duration::from_secs(4);
    loop {
        let view = host.probe("read", json!({}));
        if !view.to_string().contains("Copy Error Report") {
            break;
        }
        assert!(Instant::now() < deadline, "{view}");
        thread::sleep(Duration::from_millis(10));
    }
    let _ = fs::remove_file(&runs);
}
