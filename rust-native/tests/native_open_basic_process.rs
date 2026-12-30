//! Real offscreen native activation with the owned synthetic Workspace SDK.
#![cfg(feature = "test-tools")]
#[allow(dead_code)]
#[path = "support/native_actions.rs"]
mod actions;
use actions::{
    native_bridge::{
        runtime_host::{default_config, Config},
        Bridge,
    },
    *,
};
use ruycast_native::layout_rules;
use serde_json::{json, Value};
use std::{
    fs,
    time::{Duration, Instant},
};

fn host(command: Value) -> Bridge {
    host_with_apps(command, false, false, None)
}
/// A launcher that shows nothing until something is typed.
fn compact(command: Value) -> Bridge {
    let h = host(command);
    let mut config = config(&h);
    config["showSuggestions"] = json!(false);
    h.replace(&config, None);
    assert_eq!(h.rpc(&json!({"op":"reload"}))["ok"], true);
    h.settled(|_| true);
    h
}
#[test]
fn offscreen_search_measures_field_focus_without_counting_visible_opening() {
    let h = host(command("url", "ruycast-fixture://example"));
    show(&h, "nativeopen");
    let performance = h.rpc(&json!({"op":"performance"}));
    let stages = &performance["result"]["stages"];
    assert!(stages["launcher.fieldFocus"]["count"].as_u64().unwrap() >= 1, "{performance}");
    for stage in ["launcher.openFirst", "launcher.openLater", "launcher.parkedCheck", "launcher.parkedFallback"] {
        assert_eq!(stages[stage]["count"], 0, "{performance}");
    }
}
#[test]
fn launcher_opens_at_its_final_frame_with_one_result_layout() {
    let h = compact(command("url", "ruycast-fixture://example"));
    let mut empty = Value::Null;
    for query in ["", "nativeopen", ""] {
        show(&h, query);
        let geometry = probe(&h, "launcher-layout-read");
        assert_eq!(geometry["retainedOpeningFrame"], true, "{geometry}");
        assert_eq!(geometry["openingResultLayouts"], 1, "{geometry}");
        let shown: &[&str] = if query.is_empty() { &["Search"] } else { &["Search", "Native Open Fixture", "Actions"] };
        layout_rules::check(&geometry, shown);
        if query.is_empty() {
            if !empty.is_null() {
                assert_eq!(geometry["searchOrigin"], empty["searchOrigin"]);
                assert_eq!(geometry["height"], empty["height"]);
            }
            empty = geometry;
        } else {
            assert!(geometry["height"].as_f64() > empty["height"].as_f64(), "{geometry}");
        }
        key(&h, 53, 0, "\u{1b}", false);
        h.settled(|s| s["nativeUI"]["visible"] == false);
    }
}

#[test]
fn typing_keeps_fixed_result_geometry_and_rebuilds_the_reopened_menu() {
    let h = compact(command("url", "ruycast-fixture://example"));
    show(&h, "nativeopen");
    key(&h, 40, CMD, "k", false);
    let menu = view(&h, |v| v["actionsVisible"] == true);
    key(&h, 53, 0, "\u{1b}", false);
    view(&h, |v| v["actionsVisible"] == false);
    let initial = probe(&h, "launcher-layout-read");
    let layouts = initial["resultLayouts"].as_u64().unwrap();
    for query in ["nativeope", "nativeopen"] {
        h.probe("typing-edit", json!({"query":query}));
        view(&h, |v| v["modelQuery"] == query && v["rows"] == 1);
        let geometry = probe(&h, "launcher-layout-read");
        assert_eq!(geometry["resultLayouts"].as_u64(), Some(layouts));
        assert_eq!(geometry["searchOrigin"], initial["searchOrigin"]);
    }
    for query in ["", "nativeopen"] {
        h.probe("typing-edit", json!({"query":query}));
        view(&h, |v| v["modelQuery"] == query);
        let geometry = probe(&h, "launcher-layout-read");
        assert!(geometry["resultLayouts"].as_u64().unwrap() > layouts);
        if query.is_empty() {
            assert!(geometry["height"].as_f64() < initial["height"].as_f64(), "{geometry}");
        } else {
            assert_eq!(geometry["height"], initial["height"]);
        }
    }
    key(&h, 40, CMD, "k", false);
    let reopened = view(&h, |v| v["actionsVisible"] == true);
    assert_eq!(reopened["actionLabels"], menu["actionLabels"]);
}

#[test]
fn opening_trace_pairs_early_edits_with_the_displayed_opening() {
    let h = host(command("url", "ruycast-fixture://example"));
    show(&h, "");
    let openings = || {
        let v = h.rpc(&json!({"op":"performance"}));
        v["result"]["completedRuns"].as_array().unwrap().iter()
            .filter(|run| run["opening"]["id"].is_u64())
            .cloned().collect::<Vec<_>>()
    };
    let before = openings();
    assert_eq!(before.len(), 1);
    let first = &before[0];
    assert_eq!(first["opening"]["position"], "first");
    assert!(first["opening"]["edits"].as_array().unwrap().is_empty());
    assert!(first["opening"]["processAgeMS"].as_f64().unwrap() >= 0.);
    let bounds = |interval: &Value| (
        interval[0].as_f64().unwrap(),
        interval[1].as_f64().unwrap(),
    );
    let (begin, end) = bounds(&first["opening"]["intervalsMS"]["layout"]);
    for name in ["applyModel", "resultGeometry", "displayLookup", "chrome", "fieldSync"] {
        let (start, finish) = bounds(&first["opening"]["layoutIntervalsMS"][name]);
        assert!(begin <= start && start <= finish && finish <= end, "{first}");
    }

    h.probe("typing-burst", json!({"queries":["n","na","nat"]}));
    view(&h, |v| v["modelQuery"] == "nat");
    let after = openings();
    assert_eq!(after[0]["elapsedMS"], first["elapsedMS"]);
    let edits = after[0]["opening"]["edits"].as_array().unwrap();
    assert_eq!(edits.len(), 3);
    for (index, edit) in edits.iter().enumerate() {
        assert_eq!(edit["ordinal"], index + 1);
        assert!(edit.get("query").is_none());
    }
    assert_eq!(edits[0]["outcome"], "superseded");
    assert_eq!(edits[1]["outcome"], "superseded");
    let accepted = &edits[2];
    assert_eq!(accepted["outcome"], "acknowledged");
    let timeline = ["fieldChangedMS", "submittedMS", "workerMS", "publishedMS", "appKitStartMS", "finishedMS"]
        .map(|point| accepted[point].as_f64().unwrap());
    assert!(timeline.windows(2).all(|pair| pair[0] <= pair[1]), "{accepted}");
    assert!(accepted["sourceCallbackMS"].as_f64().unwrap() <= timeline[4], "{accepted}");

    key(&h, 53, 0, "\u{1b}", false);
    h.settled(|s| s["nativeUI"]["visible"] == false);
    show(&h, "nativeopen");
    h.probe("typing-edit", json!({"query":"nativeope"}));
    view(&h, |v| v["modelQuery"] == "nativeope");
    let after = openings();
    assert_eq!(after.len(), 2);
    assert_eq!(after[0]["opening"]["edits"].as_array().unwrap().len(), 3);
    assert_ne!(after[1]["opening"]["id"], first["opening"]["id"]);
    assert_eq!(after[1]["opening"]["position"], "later");
    assert_eq!(after[1]["opening"]["edits"][0]["ordinal"], 1);
    assert_eq!(after[1]["opening"]["edits"][0]["outcome"], "acknowledged");
}

#[test]
fn typing_only_creates_shortcut_cells_for_bound_results() {
    let mut h = Bridge::new(Config::current(), false);
    let mut config = default_config();
    config["commands"] = json!([
        {"id":"fixture.cello","kind":"snippet","title":"Cello","target":"sample"},
        {"id":"fixture.outlook","kind":"app","title":"Microsoft Outlook","target":"com.fixture.outlook",
         "aliases":["deskmail"],"hotkey":"right-cmd+n"}
    ]);
    h.replace(&config, None);
    h.start();
    show(&h, "cello");
    for (query, title, shortcut) in [
        ("outlook", "Microsoft Outlook", json!(["R⌘ N"])),
        ("cello", "Cello", Value::Null),
        ("outlook", "Microsoft Outlook", json!(["R⌘ N"])),
    ] {
        h.probe("typing-edit", json!({"query":query}));
        let v = view(&h, |v| v["modelQuery"] == query && v["rows"] == 1);
        assert_eq!(v["input"], query);
        assert_eq!(v["selectedRow"], 0);
        assert!(v["screenText"].as_array().unwrap().contains(&json!(title)));
        let labels = v["accessibilityText"].as_array().unwrap();
        assert_eq!(labels.iter().any(|label| label.as_str().unwrap().ends_with(", Right Command + n")), !shortcut.is_null());
        assert_eq!(probe(&h, "selected-shortcut-cell"), shortcut);
    }
}

#[test]
fn answers_fallbacks_and_learned_choices_work_from_the_search_field() {
    let mut search = command("url", "ruycast-fixture://search?q={query}");
    search["id"] = json!("quicklink.web-search");
    search["title"] = json!("Find It");
    let h = host(search);
    show(&h, "2 + 2 * 3");
    let answer = h.settled(|s| s["nativeUI"]["selectedId"] == "system.calculator");
    assert_eq!(answer["nativeUI"]["rows"], 1);
    let text = probe(&h, "read")["screenText"].clone();
    assert!(text.as_array().unwrap().contains(&json!("8")), "{text}");
    assert!(text.as_array().unwrap().contains(&json!("2 + 2 × 3")), "{text}");

    show(&h, "zzyzx & more");
    let offered = h.settled(|s| s["nativeUI"]["selectedId"] == "system.fallback:quicklink.web-search");
    assert_eq!(offered["nativeUI"]["rows"], 1);
    assert!(opens(&h).is_empty(), "nothing opens before Return");
    key(&h, 36, 0, "\r", false);
    done(&h);
    let trace = serde_json::to_string(&rows(&h.base.join("workspace-trace.jsonl"))).unwrap();
    assert!(trace.contains("search?q=zzyzx%20%26%20more"), "{trace}");
    let ranking = || h.rpc(&json!({"op":"search-ranking"}))["result"]["queries"]["entries"].clone();
    assert_eq!(ranking(), 0, "a fallback is not a match to learn");

    show(&h, "find i");
    key(&h, 36, 0, "\r", false);
    view(&h, |v| v["runInputInline"] == true);
    assert_eq!(ranking(), 0, "nothing has opened yet");
    h.probe("run-inline-type", json!({"text":"own words"}));
    key(&h, 36, 0, "\r", false);
    h.wait(|_| ranking() == 1);
    assert_eq!(h.rpc(&json!({"op":"search-ranking.reset","confirmed":true}))["ok"], true);
    assert_eq!(ranking(), 0);
}

