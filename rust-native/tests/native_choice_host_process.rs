//! Actual hidden AppKit keyword-choice host with owned keyboard and clipboard SDKs.
#![cfg(feature = "test-tools")]
#![allow(
    clippy::duplicate_mod,
    reason = "Bounded second-instance probes share owned host support"
)]
#[path = "support/child_output.rs"]
mod child_output;
#[allow(dead_code)]
#[path = "support/native_keyboard.rs"]
mod native_keyboard;
use native_keyboard::{
    actions::native_bridge::{runtime_host::default_config, Bridge},
    host,
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs,
    path::PathBuf,
    thread,
    time::{Duration, Instant},
};

fn choice_host_custom(
    use_guard: bool,
    body: Option<&str>,
    mode: Option<&str>,
    options: Value,
) -> Bridge {
    let mut h = host(&[], false, true, true, None);
    let executable = PathBuf::from(env!("CARGO_BIN_EXE_ruycast-native"));
    let artifact = std::env::var_os("RUYCAST_TEST_CHOICE_SDK")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            executable
                .parent()
                .unwrap()
                .join("examples/libchoice_fixture.dylib")
        });
    assert!(
        artifact.is_absolute() && artifact.is_file(),
        "Build choice-fixture first: {artifact:?}"
    );
    let guard = h.base.join("choice-guard.dylib");
    fs::copy(&artifact, &guard).unwrap();
    assert_eq!(
        Sha256::digest(fs::read(&artifact).unwrap()),
        Sha256::digest(fs::read(&guard).unwrap())
    );
    if let Some(folder) = std::env::var_os("RUYCAST_NATIVE_EVIDENCE_DIR") {
        let out = PathBuf::from(folder);
        fs::create_dir_all(&out).unwrap();
        let copy = out.join("native-choice-guard.dylib");
        fs::copy(&guard, &copy).unwrap();
        let root = native_keyboard::actions::native_bridge::runtime_host::root();
        let names = [
            "rust-native/tests/fixtures/choice_board_sdk.rs",
            "rust-native/tests/fixtures/choice_monitor_sdk.rs",
            "rust-native/tests/fixtures/choice_fixture.rs",
            "rust-native/Cargo.toml",
            "rust-native/Cargo.lock",
            "rust/Cargo.toml",
            "rust-toolchain.toml",
        ];
        let sources = names
            .into_iter()
            .map(|name| {
                (
                    name.to_owned(),
                    format!("{:x}", Sha256::digest(fs::read(root.join(name)).unwrap())),
                )
            })
            .collect::<BTreeMap<_, _>>();
        let name = copy
            .strip_prefix(&root)
            .unwrap_or(&copy)
            .to_string_lossy()
            .into_owned();
        fs::write(out.join("native-choice-bindings.json"),serde_json::to_vec_pretty(&json!({"sources":sources,"artifacts":{name:format!("{:x}",Sha256::digest(fs::read(&copy).unwrap()))}})).unwrap()).unwrap();
    }
    if use_guard {
        let keyboard = h
            .env
            .get(std::ffi::OsStr::new("DYLD_INSERT_LIBRARIES"))
            .unwrap()
            .clone();
        let paths = std::env::split_paths(&keyboard).chain(std::iter::once(guard));
        h.env.insert(
            "DYLD_INSERT_LIBRARIES".into(),
            std::env::join_paths(paths).unwrap(),
        );
    }
    let mut config = default_config();
    config["commands"] = json!([{ "id":"own.snippet", "title":"Own snippet", "kind":"snippet", "target":"Hello {field name=\"name\" default=\"World\"}{field name=\"kind\" options=\"!,?\" default=\"!\"}", "keyword":"abc" }]);
    if let Some(body) = body {
        config["commands"][0]["target"] = json!(body);
    }
    if let Some(mode) = mode {
        config["commands"][0]["snippetOutput"] = json!(mode);
    }
    if let Some(keyword) = options.get("keyword") {
        config["commands"][0]["keyword"] = keyword.clone();
    }
    if let Some(theme) = options.get("theme") {
        config["theme"] = theme.clone();
    }
    if options["barrier"] == true {
        let home = h.base.as_os_str().to_owned();
        h.env
            .insert("RUYCAST_NATIVE_TEST_CONFIG_ADOPTION_BARRIER".into(), home);
    }
    config["snippetExpansionEnabled"] = json!(true);
    h.replace(&config, None);
    h.start();
    h.settled(|s| s["snippetExpansion"] == "On");
    kw(&h, "text", json!({"value":"abc"}));
    h
}
fn choice_host_with_guard(use_guard: bool) -> Bridge {
    choice_host_custom(use_guard, None, None, json!({}))
}
fn choice_host() -> Bridge {
    choice_host_with_guard(true)
}

