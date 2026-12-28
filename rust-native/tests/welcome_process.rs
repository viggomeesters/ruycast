//! The guide of a first start and the lists that show nothing, on isolated
//! profiles in a hidden host.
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

const RETURN: (u32, &str) = (36, "\r");
const ESCAPE: (u32, &str) = (53, "");

fn settings(h: &Bridge, action: &str, fields: Value) -> Value {
    let mut fields = fields;
    fields["surface"] = json!("settings");
    h.probe(action, fields)
}
fn until(h: &Bridge, what: &str, read: impl Fn(&Bridge) -> Value, wanted: impl Fn(&Value) -> bool) -> Value {
    let deadline = Instant::now() + Duration::from_secs(6);
    loop {
        let value = read(h);
        if wanted(&value) {
            return value;
        }
        assert!(Instant::now() < deadline, "{what}: {value}");
        thread::sleep(Duration::from_millis(20));
    }
}
fn guide(h: &Bridge, step: usize) -> Value {
    until(h, &format!("step {step}"), |h| settings(h, "settings-read", json!({})), |v| v["visible"] == true && v["surface"]["guide"]["step"] == step && v["surface"]["busy"] == false)
}
fn says(value: &Value, text: &str) -> bool {
    value["text"].as_array().unwrap().iter().any(|own| own.as_str().is_some_and(|own| own.contains(text)))
}
fn click(h: &Bridge, label: &str) {
    let page = settings(h, "settings-read", json!({}));
    let index = page["buttons"].as_array().unwrap().iter().position(|button| button["label"] == label).unwrap_or_else(|| panic!("no {label}: {}", page["buttons"]));
    settings(h, "settings-control", json!({"index":index}));
}
fn key(h: &Bridge, (code, chars): (u32, &str)) {
    settings(h, "key-event", json!({"code":code,"flags":0,"chars":chars}));
}
/// Return in the launcher, or with Command, and also when it is held down.
fn enter(h: &Bridge, flags: u64, repeat: bool) {
    h.probe("key-event", json!({"code":36,"flags":flags,"chars":"\r","repeat":repeat}));
}
const COMMAND: u64 = 1 << 20;
fn closed(h: &Bridge) {
    until(h, "the guide closes", |h| h.rpc(&json!({"op":"status"}))["result"].clone(), |v| v["managementUI"]["visible"] == false);
}
fn capture(h: &Bridge, name: &str, management: bool) {
    let (fields, file) = if management { (json!({"surface":"settings"}), "native-settings-probe.png") } else { (json!({}), "native-probe.png") };
    h.probe("screenshot", fields);
    if let Some(evidence) = std::env::var_os("RUYCAST_NATIVE_EVIDENCE_DIR") {
        let directory = PathBuf::from(evidence).join("first-run");
        fs::create_dir_all(&directory).unwrap();
        fs::copy(h.profile.join(file), directory.join(format!("{name}.png"))).unwrap();
    }
}
/// A profile that nobody used, in a host that asks for the guide.
fn unused() -> Bridge {
    let mut h = Bridge::new(Config::current(), false);
    fs::remove_file(&h.config).unwrap();
    h.env.insert("RUYCAST_NATIVE_TEST_WELCOME".into(), "1".into());
    h
}
#[test]
fn a_first_start_opens_the_guide_which_never_asks_by_itself() {
    let mut h = unused();
    h.start();
    let page = guide(&h, 0);
    assert_eq!(page["focused"], "Continue");
    assert!(says(&page, "Welcome to Ruycast") && !says(&page, "macOS also uses"), "{page}");
    let marker = h.profile.join("welcome-pending");
    assert_eq!(fs::read_to_string(&marker).unwrap(), "0");
    // Control-Option-Space belongs to the input sources of macOS.
    h.rpc(&json!({"op":"welcome.fixture","inputSources":2,"symbolicHotkeys":{"61":{"enabled":true,"value":{"parameters":[32,49,786432]}}}}));
    let page = until(&h, "a warning", |h| settings(h, "settings-read", json!({})), |v| says(v, "macOS also uses"));
    assert!(says(&page, "input source"), "{page}");
    click(&h, "Keyboard Settings…");
    let opened = until(&h, "keyboard settings", |h| settings(h, "settings-read", json!({}))["opened"].clone(), |v| v.as_array().unwrap().len() == 1);
    assert!(opened[0].as_str().unwrap().contains("Keyboard"), "{opened}");
    key(&h, RETURN);
    let page = guide(&h, 1);
    assert_eq!(page["focused"], "Continue");
    assert_eq!(page["opened"].as_array().unwrap().len(), 1, "a page of the guide asked by itself");
    for name in ["Accessibility", "Input Monitoring", "Safari"] {
        assert!(says(&page, name), "{name}: {page}");
    }
    // First macOS asks; when that was refused, its settings open.
    for expected in ["ask-accessibility", "Privacy_Accessibility"] {
        click(&h, "Allow Accessibility…");
        until(&h, expected, |h| settings(h, "settings-read", json!({}))["opened"].clone(), |v| v.as_array().unwrap().last().unwrap().as_str().unwrap().contains(expected));
    }
    settings(&h, "settings-focus", json!({"label":"Allow Accessibility…"}));
    settings(&h, "guide-allowed", json!({"accessibility":true,"inputMonitoring":false}));
    let page = until(&h, "the new state", |h| settings(h, "settings-read", json!({})), |v| says(v, "Allowed"));
    assert!(!says(&page, "Allow Accessibility…") && says(&page, "Allow Input Monitoring…"), "{page}");
    assert_eq!((&page["focused"], &page["announced"]), (&json!("Continue"), &json!("Accessibility is allowed.")));
    // Another look without a change does nothing.
    let revision = |h: &Bridge| h.rpc(&json!({"op":"status"}))["result"]["managementUI"]["revision"].clone();
    let before = revision(&h);
    settings(&h, "guide-allowed", json!({"accessibility":true,"inputMonitoring":false}));
    thread::sleep(Duration::from_millis(100));
    assert_eq!(revision(&h), before);
    // macOS wants a restart after a permission: the guide goes on.
    h.stop(true);
    h.start();
    guide(&h, 1);
    click(&h, "Continue");
    let page = guide(&h, 2);
    assert!(says(&page, "stay in a file on this Mac") && says(&page, "has not started"), "{page}");
    // Return is for the switch while that has the keyboard.
    settings(&h, "settings-focus", json!({"label":"Keep Clipboard History"}));
    key(&h, RETURN);
    let page = until(&h, "history off", |h| settings(h, "settings-read", json!({})), |v| v["surface"]["busy"] == false && v["surface"]["configuration"]["clipboard"]["enabled"] == false);
    assert_eq!(page["surface"]["configuration"]["clipboard"]["limit"], default_config()["clipboard"]["limit"]);
    click(&h, "Back");
    guide(&h, 1);
    click(&h, "Continue");
    guide(&h, 2);
    click(&h, "Continue");
    guide(&h, 3);
    for _ in 0..2 {
        click(&h, "Open Launcher");
        thread::sleep(Duration::from_millis(100));
        until(&h, "the launcher", |h| h.rpc(&json!({"op":"status"}))["result"].clone(), |v| v["nativeUI"]["visible"] == true);
    }
    assert!(marker.exists());
    click(&h, "Done");
    closed(&h);
    assert!(!marker.exists());
    h.stop(true);
    h.start();
    assert_eq!(h.rpc(&json!({"op":"status"}))["result"]["managementUI"]["visible"], false);
}
#[test]
fn the_guide_stays_away_from_everybody_else_and_opens_when_asked() {
    let visible = |h: &Bridge| h.rpc(&json!({"op":"status"}))["result"]["managementUI"]["visible"].clone();
    // A profile that is in use, and a host that does not ask for the guide.
    let mut used = Bridge::new(Config::current(), false);
    used.env.insert("RUYCAST_NATIVE_TEST_WELCOME".into(), "1".into());
    used.start();
    assert_eq!(visible(&used), false);
    let mut quiet = unused();
    quiet.env.remove(std::ffi::OsStr::new("RUYCAST_NATIVE_TEST_WELCOME"));
    quiet.start();
    assert_eq!(visible(&quiet), false);
    assert!(!quiet.profile.join("welcome-pending").exists());

    assert_eq!(used.cli(&["welcome"])["ok"], true);
    guide(&used, 0);
    click(&used, "Continue");
    guide(&used, 1);
    key(&used, ESCAPE);
    closed(&used);
    assert!(!used.profile.join("welcome-pending").exists());
    // Settings opens with its own pages again, and has a way back.
    used.rpc(&json!({"op":"show","mode":"settings"}));
    until(&used, "general", |h| settings(h, "settings-read", json!({})), |v| v["surface"]["tab"] == "general");
    settings(&used, "library-tab", json!({"tab":"advanced"}));
    until(&used, "advanced", |h| settings(h, "settings-read", json!({})), |v| v["surface"]["tab"] == "advanced");
    click(&used, "Open Guide");
    guide(&used, 0);
    click(&used, "Skip Guide");
    closed(&used);
}
#[test]
fn a_hotkey_of_another_command_is_refused_with_its_name() {
    let mut h = Bridge::new(Config::current(), false);
    let mut config = default_config();
    config["commands"][0]["hotkey"] = json!("cmd+shift+9");
    let title = config["commands"][0]["title"].as_str().unwrap().to_owned();
    h.replace(&config, None);
    h.start();
    h.rpc(&json!({"op":"show","mode":"welcome"}));
    guide(&h, 0);
    settings(&h, "settings-record", json!({"index":0}));
    until(&h, "recording", |h| settings(h, "settings-read", json!({})), |v| v["recording"][0] == true);
    settings(&h, "key-event", json!({"code":25,"flags":(1u64 << 20) | (1 << 17),"chars":"9"}));
    let page = until(&h, "a refusal", |h| settings(h, "settings-read", json!({})), |v| v["surface"]["message"] != "" && v["surface"]["busy"] == false);
    assert!(page["surface"]["message"].as_str().unwrap().contains(&format!("“{title}”")), "{page}");
    layout_rules::check(&settings(&h, "launcher-layout-read", json!({})), &["Continue", "is used by", "Use Here Instead"]);
}
#[test]
fn every_step_fits_at_each_size_and_theme() {
    let mut h = Bridge::new(Config::current(), false);
    h.start();
    h.rpc(&json!({"op":"show","mode":"welcome"}));
    for theme in ["light", "dark"] {
        let mut config = default_config();
        config["theme"] = json!(theme);
        h.replace(&config, None);
        h.rpc(&json!({"op":"reload"}));
        until(&h, theme, |h| settings(h, "settings-read", json!({})), |v| v["surface"]["configuration"]["theme"] == theme && v["surface"]["busy"] == false);
        h.rpc(&json!({"op":"welcome.fixture","inputSources":2,"symbolicHotkeys":{"61":{"enabled":true,"value":{"parameters":[32,49,786432]}}}}));
        for (step, expected) in [
            (0, &["Welcome to Ruycast", "Open Launcher", "macOS also uses", "Keyboard Settings…"][..]),
            (1, &["Allow What You Want to Use", "Accessibility", "Input Monitoring", "Safari"]),
            (2, &["Clipboard History", "Keep Clipboard History"]),
            (3, &["Try It", "Your Hotkey", "Open Launcher"]),
        ] {
            settings(&h, "guide-allowed", json!({"accessibility":true,"inputMonitoring":false}));
            guide(&h, step);
            for (width, height) in [(680, 480), (760, 650), (1100, 760)] {
                settings(&h, "dashboard-size", json!({"width":width,"height":height}));
                let page = settings(&h, "settings-read", json!({}));
                println!("step {step} in {theme} at {width}");
                layout_rules::check(&page["layout"], expected);
                layout_rules::check(&page["barLayout"], &[if step == 3 { "Done" } else { "Skip Guide" }, "Step "]);
                capture(&h, &format!("guide-{step}-{theme}-{width}"), true);
                layout_rules::check(&settings(&h, "launcher-layout-read", json!({})), &["General", if step == 3 { "Done" } else { "Continue" }]);
            }
            if step < 3 {
                click(&h, "Continue");
            }
        }
        for step in (0..3).rev() {
            click(&h, "Back");
            guide(&h, step);
        }
    }
}
fn launcher(h: &Bridge, what: &str, title: &str) -> Value {
    until(h, what, |h| h.probe("read", json!({})), |v| v["screenText"].as_array().unwrap().iter().any(|text| text == title))
}
#[test]
fn every_empty_list_says_what_to_do_and_does_it() {
    let mut h = Bridge::new(Config::current(), false);
    let mut config = default_config();
    // Nothing of the user's own.
    config["commands"].as_array_mut().unwrap().retain(|command| command["kind"] == "builtin" || command["kind"] == "window");
    h.replace(&config, None);
    h.start();
    for theme in ["light", "dark"] {
        config["theme"] = json!(theme);
        config["clipboard"]["enabled"] = json!(true);
        h.replace(&config, None);
        h.rpc(&json!({"op":"reload"}));
        h.settled(|_| true);
        for (mode, title, button) in [
            ("snippets", "No snippets yet", "New Snippet"),
            ("files", "Search files and folders", "Search Everything"),
            ("utility-username-history", "No usernames yet", "Search Everything"),
            ("clipboard", "Clipboard is empty", "Clipboard Settings"),
        ] {
            h.rpc(&json!({"op":"show","mode":mode}));
            launcher(&h, mode, title);
            capture(&h, &format!("empty-{mode}-{theme}"), false);
            let layout = h.probe("launcher-layout-read", json!({}));
            layout_rules::check(&layout, &[title, button]);
            let place = |name: &str| layout_rules::Frame::of(&layout["parts"].as_array().unwrap().iter().find(|part| part["kind"] == "button" && part["name"].as_str().unwrap().contains(name)).unwrap()["frame"]);
            assert!(place(button).y > place("Actions").top(), "{mode}: the button is on the bar: {layout}");
        }
        // Only ⌘Return resumes recording.
        let paused = |h: &Bridge| h.rpc(&json!({"op":"status"}))["result"]["clipboardPaused"].clone();
        h.rpc(&json!({"op":"clipboard.pause","paused":true}));
        launcher(&h, "paused", "Clipboard history is paused");
        enter(&h, 0, false);
        thread::sleep(Duration::from_millis(100));
        assert_eq!(paused(&h), true);
        enter(&h, COMMAND, false);
        until(&h, "recording again", paused, |v| v == false);
        launcher(&h, "resumed", "Clipboard is empty");
        // A filter, and history that is off.
        h.probe("clipboard-control", json!({"operation":"filter:Images"}));
        launcher(&h, "filter", "No images in your history");
        capture(&h, &format!("empty-clipboard-filter-{theme}"), false);
        h.probe("empty-press", json!({}));
        launcher(&h, "no filter", "Clipboard is empty");
        config["clipboard"]["enabled"] = json!(false);
        h.replace(&config, None);
        h.rpc(&json!({"op":"reload"}));
        launcher(&h, "off", "Clipboard history is off");
        capture(&h, &format!("empty-clipboard-off-{theme}"), false);
        layout_rules::check(&h.probe("launcher-layout-read", json!({})), &["Clipboard history is off", "Clipboard Settings"]);
        h.probe("empty-press", json!({}));
        until(&h, "clipboard settings", |h| h.rpc(&json!({"op":"status"}))["result"].clone(), |v| v["managementUI"]["visible"] == true);

        // A search without results: the button and ⌘Return clear it. Plain
        // Return never does, also not held down or pressed twice.
        for press in [true, false] {
            h.rpc(&json!({"op":"show","query":"zzqx","mode":if press { "snippets" } else { "quicklinks" }}));
            launcher(&h, "no results", if press { "No snippets found" } else { "No quicklinks found" });
            for repeat in [false, false, true] { enter(&h, 0, repeat); }
            enter(&h, COMMAND, true);
            thread::sleep(Duration::from_millis(100));
            assert_eq!(h.probe("read", json!({}))["modelQuery"], "zzqx");
            if press {
                capture(&h, &format!("empty-search-{theme}"), false);
                h.probe("empty-press", json!({}));
            } else {
                enter(&h, COMMAND, false);
            }
            until(&h, "a clear search", |h| h.probe("read", json!({})), |v| v["modelQuery"] == "");
        }
        h.rpc(&json!({"op":"show","mode":"snippets"}));
        launcher(&h, "snippets", "No snippets yet");
        h.probe("empty-press", json!({}));
        until(&h, "a new snippet", |h| h.probe("read", json!({})), |v| v["formVisible"] == true);

        for (tab, filter, title, button) in [("snippets", "all", "No snippets yet", "New Snippet"), ("commands", "disabled", "Every command is on", "Show All Commands"), ("commands", "script", "No scripts yet", "New Script")] {
            h.rpc(&json!({"op":"show","mode":"settings"}));
            settings(&h, "library-tab", json!({"tab":tab}));
            settings(&h, "library-filter", json!({"filter":filter}));
            until(&h, title, |h| settings(h, "read", json!({})), |v| v["screenText"].as_array().unwrap().iter().any(|text| text == title));
            capture(&h, &format!("empty-settings-{tab}-{filter}-{theme}"), true);
            layout_rules::check(&settings(&h, "launcher-layout-read", json!({})), &[title, button]);
            if filter == "disabled" {
                // Return in the search field does nothing, on the button it does.
                key(&h, RETURN);
                thread::sleep(Duration::from_millis(100));
                assert_eq!(settings(&h, "read", json!({}))["rows"], 0);
                settings(&h, "empty-focus", json!({}));
                key(&h, RETURN);
                until(&h, "all commands", |h| settings(h, "read", json!({})), |v| v["rows"].as_u64().unwrap() > 0);
            }
        }
    }
}
#[test]
fn a_missing_permission_is_explained_with_the_way_to_give_it() {
    let mut h = Bridge::new(Config::current(), false);
    h.env.insert("RUYCAST_NATIVE_TEST_SYSTEM_SEARCH".into(), "owned".into());
    let mut config = default_config();
    for theme in ["light", "dark"] {
        config["theme"] = json!(theme);
        h.replace(&config, None);
        if theme == "light" { h.start(); } else { h.rpc(&json!({"op":"reload"})); }
        for (variant, title, button) in [("denied", "Could not show windows", "Open Accessibility Settings"), ("empty", "No windows yet", "Refresh")] {
            assert_eq!(h.rpc(&json!({"op":"system.fixture","action":"window-variant","variant":variant}))["ok"], true);
            h.rpc(&json!({"op":"show","mode":"windows","query":""}));
            launcher(&h, variant, title);
            capture(&h, &format!("empty-windows-{variant}-{theme}"), false);
            layout_rules::check(&h.probe("launcher-layout-read", json!({})), &[title, button]);
            h.probe("empty-press", json!({}));
        }
        let opened = h.probe("settings-read", json!({}))["opened"].clone();
        assert!(opened.as_array().unwrap().last().unwrap().as_str().unwrap().contains("Privacy_Accessibility"), "{opened}");
    }
}
#[test]
fn a_form_that_is_open_in_settings_keeps_its_text() {
    let mut h = Bridge::new(Config::current(), false);
    h.start();
    h.rpc(&json!({"op":"show","mode":"settings"}));
    settings(&h, "library-tab", json!({"tab":"snippets"}));
    until(&h, "snippets", |h| settings(h, "read", json!({})), |v| v["screenText"].as_array().unwrap().iter().any(|text| text == "Snippets"));
    settings(&h, "library-add", json!({"kind":"snippet"}));
    until(&h, "a form", |h| settings(h, "read", json!({})), |v| v["formVisible"] == true);
    settings(&h, "command-input", json!({"key":"title","text":"Half a thought"}));
    let title = |h: &Bridge| settings(h, "command-read", json!({}))["value"]["title"].clone();
    assert_eq!(title(&h), "Half a thought");
    let reply = h.rpc(&json!({"op":"show","mode":"welcome"}));
    assert!(reply["ok"] == false && reply["error"].as_str().unwrap().contains("open form"), "{reply}");
    assert_eq!(h.rpc(&json!({"op":"execute","id":"builtin.welcome"}))["ok"], true);
    h.rpc(&json!({"op":"show","mode":"clipboard"}));
    launcher(&h, "clipboard", "Clipboard is empty");
    h.probe("empty-press", json!({}));
    thread::sleep(Duration::from_millis(200));
    let form = settings(&h, "read", json!({}));
    assert!(form["formVisible"] == true && title(&h) == "Half a thought", "{form}");
}
#[test]
fn a_configuration_from_the_terminal_still_gets_the_guide() {
    let mut h = unused();
    assert_eq!(h.cli(&["config", "init"])["ok"], true);
    assert_eq!(fs::read_to_string(h.profile.join("welcome-pending")).unwrap(), "0");
    h.start();
    guide(&h, 0);
    // Not over a profile that is in use.
    h.stop(true);
    fs::remove_file(h.profile.join("welcome-pending")).unwrap();
    assert_eq!(h.cli(&["config", "init"])["ok"], true);
    assert!(!h.profile.join("welcome-pending").exists());
}
