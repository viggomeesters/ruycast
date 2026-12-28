//! Owned native keyboard scenarios; test SDK prevents global registration.
#![cfg(feature = "test-tools")]
#![allow(
    clippy::duplicate_mod,
    reason = "Direct refusal probes and the owned host share the same bounded child helper"
)]
#[path = "support/child_output.rs"]
mod child_output;
#[allow(dead_code)]
#[path = "support/native_keyboard.rs"]
mod native_keyboard;
use native_keyboard::{
    actions,
    actions::native_bridge::{runtime_host::{self, default_config}, Bridge},
    *,
};
use serde_json::{json, Value};
use std::{fs, process::Stdio, thread, time::{Duration, Instant}};

#[path = "support/opening.rs"]
mod opening;

/// Prints what an opening costs per phase. Run it from a release build:
/// `cargo test --release --features test-tools --test native_keyboard_process -- --ignored --nocapture openings_by_phase`
#[test]
#[ignore = "manual measurement of openings in a large profile"]
fn openings_by_phase() {
    let number = |name: &str, usual: f64| std::env::var(name).ok().and_then(|text| text.parse().ok()).unwrap_or(usual);
    let kinds = opening::Kind::named(&std::env::var("OPENING_KIND").unwrap_or_default());
    let h = opening::large_profile(160, 200);
    for kind in opening::Kind::ROUND {
        opening::open(&h, kind);
    }
    let rounds = number("OPENING_ROUNDS", 20.) as usize;
    opening::measure(&h, &kinds, rounds, Duration::from_secs_f64(number("OPENING_PAUSE", 0.)));
}

/// What an opening costs may not grow with the profile. This counts the work,
/// because a clock on a busy Mac says little.
#[test]
fn a_large_profile_opens_with_no_more_than_the_screen_shows() {
    let h = opening::large_profile(160, 200);
    let work = |name: &str| h.probe("launcher-layout-read", json!({}))[name].as_u64().unwrap();
    for kind in opening::Kind::ROUND {
        let built = work("cellsBuilt");
        let run = opening::open(&h, kind);
        // Of 200 items or 560 commands only what fits, with a little around it.
        assert!(work("cellsBuilt") - built <= 40, "{kind:?} built {} rows", work("cellsBuilt") - built);
        for phase in ["ownerStart", "handled", "published", "appKitStart"] {
            assert!(run["pointsMS"][phase].is_number(), "{kind:?}: {run}");
        }
        for phase in ["layout", "reconcile", "focus"] {
            assert!(run["opening"]["intervalsMS"][phase].is_array(), "{kind:?}: {run}");
        }
        if kind == opening::Kind::Clipboard {
            assert!((1..=4000).contains(&work("openingClipboardText")), "a long text waits for the window");
        }
    }
    emit(&h, 9, 6144, json!({}));
    h.settled(|s| s["nativeUI"]["visible"] == true);
    let long = "Long text 0: ".repeat(4000);
    actions::view(&h, |v| v["screenText"].as_array().unwrap().iter().any(|text| *text == *long));
    // Whoever reaches for the text before the rest was due gets all of it.
    for way in ["select-all", "focus", "voiceover"] {
        let reached = h.probe("clipboard-reach", json!({"way":way}));
        assert_eq!((&reached["before"], &reached["after"]), (&json!(4000), &json!(long.len())), "{way}");
        if way == "select-all" {
            assert!(reached["copied"] == *long, "the copy is {} long", reached["copied"].as_str().unwrap_or("").len());
        }
    }
    // The rest also comes by itself, a moment later.
    assert_eq!(h.probe("clipboard-reach", json!({"way":"wait"}))["after"], 4000);
    let until = std::time::Instant::now() + Duration::from_secs(4);
    while work("clipboardText") != long.len() as u64 {
        assert!(std::time::Instant::now() < until, "the rest of the text did not follow");
        std::thread::sleep(Duration::from_millis(20));
    }
}
#[test]
fn openings_after_system_monitor_are_still_openings_of_the_launcher() {
    let h = opening::large_profile(1, 1);
    assert_eq!(h.rpc(&json!({"op":"execute","id":"builtin.system-monitor"}))["ok"], true);
    h.probe("monitor-lifecycle", json!({"event":"close"}));
    let count = || h.rpc(&json!({"op":"performance"}))["result"]["stages"]["open.layout"]["count"].as_u64().unwrap();
    let before = count();
    // `open` looks at the recorded surface.
    let run = opening::open(&h, opening::Kind::Launcher);
    assert_eq!(count(), before + 1);
    assert!(run["opening"]["intervalsMS"]["layout"].is_array(), "{run}");
}

fn normal() -> Bridge {
    host(&[], true, true, true, None)
}
fn press(h: &Bridge) -> Value {
    emit(h, 49, 6144, json!({}))
}
fn config(h: &Bridge) -> Value {
    actions::config(h)
}
fn key_script(target: &str, args: &[String]) -> Value {
    script("script.key", "cmd+a", target, args)
}
fn read(h: &Bridge) -> Value {
    actions::probe(h, "read")
}
fn marker_path(h: &Bridge, name: &str) -> String {
    h.base.join(name).to_str().unwrap().to_owned()
}
fn wait_json(path: &std::path::Path) -> Value {
    let until = std::time::Instant::now() + Duration::from_secs(4);
    loop {
        assert!(
            std::time::Instant::now() < until,
            "Complete owned JSON not observed: {path:?}"
        );
        if let Ok(bytes) = fs::read(path) {
            if let Ok(value) = serde_json::from_slice(&bytes) {
                assert!(
                    std::time::Instant::now() < until,
                    "Complete owned JSON arrived too late: {path:?}"
                );
                return value;
            }
        }
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn native_callback_toggles_launcher_and_two_queued_presses_preserve_toggle_order() {
    let h = normal();
    assert_eq!(
        h.rpc(&json!({"op":"status"}))["result"]["nativeUI"]["visible"],
        false
    );
    assert_eq!(press(&h), json!([0]));
    h.settled(|s| s["nativeUI"]["visible"] == true);
    assert_eq!(read(&h)["windowShown"], false);
    press(&h);
    h.settled(|s| s["nativeUI"]["visible"] == false);
    assert_eq!(emit(&h, 49, 6144, json!({"count":2})), json!([0, 0]));
    h.settled(|s| s["nativeUI"]["visible"] == false);
}

#[test]
fn the_clipboard_shortcut_counts_as_a_use_of_clipboard_history() {
    let h = normal();
    assert_eq!(emit(&h, 9, 6144, json!({})), json!([0]));
    h.settled(|s| s["nativeUI"]["visible"] == true);
    let analytics = h.rpc(&json!({"op":"analytics"}));
    let row = &analytics["result"]["commands"][ruycast_native::analytics::command_key("clipboard")];
    assert_eq!((&row["sources"], &row["successes"]), (&json!({"hotkey":1}), &json!(1)), "{analytics}");
    assert_eq!(analytics["insights"]["startedWith"][0]["name"], "Hotkey");
}
#[test]
fn item_callback_uses_exact_command_not_selected_row_and_logs_hotkey_without_showing_palette() {
    let mut h = host(&[], false, true, true, None);
    let marker = marker_path(&h, "own-action");
    let mut config = default_config();
    config["commands"]
        .as_array_mut()
        .unwrap()
        .push(key_script("/usr/bin/touch", std::slice::from_ref(&marker)));
    h.replace(&config, None);
    h.start();
    h.settled(|s| s["keyboardGeneration"].as_u64().unwrap_or(0) > 0);
    assert_ne!(
        h.rpc(&json!({"op":"status"}))["result"]["nativeUI"]["selectedId"],
        "script.key"
    );
    assert_eq!(emit(&h, 0, 256, json!({})), json!([0]));
    wait_file(std::path::Path::new(&marker));
    h.wait(|s| s["scriptsRunning"] == 0);
    assert_eq!(h.rpc(&json!({"op":"usage"}))["result"]["script.key"], 1);
    assert_eq!(
        h.rpc(&json!({"op":"status"}))["result"]["nativeUI"]["visible"],
        false
    );
    let logs = h.rpc(&json!({"op":"logs"}));
    assert!(logs["result"]
        .as_array()
        .unwrap()
        .iter()
        .any(|x| x["source"] == "hotkey" && x["commandID"] == "script.key"));
    let analytics = h.rpc(&json!({"op":"analytics"}));
    let result = &analytics["result"];
    assert_eq!(result["totalSuccesses"], 1);
    assert_eq!(
        result["commands"]
            .as_object()
            .unwrap()
            .values()
            .next()
            .unwrap()["sources"],
        json!({"hotkey":1})
    );
}

#[test]
fn hotkey_snippet_failure_keeps_exact_analytics_source_before_missing_sdk_refusal() {
    let command = json!({"id":"snippet.key","title":"Owned hotkey snippet","kind":"snippet","target":"Owned text","hotkey":"cmd+a"});
    let h = host(&[command], true, true, true, None);
    assert_eq!(emit(&h, 0, 256, json!({})), json!([0]));
    let until = std::time::Instant::now() + Duration::from_secs(3);
    let result = loop {
        let value = h.rpc(&json!({"op":"analytics"}))["result"].clone();
        if value["totalFailures"] == 1 {
            break value;
        }
        assert!(std::time::Instant::now() < until);
        std::thread::sleep(Duration::from_millis(10));
    };
    assert_eq!(result["totalAttempts"], 1);
    assert_eq!(
        result["commands"]
            .as_object()
            .unwrap()
            .values()
            .next()
            .unwrap()["sources"],
        json!({"hotkey":1})
    );
    assert_eq!(read(&h)["windowShown"], false);
}

#[test]
fn reload_retires_old_ids_and_disabled_bindings() {
    let mut h = host(&[], false, true, true, None);
    let old = marker_path(&h, "old");
    let new = marker_path(&h, "new");
    let mut cfg = default_config();
    cfg["commands"]
        .as_array_mut()
        .unwrap()
        .push(key_script("/usr/bin/touch", std::slice::from_ref(&old)));
    h.replace(&cfg, None);
    h.start();
    h.settled(|s| s["keyboardGeneration"].as_u64().unwrap_or(0) > 0);
    let prior = trace(&h)
        .into_iter()
        .find(|x| x["phase"] == "register" && x["a"] == 0)
        .unwrap()["c"]
        .clone();
    let command = cfg["commands"].as_array_mut().unwrap().last_mut().unwrap();
    command["hotkey"] = json!("cmd+b");
    command["arguments"] = json!([new]);
    h.replace(&cfg, None);
    assert_eq!(h.rpc(&json!({"op":"reload"}))["ok"], true);
    h.settled(|_| true);
    assert_eq!(emit(&h, 49, 6144, json!({"id":prior})), json!([-9874]));
    assert_eq!(emit(&h, 0, 256, json!({})), json!([-9874]));
    assert!(!std::path::Path::new(&old).exists());
    assert!(!std::path::Path::new(&new).exists());
    assert_eq!(emit(&h, 11, 256, json!({})), json!([0]));
    wait_file(std::path::Path::new(&new));
    h.wait(|s| s["scriptsRunning"] == 0);
    cfg["commands"].as_array_mut().unwrap().last_mut().unwrap()["enabled"] = json!(false);
    h.replace(&cfg, None);
    assert_eq!(h.rpc(&json!({"op":"reload"}))["ok"], true);
    h.settled(|_| true);
    assert_eq!(emit(&h, 11, 256, json!({})), json!([-9874]));
    assert_eq!(h.rpc(&json!({"op":"usage"}))["result"]["script.key"], 1);
}

#[test]
fn actual_recording_waits_for_physical_unregistration_and_restores_accepted_plan() {
    let h = normal();
    h.rpc(&json!({"op":"show","query":"finder"}));
    h.settled(|_| true);
    actions::hotkey(&h);
    assert_eq!(
        h.rpc(&json!({"op":"status"}))["result"]["recordingShortcut"],
        true
    );
    assert_eq!(press(&h), json!([-9874]));
    assert_eq!(
        h.rpc(&json!({"op":"status"}))["result"]["nativeUI"]["visible"],
        true
    );
    assert!(trace(&h).iter().any(|x| x["phase"] == "unregister"));
    actions::probe(&h, "cancel-editor");
    h.settled(|s| s["recordingShortcut"] == false && s["nativeUI"]["editorOpen"] == false);
    assert_eq!(press(&h), json!([0]));
    h.settled(|s| s["nativeUI"]["visible"] == false);
}

#[test]
fn two_window_recorders_do_not_resume_on_other_window_cancel() {
    let h = normal();
    h.rpc(&json!({"op":"show","query":"finder"}));
    h.settled(|_| true);
    actions::hotkey(&h);
    h.rpc(&json!({"op":"show","mode":"settings"}));
    h.settled(|_| true);
    assert_eq!(h.rpc(&json!({"op":"native.test","surface":"settings","action":"inline-hotkey","id":"app.safari"}))["ok"],true);
    h.wait(|s| s["managementUI"]["editorOpen"] == true);
    assert_eq!(
        h.rpc(&json!({"op":"native.test","surface":"settings","action":"read"}))["result"]
            ["recording"],
        true
    );
    actions::probe(&h, "cancel-editor");
    h.settled(|s| s["nativeUI"]["editorOpen"] == false);
    assert_eq!(
        h.rpc(&json!({"op":"status"}))["result"]["recordingShortcut"],
        true
    );
    assert_eq!(press(&h), json!([-9874]));
    h.rpc(&json!({"op":"native.test","surface":"settings","action":"cancel-editor"}));
    h.wait(|s| s["recordingShortcut"] == false);
    assert_eq!(press(&h), json!([0]));
}

#[test]
fn headless_hidden_does_not_enable_keyboard_without_explicit_optin() {
    let h = host(&[], true, false, true, None);
    assert!(!h.base.join("keyboard-trace.jsonl").exists());
    assert_eq!(
        h.rpc(&json!({"op":"status"}))["result"]["nativeKeyboardService"],
        false
    );
}

#[test]
fn missing_owned_sdk_stamp_fails_before_any_global_target_or_handler() {
    let h = host(&[], false, true, false, None);
    let mut command = h.command(&h.settings.host);
    let child = command
        .arg("--native-hidden")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let output = child_output::wait(child, Duration::from_secs(4));
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stdout).contains("Complete keyboard fixture"));
    assert!(!h.base.join("keyboard-trace.jsonl").exists());
}