fn kw(h: &Bridge, control: &str, fields: Value) -> Value {
    let mut fields = fields.as_object().unwrap().clone();
    fields.insert("control".into(), json!(control));
    h.probe("keyboard-keyword", Value::Object(fields))
}
fn typed(h: &Bridge, text: &str) -> Vec<Value> {
    text.chars()
        .map(|c| kw(h, "event", json!({"text":c.to_string()}))["consumed"].clone())
        .collect()
}
fn choice(h: &Bridge, action: &str, fields: Value) -> Value {
    let mut fields = fields.as_object().unwrap().clone();
    fields.insert("choiceAction".into(), json!(action));
    kw(h, "choice", Value::Object(fields))
}
fn wait_choice(h: &Bridge, phase: &str) -> Value {
    let end = Instant::now() + Duration::from_secs(3);
    loop {
        let value = choice(h, "read-request", json!({}));
        if value["phase"] == phase {
            return value;
        }
        assert!(Instant::now() < end, "{value}");
        thread::sleep(Duration::from_millis(10));
    }
}
fn visible_host(h: Bridge) -> Bridge {
    assert_eq!(
        typed(&h, "abc"),
        vec![json!(false), json!(false), json!(false)]
    );
    let v = wait_choice(&h, "Visible");
    assert_eq!(v["anchor"], true);
    assert_eq!(v["window"], true);
    assert_eq!(kw(&h, "state", json!({}))["posts"], 0);
    choice(&h, "set", json!({"field":0,"value":"World"}));
    h
}
fn visible() -> Bridge {
    visible_host(choice_host())
}

fn wait_output(h: &Bridge) -> Value {
    let end = Instant::now() + Duration::from_secs(3);
    loop {
        let state = kw(h, "state", json!({}));
        if state["posts"].as_u64().unwrap() > 0 {
            return state;
        }
        assert!(Instant::now() < end, "{state}");
        thread::sleep(Duration::from_millis(10));
    }
}
fn inserted(state: &Value) -> String {
    let units: Vec<u16> = state["output"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["down"] == true && e["key"] == 0)
        .flat_map(|e| {
            e["units"]
                .as_array()
                .unwrap()
                .iter()
                .map(|u| u.as_u64().unwrap() as u16)
        })
        .collect();
    String::from_utf16(&units).unwrap()
}
fn activate(h: &Bridge, values: &[&str]) {
    h.probe(
        "keyboard-hid",
        json!({"control":"activation-burst","values":values}),
    );
}
#[test]
fn live_trigger_uses_original_anchor_and_single_use_replacement() {
    let h = visible();
    choice(&h, "set", json!({"field":0,"value":"Rust"}));
    choice(&h, "insert", json!({}));
    wait_choice(&h, "None");
    let output = wait_output(&h);
    assert_eq!(inserted(&output), "Hello Rust!");
    assert_eq!(
        output["output"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|v| v["key"] == 51 && v["down"] == true)
            .count(),
        3
    );
    let before = output["posts"].clone();
    assert_eq!(choice(&h, "insert", json!({}))["phase"], "None");
    assert_eq!(kw(&h, "state", json!({}))["posts"], before);
}
#[test]
fn replacement_foreign_and_unknown_activations_cancel() {
    for actor in ["replacement", "foreign", "missing", "malformed"] {
        let h = visible();
        activate(&h, &[actor]);
        wait_choice(&h, "None");
        assert_eq!(kw(&h, "state", json!({}))["posts"], 0);
    }
}
#[test]
fn own_activation_keeps_form_but_away_and_back_stays_cancelled() {
    let h = visible();
    activate(&h, &["own"]);
    assert_eq!(choice(&h, "read-request", json!({}))["phase"], "Visible");
    activate(&h, &["foreign", "own"]);
    wait_choice(&h, "None");
    assert_eq!(kw(&h, "state", json!({}))["posts"], 0);
}

