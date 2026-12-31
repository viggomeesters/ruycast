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
    assert!(text_contains(&refused, "Use it here and it loses its hotkey, or record another hotkey.") && text_contains(&refused, TAKE), "{refused}");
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
    refused_by(&h, "is used by “Sketchpad”", || press(&h, (36, CMD, "\r")));
    let again = |key, text: &str| {
        actions::probe(&h, "record");
        actions::view(&h, |v| v["recording"] == true);
        refused_by(&h, text, || press(&h, key))
    };
    again(J, "is used by “Sketchpad”");
    assert_eq!(fs::read(&h.config).unwrap(), bytes);
    assert_eq!(status(&h)["keyboardGeneration"], generation);
    // Another hotkey takes the offer away, also when that one is refused.
    let launcher = again((49, CTRL | OPT, " "), "opens the launcher. Record another hotkey.");
    assert!(!text_contains(&launcher, TAKE), "{launcher}");
    press(&h, TAKES);
    h.settled(|_| true);
    assert!(text_contains(&actions::probe(&h, "read"), "opens the launcher"));
    assert!(!text_contains(&again((9, CTRL | OPT, "v"), "opens Clipboard History. Record another hotkey."), TAKE));
    assert_eq!(fs::read(&h.config).unwrap(), bytes);
    again(J, "is used by “Sketchpad”");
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
    // Pressed once, whether the app saw the new file already or not.
    refused_by(&h, "is used by “Notebook”", || press(&h, TAKES));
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
    assert_eq!(h.probe("form-focus", json!({"name":"Save"}))["focused"], "Save");
    refused_by(&h, "is used by “Sketchpad”", || press(&h, (36, CMD, "\r")));
    actions::view(&h, |v| text_contains(v, TAKE));
    // The field that is wrong has the keyboard, and not Save.
    let focus = h.probe("form-focus", json!({}));
    assert!(focus["focused"] != TAKE && focus["help"].as_str().is_some_and(|help| help.contains("is used by “Sketchpad”")), "{focus}");
    choose((40, CMD | OPT, "k"));
    let other = actions::view(&h, |v| !text_contains(v, "is used by"));
    assert!(!text_contains(&other, TAKE) && text_contains(&other, "Save"), "{other}");
    // Its keys do nothing without the offer.
    press(&h, TAKES);
    choose(J);
    refused_by(&h, "is used by “Sketchpad”", || press(&h, (36, CMD, "\r")));
    assert_eq!(actions::config(&h), before);
    refused_by(&h, "is used by “Sketchpad”", || press(&h, (36, CMD, "\r")));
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
#[test]
fn a_found_app_loses_its_hotkey_to_a_quicklink_for_good() {
    let mut h = app_host("light");
    right_c(&h, Some(APP));
    let mut after = actions::config(&h);
    record(&h, "linkfixture", C);
    attempt(&h, "R⌘ C is used by “Atlas”. Use it here and it loses its hotkey, or record another hotkey.");
    assert_eq!(actions::config(&h), after);
    press(&h, TAKES);
    actions::saved(&h);
    for command in after["commands"].as_array_mut().unwrap() {
        if command["id"] == APP {
            command.as_object_mut().unwrap().remove("hotkey").unwrap();
            command.as_object_mut().unwrap().remove("importedHotkey").unwrap();
        } else if command["id"] == LINK {
            command["hotkey"] = json!("right-cmd+c");
        }
    }
    assert_eq!(actions::config(&h), after, "one hotkey moved and nothing else changed");
    right_c(&h, Some(LINK));
    restart_and_discover(&mut h);
    right_c(&h, Some(LINK));
    // The link gives it up, and a third command gets it.
    actions::show(&h, "linkfixture");
    actions::hotkey(&h);
    h.probe("remove-hotkey", json!({}));
    actions::saved(&h);
    right_c(&h, None);
    record(&h, "notesfixture", C);
    actions::saved(&h);
    right_c(&h, Some("fixture.notes"));
}
#[test]
fn a_refusal_by_macos_while_taking_over_leaves_both_as_they_were() {
    let h = host("dark");
    let bytes = fs::read(&h.config).unwrap();
    // While Ruycast records it holds no hotkeys, and another app takes this one.
    actions::show(&h, "canvasfixture");
    actions::hotkey(&h);
    let fault = h.base.join("fail-code");
    fs::write(&fault, J.0.to_string()).unwrap();
    press(&h, J);
    attempt(&h, "is used by “Sketchpad”");
    h.settled(|s| s["keyboardError"].is_string());
    let refused = refused_by(&h, "macOS or another app uses ⌥ ⌘ J. Record another hotkey.", || press(&h, TAKES));
    assert_eq!(refused["formVisible"], true, "{refused}");
    assert!(!text_contains(&refused, TAKE), "{refused}");
    assert_eq!(fs::read(&h.config).unwrap(), bytes);
    // The other app lets go: Sketchpad still has it.
    fs::remove_file(fault).unwrap();
    actions::probe(&h, "cancel-editor");
    actions::saved(&h);
    h.settled(|s| s["keyboardError"].is_null() && s["recordingShortcut"] == false);
    runs(&h, "sketch");
    assert_eq!(fs::read(&h.config).unwrap(), bytes);
    // And it can be taken over now.
    let before = actions::config(&h);
    record(&h, "canvasfixture", J);
    attempt(&h, "is used by “Sketchpad”");
    press(&h, TAKES);
    actions::saved(&h);
    assert_eq!(actions::config(&h), taken(&before, "fixture.sketch"));
    runs(&h, "canvas");
}
/// What is said about the hotkey of Sketchpad, until macOS gives it back.
const LOST: &str = "⌥ ⌘ J of “Sketchpad” is off: macOS or another app uses it. It comes back when it is free.";
#[test]
fn a_hotkey_that_macos_keeps_does_not_stop_another_save() {
    let h = host("light");
    let mut expected = actions::config(&h);
    let fault = lose(&h, &J.0.to_string());
    // An alias, in the launcher.
    actions::show(&h, "canvasfixture");
    actions::alias(&h);
    h.probe("alias-input", json!({"text":"canvasfixture, drawing"}));
    actions::probe(&h, "save-editor");
    actions::saved(&h);
    expected["commands"].as_array_mut().unwrap().iter_mut().find(|command| command["id"] == "fixture.canvas").unwrap()["aliases"] = json!(["canvasfixture", "drawing"]);
    assert_eq!(actions::config(&h), expected);
    // The file, from outside.
    expected["theme"] = json!("dark");
    h.replace(&expected, None);
    let reloaded = h.rpc(&json!({"op":"reload"}));
    assert!(reloaded["ok"] == true || reloaded["error"].as_str().is_some_and(|error| error.contains("is being updated")), "{reloaded}");
    h.settled(|_| true);
    actions::view(&h, |v| v["explicitAppearance"].as_str().is_some_and(|name| name.contains("Dark")));
    // A setting.
    assert_eq!(h.rpc(&json!({"op":"show","mode":"settings"}))["ok"], true);
    let read = || settings(&h, "settings-read", json!({}));
    until("Settings", || status(&h), |s| s["managementUI"]["visible"] == true);
    settings(&h, "library-tab", json!({"tab":"general"}));
    until("General", read, |v| v["visible"] == true && v["surface"]["tab"] == "general" && v["surface"]["busy"] == false);
    settings(&h, "settings-theme", json!({"index":1}));
    until("the theme", || actions::config(&h), |config| config["theme"] == "light");
    // Another hotkey, that macOS does give out.
    record(&h, "canvasfixture", (40, CMD | OPT, "k"));
    actions::saved(&h);
    assert_eq!(actions::command(&h, "fixture.canvas")["hotkey"], "alt+cmd+k");
    // The error stays, and says which command it is about.
    h.settled(|s| s["keyboardError"] == LOST && s["configError"].is_null());
    actions::view(&h, |v| text_contains(v, LOST));
    fs::remove_file(fault).unwrap();
    h.settled(|s| s["keyboardError"].is_null());
    actions::view(&h, |v| !text_contains(v, "macOS or another app"));
    runs(&h, "sketch");
}
/// ⌥⌘K, as macOS registers it: only a hotkey that is on reaches Ruycast.
const K: u32 = 40;
fn gives(value: &mut Value, id: &str, key: &str) {
    value["commands"].as_array_mut().unwrap().iter_mut().find(|command| command["id"] == id).unwrap()["hotkey"] = json!(key);
}
#[test]
fn a_start_with_a_hotkey_that_another_app_has_keeps_the_rest_working() {
    let h = host_with("light", |h, config| {
        gives(config, "fixture.notes", "alt+cmd+k");
        fs::write(h.base.join("fail-code"), J.0.to_string()).unwrap();
    });
    let warned = h.settled(|s| s["keyboardError"] == LOST);
    assert_eq!((&warned["hotkeyWarnings"], &warned["keyboardActivationPending"]), (&json!([LOST]), &json!(false)), "{warned}");
    assert_eq!(emit(&h, J.0, J_SYSTEM, json!({})), json!([-9874]));
    assert_eq!(emit(&h, K, J_SYSTEM, json!({})), json!([0]));
    until("the other hotkey", || json!(h.base.join("notes").exists()), |ran| ran == true);
    // Something else can be saved, and the CLI says what is off.
    record(&h, "canvasfixture", (46, CMD | OPT, "m"));
    actions::saved(&h);
    assert_eq!(actions::command(&h, "fixture.canvas")["hotkey"], "alt+cmd+m");
    let reloaded = h.rpc(&json!({"op":"reload"}));
    assert_eq!((&reloaded["ok"], &reloaded["result"]["hotkeyWarnings"]), (&json!(true), &json!([LOST])), "{reloaded}");
    // Nothing happens in Ruycast, and the hotkey still comes back.
    fs::remove_file(h.base.join("fail-code")).unwrap();
    h.settled(|s| s["keyboardError"].is_null() && s["hotkeyWarnings"] == json!([]));
    runs(&h, "sketch");
}
#[test]
fn turning_on_a_command_with_a_refused_hotkey_names_it() {
    let h = host_with("light", |_, config| {
        gives(config, "fixture.notes", "alt+cmd+k");
        config["commands"].as_array_mut().unwrap().iter_mut().find(|command| command["id"] == "fixture.notes").unwrap()["enabled"] = json!(false);
    });
    fs::write(h.base.join("fail-code"), K.to_string()).unwrap();
    let mut config = actions::config(&h);
    config["commands"].as_array_mut().unwrap().iter_mut().find(|command| command["id"] == "fixture.notes").unwrap().as_object_mut().unwrap().remove("enabled");
    h.replace(&config, None);
    let error = until("the refusal", || status(&h), |s| s["configError"].is_string() && s["configurationUpdating"] == false);
    assert_eq!(error["configError"], "macOS or another app uses ⌥ ⌘ K of “Notebook”. Change that hotkey first.");
}
#[test]
fn two_hotkeys_that_macos_keeps_can_be_removed_one_by_one() {
    let h = host_with("dark", |_, config| {
        config["commands"].as_array_mut().unwrap().iter_mut().find(|command| command["id"] == "fixture.notes").unwrap()["hotkey"] = json!("alt+cmd+k");
    });
    lose(&h, &format!("{} 40", J.0));
    let remove = |alias: &str, id: &str| {
        actions::show(&h, alias);
        actions::hotkey(&h);
        h.probe("remove-hotkey", json!({}));
        actions::saved(&h);
        assert!(actions::command(&h, id).get("hotkey").is_none());
    };
    remove("notesfixture", "fixture.notes");
    h.settled(|s| s["keyboardError"] == LOST);
    remove("sketchfixture", "fixture.sketch");
    h.settled(|s| s["keyboardError"].is_null());
    assert_eq!(emit(&h, J.0, J_SYSTEM, json!({})), json!([-9874]));
}
#[test]
fn a_hotkey_that_macos_keeps_can_be_removed_after_an_outside_edit() {
    let h = host("dark");
    lose(&h, &J.0.to_string());
    actions::show(&h, "sketchfixture");
    actions::hotkey(&h);
    let mut expected = actions::config(&h);
    expected["theme"] = json!("light");
    h.replace(&expected, None);
    h.probe("remove-hotkey", json!({}));
    actions::saved(&h);
    expected["commands"].as_array_mut().unwrap().iter_mut().find(|command| command["id"] == "fixture.sketch").unwrap().as_object_mut().unwrap().remove("hotkey");
    assert_eq!(actions::config(&h), expected);
    h.settled(|s| s["keyboardError"].is_null());
}
#[test]
fn a_second_click_on_the_same_place_takes_nothing() {
    let h = host("light");
    let layout = || h.probe("launcher-layout-read", json!({}));
    let apart = |a: [f64; 4], b: [f64; 4]| a[0] + a[2] <= b[0] || b[0] + b[2] <= a[0];
    let bytes = fs::read(&h.config).unwrap();
    actions::show(&h, "canvasfixture");
    actions::hotkey(&h);
    let cancel = frame(&layout(), "Cancel").unwrap();
    press(&h, J);
    attempt(&h, "is used by “Sketchpad”");
    assert_eq!(frame(&layout(), "Cancel").unwrap(), cancel);
    assert!(apart(frame(&layout(), TAKE).unwrap(), cancel));
    actions::probe(&h, "cancel-editor");
    actions::saved(&h);
    // The form with Save, and that button pressed twice.
    actions::action(&h, "Edit");
    actions::view(&h, |v| v["formVisible"] == true && text_contains(v, "Save"));
    actions::probe(&h, "record");
    actions::view(&h, |v| v["recording"] == true);
    press(&h, J);
    actions::view(&h, |v| v["recording"] == false);
    let (save, cancel) = (frame(&layout(), "Save").unwrap(), frame(&layout(), "Cancel").unwrap());
    refused_by(&h, "is used by “Sketchpad”", || { actions::probe(&h, "save-editor"); });
    let after = layout();
    assert_eq!((frame(&after, "Save"), frame(&after, "Cancel")), (Some(save), Some(cancel)));
    assert!(apart(frame(&after, TAKE).unwrap(), save) && apart(frame(&after, TAKE).unwrap(), cancel));
    refused_by(&h, "is used by “Sketchpad”", || { actions::probe(&h, "save-editor"); });
    assert_eq!(fs::read(&h.config).unwrap(), bytes);
    press(&h, TAKES);
    actions::saved(&h);
    assert_eq!(actions::command(&h, "fixture.canvas")["hotkey"], "alt+cmd+j");
}
#[test]
fn a_built_in_command_with_a_taken_hotkey_is_not_turned_on() {
    let h = host_with("light", |_, config| {
        config["commands"].as_array_mut().unwrap().push(json!({"id":"builtin.lock-screen","title":"Lock Screen","kind":"builtin","target":"lock-screen","aliases":[],"hotkey":"alt+cmd+j","enabled":false}));
    });
    let before = actions::config(&h);
    assert_eq!(h.rpc(&json!({"op":"show","mode":"settings"}))["ok"], true);
    let read = || settings(&h, "settings-read", json!({}));
    until("Settings", || status(&h), |s| s["managementUI"]["visible"] == true);
    settings(&h, "library-tab", json!({"tab":"general"}));
    let page = until("General", read, |v| v["visible"] == true && v["surface"]["tab"] == "general" && v["surface"]["busy"] == false);
    let index = page["buttons"].as_array().unwrap().iter().position(|button| button["label"] == "Lock Screen").unwrap();
    settings(&h, "settings-control", json!({"index":index}));
    until("the reason", read, |v| v["surface"]["busy"] == false && v["surface"]["message"] == "⌥ ⌘ J is used by “Sketchpad”. Change one of the two hotkeys first.");
    assert_eq!(actions::config(&h), before);
}
#[test]
fn a_setting_that_turns_on_a_refused_hotkey_names_it() {
    let h = host_with("light", |_, config| {
        config["commands"].as_array_mut().unwrap().push(json!({"id":"builtin.lock-screen","title":"Lock Screen","kind":"builtin","target":"lock-screen","aliases":[],"hotkey":"alt+cmd+k","enabled":false}));
    });
    fs::write(h.base.join("fail-code"), K.to_string()).unwrap();
    let before = actions::config(&h);
    assert_eq!(h.rpc(&json!({"op":"show","mode":"settings"}))["ok"], true);
    let read = || settings(&h, "settings-read", json!({}));
    until("Settings", || status(&h), |s| s["managementUI"]["visible"] == true);
    settings(&h, "library-tab", json!({"tab":"general"}));
    let page = until("General", read, |v| v["visible"] == true && v["surface"]["tab"] == "general" && v["surface"]["busy"] == false);
    let index = page["buttons"].as_array().unwrap().iter().position(|button| button["label"] == "Lock Screen").unwrap();
    settings(&h, "settings-control", json!({"index":index}));
    until("the reason", read, |v| v["surface"]["busy"] == false && v["surface"]["message"] == "macOS or another app uses ⌥ ⌘ K of “Lock Screen”. Change that hotkey first.");
    assert_eq!(actions::config(&h), before);
}
#[test]
fn a_repaired_configuration_loads_although_a_hotkey_is_taken() {
    let mut h = host("light");
    let config = actions::config(&h);
    h.stop(true);
    fs::write(&h.config, "{").unwrap();
    fs::remove_file(h.profile.join("config.last-good.json")).unwrap();
    fs::write(h.base.join("fail-code"), J.0.to_string()).unwrap();
    h.start();
    h.settled(|s| s["configError"].is_string() && s["keyboardGeneration"].as_u64().unwrap_or(0) > 0);
    h.replace(&config, None);
    h.settled(|s| s["configError"].is_null() && s["keyboardError"] == LOST);
    assert_eq!(actions::config(&h), config);
}
#[test]
fn a_script_of_the_folder_is_named_as_in_the_list() {
    let h = host_with("dark", |h, config| {
        let folder = h.profile.join("scripts");
        fs::create_dir(&folder).unwrap();
        fs::write(folder.join("tidy.sh"), "#!/bin/sh\n# ruycast: title = Tidy the desktop\nprintf done\n").unwrap();
        fs::set_permissions(folder.join("tidy.sh"), std::os::unix::fs::PermissionsExt::from_mode(0o700)).unwrap();
        config["commands"].as_array_mut().unwrap().push(json!({"id":"scripts/tidy.sh","title":"Older name","kind":"script","target":folder.join("tidy.sh"),"aliases":[],"hotkey":"alt+cmd+k"}));
    });
    record(&h, "canvasfixture", (40, CMD | OPT, "k"));
    attempt(&h, "⌥ ⌘ K is used by “Tidy the desktop”. Use it here and it loses its hotkey, or record another hotkey.");
}
