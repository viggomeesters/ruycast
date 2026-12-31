//! Original sixteen native Actions cases using shared owned Rust fixtures.
#![cfg(feature = "test-tools")]
#[allow(dead_code)]
#[path = "support/native_actions.rs"]
mod native_actions;
use native_actions::*;
use native_bridge::{runtime_host::{default_config, Config}, Bridge};
use serde_json::{json, Value};
use std::{fs, os::fd::AsRawFd};
fn p(h: &Bridge, action: &str, fields: Value) -> Value {
    h.probe(action, fields)
}
fn k(h: &Bridge, code: u32, flags: u64, chars: &str) -> Value {
    key(h, code, flags, chars, false)
}
fn cancel(h: &Bridge) {
    probe(h, "cancel-editor");
    saved(h);
}
fn lower_contains(v: &Value, expected: &str) -> bool {
    v["screenText"]
        .as_array()
        .unwrap()
        .iter()
        .any(|s| s.as_str().unwrap().to_lowercase().contains(expected))
}

#[test]
fn actions_keyboard_badges_and_escape_keeps_palette() {
    let h = host();
    show(&h, "finder");
    let original_config=fs::read(&h.config).unwrap();
    let original_logs=h.rpc(&json!({"op":"logs"}))["result"].clone();
    let assert_search_focus=|| {
        let text=probe(&h,"run-inline-read");
        assert_eq!(text["focused"],true);
        assert_eq!(text["text"],"finder");
        assert_eq!(text["query"],"finder");
        let current=probe(&h,"read");
        assert_eq!(current["selectedId"],"app.finder");
        assert_eq!(current["input"],"finder");
        assert_eq!(current["windowShown"],false);
    };
    assert_search_focus();
    assert_eq!(k(&h,40,CMD,"k")["keyEventHandled"],true);
    let value = view(&h, |v| v["actionsVisible"] == true);
    assert_eq!(value["selectedId"],"app.finder");
    assert_eq!(value["input"],"finder");
    assert_eq!(value["formVisible"],false);
    assert_eq!(value["windowShown"],false);
    for (label, badge) in [("Set Alias…", "⌥"), ("Set Hotkey…", "⇧")] {
        let index = value["actionLabels"].as_array().unwrap().iter().position(|v| v == label).unwrap();
        assert!(value["actionShortcuts"][index].as_str().unwrap().contains(badge));
    }
    h.capture("actions-menu");
    k(&h, 53, 0, "");
    view(&h, |v| v["actionsVisible"] == false);
    assert_eq!(
        h.rpc(&json!({"op":"status"}))["result"]["nativeUI"]["visible"],
        true
    );
    assert_search_focus();
    key(&h, 43, CMD | OPT, ",", true);
    assert_eq!(probe(&h, "read")["formVisible"], false);
    assert_search_focus();
    let binding=alias(&h);
    assert_eq!(binding["keyEventHandled"],true);
    assert_eq!(binding["editorId"],"app.finder");
    assert_eq!(binding["input"],"finder");
    assert_eq!(binding["modelQuery"],"finder");
    assert_eq!(binding["windowShown"],false);
    k(&h, 53, 0, "");
    saved(&h);
    k(&h, 40, CMD, "k");
    let menu = view(&h, |v| v["actionsVisible"] == true);
    let alias_row = menu["actionLabels"].as_array().unwrap().iter().position(|v| v == "Set Alias…").unwrap();
    for _ in 0..alias_row { k(&h, 125, 0, ""); }
    k(&h, 36, 0, "");
    view(&h, |v| {
        v["formVisible"] == true && text_contains(v, "Alias")
    });
    k(&h, 53, 0, "");
    saved(&h);
    assert_search_focus();
    assert_eq!(fs::read(&h.config).unwrap(),original_config);
    assert_eq!(h.rpc(&json!({"op":"logs"}))["result"],original_logs);
}
#[test]
fn alias_save_clear_and_cli_resolution() {
    let mut h = Bridge::new(Config::current(), false);
    let mut config = default_config();
    let finder = config["commands"].as_array_mut().unwrap().iter_mut()
        .find(|command| command["id"] == "app.finder").unwrap();
    finder["hotkey"] = json!("shift+right-cmd+n");
    h.replace(&config, None);
    h.start();
    h.settled(|_| true);
    show(&h, "finder");
    let original = command(&h, "app.finder");
    assert_eq!(original["hotkey"], "shift+right-cmd+n");
    assert_eq!(alias(&h)["aliasValue"], "finder");
    k(&h, 0, CMD, "a");
    p(&h, "alias-type", json!({"text":"myfinder, büro"}));
    assert_eq!(probe(&h, "read")["aliasValue"], "myfinder, büro");
    h.capture("alias-edit");
    k(&h, 36, 0, "\r");
    saved(&h);
    let mut expected = original;
    expected["aliases"] = json!(["myfinder", "büro"]);
    assert_eq!(command(&h, "app.finder"), expected);
    assert_eq!(h.cli(&["search", "büro"])["result"][0]["id"], "app.finder");
    alias(&h);
    p(&h, "alias-input", json!({"text":""}));
    k(&h, 36, CMD, "\r");
    saved(&h);
    expected["aliases"] = json!([]);
    assert_eq!(command(&h, "app.finder"), expected);
}
#[test]
fn alias_conflict_keeps_draft_and_allows_repair() {
    let h = host();
    show(&h, "finder");
    alias(&h);
    let before = fs::read(&h.config).unwrap();
    p(&h, "alias-input", json!({"text":"SAFARI"}));
    probe(&h, "save-editor");
    let value = view(&h, |v| lower_contains(v, "duplicate"));
    assert_eq!(value["aliasValue"], "SAFARI");
    assert_eq!(fs::read(&h.config).unwrap(), before);
    h.capture("alias-conflict");
    p(&h, "alias-type", json!({"text":"x"}));
    assert!(probe(&h, "read")["aliasValue"]
        .as_str()
        .unwrap()
        .contains('x'));
    p(&h, "alias-input", json!({"text":"repairedfinder"}));
    probe(&h, "save-editor");
    saved(&h);
    assert_eq!(
        command(&h, "app.finder")["aliases"],
        json!(["repairedfinder"])
    );
}
#[test]
fn failed_async_save_restores_native_field_focus_and_undo() {
    let h = host();
    show(&h, "finder");
    alias(&h);
    let before = fs::read(&h.config).unwrap();
    p(&h, "alias-input", json!({"text":""}));
    p(&h, "alias-type", json!({"text":"SAFARI"}));
    assert_eq!(probe(&h, "alias-undo-state")["canUndo"], true);
    probe(&h, "save-editor");
    view(&h, |v| {
        v["saveEnabled"] == true && lower_contains(v, "duplicate")
    });
    assert_eq!(fs::read(&h.config).unwrap(), before);
    assert_eq!(probe(&h, "alias-undo-state")["canUndo"], true);
    k(&h, 6, CMD, "z");
    assert_ne!(probe(&h, "read")["aliasValue"], "SAFARI");
    k(&h, 6, CMD | SHIFT, "z");
    assert_eq!(probe(&h, "read")["aliasValue"], "SAFARI");
}
#[test]
fn other_external_fields_merge_but_same_alias_change_conflicts() {
    let h = host();
    show(&h, "finder");
    alias(&h);
    let mut value = config(&h);
    value["clipboard"]["limit"] = json!(77);
    value["commands"][0]["title"] = json!("Externally renamed Finder");
    value["commands"][1]["title"] = json!("Other title");
    h.replace(&value, None);
    p(&h, "alias-input", json!({"text":"mine"}));
    probe(&h, "save-editor");
    saved(&h);
    let mut current = config(&h);
    assert_eq!(current["clipboard"]["limit"], 77);
    assert_eq!(current["commands"][0]["title"], "Externally renamed Finder");
    assert_eq!(current["commands"][1]["title"], "Other title");
    alias(&h);
    current["commands"][0]["aliases"] = json!(["outside"]);
    h.replace(&current, None);
    let before = fs::read(&h.config).unwrap();
    p(&h, "alias-input", json!({"text":"draft"}));
    probe(&h, "save-editor");
    view(&h, |v| text_contains(v, "changed elsewhere"));
    assert_eq!(fs::read(&h.config).unwrap(), before);
    assert_eq!(probe(&h, "read")["aliasValue"], "draft");
}
#[test]
fn deleted_item_and_invalid_schema_are_not_overwritten() {
    let h = host();
    show(&h, "finder");
    alias(&h);
    let mut value = config(&h);
    value["commands"]
        .as_array_mut()
        .unwrap()
        .retain(|c| c["id"] != "app.finder");
    h.replace(&value, None);
    let before = fs::read(&h.config).unwrap();
    p(&h, "alias-input", json!({"text":"mine"}));
    probe(&h, "save-editor");
    view(&h, |v| text_contains(v, "removed"));
    assert_eq!(fs::read(&h.config).unwrap(), before);
    cancel(&h);
    h.replace(&default_config(), None);
    assert_eq!(h.rpc(&json!({"op":"reload"}))["ok"], true);
    show(&h, "finder");
    alias(&h);
    let mut value = default_config();
    value["commands"][0]["unknownField"] = json!("PRIVATE-SENTINEL");
    h.replace(&value, None);
    let before = fs::read(&h.config).unwrap();
    p(&h, "alias-input", json!({"text":"mine"}));
    probe(&h, "save-editor");
    view(&h, |v| text_contains(v, "unknown field"));
    assert_eq!(fs::read(&h.config).unwrap(), before);
    assert!(!probe(&h, "read").to_string().contains("PRIVATE-SENTINEL"));
}
#[test]
fn hotkey_sides_hyper_delete_and_repeat() {
    let h = host();
    show(&h, "finder");
    let mut value = config(&h);
    value["separateCommandKeys"] = json!(true);
    h.replace(&value, None);
    h.settled(|s| s["separateCommandKeys"] == true);
    hotkey(&h);
    let before = fs::read(&h.config).unwrap();
    key(&h, 43, CMD | SHIFT, ",", true);
    assert_eq!(fs::read(&h.config).unwrap(), before);
    h.capture("hotkey-recording");
    k(&h, 45, CMD | SHIFT | 0x10, "different layout");
    saved(&h);
    assert_eq!(command(&h, "app.finder")["hotkey"], "shift+right-cmd+n");
    for (flags, expected) in [
        (CMD | 0x8, "left-cmd+n"),
        (CMD | CTRL | SHIFT | OPT | 0x10, "ctrl+alt+shift+cmd+n"),
    ] {
        hotkey(&h);
        k(&h, 45, flags, "n");
        saved(&h);
        assert_eq!(command(&h, "app.finder")["hotkey"], expected);
    }
    hotkey(&h);
    k(&h, 51, 0, "");
    saved(&h);
    assert!(command(&h, "app.finder").get("hotkey").is_none());
    hotkey(&h);
    k(&h, 9, CMD, "v");
    saved(&h);
    assert_eq!(command(&h, "app.finder")["hotkey"], "cmd+v");
    for (code, chars, expected) in [(0, "a", "cmd+a"), (6, "z", "cmd+z")] {
        hotkey(&h);
        let before=probe(&h,"recorder-priority-prepare");
        assert_eq!(before["textFocusedBefore"],true);
        assert_eq!(before["recorderFocusedAfter"],true);
        assert_eq!(before["text"],"Recorder text Ω");
        assert_eq!(before["selection"],json!([2,3]));
        assert_eq!(before["canUndo"],true);
        view(&h,|v|v["recording"]==true);
        let focused=probe(&h,"recorder-priority-read");
        assert_eq!(focused["recorderFocused"],true);
        assert_eq!(focused["textFocused"],false);
        k(&h,code,CMD,chars);
        saved(&h);
        assert_eq!(command(&h,"app.finder")["hotkey"],expected);
        let after=probe(&h,"recorder-priority-release");
        for field in ["text","selection"] {
            assert_eq!(after[field],before[field],"{expected} changed the old responder's {field}");
        }
        assert_eq!(after["textFocused"],false);
    }
}
#[test]
fn hotkey_conflict_and_solo_modifiers() {
    let h = host();
    show(&h, "finder");
    hotkey(&h);
    let before = fs::read(&h.config).unwrap();
    k(&h, 9, CTRL | OPT, "v");
    view(&h, |v| text_contains(v, "opens Clipboard History."));
    assert_eq!(fs::read(&h.config).unwrap(), before);
    assert_eq!(probe(&h, "read")["recording"], false);
    h.capture("hotkey-conflict");
    for (code, flags, expected) in [
        (59, CTRL, "ctrl+left-control"),
        (58, OPT, "alt+left-option"),
    ] {
        if probe(&h, "read")["formVisible"] != true {
            hotkey(&h);
        } else {
            probe(&h, "record");
            view(&h, |v| v["recording"] == true);
        }
        p(&h, "flags-event", json!({"code":code,"flags":flags}));
        p(&h, "flags-event", json!({"code":code,"flags":0}));
        saved(&h);
        assert_eq!(command(&h, "app.finder")["hotkey"], expected);
    }
}
#[test]
fn two_quick_taps_record_a_double_tap() {
    let h = host();
    show(&h, "finder");
    hotkey(&h);
    for flags in [CTRL, 0, CTRL, 0] {
        p(&h, "flags-event", json!({"code":59,"flags":flags}));
    }
    saved(&h);
    assert_eq!(command(&h, "app.finder")["hotkey"], "double:ctrl");
    // Escape during the wait for a second tap leaves everything as it was.
    hotkey(&h);
    let before = fs::read(&h.config).unwrap();
    for flags in [CTRL, 0] {
        p(&h, "flags-event", json!({"code":59,"flags":flags}));
    }
    cancel(&h);
    std::thread::sleep(std::time::Duration::from_millis(600));
    assert_eq!(fs::read(&h.config).unwrap(), before);
}
#[test]
fn recorder_stops_on_window_app_resign_unfocus_hide_and_cancel() {
    let h = host();
    show(&h, "finder");
    for event in ["resign-window", "resign-app", "unfocus"] {
        hotkey(&h);
        let before = fs::read(&h.config).unwrap();
        probe(&h, event);
        assert_eq!(probe(&h, "read")["recording"], false);
        p(&h, "flags-event", json!({"code":59,"flags":CTRL}));
        p(&h, "flags-event", json!({"code":59,"flags":0}));
        assert_eq!(fs::read(&h.config).unwrap(), before);
        cancel(&h);
    }
    hotkey(&h);
    let before = fs::read(&h.config).unwrap();
    probe(&h, "hide-palette");
    h.settled(|s| s["nativeUI"]["visible"] == false);
    assert_eq!(probe(&h, "read")["recording"], false);
    probe(&h, "record");
    assert_eq!(probe(&h, "read")["recording"], false);
    assert_eq!(fs::read(&h.config).unwrap(), before);
}
#[test]
fn alias_native_composition_does_not_save_or_cancel() {
    let h = host();
    show(&h, "finder");
    alias(&h);
    let before = fs::read(&h.config).unwrap();
    let token = probe(&h, "read")["editorToken"].clone();
    probe(&h, "alias-ime");
    assert_eq!(probe(&h, "read")["editorToken"], token);
    assert_eq!(fs::read(&h.config).unwrap(), before);
    cancel(&h);
}
#[test]
fn the_same_refusal_is_shown_after_every_attempt_and_goes_while_typing() {
    let h = host();
    show(&h, "finder");
    alias(&h);
    h.probe("alias-type", json!({"text":"safari"}));
    for _ in 0..2 {
        probe(&h, "save-editor");
        let refused = view(&h, |v| text_contains(v, "Duplicate alias") && text_contains(v, "Check the marked field"));
        assert_eq!(refused["formVisible"], true);
        let focus = h.probe("form-focus", json!({}));
        assert!(focus["help"].as_str().unwrap().contains("Duplicate alias") && focus["announced"].as_str().unwrap().contains("Duplicate alias"), "{focus}");
        h.probe("alias-type", json!({"text":"x"}));
        view(&h, |v| !text_contains(v, "Duplicate alias") && !text_contains(v, "Check the marked field"));
        h.probe("alias-input", json!({"text":"safari"}));
    }
    h.probe("alias-input", json!({"text":"one, One"}));
    probe(&h, "save-editor");
    view(&h, |v| text_contains(v, "it is in this list twice"));
    cancel(&h);
}
#[test]
fn return_does_what_the_focused_button_says() {
    let h = host();
    let known = |id: &str| config(&h)["commands"].as_array().unwrap().iter().any(|c| c["id"] == id);
    let ask = || {
        show(&h, "finder");
        action(&h, "Remove");
        view(&h, |v| v["formVisible"] == true && text_contains(v, "“Finder”"));
    };
    for button in ["Cancel", "Back"] {
        ask();
        assert_eq!(h.probe("form-focus", json!({"name":button}))["focused"], button);
        key(&h, 36, 0, "\r", false);
        saved(&h);
        assert!(known("app.finder"), "Return on {button} removed the command");
    }
    ask();
    assert_eq!(h.probe("form-focus", json!({}))["focused"], "Remove");
    key(&h, 36, 0, "\r", false);
    saved(&h);
    assert!(!known("app.finder"));
}
#[test]
fn a_question_shows_the_whole_name_and_nothing_hidden_in_it() {
    let h = host();
    let name = format!("Tidy \u{202e}gnp.exe\u{202c} {} end", "a very long name ".repeat(9));
    let mut cfg = config(&h);
    cfg["commands"].as_array_mut().unwrap().push(json!({"id":"own.long","title":name,"kind":"path","target":"/tmp","aliases":["ownlong"]}));
    h.replace(&cfg, None);
    assert_eq!(h.rpc(&json!({"op":"reload"}))["ok"], true);
    show(&h, "ownlong");
    action(&h, "Remove");
    let asked = view(&h, |v| v["formVisible"] == true && text_contains(v, "Undo brings it back"));
    let text = asked["screenText"].to_string();
    assert!(text.contains("Tidy gnp.exe a very long name") && text.contains("name end”") && !text.contains('\u{202e}'), "{text}");
    h.settled(|_| true);
    ruycast_native::layout_rules::check(&h.probe("launcher-layout-read", json!({})), &["name end”", "Undo brings it back", "Cancel", "Remove"]);
    cancel(&h);
}
#[test]
fn remove_confirmation_cancel_then_commit_and_disable() {
    let h = host();
    show(&h, "finder");
    action(&h, "Remove");
    view(&h, |v| v["formVisible"] == true);
    let before = fs::read(&h.config).unwrap();
    h.capture("remove-confirmation");
    cancel(&h);
    assert_eq!(fs::read(&h.config).unwrap(), before);
    action(&h, "Remove");
    view(&h, |v| v["formVisible"] == true);
    probe(&h, "save-editor");
    saved(&h);
    assert!(!config(&h)["commands"]
        .as_array()
        .unwrap()
        .iter()
        .any(|c| c["id"] == "app.finder"));
    show(&h, "safari");
    action(&h, "Disable");
    view(&h, |v| v["actionsVisible"] == false);
    h.settled(|s| s["configurationUpdating"] == false);
    assert_eq!(command(&h, "app.safari")["enabled"], false);
    assert!(!h.cli(&["search", "safari"])["result"]
        .as_array()
        .unwrap()
        .iter()
        .any(|c| c["id"] == "app.safari"));
}
#[test]
fn visible_selection_is_bound_and_unseen_selection_is_refused() {
    let mut h = Bridge::new(Config::current(), false);
    let mut fixture = default_config();
    fixture["commands"].as_array_mut().unwrap().retain(|command| {
        command["id"] == "app.finder" || command["id"] == "app.safari"
    });
    fixture["commands"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|command| command["id"] == "app.finder")
        .unwrap()["title"] = json!("Sable");
    h.replace(&fixture, None);
    h.start();
    h.settled(|_| true);

    show(&h, "sa");
    assert_eq!(probe(&h, "read")["selectedId"], "app.finder");
    p(&h, "select-and-alias", json!({"row":1}));
    view(&h, |v| v["formVisible"] == true);
    let visible = probe(&h, "read");
    assert_eq!(visible["editorId"], "app.safari", "{visible}");
    assert!(visible["screenText"]
        .as_array()
        .unwrap()
        .contains(&json!("Aliases for Safari")));
    assert!(visible["accessibilityText"]
        .as_array()
        .unwrap()
        .contains(&json!("Aliases for Safari")));
    cancel(&h);
    show(&h, "sa");
    assert_eq!(probe(&h, "read")["selectedId"], "app.finder");
    p(&h, "unseen-selection-and-alias", json!({"row":1}));
    view(&h, |v| text_contains(v, "Selection changed"));
    assert_eq!(probe(&h, "read")["formVisible"], false);
}
#[test]
fn busy_config_lock_keeps_draft_and_retries() {
    let h = host();
    show(&h, "finder");
    alias(&h);
    let before = fs::read(&h.config).unwrap();
    {
        let lock = fs::OpenOptions::new()
            .append(true)
            .create(true)
            .open(h.profile.join("config.lock"))
            .unwrap();
        assert_eq!(
            unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) },
            0
        );
        p(&h, "alias-input", json!({"text":"locked-draft"}));
        probe(&h, "save-editor");
        view(&h, |v| {
            lower_contains(v, "lock") || lower_contains(v, "busy")
        });
        assert_eq!(fs::read(&h.config).unwrap(), before);
    }
    probe(&h, "save-editor");
    saved(&h);
    assert_eq!(
        command(&h, "app.finder")["aliases"],
        json!(["locked-draft"])
    );
}
#[test]
fn queued_save_cancel_and_hide_prevent_dispatch_and_zombie_editor() {
    let h = host();
    for mode in ["schedule-save-cancel", "schedule-save-hide"] {
        show(&h, "finder");
        alias(&h);
        let token = probe(&h, "read")["editorToken"].as_u64().unwrap();
        let before = fs::read(&h.config).unwrap();
        p(&h, "alias-input", json!({"text":"must-not-save"}));
        probe(&h, mode);
        assert_eq!(h.rpc(&json!({"op":"native.delay"}))["ok"], true);
        let value = saved(&h);
        assert!(value["editorToken"].is_null());
        assert_eq!(fs::read(&h.config).unwrap(), before);
        h.settled(|s| s["nativeUI"]["visible"] == (mode == "schedule-save-cancel"));
        show(&h, "finder");
        alias(&h);
        assert!(probe(&h, "read")["editorToken"].as_u64().unwrap() > token);
        cancel(&h);
    }
}
#[test]
fn queued_menu_return_cancel_does_not_open_editor() {
    let h = host();
    show(&h, "finder");
    k(&h, 40, CMD, "k");
    view(&h, |v| v["actionsVisible"] == true);
    k(&h, 125, 0, "");
    k(&h, 125, 0, "");
    h.settled(|_| true);
    probe(&h, "schedule-menu-cancel");
    assert_eq!(h.rpc(&json!({"op":"native.delay"}))["ok"], true);
    let value = view(&h, |v| v["actionsVisible"] == false);
    assert_eq!(value["formVisible"], false);
    assert!(value["editorToken"].is_null());
    alias(&h);
    cancel(&h);
}
#[test]
fn forms_and_actions_render_with_long_titles_in_light_and_dark() {
    let h = host();
    for theme in ["light", "dark"] {
        let mut value = default_config();
        value["theme"] = json!(theme);
        value["commands"][0]["title"] = json!(format!(
            "Finder — {}",
            "Long Unicode title büro 日本語 · ".repeat(7)
        ));
        h.replace(&value, None);
        assert_eq!(h.rpc(&json!({"op":"reload"}))["ok"], true);
        h.settled(|s| s["theme"] == theme);
        show(&h, "finder");
        k(&h, 40, CMD, "k");
        view(&h, |v| v["actionsVisible"] == true);
        h.capture(&format!("actions-long-{theme}"));
        k(&h, 53, 0, "");
        alias(&h);
        p(&h, "alias-input", json!({"text":"büro, 文件, myfinder"}));
        h.capture(&format!("alias-long-{theme}"));
        cancel(&h);
        hotkey(&h);
        h.capture(&format!("hotkey-long-{theme}"));
        cancel(&h);
    }
}
#[test]
fn every_menu_action_shows_a_shortcut_that_works_with_the_menu_closed() {
    let h = host();
    show(&h, "safari");
    k(&h, 40, CMD, "k");
    let v = view(&h, |v| v["actionsVisible"] == true);
    for (label, shortcut) in v["actionLabels"].as_array().unwrap().iter().zip(v["actionShortcuts"].as_array().unwrap()) {
        assert_ne!(shortcut, "", "no shortcut on {label}");
    }
    assert_eq!(v["actionShortcuts"][0], "↵");
    k(&h, 53, 0, "");
    view(&h, |v| v["actionsVisible"] == false);
    // ⇧⌘D disables the selected row without opening the menu.
    k(&h, 2, CMD | SHIFT, "d");
    h.settled(|s| s["configurationUpdating"] == false);
    h.wait(|_| command(&h, "app.safari")["enabled"] == false);
    assert_eq!(probe(&h, "read")["actionsVisible"], false);
    // With the menu open the same keys work: ⌃X asks to remove the row.
    show(&h, "finder");
    k(&h, 40, CMD, "k");
    view(&h, |v| v["actionsVisible"] == true);
    let before = fs::read(&h.config).unwrap();
    k(&h, 7, CTRL, "x");
    let confirm = view(&h, |v| v["formVisible"] == true && v["editorId"] == "app.finder");
    assert_eq!(confirm["actionsVisible"], false);
    cancel(&h);
    assert_eq!(fs::read(&h.config).unwrap(), before);
    // With no results, ⌘N starts a new snippet and ⌘, opens Settings.
    show(&h, "not-found-Ω");
    k(&h, 40, CMD, "k");
    let v = view(&h, |v| v["actionsVisible"] == true);
    for (label, shortcut) in v["actionLabels"].as_array().unwrap().iter().zip(v["actionShortcuts"].as_array().unwrap()) {
        assert_ne!(shortcut, "", "no shortcut on {label}");
    }
    k(&h, 53, 0, "");
    view(&h, |v| v["actionsVisible"] == false);
    let before = fs::read(&h.config).unwrap();
    k(&h, 45, CMD, "n");
    let draft = view(&h, |v| v["formVisible"] == true && text_contains(v, "Name"));
    assert!(probe(&h, "command-read")["value"]["id"].as_str().unwrap().starts_with("snippet."), "{draft}");
    cancel(&h);
    assert_eq!(fs::read(&h.config).unwrap(), before);
    show(&h, "not-found-Ω");
    k(&h, 43, CMD, ",");
    h.wait(|s| s["managementUI"]["visible"] == true);
}