fn host_with_picker(command: Value, picker: bool) -> Bridge {
    host_with_apps(command, picker, false, None)
}
fn host_with_apps(
    command: Value,
    picker: bool,
    discovered: bool,
    clipboard: Option<&str>,
) -> Bridge {
    host_with_deadline(command, picker, discovered, clipboard, None)
}
fn host_with_deadline(
    command: Value,
    picker: bool,
    discovered: bool,
    clipboard: Option<&str>,
    deadline_ms: Option<u32>,
) -> Bridge {
    host_with_width(
        command,
        picker,
        discovered,
        clipboard,
        (deadline_ms, false),
        760,
        None,
    )
}
fn host_with_width(
    command: Value,
    picker: bool,
    discovered: bool,
    clipboard: Option<&str>,
    fixture: (Option<u32>, bool),
    width: u32,
    theme: Option<&str>,
) -> Bridge {
    let settings = Config::current();
    let shim = std::env::var_os("RUYCAST_TEST_WORKSPACE_SHIM")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| {
            settings
                .host
                .parent()
                .unwrap()
                .join("examples/libworkspace_fixture.dylib")
        });
    assert!(shim.is_absolute() && shim.is_file());
    let mut h = Bridge::new(settings, false);
    if let Some(deadline) = fixture.0 {
        h.env.insert(
            "RUYCAST_NATIVE_TEST_OPEN_DEADLINE_MS".into(),
            deadline.to_string().into(),
        );
    }
    if fixture.1 {
        h.env
            .insert("RUYCAST_NATIVE_TEST_TEMPLATE_BARRIER".into(), "1".into());
        h.env.insert(
            "RUYCAST_NATIVE_TEST_FIXTURE_DIR".into(),
            std::env::var_os("RUYCAST_NATIVE_TEST_FIXTURE_DIR").expect("owned fixture parent"),
        );
    }
    if picker {
        let contents = h.applications.join("Picker.app/Contents");
        fs::create_dir_all(&contents).unwrap();
        fs::write(contents.join("Info.plist"), "<?xml version=\"1.0\" encoding=\"UTF-8\"?><plist version=\"1.0\"><dict><key>CFBundleIdentifier</key><string>dev.fixture.success</string><key>CFBundlePackageType</key><string>APPL</string><key>CFBundleName</key><string>Fixture Selected Browser</string></dict></plist>").unwrap();
    }
    if discovered {
        let contents = h.applications.join("Fixture.app/Contents");
        fs::create_dir_all(&contents).unwrap();
        fs::write(contents.join("Info.plist"), "<?xml version=\"1.0\" encoding=\"UTF-8\"?><plist version=\"1.0\"><dict><key>CFBundleIdentifier</key><string>dev.fixture.discovered</string><key>CFBundleName</key><string>Discovered Native Fixture</string></dict></plist>").unwrap();
        let pane = h.applications.join("Pane.appex/Contents");
        fs::create_dir_all(&pane).unwrap();
        fs::write(pane.join("Info.plist"), "<?xml version=\"1.0\" encoding=\"UTF-8\"?><plist version=\"1.0\"><dict><key>CFBundleIdentifier</key><string>dev.fixture.pane</string><key>CFBundlePackageType</key><string>XPC!</string><key>CFBundleDisplayName</key><string>Fixture Pane</string><key>EXAppExtensionAttributes</key><dict><key>EXExtensionPointIdentifier</key><string>com.apple.Settings.extension.ui</string><key>SettingsExtensionAttributes</key><dict><key>allowsXAppleSystemPreferencesURLScheme</key><true/></dict></dict></dict></plist>").unwrap();
    }
    let mut cfg = default_config();
    if let Some(theme) = theme {
        cfg["theme"] = json!(theme);
    }
    cfg["commands"].as_array_mut().unwrap().push(command);
    h.replace(&cfg, None);
    h.env
        .insert("RUYCAST_NATIVE_TEST_WIDTH".into(), width.to_string().into());
    h.env
        .insert("DYLD_INSERT_LIBRARIES".into(), shim.into_os_string());
    let fixture_home = h.base.as_os_str().to_owned();
    h.env
        .insert("RUYCAST_WORKSPACE_FIXTURE_HOME".into(), fixture_home);
    h.env
        .insert("RUYCAST_NATIVE_TEST_CLIPBOARD_GUARD".into(), "trace".into());
    h.env
        .insert("RUYCAST_NATIVE_TEST_REQUIRE_HIDE".into(), "1".into());
    if let Some(value) = clipboard {
        h.env
            .insert("RUYCAST_NATIVE_TEST_CLIPBOARD".into(), "named".into());
        h.env
            .insert("RUYCAST_NATIVE_TEST_CLIPBOARD_TEXT".into(), value.into());
    }
    h.start();
    h.settled(|_| true);
    if picker || discovered {
        h.wait(|s| s["appDiscoveryPending"] == false);
    }
    h.env.remove(std::ffi::OsStr::new("DYLD_INSERT_LIBRARIES"));
    h.env
        .remove(std::ffi::OsStr::new("RUYCAST_WORKSPACE_FIXTURE_HOME"));
    h
}
#[test]
fn post_effect_storage_failure_and_ranking_warning_are_visible() {
    for file in ["usage.json", "search-ranking.json"] {
        let mut cmd = command("url", "ruycast-fixture://hold-sync");
        cmd["timeout"] = json!(3);
        let h = host_with_width(cmd, false, false, None, (None, false), 600, None);
        let gate = Release(h.base.join("workspace-release"));
        show(&h, "nativeopen");
        key(&h, 36, 0, "\r", false);
        wait_open_started(&h);
        assert_eq!(
            h.rpc(&json!({"op":"status"}))["result"]["openRequestsRunning"],
            1
        );
        let blocked = h.profile.join(file);
        if blocked.exists() {
            fs::remove_file(&blocked).unwrap();
        }
        fs::create_dir(&blocked).unwrap();
        fs::write(&gate.0, "release").unwrap();
        done(&h);
        h.settled(|_| true);
        assert_eq!(
            h.rpc(&json!({"op":"status"}))["result"]["nativeUI"]["visible"],
            true
        );
        let view = capture(&h, &format!("{file}-warning"));
        let text = view["screenText"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(
            text.contains("usage could not be saved")
                || text.contains("Opened, but recent choices could not be saved"),
            "{text}"
        );
        assert_eq!(rows(&h.profile.join("native-hide.jsonl")).len(), 1);
    }
}
#[test]
fn missing_application_and_template_validation_keep_action_uncommitted() {
    for theme in ["light", "dark"] {
        let h = host_with_width(
            command("app", "dev.fixture.missing"),
            false,
            false,
            None,
            (None, false),
            760,
            Some(theme),
        );
        show(&h, "nativeopen");
        key(&h, 36, 0, "\r", false);
        h.wait(|s| s["openRequestsRunning"] == 0 && s["nativeUI"]["executionRunning"] != true);
        let view = capture(&h, theme);
        let text = view["screenText"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(text.contains("App is not installed:"));
        assert!(rows(&h.profile.join("native-hide.jsonl")).is_empty());
        assert!(rows(&h.base.join("workspace-trace.jsonl"))
            .iter()
            .all(|r| !r["phase"].as_str().unwrap().starts_with("open-")));
    }
}
#[test]
fn expiry_cancel_and_config_change_before_hide_never_open() {
    for reason in ["expiry", "cancel", "config"] {
        let mut cmd = command("app", "dev.fixture.hold-resolve");
        cmd["timeout"] = json!(1);
        let h = host_with_deadline(
            cmd,
            false,
            false,
            None,
            if reason == "expiry" { Some(250) } else { None },
        );
        let gate = Release(h.base.join("workspace-release"));
        show(&h, "nativeopen");
        key(&h, 36, 0, "\r", false);
        let marker = h.base.join("resolve-entered");
        let end = Instant::now() + Duration::from_secs(4);
        while !marker.exists() {
            assert!(Instant::now() < end, "own fixture did not enter resolve");
            std::thread::sleep(Duration::from_millis(10));
        }
        if reason == "cancel" {
            key(&h, 53, 0, "", false);
        } else if reason == "config" {
            let mut cfg: Value = serde_json::from_slice(&fs::read(&h.config).unwrap()).unwrap();
            cfg["commands"].as_array_mut().unwrap().last_mut().unwrap()["target"] =
                json!("dev.fixture.changed");
            h.replace(&cfg, None);
            h.cli(&["reload"]);
        }
        h.wait(|s| s["openRequestsRunning"] == 0 && s["nativeUI"]["executionRunning"] != true);
        fs::write(&gate.0, "release").unwrap();
        h.wait(|s| s["liveExecutionWorkers"] == 0);
        assert!(rows(&h.base.join("workspace-trace.jsonl"))
            .iter()
            .all(|r| !r["phase"].as_str().unwrap().starts_with("open-")));
        assert!(rows(&h.profile.join("native-hide.jsonl")).is_empty());
    }
}
#[test]
fn native_picker_save_then_run_uses_selected_bundle_with_exact_hide() {
    let h = host_with_picker(command("url", "https://example.invalid/picker"), true);
    show(&h, "nativeopen");
    action(&h, "Edit");
    view(&h, |v| v["formVisible"] == true);
    h.settled(|_| true);
    h.probe("app-picker", json!({"command":"open"}));
    h.probe("app-picker", json!({"command":"click","index":1}));
    probe(&h, "save-editor");
    saved(&h);
    let cfg: Value = serde_json::from_slice(&fs::read(&h.config).unwrap()).unwrap();
    assert_eq!(
        cfg["commands"].as_array().unwrap().last().unwrap()["applicationID"],
        "dev.fixture.success"
    );
    activate(&h);
    let trace = rows(&h.base.join("workspace-trace.jsonl"));
    let opens = trace
        .iter()
        .filter(|r| r["phase"].as_str().unwrap().starts_with("open-"))
        .collect::<Vec<_>>();
    assert_eq!(
        opens.iter().map(|r| r["phase"].clone()).collect::<Vec<_>>(),
        vec![json!("open-with-targets"), json!("open-with")]
    );
    assert_eq!(rows(&h.profile.join("native-hide.jsonl")).len(), 1);
    assert_eq!(
        trace
            .iter()
            .find(|r| r["phase"] == "open-with-targets")
            .unwrap()["urls"],
        json!(["https://example.invalid/picker"])
    );
    assert!(trace
        .iter()
        .any(|r| r["phase"] == "resolve" && r["bundleID"] == "dev.fixture.success"));
}
fn resolved(h: &Bridge) -> Vec<Value> {
    rows(&h.base.join("workspace-trace.jsonl")).into_iter().filter(|row| row["phase"] == "resolve").map(|row| row["bundleID"].clone()).collect()
}
fn saved_command(h: &Bridge) -> Value {
    let config: Value = serde_json::from_slice(&fs::read(&h.config).unwrap()).unwrap();
    config["commands"].as_array().unwrap().iter().find(|command| command["id"] == "fixture.open").unwrap().clone()
}
#[test]
fn open_with_opens_once_and_asks_for_placeholders_first() {
    let before = command("url", "https://example.invalid/{query}");
    let h = host_with_picker(before.clone(), true);
    show(&h, "nativeopen");
    // The shortcut opens the submenu directly.
    key(&h, 31, CMD, "o", false);
    let menu = view(&h, |v| v["actionLabels"].as_array().unwrap().iter().any(|label| label.as_str().unwrap().starts_with("Fixture Selected Browser")));
    assert!(menu["actionsVisible"] == true && opens(&h).is_empty());
    let height = || {
        h.settled(|_| true);
        h.probe("launcher-layout-read", json!({}))["window"][3].clone()
    };
    let whole = height();
    h.probe("menu-type", json!({"text":"Fixture Selected Browser"}));
    assert_eq!(height(), whole, "typing in a submenu moves nothing");
    key(&h, 36, 0, "\r", false);
    view(&h, |v| v["runInputInline"] == true);
    assert!(opens(&h).is_empty(), "the placeholder comes first");
    h.probe("run-inline-type", json!({"text":"own words"}));
    key(&h, 36, 0, "\r", false);
    done(&h);
    assert_eq!(opens(&h).iter().filter(|row| row["phase"] == "open-with").count(), 1);
    assert_eq!(resolved(&h), ["dev.fixture.success"]);
    assert_eq!(saved_command(&h), before, "one opening saves nothing");
    // The next ordinary opening uses the system default again.
    show(&h, "nativeopen");
    key(&h, 36, 0, "\r", false);
    view(&h, |v| v["runInputInline"] == true);
    h.probe("run-inline-type", json!({"text":"again"}));
    key(&h, 36, 0, "\r", false);
    done(&h);
    assert_eq!(opens(&h).last().unwrap()["phase"], "open-default");
}
#[test]
fn always_open_with_saves_the_app_on_the_quicklink() {
    let h = host_with_picker(command("url", "https://example.invalid/always"), true);
    show(&h, "nativeopen");
    action(&h, "Always Open With…");
    let menu = view(&h, |v| v["actionLabels"].as_array().unwrap().len() == 1);
    assert!(menu["screenText"].as_array().unwrap().iter().any(|text| text == "Always Open With…"));
    // The second of two Returns saves nothing: no app is chosen yet.
    assert!(menu["actionSelection"].is_null(), "{menu}");
    key(&h, 36, 0, "\r", false);
    h.settled(|_| true);
    assert!(probe(&h, "read")["actionsVisible"] == true && saved_command(&h).get("applicationID").is_none());
    key(&h, 125, 0, "", false);
    view(&h, |v| v["actionSelection"] == 0);
    key(&h, 36, 0, "\r", false);
    h.wait(|_| saved_command(&h)["applicationID"] == "dev.fixture.success");
    h.settled(|_| true);
    assert!(opens(&h).is_empty());
    activate(&h);
    assert_eq!(resolved(&h), ["dev.fixture.success"]);
    // Now it can go back to the default.
    show(&h, "nativeopen");
    action(&h, "Always Open With…");
    let menu = view(&h, |v| v["actionLabels"].as_array().unwrap().last() == Some(&json!("macOS Default")));
    // A second Return, also one that is held down, keeps the saved app.
    assert_eq!(menu["actionSelection"], 0);
    key(&h, 36, 0, "\r", true);
    h.settled(|_| true);
    assert_eq!(h.probe("read", json!({}))["actionsVisible"], true);
    let before = fs::read(&h.config).unwrap();
    key(&h, 36, 0, "\r", false);
    view(&h, |v| v["actionsVisible"] == false);
    h.settled(|_| true);
    assert_eq!(fs::read(&h.config).unwrap(), before);
    // Also when macOS does not list the saved app any more.
    let mut config = config(&h);
    config["commands"].as_array_mut().unwrap().last_mut().unwrap()["applicationID"] = json!("dev.fixture.gone");
    h.replace(&config, None);
    h.cli(&["reload"]);
    let open = || {
        show(&h, "nativeopen");
        action(&h, "Always Open With…");
        let menu = view(&h, |v| v["actionLabels"][0] == "dev.fixture.gone (Not Installed)");
        assert_eq!(menu["actionSelection"], 0, "{menu}");
    };
    open();
    let before = fs::read(&h.config).unwrap();
    key(&h, 36, 0, "\r", false);
    view(&h, |v| v["actionsVisible"] == false);
    h.settled(|_| true);
    assert_eq!(fs::read(&h.config).unwrap(), before);
    open();
    for step in 1..=2 {
        key(&h, 125, 0, "", false);
        view(&h, |v| v["actionSelection"] == step);
    }
    key(&h, 36, 0, "\r", false);
    h.wait(|_| saved_command(&h).get("applicationID").is_none());
}
#[test]
fn a_name_of_more_words_opens_its_row_and_keeps_a_password_private() {
    let mut link = command("url", "https://example.invalid/?key={argument name=\"Token\" type=\"password\"}");
    link["aliases"] = json!(["sign in"]);
    let h = host(link);
    let mut config = config(&h);
    config["commands"].as_array_mut().unwrap().push(json!({"id":"own.sign","title":"Sign","kind":"url","target":"https://example.invalid/sign/{a}/{b}","aliases":["sign"]}));
    h.replace(&config, None);
    h.cli(&["reload"]);
    show(&h, "");
    // Pasted at once: the row opens, and what was a search is dropped.
    h.probe("query", json!({"query":"sign in s3cret"}));
    let shown = arguments(&h);
    assert_eq!((&shown["names"], &shown["values"]), (&json!(["Token"]), &json!([""])));
    key(&h, 53, 0, "", false);
    let back = view(&h, |v| v["arguments"]["visible"] == false);
    assert!(!back.to_string().contains("s3cret"), "{back}");
    // Typed: the shorter name waits as long as the longer one can follow.
    show(&h, "");
    for end in 1.."sign in ".len() {
        h.probe("query", json!({"query":&"sign in "[..end]}));
        h.settled(|_| true);
        assert_eq!(probe(&h, "read")["arguments"]["visible"], false, "after {end} letters");
    }
    h.probe("query", json!({"query":"sign in "}));
    assert_eq!(arguments(&h)["names"], json!(["Token"]));
    key(&h, 53, 0, "", false);
    view(&h, |v| v["arguments"]["visible"] == false);
    show(&h, "");
    h.probe("query", json!({"query":"sign here"}));
    let shown = arguments(&h);
    assert_eq!((&shown["names"], &shown["values"]), (&json!(["a", "b"]), &json!(["here", ""])));
}
#[test]
fn an_app_chosen_for_a_cancelled_form_is_forgotten() {
    let h = host_with_picker(command("url", "https://example.invalid/{query}"), true);
    show(&h, "nativeopen");
    key(&h, 31, CMD, "o", false);
    view(&h, |v| v["actionLabels"].as_array().unwrap().iter().any(|label| label.as_str().unwrap().starts_with("Fixture Selected Browser")));
    key(&h, 36, 0, "\r", false);
    view(&h, |v| v["runInputInline"] == true);
    key(&h, 53, 0, "", false);
    view(&h, |v| v["runInputInline"] == false);
    // Straight from the search field, as a link or an alias does.
    h.probe("query", json!({"query":"nativeopen own words"}));
    view(&h, |v| v["runInputInline"] == true);
    key(&h, 36, 0, "\r", false);
    done(&h);
    assert_eq!(opens(&h).last().unwrap()["phase"], "open-default");
    assert!(resolved(&h).is_empty(), "{:?}", resolved(&h));
}
fn arguments(h: &Bridge) -> Value {
    view(h, |v| v["arguments"]["visible"] == true && v["arguments"]["enabled"] == true)["arguments"].clone()
}
fn type_argument(h: &Bridge, index: usize, text: &str) {
    h.probe("argument-type", json!({"index":index,"text":text}));
}
#[test]
fn a_few_values_are_filled_in_beside_the_name_of_the_command() {
    let target = "https://example.invalid/{argument name=\"Project\" remember}/{argument name=\"Tone\" options=\"warm,short\" optional}?key={argument name=\"Token\" type=\"password\"}";
    let h = host(command("url", target));
    show(&h, "nativeopen");
    key(&h, 36, 0, "\r", false);
    let shown = arguments(&h);
    assert_eq!(shown["names"], json!(["Project", "Tone (optional)", "Token"]));
    assert_eq!((&shown["values"], &shown["secure"], &shown["focus"]), (&json!(["", "", ""]), &json!([false, false, true]), &json!(0)));
    let before = probe(&h, "read");
    assert_eq!((&before["runInputInline"], &before["formVisible"]), (&json!(true), &json!(false)));
    // Return goes to the first value that is missing, and says which.
    type_argument(&h, 0, "own & words");
    key(&h, 36, 0, "\r", false);
    let missing = view(&h, |v| v["arguments"]["focus"] == 2);
    assert!(missing["screenText"].as_array().unwrap().iter().any(|text| text == "Enter Token."), "{missing}");
    assert!(opens(&h).is_empty());
    // Tab goes round, back with Shift; a list is chosen with the arrows.
    key(&h, 48, SHIFT, "\u{19}", false);
    view(&h, |v| v["arguments"]["focus"] == 1);
    key(&h, 125, 0, "", false);
    view(&h, |v| v["arguments"]["values"][1] == "warm");
    key(&h, 1, 0, "s", false);
    view(&h, |v| v["arguments"]["values"][1] == "short");
    key(&h, 48, 0, "\t", false);
    view(&h, |v| v["arguments"]["focus"] == 2);
    key(&h, 48, 0, "\t", false);
    view(&h, |v| v["arguments"]["focus"] == 0);
    let undo = |v: &Value| v["arguments"]["undo"].clone();
    assert_eq!(undo(&probe(&h, "read")), true);
    type_argument(&h, 2, "own-secret-key");
    let read = probe(&h, "read");
    assert_eq!(undo(&read), false, "a password stays out of the undo list");
    for text in ["screenText", "accessibilityText"] {
        assert!(!read[text].to_string().contains("own-secret-key"), "a password is not shown: {}", read[text]);
    }
    // The menu and the form keep what was typed.
    key(&h, 40, CMD, "k", false);
    view(&h, |v| v["actionsVisible"] == true);
    key(&h, 53, 0, "", false);
    assert_eq!(arguments(&h)["values"], json!(["own & words", "short", "own-secret-key"]));
    key(&h, 36, CMD, "\r", false);
    let form = template_fields(&h, |v| v["fields"] == 3);
    assert_eq!(form["values"], json!(["own & words", "short", "own-secret-key"]));
    key(&h, 36, CMD, "\r", false);
    done(&h);
    assert_eq!(opens(&h)[0]["url"], "https://example.invalid/own%20%26%20words/short?key=own%2Dsecret%2Dkey");
    // Only the argument that asks for it comes back, and nothing keeps the password.
    show(&h, "nativeopen");
    key(&h, 36, 0, "\r", false);
    let again = arguments(&h);
    assert_eq!((&again["values"], &again["focus"]), (&json!(["own & words", "", ""]), &json!(2)));
    for file in fs::read_dir(&h.profile).unwrap().flatten().filter(|file| file.path().is_file()) {
        let bytes = fs::read(file.path()).unwrap();
        assert!(!String::from_utf8_lossy(&bytes).contains("own-secret-key"), "{:?} holds the password", file.file_name());
    }
    assert!(!h.rpc(&json!({"op":"logs"})).to_string().contains("own-secret-key"));
    key(&h, 53, 0, "", false);
    let back = view(&h, |v| v["arguments"]["visible"] == false);
    assert_eq!((&back["input"], &back["responderSearch"]), (&json!("nativeopen"), &json!(true)));
    // The CLI names them without values and forgets them.
    assert_eq!(h.cli(&["arguments", "list"])["result"], json!([{"id":"fixture.open","arguments":["Project"]}]));
    assert_eq!(h.cli(&["arguments", "clear", "nativeopen"])["result"]["cleared"], 1);
    assert_eq!(h.cli(&["arguments", "list"])["result"], json!([]));
}
#[test]
fn a_name_and_a_space_start_filling_in_and_more_values_get_the_form() {
    let h = host(command("url", "https://example.invalid/{a}/{b default=\"two\"}"));
    show(&h, "");
    h.probe("query", json!({"query":"nativeopen one"}));
    let shown = arguments(&h);
    assert_eq!((&shown["values"], &shown["focus"]), (&json!(["one", "two"]), &json!(0)));
    key(&h, 36, 0, "\r", false);
    done(&h);
    assert_eq!(opens(&h)[0]["url"], "https://example.invalid/one/two");
    let h = host(command("url", "https://example.invalid/{a}/{b}/{c}/{d}"));
    show(&h, "nativeopen");
    key(&h, 36, 0, "\r", false);
    assert_eq!(template_fields(&h, |v| v["fields"] == 4)["values"], json!(["", "", "", ""]));
    assert_eq!(probe(&h, "read")["runInputInline"], false);
}
#[test]
fn return_before_the_fields_are_ready_keeps_what_was_typed() {
    let waiting = |target: &str| {
        let h = host_with_width(command("url", target), false, false, None, (None, true), 760, None);
        let gate = Release(h.base.join("template-fields-release"));
        assert_eq!(h.rpc(&json!({"op":"show","query":"nativeopen one"}))["ok"], true);
        h.settled(|s| s["nativeUI"]["visible"] == true);
        wait_template_entered(&h);
        key(&h, 36, 0, "\r", false);
        fs::write(&gate.0, "release").unwrap();
        h
    };
    let h = waiting("https://example.invalid/{a}/{b default=\"two\"}");
    done(&h);
    assert_eq!(opens(&h)[0]["url"], "https://example.invalid/one/two");
    let h = waiting("https://example.invalid/{a}/{b}");
    let shown = view(&h, |v| v["arguments"]["visible"] == true && v["arguments"]["enabled"] == true);
    assert_eq!((&shown["arguments"]["values"], &shown["arguments"]["focus"]), (&json!(["one", ""]), &json!(1)));
    assert!(shown["screenText"].as_array().unwrap().iter().any(|text| text == "Enter b."), "{}", shown["screenText"]);
    assert!(opens(&h).is_empty());
    let h = waiting("https://example.invalid/{a}/{b}/{c}/{d}");
    assert_eq!(template_fields(&h, |v| v["fields"] == 4)["values"], json!(["one", "", "", ""]));
    assert!(opens(&h).is_empty());
}
#[test]
fn an_optional_value_with_a_default_can_be_left_out_in_the_row_and_the_form() {
    let target = "https://example.invalid/{argument name=\"Tone\" options=\"warm,short\" default=\"warm\" optional}/{argument name=\"Note\" default=\"n\" optional}";
    for form in [false, true] {
        let h = host(command("url", target));
        show(&h, "nativeopen");
        key(&h, 36, 0, "\r", false);
        assert_eq!(arguments(&h)["values"], json!(["warm", "n"]));
        // A Return that is held down does not run it.
        key(&h, 36, 0, "\r", true);
        h.settled(|_| true);
        type_argument(&h, 1, "");
        key(&h, 36, 0, "\r", true);
        key(&h, 48, 0, "\t", false);
        view(&h, |v| v["arguments"]["focus"] == 0);
        key(&h, 126, 0, "", false);
        view(&h, |v| v["arguments"]["values"][0] == "");
        assert!(opens(&h).is_empty());
        if form {
            key(&h, 36, CMD, "\r", false);
            assert_eq!(template_fields(&h, |v| v["fields"] == 2)["values"], json!(["", ""]));
        }
        key(&h, 36, if form { CMD } else { 0 }, "\r", false);
        done(&h);
        assert_eq!(opens(&h)[0]["url"], "https://example.invalid//");
    }
}
#[test]
fn a_choice_only_teaches_the_search_after_it_has_opened() {
    let h = host(command("url", "https://example.invalid/{a}/{b}"));
    let learned = || h.cli(&["search-ranking"])["result"]["queries"]["entries"].clone();
    let choose = || {
        show(&h, "nativeop");
        key(&h, 36, 0, "\r", false);
        arguments(&h);
    };
    choose();
    key(&h, 53, 0, "", false);
    view(&h, |v| v["arguments"]["visible"] == false);
    assert_eq!(learned(), 0, "left with Escape");
    choose();
    type_argument(&h, 0, "one");
    type_argument(&h, 1, "two");
    assert_eq!(learned(), 0, "still being filled in");
    key(&h, 36, 0, "\r", false);
    done(&h);
    h.settled(|_| true);
    assert_eq!(learned(), 1);
}
#[test]
fn a_password_typed_as_a_search_goes_nowhere() {
    let target = "https://example.invalid/?key={argument name=\"Token\" type=\"password\"}";
    let h = host(command("url", target));
    show(&h, "");
    h.probe("query", json!({"query":"nativeopen s3cret"}));
    let shown = arguments(&h);
    assert_eq!((&shown["values"], &shown["secure"]), (&json!([""]), &json!([true])));
    key(&h, 36, 0, "\r", false);
    view(&h, |v| v["screenText"].as_array().unwrap().iter().any(|text| text == "Enter Token."));
    key(&h, 53, 0, "", false);
    let back = view(&h, |v| v["arguments"]["visible"] == false);
    assert_eq!(back["input"], "nativeopen");
    assert!(opens(&h).is_empty() && !back.to_string().contains("s3cret"), "{back}");
}
#[test]
fn a_return_that_opened_the_form_does_not_also_run_it() {
    let h = host(command("url", "https://example.invalid/{a default=\"1\"}/{b default=\"2\"}"));
    show(&h, "nativeopen");
    key(&h, 36, 0, "\r", false);
    arguments(&h);
    key(&h, 36, CMD, "\r", false);
    template_fields(&h, |v| v["fields"] == 2);
    for flags in [0, CMD] {
        key(&h, 36, flags, "\r", true);
    }
    h.settled(|_| true);
    std::thread::sleep(Duration::from_millis(200));
    assert!(opens(&h).is_empty());
    key(&h, 36, 0, "\r", false);
    done(&h);
}
#[test]
fn an_edit_from_the_row_asks_for_the_new_fields_and_keeps_what_still_fits() {
    let h = host(command("url", "https://example.invalid/{a}/{b}?key={argument name=\"Token\" type=\"password\"}"));
    let edit = |target: &str| {
        key(&h, 14, CMD, "e", false);
        view(&h, |v| v["formVisible"] == true);
        h.settled(|_| true);
        h.probe("command-input", json!({"key":"target","text":target}));
        h.probe("save-editor", json!({}));
        view(&h, |v| v["formVisible"] == false);
    };
    show(&h, "nativeopen");
    key(&h, 36, 0, "\r", false);
    arguments(&h);
    for (index, text) in [(0, "one"), (1, "two"), (2, "own-secret-key")] {
        type_argument(&h, index, text);
    }
    edit("https://example.invalid/{a}/{c}?key={argument name=\"Token\" type=\"password\"}");
    let shown = arguments(&h);
    assert_eq!((&shown["names"], &shown["values"]), (&json!(["a", "c", "Token"]), &json!(["one", "", "own-secret-key"])));
    edit("https://example.invalid/only/{a}");
    let single = view(&h, |v| v["runInputInline"] == true && v["arguments"]["visible"] == false);
    assert_eq!(single["input"], "one");
    edit("https://example.invalid/{a}/{d}");
    assert_eq!(arguments(&h)["values"], json!(["one", ""]));
    type_argument(&h, 1, "last");
    key(&h, 36, 0, "\r", false);
    done(&h);
    assert_eq!(opens(&h)[0]["url"], "https://example.invalid/one/last");
}
fn command(kind: &str, target: &str) -> Value {
    json!({"id":"fixture.open","title":"Native Open Fixture","kind":kind,"target":target,"aliases":["nativeopen"]})
}
fn rows(path: &std::path::Path) -> Vec<Value> {
    fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .map(|s| serde_json::from_str(s).unwrap())
        .collect()
}
fn template_fields(h: &Bridge, predicate: impl Fn(&Value) -> bool) -> Value {
    let end = Instant::now() + Duration::from_secs(5);
    loop {
        h.settled(|_| true);
        // A few short fields start in the search row; ⌘Return opens the form.
        if h.probe("read", json!({}))["arguments"]["enabled"] == true && h.probe("read", json!({}))["arguments"]["visible"] == true {
            key(h, 36, CMD, "\r", false);
            h.settled(|_| true);
        }
        let value = h.probe("template-read", json!({}));
        if predicate(&value) {
            return value;
        }
        assert!(
            Instant::now() < end,
            "template fields did not settle: {value}"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}
fn template_key(h: &Bridge, code: u32, chars: &str) {
    key(h, code, 0, chars, false);
    h.settled(|_| true);
}
fn template_key_flags(h: &Bridge, code: u32, chars: &str, flags: u64) {
    key(h, code, flags, chars, false);
    h.settled(|_| true);
}
fn unquote(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut decoded = Vec::new();
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' && index + 2 < bytes.len() {
            if let (Some(a), Some(b)) = (
                (bytes[index + 1] as char).to_digit(16),
                (bytes[index + 2] as char).to_digit(16),
            ) {
                decoded.push((a * 16 + b) as u8);
                index += 3;
                continue;
            }
        }
        decoded.push(bytes[index]);
        index += 1;
    }
    String::from_utf8_lossy(&decoded).into_owned()
}
fn opens(h: &Bridge) -> Vec<Value> {
    rows(&h.base.join("workspace-trace.jsonl"))
        .into_iter()
        .filter(|r| r["phase"].as_str().unwrap().starts_with("open-"))
        .collect()
}
#[test]
fn real_tab_and_backtab_cross_readonly_choice_without_focus_forcing() {
    let h = host(command("url", "https://example.invalid/{a default=\"A\"}/{b default=\"One\" options=\"One,Two\"}/{c default=\"C\"}"));
    template_form(&h);
    h.probe("template-type", json!({"index":0,"text":"First"}));
    template_key(&h, 48, "\t");
    template_key(&h, 48, "\t");
    template_key(&h, 7, "x");
    assert_eq!(
        template_fields(&h, |_| true)["values"],
        json!(["First", "One", "x"])
    );
    template_key_flags(&h, 48, "\u{19}", 1 << 17);
    template_key_flags(&h, 48, "\u{19}", 1 << 17);
    template_key(&h, 12, "q");
    assert_eq!(
        template_fields(&h, |_| true)["values"],
        json!(["q", "One", "x"])
    );
    template_key(&h, 36, "\r");
    done(&h);
    assert_eq!(
        unquote(opens(&h)[0]["url"].as_str().unwrap()),
        "https://example.invalid/q/One/x"
    );
}
#[test]
fn actual_local_option_mouse_click_commits_once_and_restores_form() {
    let h = host(command(
        "url",
        "https://example.invalid/{a default=\"A\"}/{b default=\"One\" options=\"One,Two\"}",
    ));
    template_form(&h);
    template_key(&h, 48, "\t");
    template_key(&h, 49, " ");
    h.probe("template-choice", json!({"command":"click","index":1}));
    h.settled(|_| true);
    let v = template_fields(&h, |_| true);
    assert_eq!(v["choice"]["open"], false);
    assert_eq!(v["values"], json!(["A", "Two"]));
    assert_eq!(v["fieldsAXHidden"], false);
    assert_eq!(probe(&h, "read")["saveEnabled"], true);
    assert!(opens(&h).is_empty());
    template_key_flags(&h, 36, "\r", CMD);
    done(&h);
    let result = opens(&h);
    assert_eq!(result.len(), 1);
    assert_eq!(
        unquote(result[0]["url"].as_str().unwrap()),
        "https://example.invalid/A/Two"
    );
}
fn template_form(h: &Bridge) {
    show(h, "nativeopen");
    key(h, 36, 0, "\r", false);
    template_fields(h, |v| !v["fields"].is_null());
}
fn large_probe(h: &Bridge, action: &str, mut fields: Value) -> Value {
    use std::io::{BufRead, BufReader, Read, Write};
    let request = fields.as_object_mut().unwrap();
    request.insert("op".into(), json!("native.test"));
    request.insert("action".into(), json!(action));
    let mut socket = h.connect(Duration::from_secs(3));
    serde_json::to_writer(&mut socket, &fields).unwrap();
    socket.write_all(b"\n").unwrap();
    let mut line = Vec::new();
    BufReader::new(socket)
        .take(4 * 1024 * 1024 + 1)
        .read_until(b'\n', &mut line)
        .unwrap();
    assert!(
        line.len() <= 4 * 1024 * 1024 && line.ends_with(b"\n"),
        "large fixture response exceeds bound or is incomplete"
    );
    let value: Value = serde_json::from_slice(&line).unwrap();
    assert_eq!(value["ok"], true);
    value["result"].clone()
}
#[test]
fn native_form_can_open_expanded_output_above_one_mib() {
    let h = host(command(
        "url",
        "https://example.invalid/{x}{x}{y default=\"Z\"}",
    ));
    show(&h, "nativeopen");
    key(&h, 36, 0, "\r", false);
    template_fields(&h, |v| v["fields"] == 2);
    let chunk = "a".repeat(600_000);
    large_probe(&h, "template-type", json!({"index":0,"text":chunk}));
    large_probe(
        &h,
        "template-type",
        json!({"index":0,"text":chunk,"append":true}),
    );
    large_probe(&h, "save-editor", json!({}));
    done(&h);
    assert_eq!(
        opens(&h)[0]["url"],
        format!("https://example.invalid/{}Z", "a".repeat(2_400_000))
    );
}
#[test]
fn native_inline_can_submit_complete_input_above_one_mib() {
    let h = host(command("url", "https://example.invalid/{x}"));
    show(&h, "nativeopen");
    key(&h, 36, 0, "\r", false);
    let chunk = "a".repeat(600_000);
    large_probe(&h, "run-inline-type", json!({"text":chunk}));
    large_probe(&h, "run-inline-type", json!({"text":chunk}));
    large_probe(&h, "key-event", json!({"code":36,"flags":0,"chars":"\r"}));
    h.settled(|_| true);
    done(&h);
    assert_eq!(
        opens(&h)[0]["url"],
        format!("https://example.invalid/{}", "a".repeat(1_200_000))
    );
}
fn wait_template_entered(h: &Bridge) {
    let marker = h.base.join("template-fields-entered");
    let end = Instant::now() + Duration::from_secs(4);
    while !marker.exists() {
        assert!(
            Instant::now() < end,
            "own fixture did not enter template fields"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}
#[test]
fn metadata_deadline_wakes_owner_and_early_return_uses_bound_values() {
    {
        let h = host_with_width(
            command("url", "https://example.invalid/{query}"),
            false,
            false,
            None,
            (None, true),
            760,
            None,
        );
        let gate = Release(h.base.join("template-fields-release"));
        assert_eq!(
            h.rpc(&json!({"op":"show","query":"nativeopen early&value"}))["ok"],
            true
        );
        h.settled(|s| s["nativeUI"]["visible"] == true);
        wait_template_entered(&h);
        key(&h, 36, 0, "\r", false);
        fs::write(&gate.0, "release").unwrap();
        done(&h);
        assert!(opens(&h)[0]["url"]
            .as_str()
            .unwrap()
            .contains("early%26value"));
    }
    {
        let h = host_with_width(
            command("url", "https://example.invalid/{a}/{b}"),
            false,
            false,
            None,
            (None, true),
            760,
            None,
        );
        let gate = Release(h.base.join("template-fields-release"));
        show(&h, "nativeopen");
        key(&h, 36, 0, "\r", false);
        wait_template_entered(&h);
        h.wait(|s| s["nativeUI"]["templatePreparing"] != true);
        h.settled(|_| true);
        let view = probe(&h, "read");
        let text = view["screenText"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(text.contains("preparation timed out"));
        assert!(opens(&h).is_empty());
        fs::write(&gate.0, "release").unwrap();
    }
}
#[test]
fn late_metadata_is_cancelled_by_new_show_and_config_change() {
    for reason in ["show", "config", "cancel"] {
        let h = host_with_width(
            command("url", "https://example.invalid/{a}/{b}"),
            false,
            false,
            None,
            (None, true),
            760,
            None,
        );
        let gate = Release(h.base.join("template-fields-release"));
        show(&h, "nativeopen");
        key(&h, 36, 0, "\r", false);
        let marker = h.base.join("template-fields-entered");
        let end = Instant::now() + Duration::from_secs(4);
        while !marker.exists() {
            assert!(
                Instant::now() < end,
                "own fixture did not enter template fields"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(h.rpc(&json!({"op":"status"}))["ok"], true);
        if reason == "show" {
            assert_eq!(
                h.rpc(&json!({"op":"show","query":"newer query"}))["ok"],
                true
            );
            h.settled(|s| s["nativeUI"]["visible"] == true);
        } else if reason == "config" {
            let mut cfg: Value = serde_json::from_slice(&fs::read(&h.config).unwrap()).unwrap();
            cfg["commands"].as_array_mut().unwrap().last_mut().unwrap()["target"] =
                json!("https://example.invalid/new/{x}/{y}");
            h.replace(&cfg, None);
            h.cli(&["reload"]);
        } else {
            key(&h, 53, 0, "", false);
        }
        fs::write(&gate.0, "release").unwrap();
        h.wait(|s| s["nativeUI"]["templatePreparing"] != true);
        h.settled(|_| true);
        assert!(h.probe("template-read", json!({}))["fields"].is_null());
        assert!(opens(&h).is_empty());
        let text = h.probe("read", json!({}))["screenText"].clone();
        let told = text.as_array().unwrap().contains(&json!("Selection changed. Try again."));
        assert_eq!(told, reason == "config", "{text}");
    }
}
/// A saved command with the ID of the page takes its place, also a disabled one.
#[test]
fn a_system_settings_page_that_was_replaced_meanwhile_is_refused_with_a_message() {
    for enabled in [true, false] {
        let h = host_with_width(command("url", "ruycast-fixture://example"), false, true, None, (None, true), 760, None);
        let gate = Release(h.base.join("template-fields-release"));
        show(&h, "Fixture Pane");
        h.settled(|s| s["nativeUI"]["selectedId"] == "settings.dev.fixture.pane");
        key(&h, 36, 0, "\r", false);
        let marker = h.base.join("template-fields-entered");
        let end = Instant::now() + Duration::from_secs(4);
        while !marker.exists() {
            assert!(Instant::now() < end, "own fixture did not enter template fields");
            std::thread::sleep(Duration::from_millis(10));
        }
        let mut cfg = config(&h);
        cfg["commands"].as_array_mut().unwrap().push(json!({"id":"settings.dev.fixture.pane","title":"Own Page","kind":"url","target":"ruycast-fixture://own","enabled":enabled}));
        h.replace(&cfg, None);
        h.cli(&["reload"]);
        fs::write(&gate.0, "release").unwrap();
        h.settled(|s| s["nativeUI"]["templatePreparing"] != true);
        view(&h, |v| v["screenText"].as_array().unwrap().contains(&json!("Selection changed. Try again.")));
        assert!(opens(&h).is_empty());
    }
}
#[test]
fn canonical_choice_default_and_narrow_light_dark_render() {
    use objc2_foundation::NSString;
    let target = "https://example.invalid/{a name=\"Text\" default=\"fixed\"}/{b name=\"Place\" default=\"cafe\u{301}\" options=\"café,Other\"}";
    for theme in ["light", "dark"] {
        let h = host_with_width(
            command("url", target),
            false,
            false,
            None,
            (None, false),
            600,
            Some(theme),
        );
        template_form(&h);
        capture(&h, &format!("template-{theme}"));
        probe(&h, "save-editor");
        done(&h);
        let decoded = unquote(opens(&h)[0]["url"].as_str().unwrap());
        let normalized = NSString::from_str(&decoded)
            .precomposedStringWithCanonicalMapping()
            .to_string();
        assert!(normalized.contains("café"));
    }
}
#[test]
fn many_fields_are_virtualized_and_last_value_remains_reachable() {
    let target = format!(
        "https://example.invalid/{}",
        (0..5000)
            .map(|i| format!("{{f{i} default=\"x\"}}"))
            .collect::<Vec<_>>()
            .join("/")
    );
    let h = host(command("url", &target));
    template_form(&h);
    h.probe("template-type", json!({"index":4999,"text":"last-value"}));
    let v = template_fields(&h, |_| true);
    assert_eq!(v["fields"], 5000);
    assert_eq!(
        v["values"].as_array().unwrap().last().unwrap(),
        "last-value"
    );
    assert!(v["liveRows"].as_u64().unwrap() <= 32);
    probe(&h, "save-editor");
    done(&h);
    assert!(unquote(opens(&h)[0]["url"].as_str().unwrap()).ends_with("last-value"));
}
#[test]
fn long_choice_and_label_render_with_complete_accessibility_names() {
    let label = format!("Place {}", "long label ".repeat(12));
    let value = format!("Long option {}", "Ω value ".repeat(30))
        .trim_end()
        .to_owned();
    let target = format!("https://example.invalid/{{a default=\"fixed\"}}/{{b name=\"{label}\" default=\"{value}\" options=\"{value},Other\"}}");
    for theme in ["light", "dark"] {
        for width in [600, 760] {
            let h = host_with_width(
                command("url", &target),
                false,
                false,
                None,
                (None, false),
                width,
                Some(theme),
            );
            template_form(&h);
            let v = capture(&h, &format!("choice-long-{theme}-{width}"));
            assert!(v["accessibilityText"]
                .as_array()
                .unwrap()
                .contains(&json!(label)));
            template_key(&h, 48, "\t");
            template_key(&h, 49, " ");
            let v = capture(&h, &format!("choice-long-open-{theme}-{width}"));
            assert!(v["accessibilityText"]
                .as_array()
                .unwrap()
                .contains(&json!(value)));
            template_key(&h, 53, "");
            assert_eq!(template_fields(&h, |_| true)["values"][1], value);
        }
    }
}
#[test]
fn a_refused_run_marks_the_empty_fields_until_they_are_filled_in() {
    let h = host(command("url", "https://example.invalid/{Place}/{Day of travel}"));
    template_form(&h);
    let shown = |expected: bool| {
        let end = Instant::now() + Duration::from_secs(4);
        while probe(&h, "read")["screenText"].to_string().contains("Fill in the marked fields.") != expected {
            assert!(Instant::now() < end, "marked should be {expected}: {}", probe(&h, "read")["screenText"]);
            std::thread::sleep(Duration::from_millis(10));
        }
    };
    h.probe("template-type", json!({"index":0,"text":"Rome"}));
    probe(&h, "save-editor");
    shown(true);
    capture(&h, "template-refused");
    assert!(opens(&h).is_empty());
    // Refused again it still says so, with what was typed.
    h.probe("template-type", json!({"index":0,"text":"Oslo"}));
    probe(&h, "save-editor");
    h.settled(|_| true);
    shown(true);
    assert!(opens(&h).is_empty());
    assert_eq!(template_fields(&h, |_| true)["values"], json!(["Oslo", ""]));
    h.probe("template-type", json!({"index":0,"text":"Rome"}));
    h.probe("template-type", json!({"index":1,"text":"Monday"}));
    shown(false);
    probe(&h, "save-editor");
    done(&h);
    assert!(opens(&h)[0]["url"].as_str().unwrap().ends_with("Rome/Monday"));
}
fn large_choices() -> String {
    (0..10_000)
        .map(|i| format!("Choice{i}"))
        .collect::<Vec<_>>()
        .join(",")
}
#[test]
fn open_large_choice_virtualizes_last_option_and_retains_exact_value() {
    let target = format!("https://example.invalid/{{a default=\"x\"}}/{{b name=\"Place\" default=\"Choice0\" options=\"{}\"}}", large_choices());
    let h = host(command("url", &target));
    template_form(&h);
    template_key(&h, 48, "\t");
    template_key(&h, 49, " ");
    let v = template_fields(&h, |_| true);
    assert_eq!(v["choice"]["rows"], 10_000);
    assert!(v["choice"]["visibleRows"].as_u64().unwrap() <= 32);
    assert!(v["choice"]["reads"].as_u64().unwrap() < 64);
    h.probe("template-choice", json!({"command":"select","index":9999}));
    h.settled(|_| true);
    let v = template_fields(&h, |_| true);
    assert_eq!(v["values"][1], "Choice0");
    assert!(v["choice"]["reads"].as_u64().unwrap() < 128);
    capture(&h, "choice-last");
    template_key(&h, 36, "\r");
    assert_eq!(template_fields(&h, |_| true)["values"][1], "Choice9999");
    template_key_flags(&h, 36, "\r", CMD);
    done(&h);
    assert!(unquote(opens(&h)[0]["url"].as_str().unwrap()).contains("Choice9999"));
}
#[test]
fn large_choice_datasource_and_canonical_default() {
    let target = format!("https://example.invalid/{{a name=\"Text\" default=\"fixed\"}}/{{b name=\"Mode\" options=\"{}\"}}", large_choices());
    let h = host(command("url", &target));
    template_form(&h);
    let v = template_fields(&h, |_| true);
    assert!(v["optionReads"].as_u64().unwrap() < 64);
    h.probe("template-choose", json!({"index":1,"selected":9999}));
    assert_eq!(template_fields(&h, |_| true)["values"][1], "Choice9999");
    probe(&h, "save-editor");
    done(&h);
    assert!(opens(&h)[0]["url"].as_str().unwrap().contains("Choice9999"));
}
#[test]
fn single_query_field_inline_and_literal_alias_tail() {
    for query in ["nativeopen", "nativeopen literal&value"] {
        let h = host(command("url", "https://example.invalid/{query}"));
        assert_eq!(h.rpc(&json!({"op":"show","query":query}))["ok"], true);
        h.settled(|s| s["nativeUI"]["visible"] == true);
        if query == "nativeopen" {
            key(&h, 36, 0, "\r", false);
        }
        let end = Instant::now() + Duration::from_secs(5);
        while probe(&h, "read")["runInputInline"] != true {
            assert!(Instant::now() < end, "inline input did not open");
            h.settled(|_| true);
            std::thread::sleep(Duration::from_millis(10));
        }
        if query == "nativeopen" {
            h.probe("run-inline-type", json!({"text":"literal&value"}));
        }
        key(&h, 36, 0, "\r", false);
        done(&h);
        assert!(opens(&h)[0]["url"]
            .as_str()
            .unwrap()
            .contains("literal%26value"));
    }
}
#[test]
fn multi_field_text_and_lazy_choice_open_exact_rendered_url() {
    let h = host(command("url", "https://example.invalid/{first name=\"Message\"}/{second name=\"Country\" options=\"One,Two\"}"));
    let before = fs::read(&h.config).unwrap();
    show(&h, "nativeopen");
    key(&h, 36, 0, "\r", false);
    let v = template_fields(&h, |v| v["fields"] == 2);
    assert_eq!(v["values"], json!(["", ""]));
    h.probe("template-type", json!({"index":0,"text":"a&b Ω"}));
    h.probe("template-choose", json!({"index":1,"selected":1}));
    assert_eq!(
        template_fields(&h, |_| true)["values"],
        json!(["a&b Ω", "Two"])
    );
    capture(&h, "template-basic");
    assert!(probe(&h, "read")["accessibilityText"]
        .as_array()
        .unwrap()
        .contains(&json!("Message")));
    assert!(probe(&h, "read")["accessibilityText"]
        .as_array()
        .unwrap()
        .contains(&json!("Country")));
    probe(&h, "save-editor");
    done(&h);
    assert_eq!(fs::read(&h.config).unwrap(), before);
    assert_eq!(rows(&h.profile.join("native-hide.jsonl")).len(), 1);
    let results = opens(&h);
    let url = results[0]["url"].as_str().unwrap();
    assert!(url.contains("a%26b"));
    assert!(url.contains("Two"));
}
#[test]
fn actual_undo_then_run_uses_current_field_editor_and_no_secret_logs() {
    let h = host(command(
        "url",
        "https://example.invalid/{a name=\"Text\"}/{b name=\"Other\" default=\"fixed\"}",
    ));
    template_form(&h);
    h.probe("template-type", json!({"index":0,"text":"PRIVATE-first"}));
    h.settled(|_| true);
    h.probe("template-type", json!({"index":0,"text":"PRIVATE-second"}));
    h.settled(|_| true);
    key(&h, 6, CMD, "z", false);
    h.settled(|_| true);
    capture(&h, "template-undo");
    probe(&h, "save-editor");
    done(&h);
    let target = unquote(opens(&h)[0]["url"].as_str().unwrap());
    assert!(target.contains("PRIVATE-first"));
    assert!(!target.contains("PRIVATE-second"));
    let raw = serde_json::to_string(&h.rpc(&json!({"op":"logs"}))).unwrap();
    assert!(!raw.contains("PRIVATE-first"));
    assert!(!raw.contains("PRIVATE-second"));
}
#[test]
fn old_callbacks_cannot_save_or_cancel_an_alias_editor() {
    let h = host(command("url", "https://example.invalid/{a}/{b}"));
    template_form(&h);
    h.probe("template-type", json!({"index":0,"text":"old secret"}));
    h.probe("template-retain", json!({"index":0}));
    probe(&h, "cancel-editor");
    h.settled(|_| true);
    show(&h, "nativeopen");
    key(&h, 40, CMD, "k", false);
    h.settled(|_| true);
    let labels = probe(&h, "read")["actionLabels"]
        .as_array()
        .unwrap()
        .clone();
    let index = labels
        .iter()
        .position(|v| v.as_str().unwrap().starts_with("Set Alias"))
        .unwrap();
    h.probe("action-button", json!({"index":index}));
    h.settled(|_| true);
    h.probe("alias-input", json!({"text":"UNSAVED-ALIAS"}));
    let before = fs::read(&h.config).unwrap();
    h.probe("template-stale", json!({}));
    h.settled(|_| true);
    let view = probe(&h, "read");
    assert_eq!(view["formVisible"], true);
    assert_eq!(view["aliasValue"], "UNSAVED-ALIAS");
    assert_eq!(fs::read(&h.config).unwrap(), before);
    assert!(opens(&h).is_empty());
}
#[test]
fn config_replacement_rejects_run_without_losing_main_draft() {
    let h = host(command(
        "url",
        "https://example.invalid/{a name=\"Text\"}/{b name=\"Other\"}",
    ));
    template_form(&h);
    h.probe("template-type", json!({"index":0,"text":"keep draft"}));
    h.probe("template-type", json!({"index":1,"text":"second"}));
    let mut cfg: Value = serde_json::from_slice(&fs::read(&h.config).unwrap()).unwrap();
    cfg["commands"].as_array_mut().unwrap().last_mut().unwrap()["target"] =
        json!("https://example.invalid/changed/{a}/{b}");
    h.replace(&cfg, None);
    h.cli(&["reload"]);
    h.settled(|_| true);
    probe(&h, "save-editor");
    h.settled(|_| true);
    assert_eq!(
        template_fields(&h, |_| true)["values"],
        json!(["keep draft", "second"])
    );
    assert_eq!(template_fields(&h, |_| true)["enabled"], true);
    assert!(opens(&h).is_empty());
    let view = probe(&h, "read");
    let text = view["screenText"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(text.contains("Command changed"));
}
#[test]
fn old_option_table_cannot_commit_after_same_form_reopen_or_cancel() {
    let h = host(command(
        "url",
        "https://example.invalid/{a default=\"x\"}/{b default=\"One\" options=\"One,Two\"}",
    ));
    template_form(&h);
    template_key(&h, 48, "\t");
    template_key(&h, 49, " ");
    let old = template_fields(&h, |_| true);
    h.probe("template-choice", json!({"command":"retain"}));
    template_key(&h, 53, "");
    template_key(&h, 49, " ");
    let before = template_fields(&h, |_| true);
    assert!(
        before["choice"]["generation"].as_u64().unwrap()
            > old["choice"]["generation"].as_u64().unwrap()
    );
    h.probe("template-choice", json!({"command":"stale","index":1}));
    let after = template_fields(&h, |_| true);
    assert_eq!(after["choice"]["open"], true);
    assert_eq!(after["values"], before["values"]);
    assert_eq!(
        after["choice"]["generation"],
        before["choice"]["generation"]
    );
    probe(&h, "cancel-editor");
    h.settled(|_| true);
    h.probe("template-choice", json!({"command":"stale","index":1}));
    assert_eq!(template_fields(&h, |_| true)["values"], json!([]));
    assert!(opens(&h).is_empty());
}
#[test]
fn cancel_wipes_values_and_old_callbacks_cannot_operate_new_form() {
    let h = host(command(
        "url",
        "https://example.invalid/{a name=\"First\"}/{b name=\"Second\"}",
    ));
    template_form(&h);
    h.probe(
        "template-type",
        json!({"index":0,"text":"PRIVATE-OLD-VALUE"}),
    );
    h.probe("template-retain", json!({"index":0}));
    probe(&h, "cancel-editor");
    h.settled(|_| true);
    assert_eq!(h.probe("template-read", json!({}))["values"], json!([]));
    let old = h.probe("template-stale", json!({}));
    assert_eq!(old["oldValue"], "");
    assert_eq!(old["oldToken"], 0);
    template_form(&h);
    h.probe("template-type", json!({"index":0,"text":"new value"}));
    let before = h.probe("template-read", json!({}));
    h.probe("template-stale", json!({}));
    let after = h.probe("template-read", json!({}));
    assert_eq!(after["token"], before["token"]);
    assert_eq!(after["values"], before["values"]);
    assert!(opens(&h).is_empty());
}
#[test]
fn marked_input_defers_choice_and_unrelated_reload_preserves_open_list() {
    let h = host(command(
        "url",
        "https://example.invalid/{a}/{b options=\"One,Two\"}",
    ));
    template_form(&h);
    h.probe("template-mark", json!({"index":0,"text":"に"}));
    h.probe("template-choice", json!({"command":"open","index":1}));
    let v = template_fields(&h, |_| true);
    assert_eq!(v["marked"], true);
    assert_eq!(v["choice"]["open"], false);
    h.probe("template-unmark", json!({}));
    h.probe("template-choice", json!({"command":"open","index":1}));
    let before = template_fields(&h, |_| true);
    let mut cfg: Value = serde_json::from_slice(&fs::read(&h.config).unwrap()).unwrap();
    cfg["theme"] = json!("light");
    h.replace(&cfg, None);
    h.cli(&["reload"]);
    h.settled(|_| true);
    let after = template_fields(&h, |_| true);
    assert_eq!(after["choice"]["open"], true);
    assert_eq!(
        after["choice"]["generation"],
        before["choice"]["generation"]
    );
    assert_eq!(after["values"], before["values"]);
    assert_eq!(after["fieldsAXHidden"], true);
    assert!(after["fieldControlsEnabled"]
        .as_array()
        .unwrap()
        .iter()
        .all(|v| v == false));
    template_key(&h, 53, "");
    assert_eq!(template_fields(&h, |_| true)["fieldsAXHidden"], false);
}
#[test]
fn marked_text_and_unrelated_reload_preserve_live_native_editor() {
    let h = host(command(
        "url",
        "https://example.invalid/{a name=\"Text\"}/{b name=\"Other\" default=\"fixed\"}",
    ));
    template_form(&h);
    h.probe("template-mark", json!({"index":0,"text":"日本語"}));
    let before = h.probe("template-read", json!({}));
    assert_eq!(before["marked"], true);
    let mut cfg: Value = serde_json::from_slice(&fs::read(&h.config).unwrap()).unwrap();
    cfg["theme"] = json!("light");
    h.replace(&cfg, None);
    h.cli(&["reload"]);
    h.settled(|_| true);
    let after = h.probe("template-read", json!({}));
    assert_eq!(after["marked"], true);
    assert_eq!(after["token"], before["token"]);
    probe(&h, "save-editor");
    h.settled(|_| true);
    assert!(opens(&h).is_empty());
    h.probe("template-unmark", json!({}));
    h.probe("template-type", json!({"index":0,"text":"日本語"}));
    probe(&h, "save-editor");
    done(&h);
    assert!(unquote(opens(&h)[0]["url"].as_str().unwrap()).contains("日本語"));
}
#[test]
fn empty_choice_never_silently_commits_first_option() {
    let h = host(command(
        "url",
        "https://example.invalid/{a}/{b name=\"Place\" options=\"One,Two\"}",
    ));
    template_form(&h);
    template_key(&h, 48, "\t");
    template_key(&h, 49, " ");
    assert_eq!(template_fields(&h, |_| true)["choice"]["selected"], -1);
    template_key(&h, 36, "\r");
    let v = template_fields(&h, |_| true);
    assert_eq!(v["choice"]["open"], true);
    assert_eq!(v["values"][1], "");
    template_key(&h, 125, "");
    assert_eq!(template_fields(&h, |_| true)["values"][1], "");
    template_key(&h, 36, "\r");
    assert_eq!(template_fields(&h, |_| true)["values"][1], "One");
}
#[test]
fn native_list_type_selection_remains_tentative_until_return() {
    let h = host(command("url", "https://example.invalid/{a default=\"A\"}/{b default=\"Alpha\" options=\"Alpha,Beta,Gamma\"}"));
    template_form(&h);
    template_key(&h, 48, "\t");
    template_key(&h, 49, " ");
    template_key(&h, 11, "b");
    let v = template_fields(&h, |_| true);
    assert_eq!(v["choice"]["open"], true);
    assert_eq!(v["choice"]["selected"], 1);
    assert_eq!(v["values"][1], "Alpha");
    template_key(&h, 36, "\r");
    assert_eq!(template_fields(&h, |_| true)["values"][1], "Beta");
}
#[test]
fn contained_choice_keys_tentative_cancel_commit_and_native_ax_modality() {
    let h = host(command("url", "https://example.invalid/{a default=\"A\"}/{b name=\"Place\" default=\"One\" options=\"One,Two\"}/{c default=\"C\"}"));
    template_form(&h);
    template_key(&h, 48, "\t");
    template_key(&h, 49, " ");
    let v = template_fields(&h, |_| true);
    assert_eq!(v["choice"]["open"], true);
    assert_eq!(v["fieldsAXHidden"], true);
    assert!(v["fieldControlsEnabled"]
        .as_array()
        .unwrap()
        .iter()
        .all(|v| v == false));
    assert_eq!(probe(&h, "read")["saveEnabled"], false);
    template_key(&h, 125, "");
    let v = template_fields(&h, |_| true);
    assert_eq!(v["choice"]["selected"], 1);
    assert_eq!(v["values"][1], "One");
    capture(&h, "choice-open");
    template_key(&h, 7, "x");
    template_key_flags(&h, 36, "\r", CMD);
    probe(&h, "save-editor");
    h.settled(|_| true);
    assert_eq!(template_fields(&h, |_| true)["choice"]["open"], true);
    assert_eq!(
        template_fields(&h, |_| true)["values"],
        json!(["A", "One", "C"])
    );
    assert!(opens(&h).is_empty());
    template_key(&h, 53, "");
    let v = template_fields(&h, |_| true);
    assert_eq!(v["choice"]["open"], false);
    assert_eq!(v["fieldsAXHidden"], false);
    assert_eq!(v["values"][1], "One");
    assert!(v["fieldControlsEnabled"]
        .as_array()
        .unwrap()
        .iter()
        .all(|v| v == true));
    assert_eq!(probe(&h, "read")["saveEnabled"], true);
    template_key(&h, 49, " ");
    assert_eq!(template_fields(&h, |_| true)["choice"]["open"], true);
    template_key(&h, 125, "");
    template_key(&h, 36, "\r");
    let v = template_fields(&h, |_| true);
    assert_eq!(v["choice"]["open"], false);
    assert_eq!(v["values"][1], "Two");
    template_key(&h, 48, "\t");
    template_key(&h, 7, "x");
    assert_eq!(
        template_fields(&h, |_| true)["values"],
        json!(["A", "Two", "x"])
    );
}
fn capture(h: &Bridge, name: &str) -> Value {
    let view = h.probe("screenshot", json!({}));
    if let Some(out) = std::env::var_os("RUYCAST_NATIVE_EVIDENCE_DIR") {
        let path = std::path::PathBuf::from(out);
        let directory = path.parent().unwrap().join("native-open");
        fs::create_dir_all(&directory).unwrap();
        fs::copy(
            h.profile.join("native-probe.png"),
            directory.join(format!("{name}.png")),
        )
        .unwrap();
        fs::write(
            directory.join(format!("{name}.json")),
            serde_json::to_vec_pretty(&view).unwrap(),
        )
        .unwrap();
    }
    view
}
#[test]
fn failed_callback_and_post_sdk_timeout_surface_the_exact_owned_error() {
    for (kind, target) in [
        ("app", "dev.fixture.error"),
        ("url", "ruycast-fixture://hold-sync"),
    ] {
        let mut cmd = command(kind, target);
        cmd["timeout"] = json!(1);
        let h = host_with_deadline(
            cmd,
            false,
            false,
            None,
            if kind == "url" { Some(250) } else { None },
        );
        let gate = Release(h.base.join("workspace-release"));
        show(&h, "nativeopen");
        key(&h, 36, 0, "\r", false);
        done(&h);
        assert_eq!(
            h.rpc(&json!({"op":"status"}))["result"]["nativeUI"]["visible"],
            true
        );
        h.settled(|_| true);
        let view = capture(
            &h,
            if kind == "url" {
                "timeout"
            } else {
                "callback-error"
            },
        );
        let text = view["screenText"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(
            text.contains("Fixture native error") || text.contains("Check its outcome"),
            "{text}"
        );
        assert_eq!(rows(&h.profile.join("native-hide.jsonl")).len(), 1);
        assert_eq!(view["windowShown"], false);
        if kind == "url" {
            fs::write(&gate.0, "release").unwrap();
        }
    }
}
fn activate(h: &Bridge) {
    show(h, "nativeopen");
    key(h, 36, 0, "\r", false);
    done(h);
}
struct Release(std::path::PathBuf);
impl Drop for Release {
    fn drop(&mut self) {
        let _ = fs::write(&self.0, "release");
    }
}
struct ReleaseCallbacks<'a> {
    host: &'a Bridge,
    active: bool,
}
impl Drop for ReleaseCallbacks<'_> {
    fn drop(&mut self) {
        if self.active {
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                self.host.probe("workspace-release-callbacks", json!({}));
            }));
        }
    }
}
#[test]
fn gui_workspace_ignores_script_timeout_and_finishes_only_on_sdk_result() {
    for (kind, target) in [
        ("url", "ruycast-fixture://hold-sync"),
        ("app", "dev.fixture.hold"),
    ] {
        let mut cmd = command(kind, target);
        cmd["timeout"] = json!(0.1);
        let h = host(cmd);
        let gate = Release(h.base.join("workspace-release"));
        let mut callbacks = if kind == "app" {
            Some(ReleaseCallbacks {
                host: &h,
                active: true,
            })
        } else {
            None
        };
        show(&h, "nativeopen");
        key(&h, 36, 0, "\r", false);
        let marker = h.base.join("open-started");
        let end = Instant::now() + Duration::from_secs(4);
        while !marker.exists() {
            assert!(
                Instant::now() < end,
                "own fixture did not enter open-started"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        std::thread::sleep(Duration::from_millis(1200));
        let status = h.rpc(&json!({"op":"status"}))["result"].clone();
        assert_eq!(status["openRequestsRunning"], 1);
        assert_eq!(status["scriptsRunning"], 0);
        assert_eq!(status["nativeUI"]["visible"], false);
        assert!(h.cli(&["usage"])["result"].get("fixture.open").is_none());
        assert_eq!(rows(&h.profile.join("native-hide.jsonl")).len(), 1);
        if kind == "app" {
            h.probe("workspace-release-callbacks", json!({}));
            callbacks.as_mut().unwrap().active = false;
        } else {
            fs::write(&gate.0, "release").unwrap();
        }
        h.wait(|s| s["openRequestsRunning"] == 0 && s["nativeUI"]["executionRunning"] != true);
        assert_eq!(h.cli(&["usage"])["result"]["fixture.open"], 1);
        assert_eq!(
            rows(&h.base.join("workspace-trace.jsonl"))
                .iter()
                .filter(|r| r["phase"].as_str().unwrap().starts_with("open-"))
                .count(),
            1
        );
    }
}
#[test]
fn new_show_and_query_revoke_blocked_old_lookup() {
    for action_name in ["show", "query"] {
        let h = host(command("app", "dev.fixture.hold-resolve"));
        let gate = h.base.join("workspace-release");
        let _release = Release(gate.clone());
        show(&h, "nativeopen");
        key(&h, 36, 0, "\r", false);
        let marker = h.base.join("resolve-entered");
        let end = Instant::now() + Duration::from_secs(4);
        while !marker.exists() {
            assert!(Instant::now() < end, "own fixture did not enter resolve");
            std::thread::sleep(Duration::from_millis(10));
        }
        if action_name == "show" {
            show(&h, "nativeopen");
        } else {
            h.probe("query", json!({"query":"new-intent"}));
        }
        fs::write(gate, "release").unwrap();
        h.wait(|s| s["openRequestsRunning"] == 0 && s["nativeUI"]["executionRunning"] != true);
        assert!(rows(&h.base.join("workspace-trace.jsonl"))
            .iter()
            .all(|r| !r["phase"].as_str().unwrap().starts_with("open-")));
        assert!(rows(&h.profile.join("native-hide.jsonl")).is_empty());
        assert!(h.cli(&["usage"])["result"].get("fixture.open").is_none());
    }
}
fn done(h: &Bridge) {
    wait_open_started(h);
    h.wait(|s| s["openRequestsRunning"] == 0 && s["nativeUI"]["executionRunning"] != true);
}
fn wait_open_started(h: &Bridge) {
    let marker = h.base.join("open-started");
    let end = Instant::now() + Duration::from_secs(4);
    while !marker.exists() {
        assert!(
            Instant::now() < end,
            "own fixture did not enter open-started"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}
#[test]
fn gui_without_wall_timer_still_cancels_on_new_show() {
    let mut cmd = command("url", "ruycast-fixture://hold-sync");
    cmd["timeout"] = json!(0.1);
    let h = host(cmd);
    let gate = Release(h.base.join("workspace-release"));
    show(&h, "nativeopen");
    key(&h, 36, 0, "\r", false);
    wait_open_started(&h);
    std::thread::sleep(Duration::from_millis(1200));
    assert_eq!(
        h.rpc(&json!({"op":"status"}))["result"]["openRequestsRunning"],
        1
    );
    show(&h, "nativeopen");
    done(&h);
    fs::write(&gate.0, "release").unwrap();
    h.wait(|s| s["liveExecutionWorkers"] == 0);
    assert_eq!(
        h.rpc(&json!({"op":"status"}))["result"]["nativeUI"]["visible"],
        true
    );
    assert!(!probe(&h, "read")["screenText"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect::<Vec<_>>()
        .join("\n")
        .contains("Check its outcome"));
}
#[test]
fn new_show_after_sdk_entry_cannot_be_hidden_or_receive_old_failure() {
    let mut cmd = command("url", "ruycast-fixture://hold-sync");
    cmd["timeout"] = json!(1);
    let h = host(cmd);
    let gate = Release(h.base.join("workspace-release"));
    show(&h, "nativeopen");
    key(&h, 36, 0, "\r", false);
    wait_open_started(&h);
    assert_eq!(
        h.rpc(&json!({"op":"status"}))["result"]["openRequestsRunning"],
        1
    );
    show(&h, "nativeopen");
    done(&h);
    fs::write(&gate.0, "release").unwrap();
    h.wait(|s| s["liveExecutionWorkers"] == 0);
    assert_eq!(
        h.rpc(&json!({"op":"status"}))["result"]["nativeUI"]["visible"],
        true
    );
    assert_eq!(rows(&h.profile.join("native-hide.jsonl")).len(), 1);
    assert!(!probe(&h, "read")["screenText"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect::<Vec<_>>()
        .join("\n")
        .contains("Check its outcome"));
}
#[test]
fn discovered_app_is_not_required_to_be_saved_for_usage() {
    let h = host_with_apps(command("app", "dev.fixture.inline"), false, true, None);
    show(&h, "Discovered Native Fixture");
    key(&h, 36, 0, "\r", false);
    done(&h);
    assert_eq!(
        h.cli(&["usage"])["result"]["discovered.dev.fixture.discovered"],
        1
    );
    assert_eq!(rows(&h.profile.join("native-hide.jsonl")).len(), 1);
}
/// System Settings pages are found on the Mac, like apps, and open as links.
#[test]
fn a_system_settings_page_opens_with_return_and_a_click_and_is_logged() {
    let id = "settings.dev.fixture.pane";
    let h = host_with_apps(command("url", "ruycast-fixture://example"), false, true, None);
    for (times, click) in [(1, false), (2, true)] {
        show(&h, "Fixture Pane");
        h.settled(|s| s["nativeUI"]["selectedId"] == id);
        if click {
            h.probe("click", json!({"row":0}));
        } else {
            key(&h, 36, 0, "\r", false);
        }
        done(&h);
        h.settled(|s| s["nativeUI"]["visible"] == false);
        let trace = serde_json::to_string(&rows(&h.base.join("workspace-trace.jsonl"))).unwrap();
        assert_eq!(trace.matches("open-default").count(), times, "{trace}");
        assert!(trace.contains("x-apple.systempreferences:dev.fixture.pane"), "{trace}");
        assert_eq!(h.cli(&["usage"])["result"][id], times);
        let log = h.cli(&["logs", "--command", id])["result"].clone();
        assert!(log.as_array().unwrap().iter().filter(|entry| entry["success"] == true).count() == times, "{log}");
        fs::remove_file(h.base.join("open-started")).unwrap();
    }
}
#[test]
fn url_clipboard_and_literal_path_share_native_admission() {
    let h = host_with_apps(
        command("url", "https://example.invalid/{clipboard}"),
        false,
        false,
        Some("synthetic-Ω"),
    );
    activate(&h);
    let trace = rows(&h.base.join("workspace-trace.jsonl"));
    assert_eq!(
        trace
            .iter()
            .find(|r| r["phase"] == "clipboard-read")
            .unwrap()["mainThread"],
        true
    );
    assert_eq!(rows(&h.profile.join("native-hide.jsonl")).len(), 1);
    fs::remove_file(h.base.join("open-started")).unwrap();
    let path = h.base.join("own literal Ω");
    fs::write(&path, "own").unwrap();
    let mut cfg: Value = serde_json::from_slice(&fs::read(&h.config).unwrap()).unwrap();
    *cfg["commands"].as_array_mut().unwrap().last_mut().unwrap() =
        command("path", path.to_str().unwrap());
    h.replace(&cfg, None);
    h.cli(&["reload"]);
    activate(&h);
    assert_eq!(rows(&h.profile.join("native-hide.jsonl")).len(), 2);
    assert_eq!(h.cli(&["usage"])["result"]["fixture.open"], 2);
}
#[test]
fn copied_text_that_names_a_file_of_the_folder_needs_approval() {
    use std::os::unix::fs::PermissionsExt;
    let mut script = command("script", "/bin/sh");
    script["arguments"] = json!(["{clipboard}"]);
    // The profile of the fixture is `p` in its home folder.
    let h = host_with_apps(script, false, false, Some("~/p/scripts/new.sh"));
    let folder = h.profile.join("scripts");
    assert_eq!(folder, h.base.join("p/scripts"));
    fs::create_dir(&folder).unwrap();
    fs::set_permissions(&folder, fs::Permissions::from_mode(0o700)).unwrap();
    let run = || String::from_utf8(h.cli_output(&["run", "nativeopen"]).stdout).unwrap();
    assert!(!run().contains("scripts approve"), "there is no such file yet");
    fs::write(folder.join("new.sh"), "echo ran\n").unwrap();
    assert!(run().contains("scripts approve"), "{}", run());
}
#[test]
fn new_quicklink_prefill_uses_real_named_main_service_without_execution() {
    for (text, expected, name) in [
        (
            "  https://example.invalid/new  ",
            "https://example.invalid/new",
            "value",
        ),
        ("   ", "https://", "empty"),
    ] {
        let h = host_with_apps(
            command("app", "dev.fixture.inline"),
            false,
            false,
            Some(text),
        );
        show(&h, "not-found-Ω");
        let before = fs::read(&h.config).unwrap();
        action(&h, "New Quicklink");
        view(&h, |v| v["formVisible"] == true);
        let value = h.probe("command-read", json!({}))["value"].clone();
        assert!(value["id"].as_str().unwrap().starts_with("url."));
        assert_eq!(value["target"], expected);
        assert_eq!(
            fs::read_to_string(h.base.join("creation-prefill-read")).unwrap(),
            "own-named-main-thread\n"
        );
        assert_eq!(fs::read(&h.config).unwrap(), before);
        assert!(rows(&h.base.join("workspace-trace.jsonl"))
            .iter()
            .all(|r| !r["phase"].as_str().unwrap().starts_with("open-")));
        assert!(rows(&h.profile.join("native-hide.jsonl")).is_empty());
        assert_eq!(h.cli(&["usage"])["result"], json!({}));
        let screenshot = h.probe("screenshot", json!({}));
        if let Some(out) = std::env::var_os("RUYCAST_NATIVE_EVIDENCE_DIR") {
            let path = std::path::PathBuf::from(out);
            let directory = path.parent().unwrap().join("native-open");
            fs::create_dir_all(&directory).unwrap();
            fs::copy(
                h.profile.join("native-probe.png"),
                directory.join(format!("creation-prefill-{name}.png")),
            )
            .unwrap();
            fs::write(
                directory.join(format!("creation-prefill-{name}.json")),
                serde_json::to_vec_pretty(&screenshot).unwrap(),
            )
            .unwrap();
        }
        probe(&h, "cancel-editor");
        saved(&h);
    }
}
#[test]
fn existing_prompt_input_is_validated_and_executes_without_config_write() {
    let mut cmd = command("app", "dev.fixture.inline");
    cmd["inputPrompt"] = json!("Label");
    let h = host(cmd);
    let before = fs::read(&h.config).unwrap();
    show(&h, "nativeopen");
    key(&h, 36, 0, "\r", false);
    h.settled(|_| true);
    assert_eq!(probe(&h, "read")["runInputInline"], true);
    key(&h, 36, CMD, "\r", false);
    h.settled(|_| true);
    h.probe("run-input-type", json!({"text":"own prompt value"}));
    key(&h, 36, CMD, "\r", false);
    done(&h);
    assert_eq!(fs::read(&h.config).unwrap(), before);
    assert_eq!(rows(&h.profile.join("native-hide.jsonl")).len(), 1);
}
#[test]
fn open_with_uses_exact_hide_before_its_native_callback() {
    let mut cmd = command("url", "https://example.invalid/own");
    cmd["applicationID"] = json!("dev.fixture.inline");
    let h = host(cmd);
    activate(&h);
    assert!(rows(&h.base.join("workspace-trace.jsonl"))
        .iter()
        .any(|r| r["phase"] == "open-with"));
    assert_eq!(rows(&h.profile.join("native-hide.jsonl")).len(), 1);
}
#[test]
fn saved_app_hides_exact_panel_before_sdk_and_records_success() {
    let h = host(command("app", "dev.fixture.inline"));
    activate(&h);
    let hides = rows(&h.profile.join("native-hide.jsonl"));
    assert_eq!(hides.len(), 1);
    assert_eq!(hides[0]["mainThread"], true);
    assert_eq!(hides[0]["afterVisible"], false);
    assert_eq!(probe(&h, "read")["windowShown"], false);
    assert_eq!(
        h.rpc(&json!({"op":"status"}))["result"]["nativeUI"]["visible"],
        false
    );
    assert_eq!(h.cli(&["usage"])["result"]["fixture.open"], 1);
    assert!(rows(&h.base.join("workspace-trace.jsonl"))
        .iter()
        .filter(|r| r["phase"].as_str().unwrap().starts_with("open-"))
        .all(|r| r["mainThread"] == false));
}
