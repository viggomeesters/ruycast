//! Hidden Settings preferences on isolated profiles; no global input.
#![cfg(feature = "test-tools")]
#[allow(dead_code)]
#[path = "support/native_bridge.rs"]
mod native_bridge;
use native_bridge::{
    runtime_host::{default_config, Config},
    Bridge,
};
use ruycast_native::layout_rules;
use serde_json::{json, Value};
use std::{
    fs,
    path::PathBuf,
    thread,
    time::{Duration, Instant},
};

fn host() -> Bridge {
    let mut h = Bridge::new(Config::current(), false);
    let mut cfg = default_config();
    cfg["snippetExpansionEnabled"] = json!(false);
    h.replace(&cfg, None);
    h.start();
    settled(&h, |_| true);
    h.rpc(&json!({"op":"show","mode":"settings"}));
    settled(&h, |_| true);
    h
}
fn settled(h: &Bridge, predicate: impl Fn(&Value) -> bool) -> Value {
    h.wait(|s| {
        s["configurationUpdating"] != true
            && s["managementUI"]["revision"].as_u64().unwrap_or(0) > 0
            && s["managementUI"]["revision"] == s["managementUI"]["appliedRevision"]
            && predicate(s)
    })
}
fn probe_timeout(h: &Bridge, action: &str, fields: Value, timeout: Duration) -> Value {
    let mut request = fields.as_object().unwrap().clone();
    request.insert("op".into(), json!("native.test"));
    request.insert("surface".into(), json!("settings"));
    request.insert("action".into(), json!(action));
    let response = h.rpc_timeout(&Value::Object(request), timeout);
    assert_eq!(response["ok"], true, "{response}");
    response["result"].clone()
}
fn probe(h: &Bridge, action: &str, fields: Value) -> Value {
    probe_timeout(h, action, fields, Duration::from_secs(3))
}
fn nav(h: &Bridge, tab: &str) -> Value {
    probe(h, "library-tab", json!({"tab":tab}));
    settled(h, |_| true);
    probe(h, "settings-read", json!({}))
}
fn wait(h: &Bridge, predicate: impl Fn(&Value) -> bool) -> Value {
    let until = Instant::now() + Duration::from_secs(5);
    loop {
        let remaining = until.saturating_duration_since(Instant::now());
        assert!(
            !remaining.is_zero(),
            "Settings preferences did not reach the expected state: {}",
            probe(h, "settings-read", json!({}))
        );
        let status = h.rpc_timeout(
            &json!({"op":"status"}),
            remaining.min(Duration::from_secs(3)),
        )["result"]
            .clone();
        if status["configurationUpdating"] != true
            && status["managementUI"]["revision"].as_u64().unwrap_or(0) > 0
            && status["managementUI"]["revision"] == status["managementUI"]["appliedRevision"]
        {
            let remaining = until.saturating_duration_since(Instant::now());
            assert!(!remaining.is_zero());
            let value = probe_timeout(
                h,
                "settings-read",
                json!({}),
                remaining.min(Duration::from_secs(3)),
            );
            if predicate(&value) {
                return value;
            }
        }
        thread::sleep(
            Duration::from_millis(20).min(until.saturating_duration_since(Instant::now())),
        );
    }
}
fn capture(h: &Bridge, name: &str) -> Value {
    let value = probe(h, "settings-screenshot", json!({}));
    if let Some(evidence) = std::env::var_os("RUYCAST_NATIVE_EVIDENCE_DIR") {
        let dir = PathBuf::from(evidence);
        fs::create_dir_all(&dir).unwrap();
        fs::copy(
            h.profile.join("native-settings-preferences-probe.png"),
            dir.join(format!("{name}.png")),
        )
        .unwrap();
        fs::write(
            dir.join(format!("{name}.json")),
            serde_json::to_vec_pretty(&value).unwrap(),
        )
        .unwrap();
    }
    value
}
fn button(value: &Value, label: &str) -> usize {
    value["buttons"].as_array().unwrap().iter().position(|b| b["label"] == label).unwrap_or_else(|| panic!("no {label}: {}", value["buttons"]))
}
#[test]
fn every_page_fits_at_each_size_and_theme() {
    let h = host();
    for (index, theme) in [(1, "light"), (2, "dark"), (3, "graphite")] {
        nav(&h, "general");
        probe(&h, "settings-theme", json!({"index":index}));
        wait(&h, |v| v["surface"]["configuration"]["theme"] == theme);
        for tab in ["dashboard", "general", "commands", "snippets", "quicklinks", "clipboard", "advanced"] {
            nav(&h, tab);
            for (width, height) in [(680, 480), (760, 650), (1100, 760)] {
                probe(&h, "dashboard-size", json!({"width":width,"height":height}));
                let action = match tab {
                    "dashboard" => "dashboard-read",
                    "clipboard" => "clipboard-preferences-probe",
                    _ => "settings-read",
                };
                let page = probe(&h, action, json!({}));
                println!("{tab} in {theme} at {width}");
                let (whole, first): (&[&str], &[&str]) = match tab {
                    "dashboard" => (&["Last 7 Days", "Refresh", "Technical Details", "Export Diagnostics…"], &["Last 7 Days", "Refresh"]),
                    "general" => (&["Hotkeys", "Keyboard", "When Nothing Matches", "Search the Web", "Theme", "Lock Screen"], &["Hotkeys"]),
                    "clipboard" => (&["Saved Items", "Excluded Apps", "Save"], &["History", "Saved Items"]),
                    "advanced" => (&["Open Configuration…", "Keep Failures", "Version"], &["Configuration File"]),
                    "commands" => (&[], &["Search commands", "Name", "Enabled", "Finder", "Enable Finder", "Record Hotkey", "Actions"]),
                    _ => (&[], &["Search", "Name", "Add"]),
                };
                if !whole.is_empty() {
                    layout_rules::check(&page["layout"], whole);
                }
                let expected: Vec<_> = ["Dashboard", "General", "Advanced"].iter().chain(first).copied().collect();
                layout_rules::check(&probe(&h, "launcher-layout-read", json!({})), &expected);
                // Reading creates the visible rows, as VoiceOver does.
                probe(&h, "read", json!({}));
                probe(&h, "screenshot", json!({}));
                if let Some(evidence) = std::env::var_os("RUYCAST_NATIVE_EVIDENCE_DIR") {
                    fs::copy(h.profile.join("native-settings-probe.png"), PathBuf::from(evidence).join(format!("page-{tab}-{theme}-{width}.png"))).unwrap();
                }
            }
        }
    }
}
#[test]
fn snippet_expansion_extra_commands_and_log_retention_are_settings() {
    let h = host();
    let value = nav(&h, "general");
    probe(&h, "settings-control", json!({"index":button(&value, "Expand Snippets While Typing")}));
    wait(&h, |v| v["surface"]["configuration"]["snippetExpansionEnabled"] == true && v["surface"]["busy"] == false);
    let has = |config: &Value| config["commands"].as_array().unwrap().iter().any(|c| c["target"] == "lock-screen");
    let before = read_config(&h);
    for on in [true, false] {
        let value = probe(&h, "settings-read", json!({}));
        probe(&h, "settings-control", json!({"index":button(&value, "Lock Screen")}));
        wait(&h, |v| has(&v["surface"]["configuration"]) == on && v["surface"]["busy"] == false);
        assert_eq!(has(&read_config(&h)), on);
    }
    assert_eq!(read_config(&h), before);
    nav(&h, "advanced");
    probe(&h, "settings-theme", json!({"index":2}));
    wait(&h, |v| v["surface"]["failure_days"] == 90);
    assert_eq!(h.rpc(&json!({"op":"logs.retention"}))["result"]["failureDays"], 90);
}
#[test]
fn the_weekly_notice_is_on_and_its_error_text_off_until_that_is_changed() {
    let h = host();
    let original = read_config(&h);
    let page = nav(&h, "advanced");
    let value = |page: &Value, label: &str| page["buttons"][button(page, label)]["value"].clone();
    assert_eq!((value(&page, "Weekly Notice"), value(&page, "Error Text in Notice")), (json!(1), json!(0)));
    assert_eq!(read_config(&h), original, "looking changes nothing");
    let click = |label: &str, key: &str, on: bool| {
        let page = nav(&h, "advanced");
        probe(&h, "settings-control", json!({"index":button(&page, label)}));
        let page = wait(&h, |v| v["surface"]["configuration"][key] == on && v["surface"]["busy"] == false);
        assert_eq!(read_config(&h)[key], on);
        page
    };
    click("Error Text in Notice", "weeklyErrorText", true);
    let off = click("Weekly Notice", "weeklyErrors", false);
    assert!(!off.to_string().contains("Error Text in Notice"), "nothing to choose without the notice");
    let on = click("Weekly Notice", "weeklyErrors", true);
    assert_eq!(value(&on, "Error Text in Notice"), 1);
    let page = probe(&h, "settings-screenshot", json!({}));
    layout_rules::check(&page["layout"], &["Keep Failures", "Weekly Notice", "Error Text in Notice"]);
    capture(&h, "advanced-weekly-notice");
}
#[test]
fn the_notice_about_paused_shortcuts_is_on_until_that_is_changed() {
    let h = host();
    let page = nav(&h, "general");
    assert_eq!(page["buttons"][button(&page, "Paused Shortcuts Notice")]["value"], 1);
    for on in [false, true] {
        let page = nav(&h, "general");
        probe(&h, "settings-control", json!({"index":button(&page, "Paused Shortcuts Notice")}));
        wait(&h, |v| v["surface"]["configuration"]["pausedShortcutsNotice"] == on && v["surface"]["busy"] == false);
        assert_eq!(read_config(&h)["pausedShortcutsNotice"], on);
    }
}
#[test]
fn calculator_and_fallbacks_are_chosen_and_ordered_in_settings() {
    let h = host();
    let mut config = read_config(&h);
    config["commands"].as_array_mut().unwrap().extend([
        json!({"id":"maps","title":"Search Maps","kind":"url","target":"https://example.com/{query}"}),
        json!({"id":"plain","title":"Plain Link","kind":"url","target":"https://example.com/"}),
    ]);
    h.replace(&config, None);
    h.rpc(&json!({"op":"reload"}));
    let click = |label: &str| {
        let value = nav(&h, "general");
        probe(&h, "settings-control", json!({"index":button(&value, label)}));
    };
    let saved = |key: &str, expected: Value| {
        wait(&h, |v| v["surface"]["configuration"][key] == expected && v["surface"]["busy"] == false);
        assert_eq!(read_config(&h)[key], expected);
    };
    click("Answers While You Type");
    saved("calculator", json!(false));
    let value = nav(&h, "general");
    assert!(!value["surface"]["fallbacks"][1].to_string().contains("plain"));
    click("Search the Web");
    saved("fallbacks", json!([]));
    click("Search the Web");
    saved("fallbacks", json!(["quicklink.web-search"]));
    // After Search Files, which the defaults list first.
    probe(&h, "settings-menu", json!({"label":"Add Command","index":2}));
    saved("fallbacks", json!(["quicklink.web-search", "maps"]));
    click("Move Up Search Maps");
    saved("fallbacks", json!(["maps", "quicklink.web-search"]));
    let page = probe(&h, "settings-screenshot", json!({}));
    layout_rules::check(&page["layout"], &["Search Maps", "Move Up", "Search the Web"]);
    capture(&h, "general-fallbacks");
}
#[test]
fn a_change_that_cannot_be_saved_leaves_the_saved_value_and_the_keyboard() {
    let h = host();
    let value = nav(&h, "general");
    let index = button(&value, "Caps Lock as Hyper");
    assert_eq!(probe(&h, "settings-focus", json!({"label":"Caps Lock as Hyper"}))["windowShown"], false);
    let saved = fs::read(&h.config).unwrap();
    fs::write(&h.config, b"{").unwrap();
    probe(&h, "settings-control", json!({"index":index}));
    let failed = wait(&h, |v| v["surface"]["busy"] == false && v["surface"]["message"] != "");
    assert_eq!(failed["buttons"][index]["value"], 0);
    assert_eq!(failed["focused"], "Caps Lock as Hyper");
    probe(&h, "settings-theme", json!({"index":2}));
    thread::sleep(Duration::from_millis(200));
    let failed = wait(&h, |v| v["surface"]["busy"] == false);
    fs::write(&h.config, &saved).unwrap();
    h.rpc(&json!({"op":"reload"}));
    settled(&h, |_| true);
    assert!(failed["text"].as_array().unwrap().contains(&json!("System")), "the theme popup shows the saved theme");
    probe(&h, "settings-control", json!({"index":index}));
    let saved = wait(&h, |v| v["surface"]["busy"] == false && v["surface"]["configuration"]["hyperKeyEnabled"] == true);
    assert_eq!((&saved["buttons"][index]["value"], &saved["focused"]), (&json!(1), &json!("Caps Lock as Hyper")));
}
#[test]
fn command_and_a_digit_open_a_page_and_lists_are_ready_to_search() {
    let h = host();
    for (digit, code, tab, list) in [("2", 19, "general", false), ("3", 20, "commands", true), ("4", 21, "snippets", true), ("6", 22, "clipboard", false), ("5", 23, "quicklinks", true), ("1", 18, "dashboard", false)] {
        probe(&h, "key-event", json!({"code":code,"flags":1 << 20,"chars":digit}));
        settled(&h, |s| s["managementUI"]["tab"] == tab);
        if list {
            assert_eq!(probe(&h, "read", json!({}))["responderSearch"], true, "{tab}");
        }
    }
    probe(&h, "library-tab", json!({"tab":"commands"}));
    settled(&h, |s| s["managementUI"]["tab"] == "commands");
    probe(&h, "library-filter", json!({"filter":"builtin"}));
    settled(&h, |_| true);
    assert_eq!(probe(&h, "read", json!({}))["responderSearch"], true);
}
#[test]
fn clipboard_numbers_are_checked_and_typing_survives_a_new_size() {
    let h = host();
    nav(&h, "clipboard");
    let read = || probe(&h, "clipboard-preferences-probe", json!({}));
    let before = read_config(&h);
    probe(&h, "clipboard-preferences-probe", json!({"operation":"type","text":"1.000","at":3}));
    probe(&h, "dashboard-size", json!({"width":980,"height":680}));
    h.rpc(&json!({"op":"clipboard.pause","paused":true}));
    settled(&h, |_| true);
    let page = read();
    assert_eq!(page["editing"], json!(["Saved Items", 3, 0]));
    assert!(page["text"].as_array().unwrap().contains(&json!("Resume Recording")));
    probe(&h, "clipboard-preferences-probe", json!({"operation":"save"}));
    settled(&h, |_| true);
    let page = read();
    assert!(page["text"].to_string().contains("type a whole number"), "{page}");
    assert_eq!(read_config(&h), before);
    let (frame, area) = (&page["excludedFrame"], &page["excludedBox"]);
    for side in [2, 3] {
        assert!(area[side].as_f64().unwrap() - frame[side].as_f64().unwrap() < 34., "{frame} in {area}");
    }
    layout_rules::check(&probe(&h, "launcher-layout-read", json!({})), &["type a whole number", "Clipboard"]);
    capture_page(&h, "clipboard-message");
}
#[test]
fn a_theme_that_changes_under_an_open_page_colors_all_of_it() {
    let h = host();
    let theme = |name: &str| {
        let mut config = read_config(&h);
        config["theme"] = json!(name);
        h.replace(&config, None);
        h.rpc(&json!({"op":"reload"}));
        settled(&h, |s| s["theme"] == name);
    };
    let picture = || {
        probe(&h, "screenshot", json!({}));
        fs::read(h.profile.join("native-settings-probe.png")).unwrap()
    };
    theme("dark");
    nav(&h, "clipboard");
    let dark = picture();
    theme("graphite");
    let changed = picture();
    capture_page(&h, "clipboard-became-graphite");
    nav(&h, "commands");
    nav(&h, "clipboard");
    assert!(changed != dark, "graphite looks like dark");
    assert!(changed == picture(), "a part kept the old theme");
}
fn capture_page(h: &Bridge, name: &str) {
    probe(h, "screenshot", json!({}));
    if let Some(evidence) = std::env::var_os("RUYCAST_NATIVE_EVIDENCE_DIR") {
        fs::copy(h.profile.join("native-settings-probe.png"), PathBuf::from(evidence).join(format!("{name}.png"))).unwrap();
    }
}
#[test]
fn a_command_switched_off_under_never_used_stays_until_the_filter_is_left() {
    let mut h = Bridge::new(Config::current(), false);
    let mut document = serde_json::to_value(ruycast_native::analytics::Document::new(ruycast_native::activity::now() - 20. * 86_400.)).unwrap();
    document["legacyImported"] = json!(true);
    fs::write(h.profile.join("analytics.json"), serde_json::to_vec(&document).unwrap()).unwrap();
    h.replace(&default_config(), None);
    h.start();
    h.rpc(&json!({"op":"show","mode":"settings"}));
    settled(&h, |s| s["managementUI"]["visible"] == true);
    let rows = || probe(&h, "library-read", json!({}))["rows"].as_array().unwrap().iter().filter(|r| r["group"] == false).cloned().collect::<Vec<_>>();
    probe(&h, "library-filter", json!({"filter":"unused"}));
    settled(&h, |_| true);
    let before = rows();
    assert!(before.iter().any(|r| r["id"] == "app.safari"));
    probe(&h, "library-enable", json!({"id":"app.safari"}));
    h.wait(|_| read_config(&h)["commands"].as_array().unwrap().iter().any(|c| c["id"] == "app.safari" && c["enabled"] == false));
    settled(&h, |_| true);
    let after = rows();
    assert_eq!(after.len(), before.len());
    assert!(after.iter().any(|r| r["id"] == "app.safari" && r["enabled"] == false));
    probe(&h, "library-filter", json!({"filter":"all"}));
    probe(&h, "library-filter", json!({"filter":"unused"}));
    settled(&h, |_| true);
    assert!(!rows().iter().any(|r| r["id"] == "app.safari"));
}
fn read_config(h: &Bridge) -> Value {
    serde_json::from_slice(&fs::read(&h.config).unwrap()).unwrap()
}