fn input_host() -> Bridge {
    let mut h = Bridge::new(Config::current(), false);
    let mut config = default_config();
    config["commands"].as_array_mut().unwrap().push(json!({"id":"own.note","title":"Own note","kind":"script","target":"/usr/bin/true","aliases":["ownnote"],"inputPrompt":"Text"}));
    h.replace(&config, None);
    h.start();
    h.settled(|_| true);
    h
}
#[test]
fn the_button_in_the_bar_does_what_it_says_while_the_menu_is_open() {
    let h = input_host();
    let before = fs::read(&h.config).unwrap();
    show(&h, "ownnote");
    k(&h, 40, CMD, "k");
    let menu = view(&h, |v| v["actionsVisible"] == true);
    let last = menu["actionLabels"].as_array().unwrap().len() - 1;
    for _ in 0..last { k(&h, 125, 0, ""); }
    let menu = view(&h, |v| v["actionSelection"] == last);
    assert_eq!(menu["actionLabels"][last], "Remove");
    probe(&h, "bar-primary");
    let opened = view(&h, |v| v["runInputInline"] == true);
    assert_eq!((&opened["actionsVisible"], &opened["editorId"]), (&json!(false), &json!("own.note")));
    assert_eq!(fs::read(&h.config).unwrap(), before);
}
#[test]
fn keys_typed_right_after_opening_the_menu_search_the_actions() {
    let h = host();
    show(&h, "finder");
    probe(&h, "read");
    k(&h, 40, CMD, "k");
    for (code, letter) in [(1, "s"), (14, "e"), (17, "t"), (49, " "), (4, "h")] { k(&h, code, 0, letter); }
    let menu = view(&h, |v| v["actionLabels"] == json!(["Set Hotkey…"]));
    assert_eq!((&menu["input"], &menu["selectedId"]), (&json!("finder"), &json!("app.finder")));
    // VoiceOver hears the action that is highlighted now.
    assert!(menu["announced"].as_array().unwrap().iter().any(|text| text.as_str().unwrap().starts_with("Set Hotkey…, ")), "{}", menu["announced"]);
    // ⌘Z is about the typed text here.
    k(&h, 6, CMD, "z");
    view(&h, |v| v["actionLabels"].as_array().unwrap().len() > 1);
}
#[test]
fn undo_in_the_menu_is_about_the_typed_text_first() {
    let h = host();
    show(&h, "finder");
    k(&h, 7, CTRL, "x");
    view(&h, |v| v["formVisible"] == true);
    probe(&h, "save-editor");
    saved(&h);
    let removed = fs::read(&h.config).unwrap();
    show(&h, "safari");
    k(&h, 40, CMD, "k");
    view(&h, |v| v["actionLabels"].as_array().unwrap().iter().any(|label| label.as_str().unwrap().starts_with("Undo ")));
    for (code, letter) in [(1, "s"), (14, "e")] { k(&h, code, 0, letter); }
    view(&h, |v| !v["actionLabels"].as_array().unwrap().iter().any(|label| label == "Open"));
    k(&h, 6, CMD, "z");
    view(&h, |v| v["actionLabels"].as_array().unwrap().iter().any(|label| label == "Open"));
    h.settled(|_| true);
    assert_eq!(fs::read(&h.config).unwrap(), removed, "the removal stays");
    // Without typing it takes the removal back.
    k(&h, 6, CMD, "z");
    h.wait(|_| fs::read(&h.config).unwrap() != removed);
    command(&h, "app.finder");
}
#[test]
fn shortcuts_work_beside_an_inline_input_without_its_menu() {
    let h = input_host();
    show(&h, "ownnote");
    k(&h, 36, 0, "\r");
    view(&h, |v| v["runInputInline"] == true);
    k(&h, 43, CMD | SHIFT, ",");
    let recording = view(&h, |v| v["recording"] == true);
    assert_eq!(recording["editorId"], "own.note");
    k(&h, 53, 0, "");
    view(&h, |v| v["runInputInline"] == true && v["recording"] == false);
    k(&h, 7, CTRL, "x");
    view(&h, |v| v["formVisible"] == true && v["editorId"] == "own.note" && v["runInputInline"] == false);
}