struct Release(std::path::PathBuf);
impl Drop for Release {
    fn drop(&mut self) {
        let _ = fs::write(&self.0, b"");
    }
}

#[test]
fn positive_held_main_registration_keeps_owner_responsive_and_profile_locked_until_retirement() {
    let mut h = normal();
    fs::write(h.base.join("hold-register"), b"").unwrap();
    let mut cfg = config(&h);
    cfg["launcherHotkey"] = json!("cmd+a");
    h.replace(&cfg, None);
    wait_file(&h.base.join("keyboard-register-entered"));
    let release = Release(h.base.join("keyboard-register-release"));
    let at = std::time::Instant::now();
    assert_eq!(
        h.rpc(&json!({"op":"status"}))["result"]["configurationUpdating"],
        true
    );
    assert_eq!(h.rpc(&json!({"op":"search","query":"finder"}))["ok"], true);
    assert_eq!(h.rpc(&json!({"op":"show","query":"safari"}))["ok"], true);
    assert_eq!(h.rpc(&json!({"op":"quit"}))["ok"], true);
    assert!(at.elapsed() < Duration::from_millis(600));
    let mut command = h.command(&h.settings.host);
    let child = command
        .arg("--native-hidden")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let output = child_output::wait(child, Duration::from_secs(3));
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stdout).contains("already running"));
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
    assert!(trace(&h).iter().any(|x| x["phase"] == "unregister"));
}

#[test]
fn launcher_from_hotkey_report_returns_to_commands_before_toggle_hides() {
    let fixture = env!("CARGO_BIN_EXE_private-results-fixture");
    let mut h = host(&[], false, true, true, None);
    let marker = marker_path(&h, "keyboard-report-marker");
    let args = [
        "fake".to_owned(),
        "report".to_owned(),
        marker,
        json!({"ok":true,"detail":"Own keyboard report"}).to_string(),
    ];
    let mut cfg = default_config();
    cfg["commands"]
        .as_array_mut()
        .unwrap()
        .push(key_script(fixture, &args));
    h.replace(&cfg, None);
    h.start();
    h.settled(|s| s["keyboardGeneration"].as_u64().unwrap_or(0) > 0);
    assert_eq!(emit(&h, 0, 256, json!({})), json!([0]));
    actions::view(&h, |v| !v["scriptResult"].is_null());
    assert_eq!(
        h.rpc(&json!({"op":"status"}))["result"]["nativeUI"]["visible"],
        true
    );
    press(&h);
    h.settled(|s| s["nativeUI"]["visible"] == true);
    actions::view(&h, |v| v["scriptResult"].is_null());
    press(&h);
    h.settled(|s| s["nativeUI"]["visible"] == false);
}

