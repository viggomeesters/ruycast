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
    let mut h = host_for_role(&[], false, true, true, None, "NativeKeyboard");
    let mut config = default_config();
    config["theme"] = json!(theme);
    let own = commands(&h);
    config["commands"].as_array_mut().unwrap().extend(own.as_array().unwrap().iter().cloned());
    h.replace(&config, None);
    h.start();
    h.settled(|s| s["keyboardGeneration"].as_u64().unwrap_or(0) > 0);
    h
}
pub fn settings(h: &Bridge, action: &str, fields: Value) -> Value {
    let mut fields = fields;
    fields["surface"] = json!("settings");
    h.probe(action, fields)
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
pub fn record(h: &Bridge, query: &str, key: (u32, u64, &str)) {
    actions::show(h, query);
    actions::hotkey(h);
    press(h, key);
}
pub fn attempt(h: &Bridge, text: &str) -> Value {
    actions::view(h, |v| text_contains(v, text) && v["editorSaving"] == false && v["editorRequestPending"] == false)
}
/// Presses the hotkey as macOS would, and tells which command that ran.
pub fn runs(h: &Bridge, expected: &str) {
    for name in ["sketch", "canvas", "notes"] {
        let _ = fs::remove_file(h.base.join(name));
    }
    h.settled(|s| s["recordingShortcut"] == false);
    assert_eq!(emit(h, J.0, J_SYSTEM, json!({})), json!([0]));
    until("the hotkey runs its command", || json!(["sketch", "canvas", "notes"].map(|name| h.base.join(name).exists())), |ran| {
        ran == &json!(["sketch", "canvas", "notes"].map(|name| name == expected))
    });
}
/// Keeps a picture of Settings, when someone wants it.
pub fn picture(h: &Bridge, name: &str) {
    if let Some(evidence) = std::env::var_os("RUYCAST_NATIVE_EVIDENCE_DIR") {
        settings(h, "screenshot", json!({}));
        fs::copy(h.profile.join("native-settings-probe.png"), std::path::PathBuf::from(evidence).join(format!("{name}.png"))).unwrap();
    }
}
