//! Removing a hotkey in every form that records one: with the keys, with the
//! button beside it, in the file and for macOS.
#![cfg(feature = "test-tools")]
#[allow(dead_code)]
#[path = "support/hotkey_host.rs"]
mod hotkey_host;
use hotkey_host::{
    native_keyboard::{actions::{self, native_bridge::Bridge, text_contains, CMD}, emit},
    *,
};
use ruycast_native::layout_rules;
use serde_json::{json, Value};

const REMOVE: &str = "Remove Hotkey";
const DELETE: (u32, u64, &str) = (51, 0, "\u{7f}");
const HINT: &str = "Press the keys. Esc cancels, Delete removes the hotkey.";

fn settings_key(h: &Bridge, (code, flags, chars): (u32, u64, &str)) {
    settings(h, "key-event", json!({"code":code,"flags":flags,"chars":chars}));
}
fn row(h: &Bridge, query: &str, id: &str) {
    assert_eq!(h.rpc(&json!({"op":"show","mode":"settings","query":query}))["ok"], true);
    until("the row", || settings(h, "read", json!({})), |v| v["selectedId"] == id && v["input"] == query && v["inlineVisible"] == false && v["formVisible"] == false);
}
/// Settings > Commands > Edit Command, for the command with the hotkey.
fn edit(h: &Bridge) -> Value {
    row(h, "sketchfixture", "fixture.sketch");
    settings_key(h, (36, 0, "\r"));
    until("the form", || settings(h, "read", json!({})), |v| v["formVisible"] == true && v["editorId"] == "fixture.sketch")
}
fn form(h: &Bridge, what: &str, wanted: impl Fn(&Value) -> bool) -> Value {
    until(what, || settings(h, "read", json!({})), |v| v["editorSaving"] == false && v["editorRequestPending"] == false && wanted(v))
}
fn without(config: &Value) -> Value {
    let mut config = config.clone();
    for command in config["commands"].as_array_mut().unwrap() {
        if command["id"] == "fixture.sketch" {
            command.as_object_mut().unwrap().remove("hotkey").unwrap();
        }
    }
    config
}
/// The names of the buttons in view, as VoiceOver has them.
fn has_button(h: &Bridge) -> bool {
    let layout = settings(h, "launcher-layout-read", json!({}));
    layout["controls"].as_array().unwrap_or(layout["parts"].as_array().unwrap()).iter().any(|part| part.to_string().contains(REMOVE))
}
/// macOS does not know the hotkey, and it stays away after a restart.
fn gone(h: &mut Bridge) {
    h.settled(|s| s["recordingShortcut"] == false);
    assert_eq!(emit(h, J.0, J_SYSTEM, json!({})), json!([-9874]));
    assert!(!h.base.join("sketch").exists());
}