fn follow(h: &Bridge, link: &str) {
    assert_eq!(h.rpc(&json!({"op":"outside.fixture","link":link}))["ok"], true);
}
fn choices(id: &str, hotkey: Option<&str>, log: &str) -> Value {
    let does = format!(r#"printf '%s\n' "{id} $1" >> {log:?}; [ -n "$1" ] && printf '{{"ok":true}}' || printf '{{"ok":true,"choices":{{"title":"Pick {id}","placeholder":"","items":[{{"id":"1","title":"One","subtitle":"","value":"one"}},{{"id":"2","title":"Two","subtitle":"","value":"two"}}]}}}}'"#);
    json!({"id":id,"title":format!("Title {id}"),"kind":"script","target":"/bin/sh","arguments":["-c", does, "sh", "{input}"],"hotkey":hotkey})
}
#[test]
fn a_hotkey_of_the_person_never_waits_for_what_a_link_opened() {
    let mut h = host(&[], false, true, true, None);
    let log = marker_path(&h, "ran");
    let mut cfg = default_config();
    cfg["commands"].as_array_mut().unwrap().extend([choices("own.link", None, &log), choices("own.key", Some("cmd+a"), &log)]);
    h.replace(&cfg, None);
    h.start();
    h.settled(|s| s["keyboardGeneration"].as_u64().unwrap_or(0) > 0);
    assert_eq!(h.cli(&["links", "allow", "own.link"])["ok"], true);
    let ran = || fs::read_to_string(&log).unwrap_or_default().lines().map(str::to_owned).collect::<Vec<_>>();
    let linked = || {
        follow(&h, "ruycast://run/own.link");
        actions::view(&h, |v| v["scriptResult"]["title"] == "Pick own.link" && v["scriptResult"]["busy"] == false && v["scriptResult"]["selection"].is_null() && actions::text_contains(v, "Opened by a link"));
    };
    let own = || {
        assert_eq!(emit(&h, 0, 256, json!({})), json!([0]));
        let shown = actions::view(&h, |v| v["scriptResult"]["title"] == "Pick own.key" && v["scriptResult"]["busy"] == false && v["scriptResult"]["selection"] == 0);
        assert!(!actions::text_contains(&shown, "Opened by a link"), "{shown}");
    };
    // After Escape, once for the list and once for the launcher behind it.
    for escapes in [1, 2] {
        linked();
        for _ in 0..escapes { actions::key(&h, 53, 0, "\u{1b}", false); h.settled(|_| true); }
        own();
        actions::key(&h, 36, 0, "\r", false);
        h.wait(|s| s["scriptsRunning"] == 0);
        actions::view(&h, |v| v["scriptResult"].is_null());
        assert_eq!(ran().last().unwrap(), "own.key one", "after {escapes}");
    }
    // While the list of the link is still open.
    linked();
    own();
    actions::key(&h, 15, actions::CMD, "r", false);
    let before = ran().len();
    actions::view(&h, |v| ran().len() >= before && v["scriptResult"]["busy"] == false && v["scriptResult"]["selection"] == 0);
    actions::key(&h, 40, actions::CMD, "k", false);
    actions::view(&h, |v| v["actionsVisible"] == true);
    actions::key(&h, 53, 0, "\u{1b}", false);
    actions::view(&h, |v| v["actionsVisible"] == false);
    actions::key(&h, 36, 0, "\r", false);
    actions::view(&h, |v| v["scriptResult"].is_null());
    assert_eq!(ran().last().unwrap(), "own.key one");
    assert!(!ran().iter().any(|line| line.starts_with("own.link ") && line.len() > "own.link ".len()), "{:?}", ran());
}
#[test]
fn a_failed_link_run_never_moves_the_launcher_later() {
    let mut h = host(&[], false, true, true, None);
    h.env.insert("RUYCAST_NATIVE_TEST_SYSTEM_SEARCH".into(), "owned".into());
    let mut cfg = default_config();
    cfg["commands"].as_array_mut().unwrap().extend([
        json!({"id":"own.breaks","title":"Breaks","kind":"script","target":"/bin/sh","arguments":["-c","exit 3"]}),
        json!({"id":"own.left","title":"Own left","kind":"window","target":"left-half","hotkey":"cmd+a"}),
    ]);
    h.replace(&cfg, None);
    h.start();
    h.settled(|s| s["keyboardGeneration"].as_u64().unwrap_or(0) > 0);
    assert_eq!(h.cli(&["links", "allow", "own.breaks"])["ok"], true);
    let stays = |wanted: bool, what: &str| {
        let end = std::time::Instant::now() + Duration::from_secs(3);
        while h.rpc(&json!({"op":"status"}))["result"]["nativeUI"]["visible"] != wanted {
            assert!(std::time::Instant::now() < end, "{what}: {}", read(&h));
            std::thread::sleep(Duration::from_millis(15));
        }
        for _ in 0..12 {
            h.settled(|_| true);
            assert_eq!(h.rpc(&json!({"op":"status"}))["result"]["nativeUI"]["visible"], wanted, "{what}");
            std::thread::sleep(Duration::from_millis(25));
        }
    };
    let failed = || {
        actions::show(&h, "Breaks");
        follow(&h, "ruycast://run/own.breaks");
        actions::view(&h, |v| actions::text_contains(v, "Script exited with status 3"));
        // Keys that do not count leave the message alone.
        for flags in [0, actions::CMD] { actions::key(&h, 36, flags, "\r", false); }
        stays(true, "after a Return");
        assert!(actions::text_contains(&read(&h), "Script exited with status 3"));
        actions::key(&h, 53, 0, "\u{1b}", false);
        stays(false, "after Escape");
    };
    failed();
    h.probe("menu-bar-click", json!({"index":0}));
    stays(true, "the menu bar item");
    actions::key(&h, 53, 0, "\u{1b}", false);
    stays(false, "closed again");
    failed();
    assert_eq!(emit(&h, 0, 256, json!({})), json!([0]));
    stays(false, "a window layout");
    failed();
    follow(&h, "ruycast://run/own.unknown");
    stays(false, "a refused link");
    // The launcher shortcut closes a window with such a message for good.
    actions::show(&h, "Breaks");
    follow(&h, "ruycast://run/own.breaks");
    actions::view(&h, |v| actions::text_contains(v, "Script exited with status 3"));
    press(&h);
    stays(false, "the launcher shortcut");
}

#[test]
fn failed_registration_does_not_publish_editor_save_and_old_routes_survive() {
    let h = normal();
    h.rpc(&json!({"op":"show","query":"finder"}));
    h.settled(|_| true);
    let before = fs::read(&h.config).unwrap();
    let generation = h.rpc(&json!({"op":"status"}))["result"]["keyboardGeneration"].clone();
    fs::write(h.base.join("fail-code"), "11").unwrap();
    actions::hotkey(&h);
    actions::key(&h, 11, actions::CMD, "b", false);
    actions::view(&h, |v| {
        v["saveEnabled"] == true && actions::text_contains(v, "macOS or another app uses")
    });
    h.settled(|_| true);
    assert_eq!(fs::read(&h.config).unwrap(), before);
    assert_eq!(
        h.rpc(&json!({"op":"status"}))["result"]["keyboardGeneration"],
        generation
    );
    actions::probe(&h, "cancel-editor");
    h.settled(|s| s["recordingShortcut"] == false);
    assert_eq!(press(&h), json!([0]));
    h.settled(|s| s["nativeUI"]["visible"] == false);
    fs::remove_file(h.base.join("fail-code")).unwrap();
}

#[test]
fn pending_recorder_consumes_save_keys_and_cancels_during_positive_physical_hold() {
    for (theme, management) in [
        ("light", false),
        ("dark", false),
        ("light", true),
        ("dark", true),
    ] {
        let mut h = host(&[], true, true, true, Some(theme));
        let before = fs::read(&h.config).unwrap();
        let surface = if management {
            h.rpc(&json!({"op":"show","mode":"settings"}));
            "settings"
        } else {
            h.rpc(&json!({"op":"show","query":"finder"}));
            "palette"
        };
        h.settled(|_| true);
        fs::write(h.base.join("hold-unregister"), b"").unwrap();
        assert_eq!(h.rpc(&json!({"op":"native.test","surface":surface,"action":"schedule-pending-recorder","close":management}))["ok"],true);
        if management {
            h.rpc(&json!({"op":"native.test","surface":"settings","action":"inline-hotkey","id":"app.safari"}));
        } else {
            actions::key(&h, 43, actions::CMD | actions::SHIFT, ",", false);
        }
        let path = h.base.join("keyboard-pending.json");
        let mut proof = wait_json(&path);
        let text = proof.as_object_mut().unwrap().remove("screenText").unwrap();
        let accessibility = proof
            .as_object_mut()
            .unwrap()
            .remove("accessibilityText")
            .unwrap();
        assert!(text
            .as_array()
            .unwrap()
            .iter()
            .any(|x| x.as_str().unwrap().contains("Preparing")));
        assert!(accessibility
            .as_array()
            .unwrap()
            .iter()
            .any(|x| x.as_str().unwrap().contains("Preparing hotkey recording")));
        if let Some(out) = std::env::var_os("RUYCAST_NATIVE_EVIDENCE_DIR") {
            let dir = std::path::PathBuf::from(out)
                .parent()
                .unwrap()
                .join("native-keyboard");
            fs::create_dir_all(&dir).unwrap();
            let name = format!(
                "pending-{theme}-{}",
                if management { "True" } else { "False" }
            );
            fs::copy(
                h.base.join("keyboard-pending.png"),
                dir.join(format!("{name}.png")),
            )
            .unwrap();
            let mut evidence = proof.clone();
            evidence["screenText"] = text;
            evidence["accessibilityText"] = accessibility;
            fs::write(
                dir.join(format!("{name}.json")),
                serde_json::to_vec_pretty(&evidence).unwrap(),
            )
            .unwrap();
        }
        assert_eq!(
            proof,
            json!({"preparing":true,"recording":false,"consumed":[true,true],"unchanged":true,"cancelled":true,"physicalHold":true})
        );
        h.settled(|s| s["recordingShortcut"] == false);
        assert_eq!(fs::read(&h.config).unwrap(), before);
        assert!(h.process.as_mut().unwrap().try_wait().unwrap().is_none());
    }
}

#[test]
fn callback_during_commit_before_main_ack_is_deferred_until_exact_store_adoption() {
    let mut h = host(&[], false, true, true, None);
    let marker = marker_path(&h, "after-commit");
    let mut cfg = default_config();
    cfg["commands"]
        .as_array_mut()
        .unwrap()
        .push(key_script("/usr/bin/touch", std::slice::from_ref(&marker)));
    h.replace(&cfg, None);
    h.start();
    h.settled(|s| s["keyboardGeneration"].as_u64().unwrap_or(0) > 0);
    let prior = h.rpc(&json!({"op":"status"}))["result"]["keyboardGeneration"]
        .as_u64()
        .unwrap();
    fs::write(h.base.join("emit-latest-on-unregister"), b"").unwrap();
    fs::write(h.base.join("hold-unregister"), b"").unwrap();
    cfg["commands"].as_array_mut().unwrap().last_mut().unwrap()["hotkey"] = json!("cmd+b");
    h.replace(&cfg, None);
    wait_file(&h.base.join("keyboard-unregister-entered"));
    let release = Release(h.base.join("keyboard-unregister-release"));
    let status = h.rpc(&json!({"op":"status"}));
    assert_eq!(status["result"]["configurationUpdating"], true);
    assert_eq!(status["result"]["keyboardGeneration"], prior);
    assert!(!std::path::Path::new(&marker).exists());
    assert_eq!(h.rpc(&json!({"op":"usage"}))["result"], json!({}));
    assert!(trace(&h)
        .iter()
        .any(|x| x["phase"] == "unregister-latest-callback" && x["b"] == 0));
    fs::remove_file(h.base.join("emit-latest-on-unregister")).unwrap();
    drop(release);
    h.settled(|s| s["keyboardGeneration"].as_u64().unwrap() > prior);
    wait_file(std::path::Path::new(&marker));
    h.wait(|s| s["scriptsRunning"] == 0);
    assert_eq!(h.rpc(&json!({"op":"usage"}))["result"]["script.key"], 1);
}

#[test]
fn recorder_begin_reenters_registration_blocks_immediately_and_retires_new_handle() {
    let h = normal();
    h.rpc(&json!({"op":"show","query":"finder"}));
    h.settled(|_| true);
    actions::hotkey(&h);
    actions::probe(&h, "record");
    actions::view(&h, |v| {
        v["recording"] == false && v["recordingPreparing"] == false
    });
    h.settled(|s| s["recordingShortcut"] == false);
    fs::write(h.base.join("hold-register"), b"").unwrap();
    fs::write(h.base.join("pump-register"), b"").unwrap();
    actions::probe(&h, "schedule-begin-recorder");
    let mut cfg = config(&h);
    cfg["launcherHotkey"] = json!("cmd+a");
    h.replace(&cfg, None);
    let path = h.base.join("keyboard-nested-begin.json");
    let proof = wait_json(&path);
    assert_eq!(
        proof,
        json!({"preparing":true,"recording":false,"blockedCallback":{"Ok":-9874},"physicalHold":true})
    );
    actions::view(&h, |v| v["recording"] == true);
    h.settled(|s| s["configurationUpdating"] == false);
    let events = trace(&h);
    let id = events
        .iter()
        .find(|x| x["phase"] == "register" && x["a"] == 0)
        .unwrap()["c"]
        .clone();
    assert!(events
        .iter()
        .any(|x| x["phase"] == "unregister" && x["c"] == id));
    assert_eq!(emit(&h, 0, 256, json!({})), json!([-9874]));
    actions::probe(&h, "cancel-editor");
    h.settled(|s| s["recordingShortcut"] == false);
    assert_eq!(h.rpc(&json!({"op":"reload"}))["ok"], true);
    h.settled(|_| true);
    assert_eq!(emit(&h, 0, 256, json!({})), json!([0]));
}

#[test]
fn current_native_copy_and_recorder_error_renders_in_both_themes() {
    for theme in ["light", "dark"] {
        let h = host(&[], true, true, true, Some(theme));
        h.rpc(&json!({"op":"show","query":"finder"}));
        h.settled(|_| true);
        actions::hotkey(&h);
        capture(&h, &format!("recording-{theme}"));
        fs::write(h.base.join("fail-code"), "11").unwrap();
        actions::key(&h, 11, actions::CMD, "b", false);
        actions::view(&h, |v| {
            v["saveEnabled"] == true && actions::text_contains(v, "macOS or another app uses")
        });
        capture(&h, &format!("registration-error-{theme}"));
        actions::probe(&h, "cancel-editor");
        h.settled(|s| s["recordingShortcut"] == false);
    }
}

fn keyword_host(hyper: bool) -> Bridge {
    let mut h = host(&[], false, true, true, None);
    let mut config = default_config();
    config["commands"] = json!([{ "id":"own.snippet", "title":"Own snippet", "kind":"snippet", "target":"HELLO", "keyword":"abc" }]);
    config["snippetExpansionEnabled"] = json!(true);
    if hyper {
        config["hyperKeyEnabled"] = json!(true);
    }
    h.replace(&config, None);
    h.start();
    h.wait(|s| s["keywordGeneration"] == s["keyboardGeneration"] && s["snippetExpansion"] == "On");
    h
}
fn keyword(h: &Bridge, control: &str, fields: Value) -> Value {
    let mut fields = fields.as_object().unwrap().clone();
    fields.insert("control".into(), json!(control));
    h.probe("keyboard-keyword", Value::Object(fields))
}
fn keyword_type(h: &Bridge, text: &str) -> Vec<Value> {
    text.chars()
        .map(|c| keyword(h, "event", json!({"text":c.to_string()}))["consumed"].clone())
        .collect()
}
fn keyword_reset(h: &Bridge) {
    keyword(h, "event", json!({"text":""}));
    keyword(h, "clear", json!({}));
}
#[test]
fn native_keyword_adopts_catalog_and_emits_without_showing_window() {
    let h = keyword_host(false);
    assert_eq!(
        keyword_type(&h, "abc"),
        vec![json!(false), json!(false), json!(true)]
    );
    let state = keyword(&h, "state", json!({}));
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
    assert_eq!(String::from_utf16(&units).unwrap(), "HELLO");
    assert_eq!(state["valueReads"], 0);
    assert_eq!(h.probe("read", json!({}))["windowShown"], false);
    assert_eq!(
        h.rpc(&json!({"op":"status"}))["result"]["snippetExpansionComplete"],
        false
    );
}
#[test]
fn native_keyword_hyper_episode_clears_prefix() {
    let h = keyword_host(true);
    h.wait(|s| s["hyper"] == "On");
    keyword_type(&h, "ab");
    for (down, time) in [(true, 1.0), (false, 1.1)] {
        h.probe(
            "keyboard-hid",
            json!({"control":"input","usage":57,"down":down,"time":time}),
        );
    }
    assert_eq!(keyword_type(&h, "c"), vec![json!(false)]);
    assert_eq!(keyword(&h, "state", json!({}))["posts"], 0);
    keyword_reset(&h);
    assert_eq!(keyword_type(&h, "abc").last(), Some(&json!(true)));
}
#[test]
fn native_keyword_external_activation_roundtrip_clears_prefix() {
    let h = keyword_host(false);
    keyword_type(&h, "ab");
    for _ in 0..2 {
        h.probe(
            "keyboard-hid",
            json!({"control":"notification","name":"activate"}),
        );
    }
    assert_eq!(keyword_type(&h, "c"), vec![json!(false)]);
    assert_eq!(keyword(&h, "state", json!({}))["posts"], 0);
    keyword_reset(&h);
    assert_eq!(keyword_type(&h, "abc").last(), Some(&json!(true)));
}

#[test]
fn native_keyword_sleep_session_interleaving_and_resumption() {
    let h = keyword_host(false);
    keyword_type(&h, "ab");
    for name in ["sleep", "resign", "wake"] {
        h.probe(
            "keyboard-hid",
            json!({"control":"notification", "name":name}),
        );
    }
    h.wait(|s| s["snippetExpansion"] == "Paused");
    assert_eq!(keyword_type(&h, "c").last(), Some(&json!(false)));
    h.probe(
        "keyboard-hid",
        json!({"control":"notification", "name":"active"}),
    );
    h.wait(|s| s["snippetExpansion"] == "On");
    keyword_reset(&h);
    assert_eq!(keyword_type(&h, "abc").last(), Some(&json!(true)));
}
#[test]
fn native_keyword_timeout_recovers_on_main_wake_and_drops_prefix() {
    let h = keyword_host(false);
    keyword_type(&h, "ab");
    keyword(&h, "event", json!({"type":u32::MAX}));
    h.wait(|s| s["snippetExpansion"] == "On");
    assert_eq!(keyword_type(&h, "c").last(), Some(&json!(false)));
    keyword_reset(&h);
    assert_eq!(keyword_type(&h, "abc").last(), Some(&json!(true)));
}
#[test]
fn native_keyword_timer_recovers_failed_setup_without_new_input() {
    let h = keyword_host(false);
    let fault = h.base.join("keyword-fail-tap_create");
    fs::write(&fault, b"").unwrap();
    keyword(&h, "event", json!({"type":u32::MAX}));
    h.wait(|s| s["snippetExpansion"] != "On");
    fs::remove_file(fault).unwrap();
    h.wait(|s| s["snippetExpansion"] == "On");
    assert_eq!(keyword_type(&h, "abc").last(), Some(&json!(true)));
}

fn keyword_reload(h: &Bridge, config: &Value) {
    let old = h.rpc(&json!({"op":"status"}))["result"]["keyboardGeneration"]
        .as_u64()
        .unwrap();
    h.replace(config, None);
    let reply = h.rpc(&json!({"op":"reload"}));
    assert!(
        reply["ok"] == true
            || reply["error"]
                .as_str()
                .unwrap_or("")
                .contains("being updated"),
        "{reply}"
    );
    h.wait(|s| {
        s["keyboardGeneration"].as_u64().unwrap_or(0) > old
            && s["keywordGeneration"] == s["keyboardGeneration"]
            && s["configurationUpdating"] == false
    });
}
fn keyword_inserted(state: &Value) -> String {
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
#[test]
fn native_keyword_activation_burst_reaches_owner_before_coalescing() {
    let h = keyword_host(false);
    keyword(&h, "activation-listen", json!({}));
    keyword_type(&h, "ab");
    h.probe(
        "keyboard-hid",
        json!({"control":"activation-burst","values":["typed","missing","malformed","typed"]}),
    );
    let state = keyword(&h, "activation-state", json!({}));
    let events = state["events"].as_array().unwrap();
    assert_eq!(events.len(), 4);
    assert_eq!(
        events
            .iter()
            .map(|v| v["typed"].clone())
            .collect::<Vec<_>>(),
        vec![json!(true), json!(false), json!(false), json!(true)]
    );
    assert_eq!(
        events
            .iter()
            .map(|v| v["ownInstance"].clone())
            .collect::<Vec<_>>(),
        vec![json!(true), json!(false), json!(false), json!(true)]
    );
    let first = events[0]["sequence"].as_u64().unwrap();
    assert_eq!(
        events
            .iter()
            .map(|v| v["sequence"].as_u64().unwrap())
            .collect::<Vec<_>>(),
        (first..first + 4).collect::<Vec<_>>()
    );
    assert_eq!(keyword_type(&h, "c").last(), Some(&json!(false)));
    assert_eq!(keyword(&h, "state", json!({}))["posts"], 0);
    keyword_reset(&h);
    assert_eq!(keyword_type(&h, "abc").last(), Some(&json!(true)));
}
#[test]
fn native_keyword_reload_adopts_new_catalog_and_disable_retires_filter() {
    let h = keyword_host(false);
    let mut config = actions::config(&h);
    keyword_type(&h, "ab");
    config["commands"][0]["target"] = json!("NEW");
    keyword_reload(&h, &config);
    assert_eq!(keyword_type(&h, "c"), vec![json!(false)]);
    keyword_reset(&h);
    assert_eq!(keyword_type(&h, "abc").last(), Some(&json!(true)));
    assert_eq!(keyword_inserted(&keyword(&h, "state", json!({}))), "NEW");
    config["snippetExpansionEnabled"] = json!(false);
    keyword_reload(&h, &config);
    h.wait(|s| s["snippetExpansion"] == "Off");
    assert_eq!(keyword(&h, "state", json!({}))["tapValid"], false);
    assert_eq!(keyword_type(&h, "abc").last(), Some(&json!(false)));
}
#[test]
fn native_keyword_secure_exclusion_and_permission_changes_prevent_expansion() {
    let h = keyword_host(false);
    let mut config = actions::config(&h);
    for flags in [8, 16, 4096] {
        keyword(&h, "environment", json!({"flags":flags}));
        assert_eq!(keyword_type(&h, "abc").last(), Some(&json!(false)));
        assert_eq!(keyword(&h, "state", json!({}))["posts"], 0);
    }
    keyword(&h, "environment", json!({}));
    config["clipboard"]["excludedApps"] = json!(["own.keyword.target"]);
    keyword_reload(&h, &config);
    assert_eq!(keyword_type(&h, "abc").last(), Some(&json!(false)));
    assert_eq!(keyword(&h, "state", json!({}))["posts"], 0);
}

fn rich_keyword_host_for(mode: &str) -> Bridge {
    let mut h = host(&[], false, true, true, None);
    let mut config = default_config();
    config["commands"] = json!([{ "id":"own.snippet", "title":"Own snippet", "kind":"snippet", "target":"A{cursor}BC", "keyword":"x", "snippetOutput":mode }]);
    config["snippetExpansionEnabled"] = json!(true);
    h.replace(&config, None);
    h.start();
    h.wait(|s| s["keywordGeneration"] == s["keyboardGeneration"] && s["snippetExpansion"] == "On");
    h
}
fn rich_keyword_host() -> Bridge {
    rich_keyword_host_for("html")
}
#[test]
fn native_keyword_failed_registration_retains_last_good_catalog() {
    let mut h = host(&[], false, true, true, None);
    let mut config = default_config();
    config["commands"] = json!([{ "id":"own.snippet", "title":"Own snippet", "kind":"snippet", "target":"HELLO", "keyword":"abc" }]);
    config["snippetExpansionEnabled"] = json!(true);
    h.replace(&config, None);
    let barrier_home = h.base.as_os_str().to_owned();
    h.env.insert("RUYCAST_NATIVE_TEST_CONFIG_ADOPTION_BARRIER".into(), barrier_home);
    h.start();
    h.wait(|s| s["keywordGeneration"] == s["keyboardGeneration"] && s["snippetExpansion"] == "On");
    let before = h.rpc(&json!({"op":"status"}))["result"]["keyboardGeneration"].clone();
    let fault = h.base.join("fail-code");
    fs::write(&fault, "11").unwrap();
    fs::write(h.base.join("hold-config-adoption"), b"").unwrap();
    let release = Release(h.base.join("config-adoption-release"));
    config["launcherHotkey"] = json!("cmd+b");
    h.replace(&config, None);
    // The file observer starts the reload. Hold its failed receipt before
    // serialized adoption, with the native catalog deliberately pending.
    wait_file(&h.base.join("config-adoption-entered"));
    let pending = h.rpc(&json!({"op":"status"}))["result"].clone();
    assert_eq!(pending["configurationUpdating"], true);
    assert_eq!(pending["keywordGeneration"], 0);
    assert_eq!(keyword(&h, "refresh", json!({}))["status"], "Configuration pending");
    assert!(keyword_type(&h, "abc").iter().all(|v| *v == false));
    assert_eq!(keyword(&h, "state", json!({}))["posts"], 0);
    drop(release);
    h.wait(|s| s["configurationUpdating"] == false && s["keyboardGeneration"] == before);
    assert_eq!(
        h.rpc(&json!({"op":"status"}))["result"]["keywordGeneration"],
        before
    );
    assert_eq!(keyword_type(&h, "abc").last(), Some(&json!(true)));
    fs::remove_file(fault).unwrap();
}
/// The keys that moved the cursor to the left, once the app is done with that.
fn cursor_moves(h: &Bridge) -> (usize, Value) {
    let until = Instant::now() + Duration::from_secs(4);
    loop {
        let state = keyword(h, "state", json!({}));
        if state["cursorPending"] == false {
            let moves = state["output"].as_array().unwrap().iter().filter(|e| e["key"] == 123 && e["down"] == true).count();
            return (moves, state);
        }
        assert!(Instant::now() < until, "The cursor still has to move: {state}");
        thread::sleep(Duration::from_millis(5));
    }
}
#[test]
fn native_keyword_new_input_cancels_rich_cursor_before_timer() {
    let h = rich_keyword_host();
    // Both keys in one turn of the main thread: the timer cannot be first.
    assert_eq!(keyword(&h, "event-burst", json!({"text":"xz"}))["consumed"], json!([true, false]));
    let state = keyword(&h, "state", json!({}));
    assert_eq!((&state["pasteIssues"], &state["cursorPending"]), (&json!(1), &json!(false)));
    // A second paste has the same delay. When its cursor has moved, that of the
    // first would have too.
    keyword(&h, "event", json!({"text":""}));
    assert_eq!(keyword_type(&h, "x"), vec![json!(true)]);
    let (moves, state) = cursor_moves(&h);
    assert_eq!(state["pasteIssues"], 2);
    assert_eq!(moves, 2, "{state}");
}
#[test]
fn native_keyword_partial_rich_write_suppresses_effect_but_passes_trigger() {
    let mut h = rich_keyword_host();
    fs::write(h.base.join("keyword-fail-board_partial"), b"").unwrap();
    assert_eq!(keyword_type(&h, "x"), vec![json!(false)]);
    let state = keyword(&h, "state", json!({}));
    assert_eq!(state["posts"], 0);
    let bytes: Vec<u8> = state["boardText"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x.as_u64().unwrap() as u8)
        .collect();
    assert_eq!(String::from_utf8(bytes).unwrap(), "ABC");
    assert!(state["boardHTML"].is_null());
    assert_eq!(h.rpc(&json!({"op":"quit"}))["ok"], true);
    let output = h.wait_exit(Duration::from_secs(5), false);
    assert!(
        output.status.success(),
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let proof: Value =
        serde_json::from_slice(&fs::read(h.base.join("keyword-retired.json")).unwrap()).unwrap();
    assert_eq!(proof["ownChange"], state["boardCount"]);
    assert_eq!(proof["ownActive"], false);
}

#[test]
fn native_keyword_rich_write_uses_real_cursor_timer_and_retires() {
    for mode in ["html", "teams"] {
        let mut h = rich_keyword_host_for(mode);
        assert_eq!(keyword_type(&h, "x"), vec![json!(true)]);
        // The app moves the cursor in short turns, so wait for the last one.
        let (moves, state) = cursor_moves(&h);
        assert!(h.base.join("keyword-cursor-entered").exists());
        let bytes: Vec<u8> = state["pasteText"]
            .as_array()
            .unwrap()
            .iter()
            .map(|x| x.as_u64().unwrap() as u8)
            .collect();
        assert_eq!(String::from_utf8(bytes).unwrap(), "ABC");
        assert_eq!(state["pasteIssues"], 1);
        assert_eq!(moves, 2);
        assert_eq!(h.probe("read", json!({}))["windowShown"], false);
        assert_eq!(h.rpc(&json!({"op":"quit"}))["ok"], true);
        let output = h.wait_exit(Duration::from_secs(5), false);
        assert!(
            output.status.success(),
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        let proof: Value =
            serde_json::from_slice(&fs::read(h.base.join("keyword-retired.json")).unwrap())
                .unwrap();
        assert_eq!(proof["ownChange"], state["boardCount"]);
        assert_eq!(proof["ownActive"], false);
        assert_eq!(proof["state"]["allocated"], 0);
    }
}
struct RemoveFault(std::path::PathBuf);
impl Drop for RemoveFault {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}
#[test]
fn native_keyword_quit_retries_failed_invalidation_and_retains_lock() {
    let mut h = keyword_host(false);
    let fault = h.base.join("keyword-fail-invalidate");
    fs::write(&fault, b"").unwrap();
    let cleanup = RemoveFault(fault);
    assert_eq!(h.rpc(&json!({"op":"quit"}))["ok"], true);
    std::thread::sleep(Duration::from_millis(100));
    assert!(h.process.as_mut().unwrap().try_wait().unwrap().is_none());
    let child = h
        .command(&h.settings.host)
        .arg("--native-hidden")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let second = child_output::wait(child, Duration::from_secs(3));
    assert!(!second.status.success());
    assert!(String::from_utf8_lossy(&second.stdout).contains("already running"));
    drop(cleanup);
    let output = h.wait_exit(Duration::from_secs(5), false);
    assert!(
        output.status.success(),
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let proof: Value =
        serde_json::from_slice(&fs::read(h.base.join("keyword-retired.json")).unwrap()).unwrap();
    assert_eq!(proof["state"]["allocated"], 0);
    assert_eq!(proof["state"]["tapValid"], false);
}

#[test]
fn native_keyword_pending_store_keeps_observation_without_old_effects() {
    let mut h = host(&[], false, true, true, None);
    let mut config = default_config();
    config["commands"] = json!([{ "id":"own.snippet", "title":"Own snippet", "kind":"snippet", "target":"HELLO", "keyword":"abc" }]);
    config["snippetExpansionEnabled"] = json!(true);
    h.replace(&config, None);
    let barrier_home = h.base.as_os_str().to_owned();
    h.env.insert(
        "RUYCAST_NATIVE_TEST_CONFIG_ADOPTION_BARRIER".into(),
        barrier_home,
    );
    h.start();
    h.wait(|s| s["snippetExpansion"] == "On");
    keyword(&h, "activation-listen", json!({}));
    keyword_type(&h, "ab");
    let before = h.rpc(&json!({"op":"status"}))["result"]["keyboardGeneration"]
        .as_u64()
        .unwrap();
    let marker = h.base.join("config-adoption-entered");
    fs::write(h.base.join("hold-config-adoption"), b"").unwrap();
    assert!(!marker.exists());
    config["launcherHotkey"] = json!("cmd+b");
    h.replace(&config, None);
    let release = Release(h.base.join("config-adoption-release"));
    wait_file(&marker);
    let until = std::time::Instant::now() + Duration::from_secs(2);
    loop {
        let left = until.saturating_duration_since(std::time::Instant::now());
        assert!(!left.is_zero(), "configuration did not become pending");
        let status = h.rpc_timeout(&json!({"op":"status"}), left)["result"].clone();
        if status["configurationUpdating"] == true
            && status["keywordGeneration"] == 0
            && status["snippetExpansion"] == "Configuration pending"
        {
            break;
        }
        std::thread::sleep(Duration::from_millis(30).min(left));
    }
    let state = keyword(&h, "state", json!({}));
    assert_eq!(state["tapValid"], true);
    assert_eq!(state["tapEnabled"], true);
    assert_eq!(state["tapCreates"], 1);
    h.probe(
        "keyboard-hid",
        json!({"control":"activation-burst","values":["typed","missing","typed"]}),
    );
    let event_state = keyword(&h, "activation-state", json!({}));
    let events = event_state["events"].as_array().unwrap();
    assert_eq!(
        events
            .iter()
            .map(|v| v["typed"].clone())
            .collect::<Vec<_>>(),
        vec![json!(true), json!(false), json!(true)]
    );
    let first = events[0]["sequence"].as_u64().unwrap();
    assert_eq!(
        events
            .iter()
            .map(|v| v["sequence"].as_u64().unwrap())
            .collect::<Vec<_>>(),
        (first..first + 3).collect::<Vec<_>>()
    );
    let status = h.rpc(&json!({"op":"status"}));
    assert_eq!(status["result"]["configurationUpdating"], true);
    assert_eq!(status["result"]["keywordGeneration"], 0);
    assert!(keyword_type(&h, "abc").iter().all(|v| *v == false));
    assert_eq!(keyword(&h, "state", json!({}))["posts"], 0);
    drop(release);
    h.wait(|s| {
        s["keyboardGeneration"].as_u64().unwrap_or(0) > before
            && s["keywordGeneration"] == s["keyboardGeneration"]
            && s["configurationUpdating"] == false
    });
    assert_eq!(keyword_type(&h, "c").last(), Some(&json!(false)));
    keyword_reset(&h);
    assert_eq!(keyword_type(&h, "abc").last(), Some(&json!(true)));
    assert_eq!(keyword(&h, "state", json!({}))["tapCreates"], 1);
}
#[test]
fn native_keyword_two_recorders_suppress_until_both_cancel() {
    let h = keyword_host(false);
    keyword_type(&h, "ab");
    h.rpc(&json!({"op":"show","query":"Own snippet"}));
    h.settled(|s| s["nativeUI"]["selectedId"] == "own.snippet");
    actions::hotkey(&h);
    assert_eq!(
        h.rpc(&json!({"op":"status"}))["result"]["snippetExpansion"],
        "Off"
    );
    h.rpc(&json!({"op":"show","mode":"settings"}));
    h.settled(|_| true);
    h.rpc(&json!({"op":"native.test","surface":"settings","action":"inline-hotkey","id":"own.snippet"}));
    h.wait(|s| s["managementUI"]["editorOpen"] == true);
    let until = std::time::Instant::now() + Duration::from_secs(4);
    loop {
        let left = until.saturating_duration_since(std::time::Instant::now());
        assert!(!left.is_zero(), "settings recording did not start");
        if h.rpc_timeout(
            &json!({"op":"native.test","surface":"settings","action":"read"}),
            left,
        )["result"]["recording"]
            == true
        {
            break;
        }
        std::thread::sleep(Duration::from_millis(5).min(left));
    }
    h.probe("cancel-editor", json!({}));
    h.wait(|s| s["nativeUI"]["editorOpen"] == false);
    assert_eq!(
        h.rpc(&json!({"op":"status"}))["result"]["recordingShortcut"],
        true
    );
    assert_eq!(keyword_type(&h, "c").last(), Some(&json!(false)));
    assert_eq!(keyword(&h, "state", json!({}))["posts"], 0);
    h.rpc(&json!({"op":"native.test","surface":"settings","action":"cancel-editor"}));
    h.wait(|s| s["recordingShortcut"] == false);
    assert_eq!(
        h.probe("keyboard-press", json!({"code":49,"modifiers":6144}))["statuses"],
        json!([0])
    );
    h.wait(|s| s["nativeUI"]["visible"] == false);
    assert_eq!(keyword_type(&h, "c").last(), Some(&json!(false)));
    keyword_reset(&h);
    assert_eq!(keyword_type(&h, "abc").last(), Some(&json!(true)));
}

#[test]
fn native_keyword_adoption_barrier_requires_exact_owned_fixture_home() {
    let mut h = host(&[], false, true, true, None);
    let mut config = default_config();
    config["commands"] = json!([{ "id":"own.snippet", "title":"Own snippet", "kind":"snippet", "target":"HELLO", "keyword":"abc" }]);
    config["snippetExpansionEnabled"] = json!(true);
    h.replace(&config, None);
    let foreign = h.base.join("unmarked");
    fs::create_dir(&foreign).unwrap();
    h.env.insert(
        "RUYCAST_NATIVE_TEST_CONFIG_ADOPTION_BARRIER".into(),
        foreign.into_os_string(),
    );
    let before = fs::read(&h.config).unwrap();
    let child = h
        .command(&h.settings.host)
        .arg("--native-hidden")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let output = child_output::wait(child, Duration::from_secs(3));
    assert_eq!(output.status.code(), Some(1));
    let combined = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        combined.contains("Own config adoption fixture required"),
        "{combined}"
    );
    assert_eq!(fs::read(&h.config).unwrap(), before);
}

fn keyword_quit_during_effect(phase: &str, rich: bool) {
    let mut h = if rich {
        rich_keyword_host()
    } else {
        keyword_host(false)
    };
    if !rich {
        keyword_type(&h, "ab");
    }
    fs::write(h.base.join(format!("hold-keyword-{phase}")), b"").unwrap();
    let release = Release(h.base.join(format!("keyword-{phase}-release")));
    let socket = h.socket();
    let text = if rich { "x" } else { "c" };
    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let end = std::time::Instant::now() + Duration::from_secs(3);
        let request = json!({"op":"native.test","action":"keyboard-keyword","control":"event","text":text});
        let reply = runtime_host::native_probe::answered(&request, end, |request| runtime_host::status_rpc::request(&socket, request, end));
        let _ = sender.send(reply);
    });
    wait_file(&h.base.join(format!("keyword-{phase}-entered")));
    assert_eq!(h.rpc(&json!({"op":"quit"}))["ok"], true);
    let child = h
        .command(&h.settings.host)
        .arg("--native-hidden")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let second = child_output::wait(child, Duration::from_secs(3));
    assert!(!second.status.success());
    assert!(String::from_utf8_lossy(&second.stdout).contains("already running"));
    assert!(h.process.as_mut().unwrap().try_wait().unwrap().is_none());
    drop(release);
    match receiver.recv_timeout(Duration::from_secs(5)).unwrap() {
        Ok(reply) => assert_eq!(reply["ok"], true, "{reply}"),
        Err(error) => assert_eq!(error.kind(), std::io::ErrorKind::UnexpectedEof, "{error}"),
    }
    let output = h.wait_exit(Duration::from_secs(5), false);
    assert!(
        output.status.success(),
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let proof: Value =
        serde_json::from_slice(&fs::read(h.base.join("keyword-retired.json")).unwrap()).unwrap();
    let state = &proof["state"];
    assert_eq!(state["allocated"], 0);
    let events = state["output"].as_array().unwrap();
    if rich {
        assert_eq!(proof["ownActive"], false);
        if phase == "post:down" {
            assert_eq!(events.len(), 2);
            assert_eq!(events[0]["key"], 9);
            assert_eq!(events[1]["units"], json!([]));
            assert_eq!(events[1]["flags"], 0);
            assert_eq!(events[1]["down"], false);
        } else {
            assert!(events.is_empty());
        }
    } else {
        assert_eq!(state["apps"], 0);
        assert_eq!(events.len(), 2);
        assert_eq!(events[1]["down"], false);
        assert_eq!(events[1]["units"], json!([]));
    }
}
#[test]
fn native_keyword_quit_during_rich_effect_retains_profile_until_cleanup() {
    for phase in ["board_clear", "board_write", "post:down"] {
        keyword_quit_during_effect(phase, true);
    }
}
#[test]
fn native_keyword_quit_during_entered_effect_balances_keyup_and_retires() {
    keyword_quit_during_effect("post:down", false);
}

const HID_CMD: u32 = 1 << 20;
const HID_HYPER: u32 = (1 << 20) | (1 << 18) | (1 << 17) | (1 << 19);
fn hid(h: &Bridge, control: &str, fields: Value) -> Value {
    let mut fields = fields.as_object().unwrap().clone();
    fields.insert("control".into(), json!(control));
    h.probe("keyboard-hid", Value::Object(fields))
}
fn hid_host(key: &str, hyper: bool) -> (Bridge, std::path::PathBuf) {
    let mut h = host(&[], false, true, true, None);
    let marker = h.base.join("hid-action");
    let mut config = default_config();
    config["hyperKeyEnabled"] = json!(hyper);
    config["separateCommandKeys"] = json!(true);
    config["commands"].as_array_mut().unwrap().push(script(
        "hid.action",
        key,
        "/usr/bin/touch",
        &[marker.to_str().unwrap().to_owned()],
    ));
    h.replace(&config, None);
    h.start();
    h.wait(|s| s["hidGeneration"] == s["keyboardGeneration"] && s["hidStatus"] == "On");
    (h, marker)
}
#[test]
fn native_hid_sided_callback_routes_exact_item_without_showing_window() {
    let (h, marker) = hid_host("right-cmd+a", false);
    assert_eq!(
        hid(&h, "event", json!({"type":10,"key":0,"flags":HID_CMD|16}))["event"]["consumed"],
        true
    );
    wait_file(&marker);
    h.wait(|s| s["scriptsRunning"] == 0);
    assert_eq!(h.rpc(&json!({"op":"usage"}))["result"]["hid.action"], 1);
    assert_eq!(
        h.rpc(&json!({"op":"status"}))["result"]["nativeUI"]["visible"],
        false
    );
    assert!(h.rpc(&json!({"op":"logs"}))["result"]
        .as_array()
        .unwrap()
        .iter()
        .any(|row| row["source"] == "hotkey" && row["commandID"] == "hid.action"));
    assert_eq!(
        hid(&h, "event", json!({"type":11,"key":0,"flags":HID_CMD|16}))["event"]["consumed"],
        true
    );
}
#[test]
fn native_hid_physical_hyper_reaches_carbon_route_and_balances_caps() {
    let (h, marker) = hid_host("ctrl+alt+shift+cmd+a", true);
    let down = hid(&h, "input", json!({"usage":57,"down":true,"time":0}));
    assert_eq!(down["state"]["lastFlags"], HID_HYPER);
    let event = hid(&h, "event", json!({"type":10,"key":0,"flags":1<<16}));
    assert_eq!(event["event"], json!({"consumed":false,"flags":HID_HYPER}));
    wait_file(&marker);
    let up = hid(&h, "input", json!({"usage":57,"down":false,"time":0.2}));
    assert_eq!(up["state"]["lastDown"], false);
    assert_eq!(up["state"]["lastFlags"], 0);
}
#[test]
fn native_hid_modifier_tap_uses_same_saved_route() {
    let (h, marker) = hid_host("ctrl+left-control", false);
    hid(&h, "input", json!({"usage":224,"down":true,"time":1}));
    hid(&h, "input", json!({"usage":224,"down":false,"time":1.5}));
    wait_file(&marker);
    h.wait(|s| s["scriptsRunning"] == 0);
    assert_eq!(h.rpc(&json!({"op":"usage"}))["result"]["hid.action"], 1);
}

#[test]
fn native_hid_same_plan_reload_preserves_caps_and_uses_new_generation() {
    let (h, _) = hid_host("right-cmd+a", true);
    let mut config = actions::config(&h);
    hid(&h, "input", json!({"usage":57,"down":true,"time":0}));
    let before = hid(&h, "state", json!({}))["state"].clone();
    let previous = h.rpc(&json!({"op":"status"}))["result"]["keyboardGeneration"]
        .as_u64()
        .unwrap();
    config["commands"][0]["title"] = json!("Own renamed Finder");
    h.replace(&config, None);
    assert_eq!(h.rpc(&json!({"op":"reload"}))["ok"], true);
    h.wait(|s| {
        s["keyboardGeneration"].as_u64().unwrap_or(0) > previous
            && s["hidGeneration"] == s["keyboardGeneration"]
    });
    assert_eq!(
        hid(&h, "state", json!({}))["state"]["managerCreates"],
        before["managerCreates"]
    );
    assert_eq!(
        hid(&h, "event", json!({"type":10,"key":2,"flags":0}))["event"]["flags"],
        HID_HYPER
    );
}
#[test]
fn native_hid_disabled_binding_cannot_run_old_action() {
    let (h, marker) = hid_host("right-cmd+a", false);
    let mut config = actions::config(&h);
    config["commands"]
        .as_array_mut()
        .unwrap()
        .last_mut()
        .unwrap()["enabled"] = json!(false);
    h.replace(&config, None);
    assert_eq!(h.rpc(&json!({"op":"reload"}))["ok"], true);
    h.wait(|s| s["hidStatus"] == "Off");
    assert_eq!(
        hid(&h, "event", json!({"type":10,"key":0,"flags":HID_CMD|16}))["event"]["consumed"],
        false
    );
    assert!(!marker.exists());
}
#[test]
fn native_hid_sleep_and_secure_recovery_preserve_master_generation() {
    let (h, marker) = hid_host("right-cmd+a", true);
    let generation = h.rpc(&json!({"op":"status"}))["result"]["keyboardGeneration"].clone();
    hid(&h, "notification", json!({"name":"sleep"}));
    h.wait(|s| s["hidStatus"] == "Paused");
    assert_eq!(
        hid(&h, "event", json!({"type":10,"key":0,"flags":HID_CMD|16}))["event"]["consumed"],
        false
    );
    hid(&h, "notification", json!({"name":"launch"}));
    assert_eq!(
        h.rpc(&json!({"op":"status"}))["result"]["hidStatus"],
        "Paused"
    );
    hid(&h, "notification", json!({"name":"wake"}));
    h.wait(|s| s["hidStatus"] == "On");
    hid(&h, "env", json!({"value":1}));
    h.wait(|s| s["hidStatus"] == "Paused during secure input");
    assert_eq!(
        h.rpc(&json!({"op":"status"}))["result"]["keyboardGeneration"],
        generation
    );
    assert!(!marker.exists());
    hid(&h, "env", json!({"value":0}));
    h.wait(|s| s["hidStatus"] == "On");
}
/// A host that looks at the keyboard only when the test says so: with the timer
/// beside it, a look could come between any two steps.
fn pause_host(hyper: bool) -> Bridge {
    let (h, _) = hid_host("right-cmd+a", hyper);
    hid(&h, "no-timer", json!({}));
    h
}
/// Secure input goes on or off at this time.
#[track_caller]
fn secure(h: &Bridge, on: bool, time: u32) {
    hid(h, "time", json!({"value":f64::from(time)}));
    hid(h, "env", json!({"value":u32::from(on)}));
    look(h, time);
}
/// Lets the keyboard be looked at once at this time, in seconds, and waits
/// until everything that follows from it is on screen.
#[track_caller]
fn look(h: &Bridge, time: u32) {
    let looks = |s: &Value| s["keyboardLooks"].as_u64().unwrap();
    hid(h, "time", json!({"value":f64::from(time)}));
    let before = looks(&h.rpc(&json!({"op":"status"}))["result"]);
    hid(h, "notification", json!({"name":"launch"}));
    h.wait(|s| looks(s) > before);
    // A notice that came on screen has to be told to the runtime as well.
    h.settled(|_| true);
    h.settled(|_| true);
}
/// Another app takes secure input, or macOS itself does.
fn hold(h: &Bridge, name: &str, front: bool) {
    let pid = 40 + name.len();
    hid(h, "holder", json!({"pid":pid,"name":name,"front":front,"dock":true,"path":"/Applications/Own.app/Contents/MacOS/Own"}));
}
fn notice(h: &Bridge) -> Option<Value> {
    Some(h.probe("notice-read", json!({}))).filter(|notice| notice["present"] == true)
}
fn notice_text(h: &Bridge) -> Option<String> {
    notice(h).map(|notice| notice["text"].as_str().unwrap().to_owned())
}
const STUCK: &str = "Caps Lock shortcuts are paused by “Own App”. Leave its password field, or quit and reopen the app.";
#[test]
fn native_hid_stuck_secure_input_gives_one_notice_that_goes_when_the_shortcuts_work() {
    let h = pause_host(true);
    hold(&h, "Own\u{200e} App\n", false);
    look(&h, 100);
    let status = h.rpc(&json!({"op":"status"}))["result"].clone();
    assert!(status.as_object().unwrap().contains_key("secureInputHolder") && status["secureInputHolder"].is_null());
    secure(&h, true, 100);
    let status = h.wait(|s| s["hidStatus"] == "Paused during secure input");
    assert_eq!((&status["hyper"], &status["secureInputHolder"]), (&json!("Paused during secure input"), &json!("Own App")));
    look(&h, 129);
    assert_eq!(notice(&h), None);
    look(&h, 130);
    let first = notice(&h).expect("one notice");
    assert_eq!(first["text"], STUCK);
    assert_eq!((&first["nonactivating"], &first["canBecomeKey"], &first["ignoresMouse"], &first["button"], &first["windowShown"]), (&json!(true), &json!(false), &json!(true), &Value::Null, &json!(false)));
    ruycast_native::layout_rules::check(&h.probe("notice-screenshot", json!({}))["layout"], &["Caps Lock shortcuts are paused by"]);
    if let Some(folder) = std::env::var_os("RUYCAST_NATIVE_EVIDENCE_DIR") {
        fs::copy(h.profile.join("native-notice-probe.png"), std::path::PathBuf::from(folder).join("paused-shortcuts-notice.png")).unwrap();
    }
    for time in [132, 700, 20_000] {
        look(&h, time);
        assert_eq!(notice(&h).unwrap()["serial"], first["serial"], "once");
    }
    secure(&h, false, 20_000);
    assert_eq!(notice(&h), None, "it goes when the shortcuts work");
    let status = h.wait(|s| s["hidStatus"] == "On");
    assert!(status["secureInputHolder"].is_null());
    // Half a minute of work is a flicker, and no new pause.
    secure(&h, true, 20_030);
    look(&h, 20_100);
    assert_eq!(notice(&h), None);
    secure(&h, false, 20_100);
    look(&h, 20_160);
    secure(&h, true, 20_160);
    look(&h, 20_189);
    assert_eq!(notice(&h), None);
    look(&h, 20_190);
    assert_eq!(notice_text(&h).as_deref(), Some(STUCK), "a new pause");
}
#[test]
fn native_hid_secure_input_that_moves_to_another_app_or_ends_starts_again() {
    let h = pause_host(false);
    hold(&h, "First", true);
    secure(&h, true, 0);
    look(&h, 59);
    hold(&h, "Second App", true);
    look(&h, 60);
    look(&h, 119);
    assert_eq!(notice(&h), None);
    h.wait(|s| s["secureInputHolder"] == "Second App");
    // That app quits, so macOS ends its secure input.
    hid(&h, "holder", json!({}));
    secure(&h, false, 119);
    look(&h, 200);
    assert_eq!(notice(&h), None);
    // Now it stays, and macOS does not say who it is.
    secure(&h, true, 200);
    look(&h, 259);
    assert_eq!(notice(&h), None);
    assert!(h.wait(|s| s["hidStatus"] == "Paused during secure input")["secureInputHolder"].is_null());
    look(&h, 260);
    let unknown = notice(&h).unwrap();
    assert_eq!(unknown["text"], "L⌘ and R⌘ hotkeys are paused by an app that macOS does not name. Leave any password field, or quit and reopen the app that has one.");
    ruycast_native::layout_rules::check(&h.probe("notice-screenshot", json!({}))["layout"], &["L⌘ and R⌘ hotkeys are paused"]);
    hold(&h, "Third", false);
    look(&h, 262);
    look(&h, 600);
    assert_eq!(notice(&h).unwrap()["serial"], unknown["serial"], "one for the whole pause");
    h.wait(|s| s["secureInputHolder"] == "Third");
}
#[test]
fn native_hid_password_panel_without_a_dock_icon_has_a_minute() {
    let h = pause_host(true);
    hid(&h, "holder", json!({"pid":7,"name":"Own App","front":false,"dock":false}));
    secure(&h, true, 0);
    look(&h, 59);
    assert_eq!(notice(&h), None, "somebody can still be typing");
    look(&h, 60);
    assert_eq!(notice_text(&h).as_deref(), Some(STUCK));
}
#[test]
fn native_hid_a_part_of_macos_that_stays_after_unlocking_gets_a_notice_too() {
    let h = pause_host(true);
    let system = |name: &str, dock: bool, locked: bool| {
        let path = format!("/System/Library/CoreServices/{name}.app/Contents/MacOS/{name}");
        hid(&h, "holder", json!({"pid":8,"name":name,"dock":dock,"locked":locked,"path":path}));
    };
    system("loginwindow", false, true);
    secure(&h, true, 0);
    look(&h, 1000);
    system("loginwindow", false, false);
    look(&h, 1000);
    look(&h, 1299);
    assert_eq!(notice(&h), None);
    look(&h, 1300);
    assert_eq!(notice_text(&h).as_deref(), Some("Caps Lock shortcuts are paused by “loginwindow”, a part of macOS. Answer its question, or log out and back in."));
    ruycast_native::layout_rules::check(&h.probe("notice-screenshot", json!({}))["layout"], &["Caps Lock shortcuts are paused by"]);
    // An app of macOS with a Dock icon is an app.
    secure(&h, false, 1300);
    look(&h, 1360);
    system("Finder", true, false);
    secure(&h, true, 1360);
    look(&h, 1389);
    assert_eq!(notice(&h), None);
    look(&h, 1390);
    assert_eq!(notice_text(&h).as_deref(), Some("Caps Lock shortcuts are paused by “Finder”. Leave its password field, or quit and reopen the app."));
}
#[test]
fn native_hid_paused_notice_waits_for_somebody_without_waking_the_runtime() {
    let h = pause_host(true);
    let wakes = || h.rpc(&json!({"op":"status"}))["result"]["pauseWakes"].as_u64().unwrap();
    let still = |from: u32, why: &str| {
        look(&h, from);
        let before = wakes();
        for time in 1..10 {
            look(&h, from + 2 * time);
        }
        assert_eq!(wakes(), before, "{why}");
    };
    assert_eq!(h.cli(&["config", "set", "pausedShortcutsNotice", "false"])["ok"], true);
    hold(&h, "Own App", false);
    secure(&h, true, 0);
    assert!(wakes() > 0, "the name is news");
    still(40, "switched off");
    hid(&h, "nobody", json!({"value":true}));
    assert_eq!(h.cli(&["config", "set", "pausedShortcutsNotice", "true"])["ok"], true);
    still(80, "nobody there");
    assert_eq!(notice(&h), None, "an empty room");
    hid(&h, "nobody", json!({"value":false}));
    look(&h, 9000);
    assert_eq!(notice_text(&h).as_deref(), Some(STUCK), "somebody is back");
    still(9002, "told");
}
#[test]
fn native_hid_secure_input_that_nobody_is_stuck_with_is_silent() {
    let h = pause_host(true);
    let quiet = |h: &Bridge, from: u32, name: &str| {
        look(h, from);
        look(h, from + 299);
        assert_eq!(notice(h), None, "{name}");
    };
    // The screen is locked.
    hid(&h, "holder", json!({"pid":7,"name":"Own App","locked":true}));
    hid(&h, "env", json!({"value":1}));
    quiet(&h, 0, "locked");
    // The login window, or a question of macOS, for less than five minutes.
    hid(&h, "holder", json!({"pid":8,"name":"loginwindow","path":"/System/Library/CoreServices/loginwindow.app/Contents/MacOS/loginwindow"}));
    quiet(&h, 1000, "macOS");
    hold(&h, "Own App", false);
    hid(&h, "notification", json!({"name":"sleep"}));
    h.wait(|s| s["hidStatus"] == "Paused" && s["secureInputHolder"].is_null());
    quiet(&h, 2000, "asleep");
    hid(&h, "env", json!({"value":9}));
    hid(&h, "notification", json!({"name":"wake"}));
    h.wait(|s| s["hidStatus"] == "Quit Raycast to use hotkeys" && s["secureInputHolder"].is_null());
    quiet(&h, 3000, "Raycast");
    let config = actions::config(&h);
    let mut off = config.clone();
    off["hyperKeyEnabled"] = json!(false);
    off["commands"].as_array_mut().unwrap().last_mut().unwrap()["enabled"] = json!(false);
    h.replace(&off, None);
    assert_eq!(h.rpc(&json!({"op":"reload"}))["ok"], true);
    hid(&h, "env", json!({"value":1}));
    h.wait(|s| s["hidStatus"] == "Off" && s["secureInputHolder"].is_null());
    hid(&h, "time", json!({"value":4000}));
    hid(&h, "notification", json!({"name":"launch"}));
    hid(&h, "time", json!({"value":4300}));
    hid(&h, "notification", json!({"name":"launch"}));
    h.settled(|_| true);
    assert_eq!(notice(&h), None, "nothing is switched on");
    // The notice is switched off; the status still has the name.
    let mut silent = config;
    silent["pausedShortcutsNotice"] = json!(false);
    h.replace(&silent, None);
    assert_eq!(h.rpc(&json!({"op":"reload"}))["ok"], true);
    h.wait(|s| s["secureInputHolder"] == "Own App");
    quiet(&h, 5000, "switched off");
    assert_eq!(h.cli(&["config", "set", "pausedShortcutsNotice", "true"])["ok"], true);
    look(&h, 5302);
    assert_eq!(notice_text(&h).as_deref(), Some(STUCK));
}
#[test]
fn native_hid_paused_notice_waits_for_a_moment_at_which_it_is_seen() {
    let mut h = pause_host(true);
    h.stop(true);
    let [full, locked] = ["test-full-screen", "test-screen-locked"].map(|name| h.profile.join(name));
    fs::write(&full, "").unwrap();
    h.env.insert("RUYCAST_NATIVE_TEST_FULL_SCREEN".into(), full.clone().into());
    h.start();
    h.wait(|s| s["hidGeneration"] == s["keyboardGeneration"] && s["hidStatus"] == "On");
    hid(&h, "no-timer", json!({}));
    hold(&h, "Other App", false);
    secure(&h, true, 0);
    look(&h, 40);
    assert_eq!(notice(&h), None, "an app has the whole screen");
    fs::write(&locked, "").unwrap();
    fs::remove_file(&full).unwrap();
    look(&h, 42);
    assert_eq!(notice(&h), None, "nobody sees a locked screen");
    assert_eq!(h.rpc(&json!({"op":"show"}))["ok"], true);
    h.settled(|s| s["nativeUI"]["visible"] == true);
    fs::remove_file(&locked).unwrap();
    look(&h, 44);
    assert_eq!(notice(&h), None, "not in front of the launcher");
    // By then it is another app.
    hold(&h, "Own App", false);
    look(&h, 46);
    h.probe("hide-palette", json!({}));
    h.settled(|s| s["nativeUI"]["visible"] == false);
    look(&h, 75);
    assert_eq!(notice(&h), None);
    look(&h, 76);
    assert_eq!(notice_text(&h).as_deref(), Some(STUCK));
}
#[test]
fn native_hid_settings_say_who_pauses_the_shortcuts() {
    let h = pause_host(true);
    let settings = |action: &str, fields: Value| {
        let mut fields = fields.as_object().unwrap().clone();
        fields.insert("surface".into(), json!("settings"));
        h.probe(action, Value::Object(fields))
    };
    let shown = |text: &str| {
        let end = Instant::now() + Duration::from_secs(60);
        loop {
            let page = settings("settings-read", json!({}));
            if page["text"].to_string().contains(text) {
                return page;
            }
            assert!(Instant::now() < end, "no {text}: {}", page["text"]);
            thread::sleep(Duration::from_millis(20));
        }
    };
    assert_eq!(h.rpc(&json!({"op":"show","mode":"settings"}))["ok"], true);
    h.settled(|_| true);
    settings("library-tab", json!({"tab":"general"}));
    let page = shown("Caps Lock as Hyper");
    assert!(!page["text"].to_string().contains("Paused during secure input"));
    hold(&h, "Own App", true);
    hid(&h, "env", json!({"value":1}));
    let page = shown("By “Own App”. Leave its password field, or quit and reopen the app.");
    assert!(page["text"].to_string().contains("Paused during secure input"));
    let picture = settings("settings-screenshot", json!({}));
    ruycast_native::layout_rules::check(&picture["layout"], &["Paused during secure input", "By “Own App”", "Paused Shortcuts Notice"]);
    if let Some(folder) = std::env::var_os("RUYCAST_NATIVE_EVIDENCE_DIR") {
        fs::copy(h.profile.join("native-settings-preferences-probe.png"), std::path::PathBuf::from(folder).join("paused-shortcuts-settings.png")).unwrap();
    }
    // Another app does not end the recording of a hotkey.
    let recording = || settings("settings-read", json!({}))["recording"][0] == true;
    settings("settings-record", json!({"index":0}));
    let end = Instant::now() + Duration::from_secs(60);
    while !recording() {
        assert!(Instant::now() < end, "no recording");
        thread::sleep(Duration::from_millis(20));
    }
    hold(&h, "Another App", true);
    look(&h, 1);
    h.wait(|s| s["secureInputHolder"] == "Another App" && s["managementUI"]["revision"] == s["managementUI"]["appliedRevision"]);
    assert!(recording());
    settings("settings-record", json!({"index":0}));
    assert!(!recording());
    shown("By “Another App”.");
    settings("library-tab", json!({"tab":"advanced"}));
    assert!(shown("Weekly Notice")["surface"]["paused"].is_null(), "only General says it");
    settings("library-tab", json!({"tab":"general"}));
    shown("By “Another App”.");
    hid(&h, "holder", json!({}));
    look(&h, 2);
    shown("By an app that macOS does not name.");
}
#[test]
fn native_hid_refresh_timer_recovers_file_fault_without_new_input() {
    let (h, _) = hid_host("right-cmd+a", true);
    let fault = h.base.join("hid-fail-tap_create");
    fs::write(&fault, b"").unwrap();
    hid(&h, "event", json!({"type":u32::MAX,"key":0,"flags":0}));
    h.wait(|s| s["hidStatus"] != "On");
    fs::remove_file(fault).unwrap();
    h.wait(|s| s["hidStatus"] == "On");
}

#[test]
fn native_hid_sleep_and_inactive_session_require_separate_release_in_both_orders() {
    for (first, second, release_first, release_second) in [
        ("sleep", "resign", "wake", "active"),
        ("resign", "sleep", "active", "wake"),
    ] {
        let (h, marker) = hid_host("ctrl+left-control", true);
        hid(&h, "input", json!({"usage":224,"down":true,"time":1}));
        for name in [
            first,
            second,
            first,
            second,
            release_first,
            "launch",
            "terminate",
            release_first,
        ] {
            hid(&h, "notification", json!({"name":name}));
            let status = h.rpc(&json!({"op":"status"}));
            assert_eq!(status["result"]["hidStatus"], "Paused", "{name}");
            let state = hid(&h, "state", json!({}));
            assert_eq!(state["state"]["manager"], false, "{name}");
            assert_eq!(state["state"]["caps"], 0, "{name}");
            assert!(!marker.exists(), "{name}");
        }
        hid(&h, "notification", json!({"name":release_second}));
        h.wait(|s| s["hidStatus"] == "On");
        hid(&h, "input", json!({"usage":224,"down":false,"time":1.2}));
        assert!(!marker.exists());
        hid(&h, "input", json!({"usage":224,"down":true,"time":2}));
        hid(&h, "input", json!({"usage":224,"down":false,"time":2.2}));
        wait_file(&marker);
    }
}
#[test]
fn native_hid_eventless_recording_invalidates_old_modifier_tap() {
    let (h, marker) = hid_host("ctrl+left-control", false);
    hid(&h, "input", json!({"usage":224,"down":true,"time":1}));
    h.rpc(&json!({"op":"show","query":"finder"}));
    h.settled(|_| true);
    h.probe(
        "key-event",
        json!({"code":43,"flags":(1<<20)|(1<<17),"chars":","}),
    );
    actions::view(&h, |v| v["recording"] == true);
    h.probe("cancel-editor", json!({}));
    h.wait(|s| s["recordingShortcut"] == false);
    hid(&h, "input", json!({"usage":224,"down":false,"time":1.2}));
    assert!(!marker.exists());
    hid(&h, "input", json!({"usage":224,"down":true,"time":2}));
    hid(&h, "input", json!({"usage":224,"down":false,"time":2.2}));
    wait_file(&marker);
}
#[test]
fn native_hid_permission_health_saves_plan_and_carbon_remains_available() {
    let (h, _) = hid_host("right-cmd+a", false);
    let mut config = actions::config(&h);
    hid(&h, "env", json!({"value":2}));
    h.wait(|s| {
        s["hidStatus"]
            .as_str()
            .is_some_and(|v| v.starts_with("Allow Accessibility"))
    });
    config["commands"][0]["title"] = json!("Saved with unavailable HID");
    h.replace(&config, None);
    assert_eq!(h.rpc(&json!({"op":"reload"}))["ok"], true);
    h.wait(|s| s["hidGeneration"] == s["keyboardGeneration"]);
    assert_eq!(
        actions::config(&h)["commands"][0]["title"],
        "Saved with unavailable HID"
    );
    assert_eq!(
        h.probe("keyboard-press", json!({"code":49,"modifiers":6144}))["statuses"],
        json!([0])
    );
    h.wait(|s| s["nativeUI"]["visible"] == true);
    hid(&h, "env", json!({"value":0}));
    h.wait(|s| s["hidStatus"] == "On");
}

#[test]
fn native_hid_two_recorders_suppress_actions_keep_hyper_and_clear_old_tap() {
    let (h, marker) = hid_host("ctrl+left-control", true);
    hid(&h, "input", json!({"usage":224,"down":true,"time":1}));
    h.rpc(&json!({"op":"show","query":"finder"}));
    h.wait(|s| s["nativeUI"]["visible"] == true);
    h.probe(
        "key-event",
        json!({"code":43,"flags":(1<<20)|(1<<17),"chars":","}),
    );
    h.wait(|s| s["recordingShortcut"] == true);
    actions::view(&h, |v| v["recording"] == true);
    h.rpc(&json!({"op":"show","mode":"settings"}));
    h.wait(|s| s["managementUI"]["visible"] == true);
    h.rpc(&json!({"op":"native.test","surface":"settings","action":"inline-hotkey","id":"app.safari"}));
    h.wait(|s| s["managementUI"]["editorOpen"] == true);
    let until = std::time::Instant::now() + Duration::from_secs(4);
    loop {
        let left = until.saturating_duration_since(std::time::Instant::now());
        assert!(!left.is_zero());
        if h.rpc_timeout(
            &json!({"op":"native.test","surface":"settings","action":"read"}),
            left,
        )["result"]["recording"]
            == true
        {
            break;
        }
        std::thread::sleep(Duration::from_millis(10).min(left));
    }
    h.probe("cancel-editor", json!({}));
    h.wait(|s| s["nativeUI"]["editorOpen"] == false);
    let recording = h.rpc(&json!({"op":"status"}))["result"].clone();
    assert_eq!(recording["recordingShortcut"], true);
    assert_eq!(recording["hyper"], "On");
    assert_eq!(recording["modifierTaps"], "Off");
    assert_eq!(recording["sidedShortcuts"], "Off");
    for (down, time) in [(false, 1.2), (true, 1.3), (false, 1.5)] {
        hid(&h, "input", json!({"usage":224,"down":down,"time":time}));
    }
    assert!(!marker.exists());
    hid(&h, "input", json!({"usage":57,"down":true,"time":2}));
    assert_eq!(
        hid(&h, "event", json!({"type":10,"key":2,"flags":0}))["event"]["flags"],
        HID_HYPER
    );
    hid(&h, "input", json!({"usage":57,"down":false,"time":2.1}));
    h.rpc(&json!({"op":"native.test","surface":"settings","action":"cancel-editor"}));
    h.wait(|s| s["recordingShortcut"] == false);
    hid(&h, "input", json!({"usage":224,"down":false,"time":2.2}));
    assert!(!marker.exists());
    hid(&h, "input", json!({"usage":224,"down":true,"time":3}));
    hid(&h, "input", json!({"usage":224,"down":false,"time":3.2}));
    wait_file(&marker);
}
#[test]
fn native_hid_quit_retains_profile_and_recovers_after_worker_stop() {
    for fault in [
        "hid-fail-manager_close",
        "hid-fail-invalidate",
        "caps-fail-set:false",
    ] {
        let (mut h, _) = hid_host("right-cmd+a", true);
        hid(&h, "input", json!({"usage":57,"down":true,"time":0}));
        let path = h.base.join(fault);
        fs::write(&path, b"").unwrap();
        let cleanup = RemoveFault(path);
        assert_eq!(h.rpc(&json!({"op":"quit"}))["ok"], true);
        std::thread::sleep(Duration::from_millis(150));
        assert!(
            h.process.as_mut().unwrap().try_wait().unwrap().is_none(),
            "{fault}"
        );
        let child = h
            .command(&h.settings.host)
            .arg("--native-hidden")
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let second = child_output::wait(child, Duration::from_secs(3));
        assert!(!second.status.success());
        assert!(String::from_utf8_lossy(&second.stdout).contains("already running"));
        drop(cleanup);
        let pid = h.process.as_ref().unwrap().id();
        let output = h.wait_exit(Duration::from_secs(5), false);
        assert!(
            output.status.success(),
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        let proof: Value =
            serde_json::from_slice(&fs::read(h.base.join("keyboard-retired.json")).unwrap())
                .unwrap();
        assert_eq!(proof["pid"], pid);
        assert_eq!(proof["state"]["allocated"], 0);
        assert_eq!(proof["state"]["caps"], 0);
    }
}

#[test]
fn native_hid_quit_recovers_when_manager_already_closed_after_error() {
    let (mut h, _) = hid_host("right-cmd+a", true);
    let path = h.base.join("hid-fail-manager_close_closed");
    fs::write(&path, b"").unwrap();
    let _cleanup = RemoveFault(path);
    assert_eq!(h.rpc(&json!({"op":"quit"}))["ok"], true);
    let output = h.wait_exit(Duration::from_secs(5), false);
    assert!(output.status.success(), "{}{}", String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr));
    let proof: Value = serde_json::from_slice(&fs::read(h.base.join("keyboard-retired.json")).unwrap()).unwrap();
    assert_eq!(proof["state"]["allocated"], 0);
    assert_eq!(proof["state"]["caps"], 0);
}

#[test]
fn native_hid_status_not_on_while_sdk_teardown_is_held() {
    let (h, _) = hid_host("right-cmd+a", true);
    let mut config = actions::config(&h);
    let hold = h.base.join("hid-hold-manager_close");
    fs::write(&hold, b"").unwrap();
    let cleanup = RemoveFault(hold);
    config["commands"]
        .as_array_mut()
        .unwrap()
        .last_mut()
        .unwrap()["hotkey"] = json!("right-cmd+b");
    h.replace(&config, None);
    let socket = h.socket();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let result = actions::native_bridge::runtime_host::status_rpc::request(
            &socket,
            &json!({"op":"reload"}),
            std::time::Instant::now() + Duration::from_secs(3),
        );
        let _ = tx.send(result);
    });
    wait_file(&h.base.join("hid-entered-manager_close"));
    let status = h.rpc(&json!({"op":"status"}))["result"].clone();
    assert_ne!(status["hidStatus"], "On");
    assert_ne!(status["hyper"], "On");
    assert_ne!(status["sidedShortcuts"], "On");
    assert_eq!(status["hidRecoveryPending"], true);
    drop(cleanup);
    assert_eq!(
        rx.recv_timeout(Duration::from_secs(3)).unwrap().unwrap()["ok"],
        true
    );
    h.wait(|s| s["hidStatus"] == "On" && s["hidGeneration"] == s["keyboardGeneration"]);
}
#[test]
fn native_hid_source_callback_failure_keeps_cleanup_and_profile_until_recovered() {
    let (mut h, _) = hid_host("right-cmd+a", true);
    hid(&h, "input", json!({"usage":57,"down":true,"time":0}));
    let fault = h.base.join("hid-fail-manager_close");
    fs::write(&fault, b"").unwrap();
    let cleanup = RemoveFault(fault);
    let end = std::time::Instant::now() + Duration::from_secs(3);
    let request = json!({"op":"native.test","action":"keyboard-source-failure"});
    if let Ok(reply) = runtime_host::native_probe::answered(&request, end, |request| runtime_host::status_rpc::request(&h.socket(), request, end)) {
        assert_eq!(reply["ok"], true, "{reply}");
    }
    std::thread::sleep(Duration::from_millis(150));
    assert!(h.process.as_mut().unwrap().try_wait().unwrap().is_none());
    let child = h
        .command(&h.settings.host)
        .arg("--native-hidden")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let second = child_output::wait(child, Duration::from_secs(3));
    assert!(!second.status.success());
    assert!(String::from_utf8_lossy(&second.stdout).contains("already running"));
    drop(cleanup);
    let pid = h.process.as_ref().unwrap().id();
    let output = h.wait_exit(Duration::from_secs(5), false);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("owned source callback failure"));
    let record = fs::read_to_string(h.profile.join("crashes.jsonl")).unwrap();
    assert!(record.contains("\"kind\":\"panic\"") && record.contains("src/native.rs:"), "{record}");
    assert!(!record.contains("owned source callback failure"), "a panic message can hold user data");
    let proof: Value =
        serde_json::from_slice(&fs::read(h.base.join("keyboard-retired.json")).unwrap()).unwrap();
    assert_eq!(proof["pid"], pid);
    assert_eq!(proof["state"]["allocated"], 0);
    assert_eq!(proof["state"]["caps"], 0);
}

