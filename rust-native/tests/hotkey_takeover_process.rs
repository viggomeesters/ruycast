//! A hotkey that something else has: every place that records one names the
//! owner and changes nothing, until the user takes it over in one save.
#![cfg(feature = "test-tools")]
#[allow(dead_code)]
#[path = "support/hotkey_host.rs"]
mod hotkey_host;
use hotkey_host::{
    native_keyboard::{actions::{self, text_contains, CMD, CTRL, OPT, SHIFT}, emit},
    *,
};
use ruycast_native::layout_rules;
use serde_json::{json, Value};
use std::fs;

/// The configuration when Canvas has the hotkey of the named command.
fn taken(before: &Value, from: &str) -> Value {
    let mut after = before.clone();
    for command in after["commands"].as_array_mut().unwrap() {
        if command["id"] == from {
            command.as_object_mut().unwrap().remove("hotkey").unwrap();
        } else if command["id"] == "fixture.canvas" {
            command["hotkey"] = json!("alt+cmd+j");
        }
    }
    after
}
#[test]
fn the_form_names_the_owner_and_takes_over_only_when_asked() {
    let h = host("dark");
    record(&h, "canvasfixture", J);
    let refused = attempt(&h, "⌥ ⌘ J is used by “Sketchpad”.");
    assert!(text_contains(&refused, "“Sketchpad” loses its hotkey") && text_contains(&refused, TAKE), "{refused}");
    assert!(!h.probe("launcher-layout-read", json!({})).to_string().contains("Remove Hotkey"), "this command has no hotkey to remove");
    let bytes = fs::read(&h.config).unwrap();
    let generation = status(&h)["keyboardGeneration"].clone();
    let before = actions::config(&h);
    // VoiceOver says it, and the button says who loses the hotkey.
    let focus = h.probe("form-focus", json!({}));
    assert!(focus["announced"].as_str().unwrap().contains("is used by “Sketchpad”"), "{focus}");
    assert!(focus["help"].as_str().unwrap().contains("is used by “Sketchpad”"), "the recorder has the keyboard: {focus}");
    let button = h.probe("form-focus", json!({"name":TAKE}));
    assert_eq!((&button["focused"], &button["help"]), (&json!(TAKE), &json!("“Sketchpad” loses its hotkey.")));
    // Saving again and a key that is still down do not take anything over.
    actions::key(&h, 36, CMD | SHIFT, "\r", true);
    press(&h, (36, CMD, "\r"));
    attempt(&h, "is used by “Sketchpad”");
    actions::probe(&h, "record");
    actions::view(&h, |v| v["recording"] == true);
    press(&h, J);
    attempt(&h, "is used by “Sketchpad”");
    assert_eq!(fs::read(&h.config).unwrap(), bytes);
    assert_eq!(status(&h)["keyboardGeneration"], generation);
    // Another hotkey takes the offer away, also when that one is refused.
    actions::probe(&h, "record");
    actions::view(&h, |v| v["recording"] == true);
    press(&h, (49, CTRL | OPT, " "));
    let launcher = attempt(&h, "opens the launcher. Record another hotkey.");
    assert!(!text_contains(&launcher, TAKE), "{launcher}");
    press(&h, TAKES);
    h.settled(|_| true);
    assert!(text_contains(&actions::probe(&h, "read"), "opens the launcher"));
    actions::probe(&h, "record");
    actions::view(&h, |v| v["recording"] == true);
    press(&h, (9, CTRL | OPT, "v"));
    assert!(!text_contains(&attempt(&h, "opens Clipboard History. Record another hotkey."), TAKE));
    assert_eq!(fs::read(&h.config).unwrap(), bytes);
    actions::probe(&h, "record");
    actions::view(&h, |v| v["recording"] == true);
    press(&h, J);
    attempt(&h, "is used by “Sketchpad”");
    press(&h, TAKES);
    actions::saved(&h);
    h.settled(|_| true);
    assert_eq!(actions::config(&h), taken(&before, "fixture.sketch"), "one hotkey moved and nothing else changed");
    runs(&h, "canvas");
}
#[test]
fn an_owner_that_changed_in_between_is_shown_before_anything_is_taken() {
    let h = host("light");
    record(&h, "canvasfixture", J);
    attempt(&h, "is used by “Sketchpad”");
    let mut other = actions::config(&h);
    for command in other["commands"].as_array_mut().unwrap() {
        if command["id"] == "fixture.sketch" {
            command.as_object_mut().unwrap().remove("hotkey");
        } else if command["id"] == "fixture.notes" {
            command["hotkey"] = json!("alt+cmd+j");
        }
    }
    h.replace(&other, None);
    let bytes = fs::read(&h.config).unwrap();
    // Not asleep: whether the app saw the new file already does not matter.
    until("the new owner is shown", || {
        press(&h, TAKES);
        attempt(&h, "")
    }, |v| text_contains(v, "is used by “Notebook”"));
    assert_eq!(fs::read(&h.config).unwrap(), bytes);
    actions::view(&h, |v| text_contains(v, TAKE) && v["saveEnabled"] == true);
    press(&h, TAKES);
    actions::saved(&h);
    assert_eq!(actions::config(&h), taken(&other, "fixture.notes"));
    runs(&h, "canvas");
}
#[test]
fn a_save_that_fails_leaves_both_commands_as_they_were() {
    let h = host("light");
    record(&h, "canvasfixture", J);
    attempt(&h, "is used by “Sketchpad”");
    let bytes = fs::read(&h.config).unwrap();
    // Another process saves the configuration right now.
    let lock = fs::File::options().append(true).create(true).open(h.profile.join("config.lock")).unwrap();
    lock.lock().unwrap();
    press(&h, TAKES);
    let failed = actions::view(&h, |v| text_contains(v, "Try again") && !text_contains(v, "is used by") && v["editorSaving"] == false && v["editorRequestPending"] == false);
    drop(lock);
    assert_eq!(failed["formVisible"], true, "{failed}");
    assert!(!text_contains(&failed, TAKE), "{failed}");
    assert_eq!(fs::read(&h.config).unwrap(), bytes);
    actions::probe(&h, "cancel-editor");
    actions::saved(&h);
    runs(&h, "sketch");
}
#[test]
fn a_full_form_saves_its_other_fields_with_the_hotkey() {
    let h = host("dark");
    actions::show(&h, "canvasfixture");
    actions::action(&h, "Edit");
    actions::view(&h, |v| v["formVisible"] == true && text_contains(v, "Save"));
    let before = actions::config(&h);
    h.probe("form-focus", json!({"name":"Name"}));
    h.probe("command-type", json!({"text":"Canvas two"}));
    let choose = |key| {
        actions::probe(&h, "record");
        actions::view(&h, |v| v["recording"] == true);
        press(&h, key);
        actions::view(&h, |v| v["recording"] == false);
    };
    choose(J);
    press(&h, (36, CMD, "\r"));
    attempt(&h, "is used by “Sketchpad”");
    actions::view(&h, |v| text_contains(v, TAKE));
    choose((40, CMD | OPT, "k"));
    let other = actions::view(&h, |v| !text_contains(v, "is used by"));
    assert!(!text_contains(&other, TAKE) && text_contains(&other, "Save"), "{other}");
    // Its keys do nothing without the offer.
    press(&h, TAKES);
    choose(J);
    press(&h, (36, CMD, "\r"));
    attempt(&h, "is used by “Sketchpad”");
    assert_eq!(actions::config(&h), before);
    press(&h, (36, CMD, "\r"));
    attempt(&h, "is used by “Sketchpad”");
    assert_eq!(actions::config(&h), before);
    press(&h, TAKES);
    actions::saved(&h);
    let mut after = taken(&before, "fixture.sketch");
    after["commands"].as_array_mut().unwrap().iter_mut().find(|command| command["id"] == "fixture.canvas").unwrap()["title"] = json!("Canvas two");
    assert_eq!(actions::config(&h), after);
    runs(&h, "canvas");
}
#[test]
fn a_double_tap_and_the_sides_of_command_say_what_they_conflict_with() {
    let h = host("dark");
    let mut config = actions::config(&h);
    let sketch = config["commands"].as_array().unwrap().iter().position(|command| command["id"] == "fixture.sketch").unwrap();
    config["commands"][sketch]["hotkey"] = json!("double:left-ctrl");
    config["separateCommandKeys"] = json!(true);
    h.replace(&config, None);
    assert_eq!(h.rpc(&json!({"op":"reload"}))["ok"], true);
    // The other Command key is another hotkey, not a conflict.
    record(&h, "canvasfixture", J);
    actions::saved(&h);
    record(&h, "notesfixture", (38, CMD | OPT | 0x10, "j"));
    actions::saved(&h);
    assert_eq!(actions::command(&h, "fixture.notes")["hotkey"], "alt+right-cmd+j");
    actions::show(&h, "canvasfixture");
    actions::hotkey(&h);
    for flags in [CTRL, 0] {
        h.probe("flags-event", json!({"code":59,"flags":flags}));
    }
    attempt(&h, "⌃ cannot be used next to 2× ⌃, which is used by “Sketchpad”.");
    press(&h, TAKES);
    actions::saved(&h);
    assert_eq!(actions::command(&h, "fixture.canvas")["hotkey"], "ctrl+left-control");
    assert!(actions::command(&h, "fixture.sketch").get("hotkey").is_none());
}
#[test]
fn a_command_that_is_off_keeps_its_hotkey_and_cannot_be_turned_on_with_it() {
    let h = host("light");
    let mut config = actions::config(&h);
    for command in config["commands"].as_array_mut().unwrap() {
        if command["id"] == "fixture.sketch" { command["enabled"] = json!(false); }
    }
    h.replace(&config, None);
    assert_eq!(h.rpc(&json!({"op":"reload"}))["ok"], true);
    record(&h, "canvasfixture", J);
    actions::saved(&h);
    assert_eq!(actions::command(&h, "fixture.sketch")["hotkey"], "alt+cmd+j");
    assert_eq!(h.rpc(&json!({"op":"show","mode":"settings","query":"sketchfixture"}))["ok"], true);
    let read = || settings(&h, "read", json!({}));
    until("the row", read, |v| v["selectedId"] == "fixture.sketch" && v["input"] == "sketchfixture");
    settings(&h, "library-enable", json!({"id":"fixture.sketch"}));
    until("the reason", read, |v| text_contains(v, "⌥ ⌘ J is used by “Canvas”. Change one of the two hotkeys first."));
    assert_eq!(actions::command(&h, "fixture.sketch")["enabled"], false);
}
#[test]
fn a_row_in_settings_offers_the_same() {
    let h = host("light");
    let read = || settings(&h, "read", json!({}));
    let open = || {
        assert_eq!(h.rpc(&json!({"op":"show","mode":"settings","query":"canvasfixture"}))["ok"], true);
        until("the row", read, |v| v["selectedId"] == "fixture.canvas" && v["input"] == "canvasfixture");
        settings(&h, "inline-hotkey", json!({"id":"fixture.canvas"}));
        until("the recorder in the row", read, |v| v["recording"] == true && v["inlineVisible"] == true && v["editorId"] == "fixture.canvas");
    };
    let refused = || {
        settings(&h, "key-event", json!({"code":J.0,"flags":J.1,"chars":J.2}));
        until("the refusal", read, |v| text_contains(v, "is used by “Sketchpad”") && text_contains(v, TAKE) && v["editorSaving"] == false && v["editorRequestPending"] == false)
    };
    open();
    refused();
    let before = actions::config(&h);
    let layout = settings(&h, "launcher-layout-read", json!({}));
    layout_rules::check(&layout, &["⌥ ⌘ J is used by “Sketchpad”.", TAKE]);
    let message = layout["parts"].as_array().unwrap().iter().find(|part| part["name"].as_str().is_some_and(|name| name.contains("is used by"))).unwrap();
    assert_eq!((&message["shortened"], &message["clipped"]), (&json!(false), &json!(false)), "{message}");
    picture(&h, "hotkey-taken-row");
    // Escape leaves everything as it was.
    settings(&h, "key-event", json!({"code":53,"flags":0,"chars":""}));
    until("the form closes", read, |v| v["inlineVisible"] == false && !text_contains(v, TAKE));
    assert_eq!(actions::config(&h), before);
    open();
    refused();
    settings(&h, "key-event", json!({"code":36,"flags":CMD|SHIFT,"chars":"\r"}));
    until("the hotkey moved", || actions::config(&h), |config| *config == taken(&before, "fixture.sketch"));
    until("the form closes", read, |v| v["inlineVisible"] == false && !text_contains(v, TAKE));
    runs(&h, "canvas");
}
#[test]
fn the_launcher_hotkey_can_come_from_a_command_but_not_from_the_clipboard() {
    let mut h = host("dark");
    for page in ["general", "welcome"] {
        if page == "welcome" { h = host("light"); }
        assert_eq!(h.rpc(&json!({"op":"show","mode":if page == "welcome" { page } else { "settings" }}))["ok"], true);
        let read = || settings(&h, "settings-read", json!({}));
        until("Settings", || status(&h), |s| s["managementUI"]["visible"] == true);
        if page == "general" { settings(&h, "library-tab", json!({"tab":page})); }
        until(page, read, |v| v["visible"] == true && v["surface"]["tab"] == page && v["surface"]["busy"] == false);
        let before = actions::config(&h);
        let press = |code: u32, flags: u64, chars: &str| {
            settings(&h, "settings-record", json!({"index":0}));
            until("recording", read, |v| v["recording"][0] == true);
            settings(&h, "key-event", json!({"code":code,"flags":flags,"chars":chars}));
        };
        let says = |text: &str| {
            until(text, || settings(&h, "read", json!({})), |v| text_contains(v, text));
            until("ready", read, |v| v["surface"]["busy"] == false)
        };
        press(9, CTRL | OPT, "v");
        assert!(says("⌃ ⌥ V opens Clipboard History. Record another hotkey.")["surface"]["offer"].is_null());
        press(J.0, J.1, J.2);
        says("⌥ ⌘ J is used by “Sketchpad”.");
        assert_eq!(actions::config(&h), before);
        layout_rules::check(&settings(&h, "launcher-layout-read", json!({})), &["is used by “Sketchpad”.", TAKE]);
        picture(&h, &format!("hotkey-taken-{page}"));
        settings(&h, "key-event", json!({"code":36,"flags":CMD|SHIFT,"chars":"\r"}));
        let mut after = before.clone();
        after["launcherHotkey"] = json!("alt+cmd+j");
        for command in after["commands"].as_array_mut().unwrap() {
            if command["id"] == "fixture.sketch" { command.as_object_mut().unwrap().remove("hotkey"); }
        }
        until("the hotkey moved", || actions::config(&h), |config| *config == after);
        until("the message goes", read, |v| v["surface"]["message"] == "" && v["surface"]["offer"].is_null() && v["surface"]["busy"] == false);
        h.settled(|s| s["recordingShortcut"] == false);
        // The launcher opens with it now, and Sketchpad did not run.
        assert_eq!(emit(&h, J.0, J_SYSTEM, json!({})), json!([0]));
        h.settled(|s| s["nativeUI"]["visible"] == true);
        assert!(!h.base.join("sketch").exists());
    }
}