#[test]
fn a_script_that_fails_teaches_the_search_nothing() {
    let mut h = Bridge::new(Config::current(), false);
    let mut config = default_config();
    for (id, target) in [("own.fails", "/usr/bin/false"), ("own.works", "/usr/bin/true")] {
        config["commands"].as_array_mut().unwrap().push(json!({"id":id,"title":id,"kind":"script","target":target}));
    }
    h.replace(&config, None);
    h.start();
    h.settled(|_| true);
    for (query, id, count) in [("own.fail", "own.fails", 0), ("own.work", "own.works", 1)] {
        show(&h, query);
        view(&h, |v| v["selectedId"] == id);
        k(&h, 36, 0, "\r");
        h.wait(|s| s["scriptsRunning"] == 0);
        h.settled(|_| true);
        assert_eq!(h.cli(&["search-ranking"])["result"]["queries"]["entries"], count, "{id}");
    }
}
#[test]
fn favorites_are_pinned_moved_and_opened_before_anything_is_typed() {
    let mut h = Bridge::new(Config::current(), false);
    let mut config = default_config();
    config.as_object_mut().unwrap().remove("showSuggestions");
    config["commands"].as_array_mut().unwrap().push(json!({"id":"own.note","title":"Own note","kind":"script","target":"/usr/bin/true","aliases":["ownnote"],"inputPrompt":"Text"}));
    h.replace(&config, None);
    h.start();
    h.settled(|_| true);
    // Someone new sees where to begin.
    show(&h, "");
    let start = probe(&h, "read");
    assert!(text_contains(&start, "Suggestions") && !text_contains(&start, "Favorites") && text_contains(&start, "Clipboard History"), "{}", start["screenText"]);
    assert!(start["selectedId"].is_string());
    let favorites = || self::config(&h)["favorites"].clone();
    for name in ["ownnote", "documents", "clip"] {
        show(&h, name);
        k(&h, 3, CMD | SHIFT, "f");
        h.settled(|s| s["configurationUpdating"] == false);
    }
    h.wait(|_| favorites() == json!(["own.note", "path.documents", "clipboard"]));
    show(&h, "");
    let home = view(&h, |v| text_contains(v, "Favorites"));
    assert_eq!(home["selectedId"], "own.note", "the first favorite");
    assert!(home["rows"].as_u64().unwrap() > 5, "two headings, three favorites and what follows");
    // Up is not there for the first one; down moves it and keeps it selected.
    assert!(!home["availableActions"].as_array().unwrap().iter().any(|title| title == "Move Up in Favorites"));
    k(&h, 125, CMD | OPT, "\u{f701}");
    h.wait(|_| favorites() == json!(["path.documents", "own.note", "clipboard"]));
    view(&h, |v| v["selectedId"] == "own.note" && v["availableActions"].as_array().unwrap().iter().any(|title| title == "Move Up in Favorites"));
    // ⌘2 opens the second row, without its heading.
    k(&h, 19, CMD, "2");
    view(&h, |v| v["runInputInline"] == true && v["editorId"] == "own.note");
    k(&h, 53, 0, "");
    view(&h, |v| v["runInputInline"] == false);
    // The CLI has the same list, by ID or alias.
    assert_eq!(h.cli(&["favorites", "move", "clip", "1"])["ok"], true);
    let listed = h.cli(&["favorites", "list"])["result"].clone();
    assert_eq!(listed[0], json!({"place":1,"id":"clipboard","title":"Clipboard History"}));
    // Removed elsewhere: Return must not run the row that took its place.
    show(&h, "");
    k(&h, 125, 0, "\u{f701}");
    view(&h, |v| v["selectedId"] == "path.documents");
    assert_eq!(h.cli(&["favorites", "remove", "path.documents"])["ok"], true);
    view(&h, |v| v["selectedId"].is_null());
    assert_eq!(favorites(), json!(["clipboard", "own.note"]));
    assert!(!h.cli_output(&["favorites", "add", "no.such.command"]).status.success());
    // What was opened last is still known after a restart.
    show(&h, "ownnote");
    k(&h, 36, 0, "\r");
    view(&h, |v| v["runInputInline"] == true);
    h.probe("run-inline-type", json!({"text":"x"}));
    k(&h, 36, 0, "\r");
    h.wait(|s| s["nativeUI"]["visible"] == false && s["scriptsRunning"] == 0);
    assert_eq!(h.cli(&["favorites", "remove", "own.note"])["ok"], true);
    h.stop(true);
    h.start();
    h.settled(|_| true);
    show(&h, "");
    let after = view(&h, |v| text_contains(v, "Suggestions"));
    assert!(text_contains(&after, "Own note"), "{}", after["screenText"]);
    // The compact launcher shows nothing until something is typed.
    let mut compact = self::config(&h);
    compact["showSuggestions"] = json!(false);
    h.replace(&compact, None);
    h.rpc(&json!({"op":"reload"}));
    show(&h, "");
    view(&h, |v| v["rows"] == 0);
    k(&h, 18, CMD, "1");
    h.settled(|_| true);
    assert_eq!(probe(&h, "read")["runInputInline"], false);
}