#[test]
fn native_hid_quit_hides_panels_and_recorders_before_held_sdk() {
    for (force, stop_at) in [(true, "quit"), (false, "quit"), (false, "before-pump"), (false, "before-refresh"), (true, "before-refresh")] {
        let (mut h, _) = hid_host("right-cmd+a", true);
        h.rpc(&json!({"op":"show","query":"finder"}));
        h.settled(|_| true);
        h.probe(
            "key-event",
            json!({"code":43,"flags":(1<<20)|(1<<17),"chars":","}),
        );
        actions::view(&h, |v| v["recording"] == true);
        h.rpc(&json!({"op":"show","mode":"settings"}));
        h.wait(|s| s["managementUI"]["visible"] == true);
        h.rpc(&json!({"op":"native.test","surface":"settings","action":"inline-hotkey","id":"app.safari"}));
        let until = std::time::Instant::now() + Duration::from_secs(4);
        loop {
            let left = until.saturating_duration_since(std::time::Instant::now());
            assert!(!left.is_zero());
            if h.rpc_timeout(
                &json!({"op":"native.test","surface":"settings","action":"read"}),
                left,
            )["result"]["recording"]
                == true
            {
                break;
            }
            std::thread::sleep(Duration::from_millis(10).min(left));
        }
        let armed = h.probe("keyboard-shutdown-witness", json!({"forceVisible":force}));
        assert_eq!(armed["panelsVisible"], json!([force, force]));
        assert_eq!(armed["mainOrKey"], json!([false, false]));
        if !force {
            assert_eq!(armed["recordersActive"], json!([true, true]));
        }
        let hold = h.base.join("hid-hold-manager_close");
        fs::write(&hold, b"").unwrap();
        let cleanup = RemoveFault(hold);
        if stop_at != "quit" {
            h.probe(&format!("keyboard-stop-{stop_at}"), json!({}));
        } else {
            assert_eq!(h.rpc(&json!({"op":"quit"}))["ok"], true);
        }
        wait_file(&h.base.join("hid-entered-manager_close"));
        assert!(h.process.as_mut().unwrap().try_wait().unwrap().is_none());
        let proof: Value =
            serde_json::from_slice(&fs::read(h.base.join("shutdown-sdk-witness.json")).unwrap())
                .unwrap();
        if let Some(evidence) = std::env::var_os("RUYCAST_NATIVE_EVIDENCE_DIR") {
            let dir = std::path::PathBuf::from(evidence);
            fs::create_dir_all(&dir).unwrap();
            let suffix = match stop_at {
                "before-pump" => "BeforePump",
                "before-refresh" if force => "BeforeRefreshVisible",
                "before-refresh" => "BeforeRefresh",
                _ if force => "True",
                _ => "False",
            };
            fs::write(
                dir.join(format!("quit-order-{suffix}.json")),
                serde_json::to_vec_pretty(&json!({"armed":armed,"atSdk":proof})).unwrap(),
            )
            .unwrap();
        }
        assert_eq!(proof["pid"], h.process.as_ref().unwrap().id());
        assert_eq!(proof["mainThread"], true);
        assert_eq!(proof["running"], false);
        assert_eq!(proof["recording"], false);
        let panels = proof["panels"].as_array().unwrap();
        assert_eq!(panels.len(), 2);
        for panel in panels {
            assert_eq!(panel["visible"], false);
            assert_eq!(panel["modelVisible"], false);
            assert_eq!(panel["recording"], false);
            assert_eq!(panel["preparing"], false);
            assert_eq!(panel["connectionStopped"], true);
        }
        drop(cleanup);
        let output = h.wait_exit(Duration::from_secs(5), false);
        assert!(
            output.status.success(),
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }
}
#[test]
fn native_hid_forwarded_event_revoked_during_recovery_carbon_preserved() {
    for blocked in [2, 4, 8] {
        let mut h = host(&[], false, true, true, None);
        let hid_marker = h.base.join("stale-hid");
        let carbon_marker = h.base.join("valid-carbon");
        let mut config = default_config();
        config["separateCommandKeys"] = json!(true);
        let hid_command = script(
            "hid.action",
            "right-cmd+a",
            "/usr/bin/touch",
            &[hid_marker.to_str().unwrap().to_owned()],
        );
        let mut carbon = script(
            "carbon.action",
            "cmd+b",
            "/usr/bin/touch",
            &[carbon_marker.to_str().unwrap().to_owned()],
        );
        carbon["aliases"] = json!(["carbon-own"]);
        config["commands"]
            .as_array_mut()
            .unwrap()
            .extend([hid_command, carbon]);
        h.replace(&config, None);
        h.start();
        h.wait(|s| s["hidStatus"] == "On");
        let steps = json!([
            {"control":"event","type":10,"key":0,"flags":HID_CMD|16},
            {"when":{"forwarded":1},"control":"carbon","key":11,"modifiers":256},
            {"control":"env","value":blocked},
            {"when":{"on":false},"control":"state"},
            {"control":"env","value":0},
            {"when":{"on":true},"control":"state"},
            {"control":"release-owner"},
        ]);
        h.probe("keyboard-schedule", json!({"steps":steps}));
        let socket = h.socket();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let result = actions::native_bridge::runtime_host::status_rpc::request(
                &socket,
                &json!({"op":"native.delay","executionBarrier":true,"holdOwner":true}),
                std::time::Instant::now() + Duration::from_secs(3),
            );
            let _ = tx.send(result);
        });
        let release = Release(h.profile.join("owner-delay-release"));
        for step in 0..7 {
            wait_file(&h.base.join(format!("hid-schedule-{step}.json")));
        }
        drop(release);
        assert_eq!(
            rx.recv_timeout(Duration::from_secs(3)).unwrap().unwrap()["ok"],
            true
        );
        let proofs: Vec<Value> = (0..7)
            .map(|i| {
                serde_json::from_slice(
                    &fs::read(h.base.join(format!("hid-schedule-{i}.json"))).unwrap(),
                )
                .unwrap()
            })
            .collect();
        assert!(proofs
            .iter()
            .all(|p| p["ownerEntered"] == true && p["ownerStillHeld"] == true));
        assert!(proofs[3]["forwarded"].as_u64().unwrap() >= 1);
        assert_ne!(proofs[3]["health"]["status"], "On");
        assert_eq!(proofs[5]["health"]["status"], "On");
        assert!(
            proofs[5]["hookEpoch"].as_u64().unwrap() > proofs[0]["hookEpoch"].as_u64().unwrap()
        );
        wait_file(&carbon_marker);
        h.wait(|s| s["scriptsRunning"] == 0);
        assert!(!hid_marker.exists());
    }
}