#[test]
fn extra_input_during_pending_capture_cancels_without_reuse() {
    let h = choice_host();
    assert_eq!(
        kw(&h, "event-burst", json!({"text":"abcX"}))["consumed"],
        json!([false, false, false, false])
    );
    wait_choice(&h, "None");
    assert_eq!(kw(&h, "state", json!({}))["posts"], 0);
}
#[test]
fn changed_anchor_and_secure_policy_fail_closed() {
    for field in [json!({"value":"changed"}), json!({"value":"abc","at":1})] {
        let h = choice_host();
        kw(&h, "text", field);
        typed(&h, "abc");
        wait_choice(&h, "None");
        assert_eq!(kw(&h, "state", json!({}))["posts"], 0);
    }
    let h = visible();
    kw(&h, "environment", json!({"flags":4096}));
    choice(&h, "insert", json!({}));
    wait_choice(&h, "None");
    assert_eq!(kw(&h, "state", json!({}))["posts"], 0);
}
#[test]
fn global_external_click_cancels_without_activating_original() {
    let h = visible();
    assert_eq!(
        kw(&h, "choice-monitors", json!({})),
        json!({"created":1,"removed":0,"delivered":0,"active":1})
    );
    choice(&h, "click", json!({}));
    wait_choice(&h, "None");
    assert_eq!(kw(&h, "state", json!({}))["posts"], 0);
    assert_eq!(
        kw(&h, "choice-monitors", json!({})),
        json!({"created":1,"removed":1,"delivered":1,"active":0})
    );
    assert_eq!(kw(&h, "state", json!({}))["activationRequests"], 0);
}
#[test]
fn original_anchor_is_rechecked_after_confirmation() {
    let h = visible();
    kw(&h, "text", json!({"value":"different"}));
    choice(&h, "insert", json!({}));
    wait_choice(&h, "None");
    assert_eq!(kw(&h, "state", json!({}))["posts"], 0);
}