#[test]
fn delete_and_save_in_the_edit_form_remove_the_hotkey() {
    let mut h = host("light");
    let before = actions::config(&h);
    edit(&h);
    settings(&h, "record", json!({}));
    form(&h, "recording", |v| v["recording"] == true);
    settings_key(&h, DELETE);
    form(&h, "no hotkey", |v| v["recording"] == false && !text_contains(v, "⌥ ⌘ J"));
    assert_eq!(actions::config(&h), before, "Save decides");
    settings_key(&h, (36, CMD, "\r"));
    form(&h, "the form closes", |v| v["formVisible"] == false);
    assert_eq!(actions::config(&h), without(&before));
    gone(&mut h);
}
#[test]
fn the_edit_form_has_a_button_that_counts_after_save() {
    let mut h = host("light");
    let before = actions::config(&h);
    edit(&h);
    layout_rules::check(&settings(&h, "launcher-layout-read", json!({})), &["Runs it from any app.", REMOVE]);
    // While it listens the form says what the keys do.
    settings(&h, "record", json!({}));
    form(&h, "the hint", |v| v["recording"] == true && text_contains(v, HINT));
    assert!(has_button(&h));
    // Tab leaves the recorder for the button beside it.
    settings_key(&h, (48, 0, "\t"));
    form(&h, "the usual hint", |v| v["recording"] == false && text_contains(v, "Runs it from any app.") && text_contains(v, "⌥ ⌘ J"));
    assert_eq!(settings(&h, "form-focus", json!({}))["focused"], REMOVE);
    // Cancel keeps the hotkey.
    settings(&h, "remove-hotkey", json!({}));
    form(&h, "no hotkey", |v| text_contains(v, "Record Hotkey"));
    assert!(!has_button(&h));
    assert_eq!(settings(&h, "form-focus", json!({}))["announced"], "Hotkey removed");
    settings_key(&h, (53, 0, ""));
    form(&h, "the form closes", |v| v["formVisible"] == false);
    assert_eq!(actions::config(&h), before);
    // Save removes it.
    edit(&h);
    settings(&h, "remove-hotkey", json!({}));
    form(&h, "no hotkey", |v| text_contains(v, "Record Hotkey"));
    settings_key(&h, (36, CMD, "\r"));
    form(&h, "the form closes", |v| v["formVisible"] == false);
    assert_eq!(actions::config(&h), without(&before));
    gone(&mut h);
    // A command without a hotkey has nothing to remove.
    edit(&h);
    assert!(!has_button(&h));
}
#[test]
fn the_small_form_and_the_row_remove_it_at_once() {
    let mut h = host("dark");
    let before = actions::config(&h);
    actions::show(&h, "sketchfixture");
    actions::hotkey(&h);
    actions::view(&h, |v| text_contains(v, HINT));
    layout_rules::check(&h.probe("launcher-layout-read", json!({})), &["Press hotkey", REMOVE]);
    h.probe("remove-hotkey", json!({}));
    actions::saved(&h);
    assert_eq!(actions::config(&h), without(&before));
    gone(&mut h);
    // The key is free for another command.
    record(&h, "canvasfixture", J);
    actions::saved(&h);
    runs(&h, "canvas");
    // The row of a command in Settings.
    row(&h, "canvasfixture", "fixture.canvas");
    settings(&h, "inline-hotkey", json!({"id":"fixture.canvas"}));
    form(&h, "the recorder in the row", |v| v["recording"] == true && v["inlineVisible"] == true && v["editorId"] == "fixture.canvas");
    layout_rules::check(&settings(&h, "launcher-layout-read", json!({})), &["Press hotkey", REMOVE]);
    settings(&h, "remove-hotkey", json!({}));
    form(&h, "the row closes", |v| v["inlineVisible"] == false);
    assert_eq!(actions::config(&h), without(&before));
}
#[test]
fn a_removed_hotkey_stays_away_after_a_restart_and_the_launcher_keeps_its_own() {
    let mut h = host("light");
    let mut config = actions::config(&h);
    for command in config["commands"].as_array_mut().unwrap() {
        if command["id"] == "fixture.sketch" { command["importedHotkey"] = json!("alt+cmd+j"); }
    }
    h.replace(&config, None);
    assert_eq!(h.rpc(&json!({"op":"reload"}))["ok"], true);
    // A discovered app has no entry in the file until something is saved.
    edit(&h);
    settings(&h, "remove-hotkey", json!({}));
    form(&h, "no hotkey", |v| text_contains(v, "Record Hotkey"));
    settings_key(&h, (36, CMD, "\r"));
    form(&h, "the form closes", |v| v["formVisible"] == false);
    let sketch = actions::command(&h, "fixture.sketch");
    assert!(sketch.get("hotkey").is_none() && sketch.get("importedHotkey").is_none(), "{sketch}");
    let after = actions::config(&h);
    h.stop(true);
    h.start();
    h.settled(|s| s["keyboardGeneration"].as_u64().unwrap_or(0) > 0);
    assert_eq!(actions::config(&h), after);
    gone(&mut h);
    h.rpc(&json!({"op":"show","mode":"settings"}));
    settings(&h, "library-tab", json!({"tab":"general"}));
    until("General", || settings(&h, "settings-read", json!({})), |v| v["visible"] == true && v["surface"]["tab"] == "general" && v["surface"]["busy"] == false);
    assert!(!has_button(&h));
    settings(&h, "settings-record", json!({"index":0}));
    until("recording", || settings(&h, "settings-read", json!({})), |v| v["recording"][0] == true);
    settings_key(&h, DELETE);
    until("not recording", || settings(&h, "settings-read", json!({})), |v| v["recording"][0] == false);
    assert_eq!(actions::config(&h), after);
}