#[test]
fn a_click_on_undo_in_the_notice_brings_the_command_back() {
    let h = host();
    let before = fs::read(&h.config).unwrap();
    show(&h, "finder");
    k(&h, 7, CTRL, "x");
    view(&h, |v| v["formVisible"] == true);
    probe(&h, "save-editor");
    saved(&h);
    assert_ne!(fs::read(&h.config).unwrap(), before);
    let mut notice = p(&h, "notice-read", json!({}));
    for _ in 0..100 {
        if notice["undo"] == true { break; }
        std::thread::sleep(std::time::Duration::from_millis(20));
        notice = p(&h, "notice-read", json!({}));
    }
    assert!(notice["undo"] == true && notice["windowShown"] == false, "{notice}");
    p(&h, "notice-undo", json!({}));
    h.wait(|_| config(&h)["commands"].as_array().unwrap().iter().any(|command| command["id"] == "app.finder"));
    assert_eq!(config(&h), serde_json::from_slice::<Value>(&before).unwrap(), "in its old place");
}
#[test]
fn the_performance_check_reads_the_running_app() {
    let h = host();
    show(&h, "finder");
    let output = h.cli_output(&["performance", "check"]);
    let reply: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(reply["ok"], true, "{reply}");
    // A debug build on a busy Mac may be slow; the exit code says so.
    assert_eq!(output.status.code(), Some(if reply["withinBudget"] == true { 0 } else { 1 }));
    let rows = reply["result"].as_array().unwrap();
    assert_eq!(rows.iter().map(|row| row["name"].as_str().unwrap()).collect::<Vec<_>>(), ["opening", "typing", "start", "memory", "idleCpu"]);
    for name in ["start", "memory"] {
        let row = rows.iter().find(|row| row["name"] == name).unwrap();
        assert!(row["samples"] == 1 && row["measured"].as_f64().unwrap() > 0. && row["result"] != "too few samples", "{row}");
    }
    let over = rows.iter().any(|row| row["result"] == "over budget");
    assert_eq!(reply["withinBudget"], !over);
    assert_eq!(probe(&h, "read")["windowShown"], false);
}