#[test]
fn missing_complete_clipboard_substitute_refuses_before_ui() {
    let h = choice_host_with_guard(false);
    typed(&h, "abc");
    wait_choice(&h, "None");
    assert_eq!(kw(&h, "state", json!({}))["posts"], 0);
}
#[test]
fn malformed_known_ax_value_cannot_authorize_live_choice() {
    let h = choice_host();
    kw(&h, "text", json!({"units":[0xd800,97,98,99],"at":4}));
    typed(&h, "abc");
    wait_choice(&h, "None");
    assert_eq!(kw(&h, "state", json!({}))["posts"], 0);
    let h = visible();
    kw(&h, "text", json!({"units":[97,98,99,0xd801],"at":3}));
    choice(&h, "insert", json!({}));
    wait_choice(&h, "None");
    assert_eq!(kw(&h, "state", json!({}))["posts"], 0);
}
#[test]
fn lost_observation_and_shutdown_retire_native_request() {
    let h = visible();
    kw(&h, "event", json!({"type":u32::MAX}));
    wait_choice(&h, "None");
    assert_eq!(kw(&h, "state", json!({}))["posts"], 0);
    let mut h = visible();
    assert_eq!(h.rpc(&json!({"op":"quit"}))["ok"], true);
    let output = h.wait_exit(Duration::from_secs(5), false);
    assert!(
        output.status.success(),
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(!h.profile.join("control.sock").exists());
    let proof: Value =
        serde_json::from_slice(&fs::read(h.base.join("keyword-retired.json")).unwrap()).unwrap();
    assert_eq!(proof["state"]["allocated"], 0);
}

#[test]
fn compatible_confirmed_configuration_preserves_user_draft() {
    let h = visible();
    let mut config = native_keyboard::actions::config(&h);
    choice(&h, "set", json!({"field":0,"value":"Kept"}));
    config["commands"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id":"other","title":"Other","kind":"url","target":"https://example.com"}));
    config["theme"] = json!("light");
    let before = h.rpc(&json!({"op":"status"}))["result"]["keyboardGeneration"]
        .as_u64()
        .unwrap();
    h.replace(&config, None);
    h.wait(|s| {
        s["keyboardGeneration"].as_u64().unwrap_or(0) > before
            && s["keywordGeneration"] == s["keyboardGeneration"]
            && s["configurationUpdating"] == false
    });
    let request = choice(&h, "read-request", json!({}));
    assert_eq!(request["phase"], "Visible", "{request}");
    let view = choice(&h, "read", json!({}));
    assert_eq!(view["values"], json!(["Kept", "!"]));
    assert_eq!(view["appearance"], "NSAppearanceNameAqua");
    choice(&h, "insert", json!({}));
    assert_eq!(inserted(&wait_output(&h)), "Hello Kept!");
}
#[test]
fn changed_or_removed_original_command_cancels() {
    for remove in [false, true] {
        let h = visible();
        let mut config = native_keyboard::actions::config(&h);
        let before = h.rpc(&json!({"op":"status"}))["result"]["keyboardGeneration"]
            .as_u64()
            .unwrap();
        if remove {
            config["commands"] = json!([]);
        } else {
            config["commands"][0]["title"] = json!("Changed");
        }
        h.replace(&config, None);
        h.wait(|s| {
            s["keyboardGeneration"].as_u64().unwrap_or(0) > before
                && s["configurationUpdating"] == false
        });
        wait_choice(&h, "None");
        assert_eq!(kw(&h, "state", json!({}))["posts"], 0);
    }
}
#[test]
fn return_waits_for_original_and_new_input_cancels_while_returning() {
    for cancel in [false, true] {
        let h = visible();
        activate(&h, &["own"]);
        kw(&h, "environment", json!({"pid":"self","app":u64::MAX}));
        choice(&h, "insert", json!({}));
        wait_choice(&h, "Returning");
        if cancel {
            kw(&h, "event", json!({"text":"x"}));
            wait_choice(&h, "None");
            assert_eq!(kw(&h, "state", json!({}))["posts"], 0);
        } else {
            kw(&h, "environment", json!({"app":1,"pid":42}));
            activate(&h, &["original"]);
            assert_eq!(inserted(&wait_output(&h)), "Hello World!");
        }
        assert_eq!(kw(&h, "state", json!({}))["activationRequests"], 1);
    }
}

fn analytics(h: &Bridge) -> Value {
    h.rpc(&json!({"op":"analytics"}))["result"].clone()
}
fn wait_notice(h: &Bridge, text: &str) -> Value {
    let end = Instant::now() + Duration::from_secs(3);
    loop {
        let notice = h.probe("notice-read", json!({}));
        if notice["text"] == text {
            return notice;
        }
        assert!(Instant::now() < end, "{notice}");
        thread::sleep(Duration::from_millis(10));
    }
}
#[test]
fn choice_analytics_records_once_at_apply_and_preserves_pause() {
    let h = visible();
    assert_eq!(
        h.rpc(&json!({"op":"analytics.reset","confirmed":true}))["ok"],
        true
    );
    assert_eq!(analytics(&h)["totalAttempts"], 0);
    choice(&h, "insert", json!({}));
    wait_choice(&h, "None");
    wait_output(&h);
    let data = analytics(&h);
    assert_eq!(
        (
            data["totalAttempts"].clone(),
            data["totalSuccesses"].clone(),
            data["totalFailures"].clone()
        ),
        (json!(1), json!(1), json!(0))
    );
    assert_eq!(
        data["commands"]
            .as_object()
            .unwrap()
            .values()
            .next()
            .unwrap()["sources"],
        json!({"snippet":1})
    );
    choice(&h, "insert", json!({}));
    assert_eq!(analytics(&h)["totalAttempts"], 1);
    let h = visible();
    assert_eq!(
        h.rpc(&json!({"op":"analytics.settings","enabled":false}))["ok"],
        true
    );
    choice(&h, "insert", json!({}));
    wait_choice(&h, "None");
    wait_output(&h);
    assert_eq!(analytics(&h)["totalAttempts"], 0);
}
#[test]
fn return_failures_show_feedback_without_false_attempt() {
    let h = visible();
    fs::write(h.base.join("keyword-fail-app_activate"), b"").unwrap();
    choice(&h, "insert", json!({}));
    wait_choice(&h, "None");
    wait_notice(&h, "The app is unavailable. Type the keyword again.");
    assert_eq!(analytics(&h)["totalAttempts"], 0);
    let h = visible();
    kw(&h, "text", json!({"value":"changed","at":7}));
    choice(&h, "insert", json!({}));
    wait_choice(&h, "None");
    wait_notice(&h, "The text field changed. Type the keyword again.");
    assert_eq!(analytics(&h)["totalAttempts"], 0);
}
#[test]
fn bounded_original_return_failure_has_feedback_without_attempt_or_output() {
    let h = visible();
    activate(&h, &["own"]);
    kw(&h, "environment", json!({"pid":"self","app":u64::MAX}));
    choice(&h, "insert", json!({}));
    wait_choice(&h, "None");
    wait_notice(&h, "The text field changed. Type the keyword again.");
    assert_eq!(analytics(&h)["totalAttempts"], 0);
    assert_eq!(kw(&h, "state", json!({}))["posts"], 0);
}

#[test]
fn rich_choice_uses_original_target_and_delayed_cursor() {
    for mode in ["html", "teams"] {
        let h=visible_host(choice_host_custom(true,Some("Hello {field name=\"name\" default=\"World\"}{field name=\"kind\" options=\"!,?\" default=\"!\"} {cursor}TAIL"),Some(mode),json!({})));
        choice(&h, "insert", json!({}));
        let mut state = wait_output(&h);
        let end = Instant::now() + Duration::from_secs(2);
        let count = |state: &Value| {
            state["output"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|v| v["key"] == 123 && v["down"] == true)
                .count()
        };
        while count(&state) < 4 && Instant::now() < end {
            thread::sleep(Duration::from_millis(10));
            state = kw(&h, "state", json!({}));
        }
        let text: Vec<u8> = state["pasteText"]
            .as_array()
            .unwrap()
            .iter()
            .map(|x| x.as_u64().unwrap() as u8)
            .collect();
        assert_eq!(String::from_utf8(text).unwrap(), "Hello World! TAIL");
        assert_eq!(count(&state), 4);
        assert_eq!(state["pasteIssues"], 1);
    }
}
struct ReleaseOnDrop(PathBuf);
impl Drop for ReleaseOnDrop {
    fn drop(&mut self) {
        let _ = fs::write(&self.0, b"");
    }
}
#[test]
fn quit_keeps_profile_through_held_native_monitor_cleanup() {
    let mut h = visible();
    fs::write(h.base.join("hold-choice-remove"), b"").unwrap();
    let release = ReleaseOnDrop(h.base.join("choice-remove-release"));
    kw(&h, "choice-schedule-click", json!({}));
    native_keyboard::wait_file(&h.base.join("choice-remove-entered"));
    assert_eq!(h.rpc(&json!({"op":"quit"}))["ok"], true);
    let child = h
        .command(&h.settings.host)
        .arg("--native-hidden")
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let other = child_output::wait(child, Duration::from_secs(3));
    assert!(!other.status.success());
    assert!(String::from_utf8_lossy(&other.stdout).contains("already running"));
    assert!(h.process.as_mut().unwrap().try_wait().unwrap().is_none());
    drop(release);
    let output = h.wait_exit(Duration::from_secs(5), false);
    assert!(
        output.status.success(),
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(!h.profile.join("control.sock").exists());
}

fn capture_choice(h: &Bridge, name: &str) -> Value {
    let value = choice(h, "render", json!({}));
    assert_eq!(value["labels"], json!(["name", "kind"]));
    assert_eq!(value["nativeIsKey"], false);
    assert_eq!(value["nativeVisible"], false);
    let expected = if name.ends_with("dark") {
        "NSAppearanceNameDarkAqua"
    } else {
        "NSAppearanceNameAqua"
    };
    assert_eq!(value["appearance"], expected);
    assert_eq!(value["explicitAppearance"], expected);
    if let Some(folder) = std::env::var_os("RUYCAST_NATIVE_EVIDENCE_DIR") {
        let dir = PathBuf::from(folder)
            .parent()
            .unwrap()
            .join("native-choice");
        fs::create_dir_all(&dir).unwrap();
        fs::copy(h.base.join("choice.png"), dir.join(format!("{name}.png"))).unwrap();
        fs::write(
            dir.join(format!("{name}.json")),
            serde_json::to_vec_pretty(&value).unwrap(),
        )
        .unwrap();
    }
    value
}
#[test]
fn pending_configuration_blocks_submit_and_preserves_real_draft() {
    for theme in ["light", "dark"] {
        let h = visible_host(choice_host_custom(
            true,
            None,
            None,
            json!({"barrier":true,"theme":theme}),
        ));
        let mut config = native_keyboard::actions::config(&h);
        choice(&h, "set", json!({"field":0,"value":"Kept"}));
        assert_eq!(
            capture_choice(&h, &format!("ready-{theme}"))["insertEnabled"],
            true
        );
        let before = h.rpc(&json!({"op":"status"}))["result"]["keyboardGeneration"]
            .as_u64()
            .unwrap();
        fs::write(h.base.join("hold-config-adoption"), b"").unwrap();
        let release = ReleaseOnDrop(h.base.join("config-adoption-release"));
        config["commands"].as_array_mut().unwrap().push(json!({"id":"unrelated","title":"Unrelated","kind":"url","target":"https://example.com"}));
        h.replace(&config, None);
        native_keyboard::wait_file(&h.base.join("config-adoption-entered"));
        h.wait(|s| s["configurationUpdating"] == true && s["keywordGeneration"] == 0);
        let result = choice(&h, "insert", json!({}));
        assert_eq!(result["live"], true);
        assert_eq!(result["insertEnabled"], false);
        assert_eq!(choice(&h, "submit-key", json!({}))["live"], true);
        assert_eq!(result["values"], json!(["Kept", "!"]));
        assert_eq!(choice(&h, "read-request", json!({}))["phase"], "Visible");
        assert_eq!(kw(&h, "state", json!({}))["posts"], 0);
        assert_eq!(
            capture_choice(&h, &format!("pending-{theme}"))["insertEnabled"],
            false
        );
        activate(&h, &["own"]);
        assert_eq!(choice(&h, "read-request", json!({}))["phase"], "Visible");
        drop(release);
        h.wait(|s| {
            s["keywordGeneration"] == s["keyboardGeneration"]
                && s["keyboardGeneration"].as_u64().unwrap_or(0) > before
                && s["configurationUpdating"] == false
        });
        assert_eq!(choice(&h, "read", json!({}))["insertEnabled"], true);
        choice(&h, "insert", json!({}));
        assert_eq!(inserted(&wait_output(&h)), "Hello Kept!");
    }
}
#[test]
fn plain_analytics_and_rich_partial_failure_notice() {
    let h = choice_host_custom(true, Some("Hello"), None, json!({}));
    assert_eq!(
        typed(&h, "abc"),
        vec![json!(false), json!(false), json!(true)]
    );
    let data = analytics(&h);
    assert_eq!(
        (
            data["totalAttempts"].clone(),
            data["totalSuccesses"].clone()
        ),
        (json!(1), json!(1))
    );
    for theme in ["light", "dark"] {
        let h = choice_host_custom(
            true,
            Some("A{cursor}BC"),
            Some("html"),
            json!({"keyword":"x","theme":theme}),
        );
        fs::write(h.base.join("keyword-fail-board_partial"), b"").unwrap();
        assert_eq!(typed(&h, "x"), vec![json!(false)]);
        let data = analytics(&h);
        assert_eq!(
            (data["totalAttempts"].clone(), data["totalFailures"].clone()),
            (json!(1), json!(1))
        );
        assert_eq!(
            data["events"].as_array().unwrap().last().unwrap()["code"],
            "action-failed"
        );
        let text = "Snippet insertion may be incomplete. Check the text before retrying.";
        let notice = wait_notice(&h, text);
        assert_eq!(notice["windowShown"], false);
        assert_eq!(notice["nonactivating"], true);
        assert_eq!(notice["ignoresMouse"], true);
        assert_eq!(notice["timer"], true);
        let render = h.probe("notice-screenshot", json!({}));
        assert_eq!(render["text"], text);
        assert_eq!(
            render["appearance"],
            if theme == "light" {
                "NSAppearanceNameAqua"
            } else {
                "NSAppearanceNameDarkAqua"
            }
        );
        if let Some(folder) = std::env::var_os("RUYCAST_NATIVE_EVIDENCE_DIR") {
            let dir = PathBuf::from(folder)
                .parent()
                .unwrap()
                .join("snippet-feedback");
            fs::create_dir_all(&dir).unwrap();
            fs::copy(
                h.profile.join("native-notice-probe.png"),
                dir.join(format!("partial-{theme}.png")),
            )
            .unwrap();
            fs::write(
                dir.join(format!("partial-{theme}.json")),
                serde_json::to_vec_pretty(&render).unwrap(),
            )
            .unwrap();
        }
    }
}
