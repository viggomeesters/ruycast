//! Three commands of our own in a hidden host with the keyboard fixture.
#[allow(dead_code)]
#[path = "native_keyboard.rs"]
pub mod native_keyboard;
use native_keyboard::{
    actions::{self, native_bridge::{runtime_host::default_config, Bridge}, text_contains, CMD, OPT, SHIFT},
    emit, host_for_role,
};
use serde_json::{json, Value};
use std::{
    fs, thread,
    time::{Duration, Instant},
};

pub const TAKE: &str = "Use Here Instead";
/// ⌥⌘J, as a key press in a window and as macOS registers it.
pub const J: (u32, u64, &str) = (38, CMD | OPT, "j");
pub const J_SYSTEM: u32 = 256 + 2048;

/// Two commands that leave a file when they run, and a third without a hotkey.
pub fn commands(h: &Bridge) -> Value {
    let command = |name: &str, title: &str, key: Option<&str>| {
        let mut value = json!({"id":format!("fixture.{name}"),"title":title,"kind":"script","target":"/usr/bin/touch","arguments":[h.base.join(name)],"aliases":[format!("{name}fixture")],"timeout":5});
        if let Some(key) = key {
            value["hotkey"] = json!(key);
        }
        value
    };
    json!([command("sketch", "Sketchpad", Some("alt+cmd+j")), command("canvas", "Canvas", None), command("notes", "Notebook", None)])
}
pub fn host(theme: &str) -> Bridge {
    host_with(theme, |_, _| {})
}
/// The same, after `change` had the folder and the configuration.
pub fn host_with(theme: &str, change: impl FnOnce(&Bridge, &mut Value)) -> Bridge {
    let mut h = host_for_role(&[], false, true, true, None, "NativeKeyboard");
    let mut config = default_config();
    config["theme"] = json!(theme);
    let own = commands(&h);
    config["commands"].as_array_mut().unwrap().extend(own.as_array().unwrap().iter().cloned());
    change(&h, &mut config);
    h.replace(&config, None);
    h.start();
    h.settled(|s| s["keyboardGeneration"].as_u64().unwrap_or(0) > 0);
    h
}
#[track_caller]
pub fn settings(h: &Bridge, action: &str, fields: Value) -> Value {
    let mut fields = fields;
    fields["surface"] = json!("settings");
    // The first look at a page waits until it is drawn, which takes seconds on
    // a busy Mac.
    h.probe_until(action, fields, Instant::now() + Duration::from_secs(10))
}
pub fn until(what: &str, read: impl Fn() -> Value, wanted: impl Fn(&Value) -> bool) -> Value {
    let deadline = Instant::now() + Duration::from_secs(8);
    loop {
        let value = read();
        if wanted(&value) {
            return value;
        }
        assert!(Instant::now() < deadline, "{what}: {value}");
        thread::sleep(Duration::from_millis(15));
    }
}
pub fn press(h: &Bridge, (code, flags, chars): (u32, u64, &str)) {
    actions::key(h, code, flags, chars, false);
}
pub const TAKES: (u32, u64, &str) = (36, CMD | SHIFT, "\r");
pub fn status(h: &Bridge) -> Value {
    h.rpc(&json!({"op":"status"}))["result"].clone()
}
/// Opens the hotkey form of the command with this alias and records a hotkey.
#[track_caller]
pub fn record(h: &Bridge, query: &str, key: (u32, u64, &str)) {
    actions::show(h, query);
    actions::hotkey(h);
    press(h, key);
}
pub fn attempt(h: &Bridge, text: &str) -> Value {
    actions::view(h, |v| text_contains(v, text) && v["editorSaving"] == false && v["editorRequestPending"] == false)
}
/// Does something that the form refuses again, and waits for that new answer:
/// the text of the last one can still be there.
pub fn refused_by(h: &Bridge, text: &str, act: impl FnOnce()) -> Value {
    let before = actions::view(h, |v| v["editorAttempt"].is_u64())["editorAttempt"].as_u64().unwrap();
    act();
    actions::view(h, |v| v["editorAttempt"].as_u64() > Some(before) && text_contains(v, text) && v["editorSaving"] == false && v["editorRequestPending"] == false)
}
/// Presses the hotkey as macOS would, and tells which command that ran.
#[track_caller]
pub fn runs(h: &Bridge, expected: &str) {
    for name in ["sketch", "canvas", "notes"] {
        let _ = fs::remove_file(h.base.join(name));
    }
    h.settled(|s| s["recordingShortcut"] == false);
    assert_eq!(emit(h, J.0, J_SYSTEM, json!({})), json!([0]));
    until("the hotkey runs its command", || json!(["sketch", "canvas", "notes"].map(|name| h.base.join(name).exists())), |ran| {
        ran == &json!(["sketch", "canvas", "notes"].map(|name| name == expected))
    });
    // The command closes the launcher when it is done. A launcher that was open
    // is waited for, or this would close the one that the test opens next.
    h.settled(|s| s["nativeUI"]["visible"] == false);
}
/// Another app takes these keys while Ruycast records, and keeps them. Gives
/// the file that does so: without it the keys are free again.
pub fn lose(h: &Bridge, codes: &str) -> std::path::PathBuf {
    let fault = h.base.join("fail-code");
    actions::show(h, "canvasfixture");
    actions::hotkey(h);
    fs::write(&fault, codes).unwrap();
    actions::probe(h, "cancel-editor");
    actions::saved(h);
    h.settled(|s| s["recordingShortcut"] == false && s["keyboardError"].is_string());
    fault
}
/// Where the button with this name is in the window; a message is longer.
pub fn frame(layout: &Value, name: &str) -> Option<[f64; 4]> {
    let part = layout["parts"].as_array().unwrap().iter().filter(|part| part["name"].as_str().is_some_and(|own| own.starts_with(name))).min_by_key(|part| part["name"].as_str().map(str::len))?;
    Some(std::array::from_fn(|index| part["frame"][index].as_f64().unwrap()))
}
/// Keeps a picture of Settings, when someone wants it.
pub fn picture(h: &Bridge, name: &str) {
    if let Some(evidence) = std::env::var_os("RUYCAST_NATIVE_EVIDENCE_DIR") {
        settings(h, "screenshot", json!({}));
        fs::copy(h.profile.join("native-settings-probe.png"), std::path::PathBuf::from(evidence).join(format!("{name}.png"))).unwrap();
    }
}
/// An installed app that Ruycast finds, and that the user gave right ⌘ C.
pub const APP: &str = "app.dev.fixture.atlas";
pub const LINK: &str = "fixture.link";
/// Right ⌘ C, as a key press in a window.
pub const C: (u32, u64, &str) = (8, CMD | 0x10, "c");
pub fn install(h: &Bridge, id: &str, title: &str) {
    let contents = h.applications.join(format!("{title}.app/Contents"));
    fs::create_dir_all(&contents).unwrap();
    // The folder is there before the file, which comes whole.
    let staged = contents.join("Info.candidate");
    fs::write(&staged, format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?><plist version=\"1.0\"><dict><key>CFBundleIdentifier</key><string>{id}</string><key>CFBundlePackageType</key><string>APPL</string><key>CFBundleName</key><string>{title}</string></dict></plist>")).unwrap();
    fs::rename(staged, contents.join("Info.plist")).unwrap();
}
/// That app and a quicklink, with the Command keys apart.
pub fn app_host(theme: &str) -> Bridge {
    let h = host_with(theme, |h, config| {
        install(h, "dev.fixture.atlas", "Atlas");
        config["separateCommandKeys"] = json!(true);
        config["commands"].as_array_mut().unwrap().extend([
            json!({"id":APP,"title":"Atlas","kind":"app","target":"dev.fixture.atlas","aliases":["atlasfixture"],"hotkey":"right-cmd+c","importedHotkey":"right-cmd+c"}),
            json!({"id":LINK,"title":"Handbook","kind":"url","target":"https://example.invalid/","aliases":["linkfixture"]}),
        ]);
    });
    found(&h);
    h
}
/// The apps are read, and macOS has the hotkeys of the configuration.
fn found(h: &Bridge) {
    h.settled(|s| s["appDiscoveryPending"] == false && s["keyboardGeneration"].as_u64().unwrap_or(0) > 0 && s["hidGeneration"] == s["keyboardGeneration"] && s["recordingShortcut"] == false && s["keyboardError"].is_null());
}
fn titles(h: &Bridge, query: &str) -> Value {
    h.rpc(&json!({"op":"search","query":query,"limit":0}))["result"].as_array().unwrap().iter().filter(|row| row["kind"] == "app").map(|row| row["title"].clone()).collect()
}
/// Restarts, and then finds an app that was installed while Ruycast runs. The
/// configuration stays, and so do the apps in the list.
pub fn restart_and_discover(h: &mut Bridge) {
    let before = actions::config(h);
    h.stop(true);
    h.start();
    found(h);
    assert_eq!(titles(h, "atlas"), json!(["Atlas"]));
    install(h, "dev.fixture.meridian", "Meridian");
    let deadline = Instant::now() + Duration::from_secs(25);
    while titles(h, "meridian") != json!(["Meridian"]) {
        assert!(Instant::now() < deadline, "the new app was not found");
        thread::sleep(Duration::from_millis(50));
    }
    found(h);
    assert_eq!(titles(h, "atlas"), json!(["Atlas"]), "not a second one without the override");
    assert_eq!(actions::config(h), before);
}
/// Presses right ⌘ C in any app, and tells which command it ran.
pub fn right_c(h: &Bridge, expected: Option<&str>) {
    found(h);
    let ran = || -> Vec<Value> {
        h.rpc(&json!({"op":"logs"}))["result"].as_array().unwrap().iter().filter(|row| row["source"] == "hotkey" && row["phase"] == "command.start").map(|row| row["commandID"].clone()).collect()
    };
    let before = ran();
    for kind in [10, 11] {
        let event = h.probe("keyboard-hid", json!({"control":"event","type":kind,"key":8,"flags":(1u32 << 20) | 16}));
        assert_eq!(event["event"]["consumed"], expected.is_some(), "{event}");
    }
    if let Some(id) = expected {
        until("the hotkey runs its command", || json!(ran()), |now| now.as_array().unwrap().len() > before.len());
        assert_eq!(ran().iter().filter(|row| **row == json!(id)).count(), before.iter().filter(|row| **row == json!(id)).count() + 1);
    }
    h.settled(|_| true);
    assert_eq!(ran().len(), before.len() + usize::from(expected.is_some()));
}