#[test]
fn a_command_that_opens_a_view_teaches_the_search_at_once() {
    let mut h = Bridge::new(Config::current(), false);
    h.env.insert("RUYCAST_NATIVE_TEST_SYSTEM_SEARCH".into(), "owned".into());
    let mut value = default_config();
    value["commands"].as_array_mut().unwrap().push(json!({"id":"own.history","title":"Text History","kind":"builtin","target":"utility-text-history"}));
    h.replace(&value, None);
    h.start();
    h.settled(|_| true);
    for (count, query, id) in [(1, "text his", "own.history"), (2, "safari ta", "builtin.safari-tabs"), (3, "create quick", "builtin.create-quicklink"), (4, "search snip", "builtin.snippets"), (5, "dashb", "builtin.dashboard")] {
        show(&h, query);
        view(&h, |v| v["selectedId"] == id);
        k(&h, 36, 0, "\r");
        h.settled(|_| true);
        h.wait(|_| h.cli(&["search-ranking"])["result"]["queries"]["entries"] == count);
        if id == "builtin.create-quicklink" { cancel(&h); }
    }
}

/// Letter by letter through the field itself, which then has something to
/// undo. The `query` probe only sets the text.
fn write(h: &Bridge, text: &str) {
    let before = probe(h, "read")["input"].as_str().unwrap().to_owned();
    for letter in text.chars() { k(h, 0, 0, &letter.to_string()); }
    view(h, |v| v["input"] == format!("{before}{text}"));
    h.settled(|_| true);
}
/// The files of this home that Search Files finds, opened as a person does.
fn files(names: &[&str]) -> Bridge {
    let mut h = Bridge::new(Config::current(), false);
    h.env.insert("RUYCAST_NATIVE_TEST_SYSTEM_SEARCH".into(), "owned".into());
    for name in names { fs::write(h.base.join(name), name).unwrap(); }
    h.start();
    h.settled(|_| true);
    assert_eq!(h.rpc(&json!({"op":"system.fixture","action":"files","names":names}))["ok"], true);
    show(&h, "");
    write(&h, "search files");
    view(&h, |v| v["selectedId"] == "builtin.search-files");
    k(&h, 36, 0, "\r");
    view(&h, |v| text_contains(v, "Files") && v["input"] == "");
    h.settled(|_| true);
    h
}
#[test]
fn undo_brings_back_a_file_that_was_searched_for() {
    for (names, left) in [(&["own-report-680.png"][..], 0), (&["own-report-680.png", "own-report-681.png"], 1)] {
        let h = files(names);
        let there = || names.iter().filter(|name| fs::read(h.base.join(name)).is_ok_and(|bytes| bytes == name.as_bytes())).count();
        let rows = |count: usize| view(&h, |v| v["rows"] == count && (count == 0 || v["selectedId"].as_str().is_some_and(|id| id.starts_with("system.file."))));
        let remove = || {
            rows(left + 1);
            k(&h, 7, CTRL, "x");
            h.wait(|_| there() == left);
            rows(left);
            view(&h, |v| v["availableActions"].as_array().unwrap().iter().any(|title| title.as_str().unwrap().starts_with("Undo Move")));
        };
        let back = || { h.wait(|_| there() == left + 1); assert_eq!(rows(left + 1)["input"], "own-report"); };
        write(&h, "own-report");
        remove();
        k(&h, 6, CMD, "z");
        back();
        // From the open menu, where nothing was typed.
        remove();
        k(&h, 40, CMD, "k");
        view(&h, |v| v["actionsVisible"] == true);
        k(&h, 6, CMD, "z");
        back();
        view(&h, |v| v["actionsVisible"] == false);
        // What is typed later comes first, and can be typed again.
        remove();
        write(&h, "-x");
        k(&h, 6, CMD, "z");
        view(&h, |v| v["input"] == "own-report");
        k(&h, 6, CMD | SHIFT, "z");
        view(&h, |v| v["input"] == "own-report-x");
        k(&h, 6, CMD, "z");
        view(&h, |v| v["input"] == "own-report");
        h.settled(|_| true);
        assert_eq!(there(), left, "only the text so far");
        k(&h, 6, CMD, "z");
        back();
    }
}
#[test]
fn undo_goes_back_through_removals_and_leaves_text_that_came_after_them() {
    let h = files(&["own-a.txt", "own-b.txt"]);
    let there = |name: &str| h.base.join(name).exists();
    write(&h, "own");
    for left in [1, 0] {
        view(&h, |v| v["rows"] == left + 1 && v["selectedId"].is_string());
        k(&h, 7, CTRL, "x");
        view(&h, |v| v["rows"] == left);
        h.settled(|_| true);
    }
    assert!(!there("own-a.txt") && !there("own-b.txt"));
    write(&h, "-");
    // The notice brings the last one back; the typed text is newer than both.
    p(&h, "notice-undo", json!({}));
    h.wait(|_| there("own-a.txt") != there("own-b.txt"));
    h.settled(|_| true);
    k(&h, 6, CMD, "z");
    view(&h, |v| v["input"] == "own");
    h.settled(|_| true);
    assert!(there("own-a.txt") != there("own-b.txt"));
    k(&h, 6, CMD, "z");
    h.wait(|_| there("own-a.txt") && there("own-b.txt"));
}
#[test]
fn undo_brings_back_a_command_whose_name_was_typed() {
    let h = host();
    let before = config(&h);
    show(&h, "");
    write(&h, "finder");
    view(&h, |v| v["selectedId"] == "app.finder");
    k(&h, 7, CTRL, "x");
    view(&h, |v| v["formVisible"] == true);
    k(&h, 36, 0, "\r");
    saved(&h);
    h.wait(|_| config(&h) != before);
    h.settled(|_| true);
    k(&h, 6, CMD, "z");
    h.wait(|_| config(&h) == before);
}
#[test]
fn undo_does_nothing_while_what_a_link_opened_waits() {
    let h = files(&["own-report-680.png"]);
    let file = h.base.join("own-report-680.png");
    write(&h, "own-report");
    view(&h, |v| v["rows"] == 1 && v["selectedId"].is_string());
    k(&h, 7, CTRL, "x");
    view(&h, |v| v["rows"] == 0);
    assert_eq!(h.rpc(&json!({"op":"outside.fixture","link":"ruycast://search?query=finder"}))["ok"], true);
    view(&h, |v| v["input"] == "finder" && text_contains(v, "Opened by a link"));
    for wait in [0, 1100] {
        std::thread::sleep(std::time::Duration::from_millis(wait));
        k(&h, 6, CMD, "z");
        h.settled(|_| true);
        k(&h, 36, 0, "\r");
        std::thread::sleep(std::time::Duration::from_millis(150));
        h.settled(|_| true);
        let shown = view(&h, |v| text_contains(v, "Opened by a link"));
        assert!(shown["selectedId"].is_null() && shown["input"] == "finder" && !file.exists(), "{shown}");
    }
    std::thread::sleep(std::time::Duration::from_millis(1100));
    k(&h, 125, 0, "\u{f701}");
    view(&h, |v| v["selectedId"].is_string());
    k(&h, 6, CMD, "z");
    h.wait(|_| file.exists());
}