#[test]
fn general_actual_controls_write_config_preserve_unknown_fields_and_themes() {
    let h = host();
    let value = nav(&h, "general");
    assert_eq!(value["visible"], true);
    assert!(value["text"]
        .as_array()
        .unwrap()
        .contains(&json!("Open Launcher")));
    let before = read_config(&h);
    assert!(value["buttons"]
        .as_array()
        .unwrap()
        .iter()
        .all(|b| b["role"] == "AXCheckBox" || b["role"] == "AXButton"));
    for (index, key, default) in [
        (0, "hyperKeyEnabled", false),
        (1, "separateCommandKeys", true),
        (2, "menuBarVisible", true),
    ] {
        probe(&h, "settings-control", json!({"index":index}));
        wait(&h, |v| {
            v["surface"]["configuration"]
                .get(key)
                .cloned()
                .unwrap_or(json!(default))
                != before.get(key).cloned().unwrap_or(json!(default))
        });
    }
    for (index, theme) in [(1, "light"), (2, "dark"), (3, "graphite"), (0, "system")] {
        probe(&h, "settings-theme", json!({"index":index}));
        wait(&h, |v| v["surface"]["configuration"]["theme"] == theme);
        for (width, height) in [(680, 480), (980, 680)] {
            probe(&h, "dashboard-size", json!({"width":width,"height":height}));
            capture(&h, &format!("general-{theme}-{width}-{height}"));
        }
    }
    let after = read_config(&h);
    assert_eq!(after["commands"], before["commands"]);
    assert_eq!(after["snippetExpansionEnabled"], false);
    assert_eq!(probe(&h, "read", json!({}))["windowShown"], false);
}
#[test]
fn record_both_shortcuts_local_events_cancel_and_navigation_release() {
    let h = host();
    nav(&h, "general");
    for (index, key, code, chars) in [
        (0, "launcherHotkey", 0, "a"),
        (1, "clipboardHotkey", 11, "b"),
    ] {
        probe(&h, "settings-record", json!({"index":index}));
        let value = wait(&h, |v| v["recording"][index] == true);
        assert!(value["preparing"]
            .as_array()
            .unwrap()
            .iter()
            .all(|v| v == false));
        probe(
            &h,
            "key-event",
            json!({"code":code,"flags":(1<<20)|(1<<19),"chars":chars}),
        );
        wait(&h, |v| {
            v["surface"]["configuration"][key] == format!("alt+cmd+{chars}")
        });
    }
    probe(&h, "settings-record", json!({"index":0}));
    wait(&h, |v| v["recording"][0] == true);
    let before = fs::read(&h.config).unwrap();
    probe(&h, "key-event", json!({"code":53,"flags":0,"chars":""}));
    wait(&h, |v| {
        v["recording"]
            .as_array()
            .unwrap()
            .iter()
            .all(|x| x == false)
    });
    assert_eq!(fs::read(&h.config).unwrap(), before);
    probe(&h, "settings-record", json!({"index":1}));
    wait(&h, |v| v["recording"][1] == true);
    nav(&h, "commands");
    assert!(probe(&h, "settings-read", json!({}))["recording"]
        .as_array()
        .unwrap()
        .iter()
        .all(|x| x == false));
    nav(&h, "general");
    probe(&h, "settings-retain", json!({"index":0}));
    let before = fs::read(&h.config).unwrap();
    probe(&h, "window-close", json!({}));
    settled(&h, |s| s["managementUI"]["visible"] == false);
    h.rpc(&json!({"op":"show","mode":"settings"}));
    settled(&h, |_| true);
    nav(&h, "general");
    probe(&h, "settings-stale", json!({}));
    settled(&h, |_| true);
    assert_eq!(fs::read(&h.config).unwrap(), before);
}
#[test]
fn advanced_reload_open_permissions_and_fake_folder_cancel_stale_guard() {
    let h = host();
    let value = nav(&h, "advanced");
    let version = h.rpc(&json!({"op":"status"}))["result"]["version"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(value["text"]
        .as_array()
        .unwrap()
        .contains(&json!(format!("Ruycast {version}"))));
    probe(&h, "dashboard-size", json!({"width":680,"height":480}));
    capture(&h, "advanced-680-480");
    probe(&h, "settings-control", json!({"index":0}));
    let value = wait(&h, |v| !v["opened"].as_array().unwrap().is_empty());
    assert_eq!(
        value["opened"].as_array().unwrap().last().unwrap(),
        &json!(h.config.to_str().unwrap())
    );
    probe(&h, "settings-control", json!({"index":3}));
    let value = wait(&h, |v| v["opened"].as_array().unwrap().len() == 2);
    assert!(value["opened"]
        .as_array()
        .unwrap()
        .last()
        .unwrap()
        .as_str()
        .unwrap()
        .contains("Privacy_Accessibility"));
    probe(&h, "settings-control", json!({"index":2}));
    settled(&h, |_| true);
    assert_eq!(
        probe(&h, "settings-read", json!({}))["surface"]["busy"],
        false
    );
    probe(&h, "settings-control", json!({"index":1}));
    let value = probe(&h, "settings-read", json!({}));
    assert_eq!(value["fixtureDialog"], true);
    assert_eq!(
        probe(
            &h,
            "settings-folder-complete",
            json!({"serial":value["dialogSerial"],"accepted":false})
        )["accepted"],
        true
    );
    probe(&h, "settings-control", json!({"index":1}));
    let value = probe(&h, "settings-read", json!({}));
    nav(&h, "commands");
    nav(&h, "advanced");
    let target = h.base.join("moved");
    fs::create_dir(&target).unwrap();
    assert_eq!(
        probe(
            &h,
            "settings-folder-complete",
            json!({"serial":value["dialogSerial"],"accepted":true,"path":target})
        )["accepted"],
        false
    );
    assert!(!target.join("config.json").exists());
    probe(&h, "settings-control", json!({"index":1}));
    let value = probe(&h, "settings-read", json!({}));
    assert_eq!(
        probe(
            &h,
            "settings-folder-complete",
            json!({"serial":value["dialogSerial"],"accepted":true,"path":target})
        )["accepted"],
        true
    );
    wait(&h, |v| {
        v["surface"]["directory"] == target.to_str().unwrap()
    });
    assert!(target.join("config.json").exists());
    assert!(h.config.exists());
}
#[test]
fn the_script_folder_can_be_seen_opened_changed_and_reset() {
    let h = host();
    let before = read_config(&h);
    let press = |label: &str| {
        let value = nav(&h, "advanced");
        probe(&h, "settings-control", json!({"index":button(&value, label)}));
    };
    let standard = h.config.with_file_name("scripts");
    let value = nav(&h, "advanced");
    assert!(value["text"].as_array().unwrap().contains(&json!(standard)) && !value["buttons"].to_string().contains("Use Default"));
    press("Open Script Folder");
    let value = wait(&h, |v| !v["opened"].as_array().unwrap().is_empty());
    assert_eq!(value["opened"], json!([standard]));
    press("Choose Script Folder…");
    let folder = h.base.join("own scripts");
    fs::create_dir(&folder).unwrap();
    let serial = probe(&h, "settings-read", json!({}))["dialogSerial"].clone();
    probe(&h, "settings-folder-complete", json!({"serial":serial,"accepted":true,"path":folder}));
    wait(&h, |v| v["surface"]["busy"] == false && v["surface"]["configuration"]["scriptFolder"] == json!(folder));
    assert_eq!(read_config(&h)["scriptFolder"], json!(folder));
    let page = probe(&h, "settings-screenshot", json!({}));
    layout_rules::check(&page["layout"], &["Script Folder", "Use Default"]);
    capture(&h, "advanced-scripts");
    press("Use Default");
    wait(&h, |v| v["surface"]["busy"] == false && v["surface"]["configuration"]["scriptFolder"].is_null());
    assert_eq!(read_config(&h), before);
}
#[test]
fn finding_text_in_images_has_a_switch() {
    let h = host();
    nav(&h, "clipboard");
    let before = read_config(&h);
    let save = |on: bool| {
        probe(&h, "clipboard-preferences-save", json!({"recognizeText":on}));
        settled(&h, |_| true);
    };
    let page = probe(&h, "clipboard-preferences-probe", json!({}));
    assert!(page["accessibility"].as_array().unwrap().contains(&json!("Find Text in Images")), "{page}");
    save(true);
    assert_eq!(read_config(&h), before, "on is what an absent setting means");
    save(false);
    assert_eq!(read_config(&h)["clipboard"]["recognizeText"], false);
    save(true);
    assert_eq!(read_config(&h)["clipboard"]["recognizeText"], true);
}
#[test]
fn joining_copies_is_off_until_it_is_switched_on() {
    let h = host();
    nav(&h, "clipboard");
    let before = read_config(&h);
    let save = |on: bool| {
        probe(&h, "clipboard-preferences-save", json!({"joinCopies":on}));
        settled(&h, |_| true);
    };
    let page = probe(&h, "clipboard-preferences-probe", json!({}));
    assert!(page["accessibility"].as_array().unwrap().contains(&json!("Join Copies")), "{page}");
    layout_rules::check(&page["layout"], &["Join Copies"]);
    save(false);
    assert_eq!(read_config(&h), before, "off is what an absent setting means");
    save(true);
    assert_eq!(read_config(&h)["clipboard"]["joinCopies"], true);
    save(false);
    assert_eq!(read_config(&h)["clipboard"]["joinCopies"], false);
}
#[test]
fn menu_health_discards_stale_work_and_respects_permission_revoke() {
    let h = host();
    let menu_wait = |predicate: &dyn Fn(&Value) -> bool| {
        let until = Instant::now() + Duration::from_secs(5);
        loop {
            let value = h.probe("menu-bar-read", json!({}));
            if predicate(&value) { break value; }
            assert!(Instant::now() < until, "menu health did not settle: {value}");
            thread::sleep(Duration::from_millis(10));
        }
    };
    let shown = |v: &Value, state: &str, neutral: bool| {
        assert_eq!(v["presentation"]["state"], state, "rendered menu state: {v}");
        assert_eq!(v["presentation"]["neutralIcon"], neutral, "rendered icon: {v}");
    };
    h.probe("menu-health-fixture-enable", json!({}));
    let first = menu_wait(&|v| v["fixtureStarts"] == 1 && v["checking"] == true);
    assert_eq!(first["nativeRegistrations"], 0);
    shown(&first, "checking", true);
    assert_eq!(first["presentation"]["accessibilityLabel"], "Ruycast, checking");
    assert_eq!(first["presentation"]["toolTip"], "Ruycast · Checking…");
    let calls_before = first["fixtureCalls"].clone();
    h.probe("menu-health-fixture-pump", json!({}));
    assert_eq!(h.probe("menu-bar-read", json!({}))["fixtureCalls"], calls_before);
    h.probe("menu-health-fixture-change", json!({"event":true}));
    h.probe("menu-health-fixture-change", json!({"ax":false}));
    let denied = h.probe("menu-bar-read", json!({}));
    assert_eq!(denied["checking"], false);
    assert_eq!(denied["state"]["healthy"], false);
    shown(&denied, "needsAttention", false);
    let input_before = denied["fixtureCalls"][1].as_u64().unwrap();
    h.probe("menu-health-fixture-change", json!({"event":true}));
    let denied_again = h.probe("menu-bar-read", json!({}));
    assert_eq!(denied_again["fixtureCalls"][1], input_before);
    h.probe("menu-health-fixture-change", json!({"release":true,"answer":true}));
    let released = menu_wait(&|v| v["fixtureBusy"] == false);
    assert_eq!(released["fixtureStarts"], 1, "revoked permission started a replacement");
    h.probe("menu-health-fixture-change", json!({"ax":true}));
    let second = menu_wait(&|v| v["fixtureStarts"] == 2 && v["checking"] == true);
    assert_eq!(second["nativeRegistrations"], 0);
    shown(&second, "checking", true);
    h.probe("menu-health-fixture-change", json!({"hold":true,"release":true,"answer":true}));
    menu_wait(&|v| v["fixtureCompleted"] == 2);
    h.probe("menu-health-fixture-change", json!({"event":true}));
    h.probe("menu-health-fixture-change", json!({"hold":false}));
    let latest = menu_wait(&|v| v["fixtureStarts"] == 3 && v["checking"] == true);
    assert_eq!(latest["state"]["healthy"], false, "stale healthy reply was adopted");
    shown(&latest, "checking", true);
    h.probe("menu-health-fixture-change", json!({"release":true,"answer":true}));
    let done = menu_wait(&|v| v["fixtureBusy"] == false && v["checking"] == false);
    assert_eq!(done["state"]["healthy"], true);
    assert_eq!(done["fixtureStarts"], 3);
    shown(&done, "running", true);
    assert_eq!(done["presentation"]["accessibilityLabel"], "Ruycast, running");
    // A competing app appearing must surface as needing attention, not as a
    // lingering neutral checking state.
    h.probe("menu-health-fixture-change", json!({"event":true}));
    shown(&menu_wait(&|v| v["fixtureStarts"] == 4 && v["checking"] == true), "checking", true);
    h.probe("menu-health-fixture-change", json!({"release":true,"answer":false}));
    let conflict = menu_wait(&|v| v["fixtureBusy"] == false && v["checking"] == false);
    assert_eq!(conflict["state"]["healthy"], false);
    shown(&conflict, "needsAttention", false);
    assert_eq!(conflict["presentation"]["accessibilityLabel"], "Ruycast, needs attention");
    h.probe("menu-health-fixture-change", json!({"event":true}));
    let pending_conflict = menu_wait(&|v| v["fixtureStarts"] == 5);
    shown(&pending_conflict, "needsAttention", false);
    h.probe("menu-health-fixture-change", json!({"release":true,"answer":true}));
    shown(&menu_wait(&|v| v["fixtureBusy"] == false && v["state"]["healthy"] == true), "running", true);
    h.probe("menu-health-fixture-change", json!({"event":true}));
    menu_wait(&|v| v["fixtureStarts"] == 6);
    h.probe("menu-health-fixture-change", json!({"release":true,"answer":false}));
    shown(&menu_wait(&|v| v["fixtureBusy"] == false && v["checking"] == false), "needsAttention", false);
    h.probe("menu-health-fixture-change", json!({"event":true}));
    menu_wait(&|v| v["fixtureStarts"] == 7);
    h.probe("menu-health-fixture-change", json!({"visible":false}));
    h.probe("menu-health-fixture-change", json!({"release":true,"answer":true}));
    let hidden = menu_wait(&|v| v["fixtureBusy"] == false && v["state"]["visible"] == false);
    assert_eq!(hidden["fixtureStarts"], 7);
    assert!(hidden["presentation"].is_null(), "hidden menu kept a presentation: {hidden}");
    h.probe("menu-health-fixture-change", json!({"visible":true}));
    shown(&menu_wait(&|v| v["fixtureStarts"] == 8), "needsAttention", false);
    h.probe("menu-health-fixture-change", json!({"event":true}));
    h.probe("menu-health-fixture-change", json!({"input":false}));
    let input_denied = h.probe("menu-bar-read", json!({}));
    assert_eq!(input_denied["state"]["healthy"], false);
    assert_eq!(input_denied["checking"], false);
    shown(&input_denied, "needsAttention", false);
    h.probe("menu-health-fixture-change", json!({"release":true,"answer":true}));
    let input_denied = menu_wait(&|v| v["fixtureBusy"] == false);
    assert_eq!(input_denied["fixtureStarts"], 8, "revoked Input Monitoring started a replacement");
    shown(&input_denied, "needsAttention", false);
    h.probe("menu-health-fixture-change", json!({"input":true}));
    menu_wait(&|v| v["fixtureStarts"] == 9);
    h.probe("menu-health-fixture-stop", json!({}));
    let stopped = h.probe("menu-bar-read", json!({}));
    h.probe("menu-health-fixture-change", json!({"event":true,"release":true,"answer":true}));
    menu_wait(&|v| v["fixtureCompleted"] == 9);
    let after_stop = h.probe("menu-bar-read", json!({}));
    assert_eq!(after_stop["state"], stopped["state"]);
    assert_eq!(after_stop["fixtureStarts"], stopped["fixtureStarts"]);
    assert_eq!(after_stop["presentation"], stopped["presentation"]);
    assert_eq!(after_stop["nativeRegistrations"], 0);
}

#[test]
fn menu_bar_hidden_substitution_live_visibility_and_retired_callbacks() {
    let h = host();
    let menu = h.probe("menu-bar-read", json!({}));
    assert_eq!(menu["hiddenSubstitution"], true);
    assert_eq!(menu["nativeRegistrations"], 0);
    assert_eq!(menu["items"], json!(["Open Launcher", "Settings…", "Quit"]));
    h.probe("menu-bar-retain", json!({}));
    nav(&h, "general");
    probe(&h, "settings-control", json!({"index":2}));
    wait(&h, |v| {
        v["surface"]["configuration"]["menuBarVisible"] == false
    });
    probe(&h, "window-close", json!({}));
    settled(&h, |_| true);
    h.probe("menu-bar-stale", json!({}));
    settled(&h, |_| true);
    assert_eq!(
        h.rpc(&json!({"op":"status"}))["result"]["nativeUI"]["visible"],
        false
    );
    h.rpc(&json!({"op":"show","mode":"settings"}));
    settled(&h, |_| true);
    nav(&h, "general");
    probe(&h, "settings-control", json!({"index":2}));
    wait(&h, |v| {
        v["surface"]["configuration"]["menuBarVisible"] == true
    });
    h.probe("menu-bar-click", json!({"index":0}));
    h.wait(|s| s["nativeUI"]["visible"] == true);
    assert_eq!(h.probe("read", json!({}))["windowShown"], false);
    h.probe("menu-bar-click", json!({"index":1}));
    settled(&h, |_| true);
    assert_eq!(
        h.rpc(&json!({"op":"status"}))["result"]["managementUI"]["visible"],
        true
    );
}