#[test]
fn unwritable_clipboard_history_never_costs_the_shortcuts() {
    struct Locked(std::ffi::CString);
    impl Drop for Locked {
        fn drop(&mut self) {
            unsafe { libc::chflags(self.0.as_ptr(), 0) };
        }
    }
    let expired = r#"[{"id":"old","text":"x","date":"2001-01-01T00:00:00Z","source":"fixture"}]"#;
    for (history, count) in [(expired, 1), ("[ damaged", 0)] {
        let mut h = host(&[], false, true, true, None);
        let file = h.profile.join("clipboard.json");
        fs::write(&file, history).unwrap();
        // Neither replaced nor renamed: like a disk that refuses every write.
        let path = std::ffi::CString::new(file.to_str().unwrap()).unwrap();
        assert_eq!(unsafe { libc::chflags(path.as_ptr(), libc::UF_IMMUTABLE as _) }, 0);
        let locked = Locked(path);
        h.start();
        let status = h.settled(|s| s["keyboardGeneration"].as_u64().unwrap_or(0) > 0);
        assert_eq!(status["keyboardActivationPending"], false);
        assert_eq!(status["clipboardCount"], count);
        assert!(status["clipboardCleanupError"].is_string(), "{status}");
        press(&h);
        h.settled(|s| s["nativeUI"]["visible"] == true);
        assert_eq!(fs::read_to_string(&file).unwrap(), history);
        drop(locked);
    }
}