fn index(h: &Bridge, fields: Value) -> u64 {
    let mut request = json!({"op":"system.fixture","action":"file-index"});
    request.as_object_mut().unwrap().extend(fields.as_object().unwrap().clone());
    h.rpc(&request)["result"]["looks"].as_u64().unwrap()
}
fn index_line(state: &str) -> &'static str {
    match state {
        "stalled" => "Spotlight finds no new files. Restarting this Mac may help.",
        "stuck" => "Spotlight finds no new files. Rebuild its index.",
        "building" => "Spotlight is still building its index. New files may be missing.",
        _ => "",
    }
}
fn index_status(h: &Bridge) -> (String, String) {
    let status = h.rpc(&json!({"op":"status"}))["result"].clone();
    let text = |key: &str| status[key].as_str().unwrap_or_default().to_owned();
    (text("fileIndex"), text("fileIndexWarning"))
}
#[test]
fn a_search_for_files_says_when_spotlight_finds_no_new_ones() {
    let settings = |h: &Bridge| h.probe("settings-read", json!({}))["opened"].as_array().unwrap().len();
    for (state, title) in [("stalled", "Spotlight finds no new files"), ("stuck", "Spotlight finds no new files"), ("building", "Not in the index yet"), ("off", "Spotlight is off for this disk"), ("working", "No files found")] {
        let mut h = Bridge::new(Config::current(), false);
        h.env.insert("RUYCAST_NATIVE_TEST_SYSTEM_SEARCH".into(), "owned".into());
        h.start();
        h.settled(|_| true);
        assert_eq!(index(&h, json!({"state":state})), 0, "nothing is looked at before files are searched");
        assert_eq!(index_status(&h), ("unknown".into(), String::new()));
        assert_eq!(h.rpc(&json!({"op":"system.fixture","action":"files","names":["own-report.txt"]}))["ok"], true);
        assert_eq!(h.rpc(&json!({"op":"show","mode":"files","query":""}))["ok"], true);
        h.wait(|_| index_status(&h).0 == state);
        // A quiet line below what was found, and no failure of the search.
        h.probe("query", json!({"query":"own-report"}));
        view(&h, |v| v["rows"] == 1 && v["selectedId"].is_string() && ["stalled", "stuck", "building"].iter().all(|other| text_contains(v, index_line(other)) == (*other == state)));
        h.probe("query", json!({"query":"nowhere"}));
        let empty = view(&h, |v| v["rows"] == 0 && text_contains(v, title));
        assert!(index_line(state).is_empty() || !text_contains(&empty, index_line(state)), "said once: {empty}");
        assert_eq!(text_contains(&empty, "Clear Search"), ["working", "building"].contains(&state));
        assert_eq!(text_contains(&empty, "Restarting this Mac may help"), state == "stalled");
        if state != "working" && state != "building" {
            let before = settings(&h);
            k(&h, 36, CMD, "\r");
            h.wait(|_| settings(&h) == before + 1);
            assert!(h.probe("settings-read", json!({}))["opened"].to_string().contains("Spotlight-Settings"));
        }
        assert_eq!(index(&h, json!({})), 1, "one look for all this typing");
        assert_eq!(index_status(&h), (state.into(), index_line(state).into()));
        let output = h.cli_output(&["status"]);
        assert_eq!(String::from_utf8_lossy(&output.stdout).contains("finds no new files"), ["stalled", "stuck"].contains(&state));
        // Other lists never mention it.
        show(&h, "zzqx");
        let other = view(&h, |v| v["input"] == "zzqx");
        assert!(!text_contains(&other, "Spotlight"), "{other}");
    }
}
#[test]
fn an_answer_about_the_index_never_changes_a_list_that_is_shown() {
    let h = files(&["own-report.txt"]);
    index(&h, json!({"state":"stalled","delay":1200}));
    h.probe("query", json!({"query":"nowhere"}));
    view(&h, |v| text_contains(v, "Clear Search"));
    h.wait(|_| index_status(&h).0 == "stalled");
    std::thread::sleep(std::time::Duration::from_millis(200));
    let shown = view(&h, |v| text_contains(v, "Clear Search"));
    assert!(!text_contains(&shown, "Spotlight"), "{shown}");
    k(&h, 36, CMD, "\r");
    view(&h, |v| v["input"] == "");
    assert!(h.probe("settings-read", json!({}))["opened"].as_array().unwrap().is_empty());
    h.probe("query", json!({"query":"nowhere"}));
    view(&h, |v| text_contains(v, "Spotlight finds no new files"));
}
#[test]
fn the_command_line_alone_learns_about_the_index() {
    let mut h = Bridge::new(Config::current(), false);
    h.env.insert("RUYCAST_NATIVE_TEST_SYSTEM_SEARCH".into(), "owned".into());
    h.start();
    h.settled(|_| true);
    let search = || h.rpc(&json!({"op":"search","mode":"files","query":"Fixture"}));
    let warning = |reply: Value| reply["fileIndexWarning"].as_str().unwrap_or_default().to_owned();
    // The search waits a moment for the look that began with it.
    index(&h, json!({"state":"stalled","delay":600}));
    let found = search();
    assert_eq!(found["result"].as_array().unwrap().len(), 2);
    assert_eq!(warning(found), index_line("stalled"));
    let output = h.cli_output(&["search", "Fixture", "--mode", "files"]);
    assert!(String::from_utf8_lossy(&output.stdout).contains("finds no new files"), "{output:?}");
    // Not longer than a moment, and the answer is there for whoever asks
    // later, however long that takes.
    index(&h, json!({"state":"building","delay":3000}));
    let begun = std::time::Instant::now();
    assert_eq!(warning(search()), index_line("stalled"), "the last answer still holds");
    assert!(begun.elapsed() < std::time::Duration::from_millis(2900));
    std::thread::sleep(std::time::Duration::from_secs(12));
    assert_eq!(index_status(&h), ("building".into(), index_line("building").into()));
    assert_eq!(index(&h, json!({"delay":0})), 2);
    assert_eq!(warning(search()), index_line("building"));
    // Off is nobody's surprise here.
    index(&h, json!({"state":"off"}));
    assert_eq!(warning(search()), "");
    assert_eq!(index_status(&h).0, "off");
}
