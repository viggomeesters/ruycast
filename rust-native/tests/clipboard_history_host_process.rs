//! Actual hidden history host with a private complete Rust SDK and named boards.
#![cfg(feature = "test-tools")]
#[allow(dead_code)]
#[path = "support/native_bridge.rs"]
mod native_bridge;
use native_bridge::{runtime_host, Bridge};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs,
    path::PathBuf,
    thread,
    time::{Duration, Instant},
};

// Match unittest sequencing while each host keeps its private SDK and board.
static HOST_SCENARIOS: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn host(clipboard: Value) -> Bridge {
    host_options(clipboard, 760, "light")
}
fn host_options(clipboard: Value, width: u64, theme: &str) -> Bridge {
    host_reading(clipboard, width, theme, false)
}
/// With `recognize` the host also reads the text in images, as the app does.
fn host_reading(clipboard: Value, width: u64, theme: &str, recognize: bool) -> Bridge {
    host_with(clipboard, width, theme, if recognize { &["RUYCAST_NATIVE_TEST_RECOGNIZE"] } else { &[] })
}
fn host_with(clipboard: Value, width: u64, theme: &str, switches: &[&str]) -> Bridge {
    let mut h = Bridge::new(runtime_host::Config::current(), false);
    let mut config = runtime_host::default_config();
    config["theme"] = json!(theme);
    for (key, value) in clipboard.as_object().unwrap() {
        config["clipboard"][key] = value.clone();
    }
    h.replace(&config, None);
    let artifact = PathBuf::from(
        std::env::var_os("RUYCAST_TEST_HISTORY_SDK")
            .expect("Set the actual complete Rust clipboard history SDK"),
    );
    assert!(artifact.is_absolute() && artifact.is_file());
    let private = h.base.join("clipboard-history-effects.dylib");
    fs::copy(&artifact, &private).unwrap();
    assert_eq!(
        Sha256::digest(fs::read(&artifact).unwrap()),
        Sha256::digest(fs::read(&private).unwrap())
    );
    for (key, value) in [
        ("DYLD_INSERT_LIBRARIES", private.clone().into_os_string()),
        (
            "RUYCAST_WORKSPACE_FIXTURE_HOME",
            h.base.clone().into_os_string(),
        ),
        ("RUYCAST_NATIVE_TEST_CLIPBOARD", "named".into()),
        ("RUYCAST_NATIVE_TEST_SNIPPET", "1".into()),
        ("RUYCAST_NATIVE_TEST_CLIPBOARD_GUARD", "1".into()),
        ("RUYCAST_NATIVE_TEST_WIDTH", width.to_string().into()),
    ] {
        h.env.insert(key.into(), value);
    }
    for name in switches {
        h.env.insert((*name).into(), "1".into());
        if *name == GUIDE {
            // A first start that was interrupted at the permissions.
            fs::write(h.profile.join("welcome-pending"), "1").unwrap();
        }
    }
    binding(&h, &artifact, &private);
    h.start();
    h.settled(|_| true);
    h
}
const GUIDE: &str = "RUYCAST_NATIVE_TEST_WELCOME";
#[test]
fn nothing_is_kept_before_the_guide_came_to_clipboard_history() {
    let _serial = HOST_SCENARIOS.lock().unwrap();
    for ways in [&["Continue", "Continue"][..], &["Skip Guide"]] {
        let h = host_with(json!({}), 760, "light", &[GUIDE]);
        let click = |label: &str| {
            let read = || h.probe("settings-read", json!({"surface":"settings"}));
            let until = std::time::Instant::now() + Duration::from_secs(5);
            let index = loop {
                let page = read();
                if let Some(index) = page["buttons"].as_array().unwrap().iter().position(|button| button["label"] == label && button["enabled"] == true) { break index; }
                assert!(std::time::Instant::now() < until, "no {label}: {page}");
                thread::sleep(Duration::from_millis(20));
            };
            h.probe("settings-control", json!({"surface":"settings","index":index}));
            thread::sleep(Duration::from_millis(200));
        };
        fixture(&h, "before the guide");
        for (index, way) in ways.iter().enumerate() {
            assert_eq!(items(&h), json!([]), "kept before {way}");
            if index == 1 { fixture(&h, "at the step itself"); }
            click(way);
        }
        thread::sleep(Duration::from_millis(700));
        assert_eq!(items(&h), json!([]), "an old copy was kept afterwards");
        fixture(&h, "after");
        let kept = items(&h);
        assert!(kept.as_array().unwrap().len() == 1 && kept[0]["text"] == "after", "{kept}");
    }
}
fn fixture(h: &Bridge, text: &str) {
    fixture_payload(h, json!({"Text":text}));
}
fn fixture_payload(h: &Bridge, payload: Value) {
    fixture_fields(h, payload, json!({}));
}
fn fixture_fields(h: &Bridge, payload: Value, mut fields: Value) {
    fields["payload"] = payload;
    fields["defer"] = json!(true);
    let value = h.probe("clipboard-fixture", fields);
    thread::sleep(Duration::from_millis(500));
    assert_eq!(value["namedBoard"], true);
}
// Exact bytes from the original synthetic 2×2 RGBA PNG helper.
fn png() -> &'static [u8] {
    &[
        137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 2, 0, 0, 0, 2, 8, 6,
        0, 0, 0, 114, 182, 13, 36, 0, 0, 0, 17, 73, 68, 65, 84, 120, 156, 99, 104, 112, 80, 248,
        15, 194, 12, 48, 6, 0, 64, 180, 7, 125, 193, 185, 247, 76, 0, 0, 0, 0, 73, 69, 78, 68, 174,
        66, 96, 130,
    ]
}
fn items(h: &Bridge) -> Value {
    h.rpc(&json!({"op":"clipboard.list"}))["result"].clone()
}

#[test]
fn test_pause_disable_and_source_exclusion() {
    let _serial = HOST_SCENARIOS.lock().unwrap();
    // Keep all three hosts alive until the scenario ends, as unittest cleanup did.
    let mut hosts = Vec::new();
    for config in [
        json!({"enabled":false}),
        json!({"excludedApps":["fixture"]}),
    ] {
        let h = host(config);
        fixture(&h, "not captured");
        assert_eq!(items(&h), json!([]));
        hosts.push(h);
    }
    let h = host(json!({}));
    assert_eq!(
        h.rpc(&json!({"op":"clipboard.pause","paused":true}))["ok"],
        true
    );
    fixture(&h, "paused");
    assert_eq!(items(&h), json!([]));
    assert_eq!(
        h.rpc(&json!({"op":"clipboard.pause","paused":false}))["ok"],
        true
    );
    fixture(&h, "resumed");
    h.wait(|s| s["clipboardCount"] == 1);
    // Copied during a pause, and still on the clipboard when it ends.
    assert_eq!(h.rpc(&json!({"op":"clipboard.pause","paused":true}))["ok"], true);
    fixture(&h, "copied while paused");
    assert_eq!(h.rpc(&json!({"op":"clipboard.pause","paused":false}))["ok"], true);
    std::thread::sleep(std::time::Duration::from_secs(1));
    let found = items(&h);
    assert_eq!(found.as_array().unwrap().len(), 1, "{found}");
    assert_eq!(found[0]["text"], "resumed");
    // Copied just before a pause, before anyone looked.
    fixture_fields(&h, json!({"Text":"just before"}), json!({"defer":true}));
    assert_eq!(h.rpc(&json!({"op":"clipboard.pause","paused":true}))["ok"], true);
    h.wait(|s| s["clipboardCount"] == 2);
    assert_eq!(items(&h)[0]["text"], "just before");
    // The service is stopped during the pause and starts again after it.
    assert_eq!(h.rpc(&json!({"op":"services.fixture"}))["ok"], true);
    h.wait(|s| s["stoppedServices"].as_array().is_some_and(|stopped| stopped.len() == 1));
    fixture(&h, "copied while paused and stopped");
    assert_eq!(h.rpc(&json!({"op":"clipboard.pause","paused":false}))["ok"], true);
    assert_eq!(h.rpc(&json!({"op":"services.restart"}))["ok"], true);
    std::thread::sleep(std::time::Duration::from_secs(1));
    assert_eq!(items(&h).as_array().unwrap().len(), 2, "{}", items(&h));
    // Opening the history does not wait for the next look, however slow.
    fixture_fields(&h, json!({"Text":"just copied"}), json!({"defer":true}));
    let opened = Instant::now();
    assert_eq!(h.rpc(&json!({"op":"show","mode":"clipboard"}))["ok"], true);
    h.wait(|s| s["clipboardCount"] == 3);
    assert!(opened.elapsed() < Duration::from_millis(1500), "{:?}", opened.elapsed());
    hosts.push(h);
}

#[test]
fn test_atomic_import_dedup_and_external_edit_capture_base() {
    let _serial = HOST_SCENARIOS.lock().unwrap();
    let h = host(json!({}));
    fixture(&h, "first");
    h.wait(|s| s["clipboardCount"] == 1);
    let current = items(&h);
    let mut external = current.as_array().unwrap().clone();
    external.push(json!({"id":"external", "text":"External owned edit", "source":"fixture", "date":current[0]["date"]}));
    let file = h.profile.join("clipboard.json");
    fs::write(&file, serde_json::to_vec(&external).unwrap()).unwrap();
    fixture(&h, "second");
    h.wait(|s| s["clipboardCount"] == 3);
    assert!(items(&h)
        .as_array()
        .unwrap()
        .iter()
        .any(|c| c["id"] == "external"));
    let before = fs::read(&file).unwrap();
    let bad = json!([
        {"id":"raycast-valid", "text":"valid", "source":"fixture", "date":current[0]["date"]},
        {"id":"invalid", "text":"bad", "source":"fixture", "date":current[0]["date"]}
    ]);
    assert_eq!(
        h.rpc(&json!({"op":"clipboard.import", "items":bad}))["ok"],
        false
    );
    assert_eq!(fs::read(&file).unwrap(), before);
}

#[test]
fn test_rich_copy_routes_and_invalid_data_do_not_clear_destination() {
    let _serial = HOST_SCENARIOS.lock().unwrap();
    let h = host(json!({}));
    use objc2_foundation::{NSString, NSURL};
    let sources = [
        h.base.join("synthetic missing a.txt"),
        h.base.join("synthetic missing b.txt"),
    ];
    assert!(sources.iter().all(|source| !source.exists()));
    let file_urls = sources
        .iter()
        .map(|source| {
            NSURL::fileURLWithPath(&NSString::from_str(source.to_str().unwrap()))
                .absoluteString()
                .unwrap()
                .to_string()
        })
        .collect::<Vec<_>>();
    fixture_payload(
        &h,
        json!({"Files":file_urls.clone()}),
    );
    h.wait(|s| s["clipboardCount"] == 1);
    let files = items(&h);
    assert_eq!(files[0]["fileURLs"], json!(file_urls));
    assert!(sources.iter().all(|source| !source.exists()));
    assert_eq!(h.probe("clipboard-fixture", json!({"clearBoard":true}))["cleared"], true);
    assert_eq!(
        h.probe("clipboard-fixture", json!({"readCopiedFileURLs":true}))["fileURLs"],
        json!([])
    );
    assert_eq!(
        h.cli(&["clipboard", "copy", files[0]["id"].as_str().unwrap()])["ok"],
        true
    );
    let readback = h.probe("clipboard-fixture", json!({"readCopiedFileURLs":true}));
    assert_eq!(readback["fileURLs"], json!(file_urls));
    assert!(sources.iter().all(|source| !source.exists()));
    fixture_payload(&h, json!({"Image":png()}));
    h.wait(|s| s["clipboardCount"] == 2);
    let image = items(&h)[0].clone();
    assert_eq!(
        h.probe("clipboard-fixture", json!({"clearBoard":true}))["cleared"],
        true
    );
    assert_eq!(
        h.probe("clipboard-fixture", json!({"readCopiedPNG":true}))["png"],
        Value::Null
    );
    assert_eq!(
        h.cli(&["clipboard", "copy", image["id"].as_str().unwrap()])["ok"],
        true
    );
    let copied_png = h.probe("clipboard-fixture", json!({"readCopiedPNG":true}))["png"]
        .as_array()
        .expect("copied PNG bytes on the owned named board")
        .iter()
        .map(|byte| byte.as_u64().unwrap() as u8)
        .collect::<Vec<_>>();
    use objc2_app_kit::NSBitmapImageRep;
    use objc2_foundation::NSData;
    let copied = NSBitmapImageRep::imageRepWithData(&NSData::with_bytes(&copied_png))
        .expect("decode copied PNG");
    let original = NSBitmapImageRep::imageRepWithData(&NSData::with_bytes(png()))
        .expect("decode fixture PNG");
    assert_eq!((copied.pixelsWide(), copied.pixelsHigh()), (2, 2));
    let actual = copied.colorAtX_y(1, 1).expect("copied pixel");
    let expected = original.colorAtX_y(1, 1).expect("fixture pixel");
    assert!((actual.redComponent() - expected.redComponent()).abs() < 0.005);
    assert!((actual.greenComponent() - expected.greenComponent()).abs() < 0.005);
    assert!((actual.blueComponent() - expected.blueComponent()).abs() < 0.005);
    assert_eq!(actual.alphaComponent(), 1.0);
    let trace = h.base.join("workspace-trace.jsonl");
    let before = fs::read_to_string(&trace)
        .unwrap()
        .matches("snippet-clear")
        .count();
    fs::write(
        h.profile.join(image["dataFile"].as_str().unwrap()),
        b"invalid image",
    )
    .unwrap();
    let result = h.rpc(&json!({"op":"clipboard.copy", "id":image["id"]}));
    assert_eq!(result["ok"], false);
    assert_eq!(
        fs::read_to_string(&trace)
            .unwrap()
            .matches("snippet-clear")
            .count(),
        before
    );
}

#[test]
fn test_capture_text_files_image_and_private_own_activation_filters() {
    let _serial = HOST_SCENARIOS.lock().unwrap();
    let mut h = host(json!({}));
    fixture(&h, "Synthetic Å\nSecond line");
    h.wait(|s| s["clipboardCount"] == 1);
    assert_eq!(items(&h)[0]["text"], "Synthetic Å\nSecond line");
    for kind in [
        "org.nspasteboard.ConcealedType",
        "org.nspasteboard.TransientType",
        "org.nspasteboard.AutoGeneratedType",
    ] {
        fixture_fields(
            &h,
            json!({"Text":format!("private {kind}")}),
            json!({"private":kind}),
        );
        assert_eq!(items(&h).as_array().unwrap().len(), 1);
    }
    fixture_fields(&h, json!({"Text":"own"}), json!({"own":true}));
    assert_eq!(items(&h).as_array().unwrap().len(), 1);
    fixture_fields(
        &h,
        json!({"Text":"uncertain source"}),
        json!({"activation":true}),
    );
    assert_eq!(items(&h).as_array().unwrap().len(), 1);
    fixture_payload(
        &h,
        json!({"Files":["file:///synthetic/missing%20file.txt"]}),
    );
    h.wait(|s| s["clipboardCount"] == 2);
    assert_eq!(
        items(&h)[0]["fileURLs"],
        json!(["file:///synthetic/missing%20file.txt"])
    );
    fixture_payload(&h, json!({"Image":png()}));
    h.wait(|s| s["clipboardCount"] == 3);
    let image = items(&h)[0].clone();
    assert_eq!(image["contentType"], "image");
    assert!(
        fs::read(h.profile.join(image["dataFile"].as_str().unwrap()))
            .unwrap()
            .starts_with(b"\x89PNG")
    );
    assert_eq!(h.rpc(&json!({"op":"quit"}))["ok"], true);
    let deadline = Instant::now() + Duration::from_secs(4);
    let output = h.wait_exit(Duration::from_secs(4), false);
    assert!(
        Instant::now() < deadline,
        "Quit and output drains exceeded original four-second deadline"
    );
    assert_eq!(
        output.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        serde_json::from_slice::<Value>(&output.stdout).unwrap()["result"]["state"],
        "stopped"
    );
    assert!(!h.profile.join("control.sock").exists());
}

#[test]
fn test_cli_text_copy_roundtrips_to_owned_named_board() {
    let _serial = HOST_SCENARIOS.lock().unwrap();
    let h = host(json!({}));
    fixture(&h, "Synthetic clipboard text Å");
    h.wait(|s| s["clipboardCount"] == 1);
    let item = items(&h)[0].clone();
    assert_eq!(item["text"], "Synthetic clipboard text Å");
    assert_eq!(
        h.probe("clipboard-fixture", json!({"clearBoard":true}))["cleared"],
        true
    );
    assert_eq!(
        h.probe("clipboard-fixture", json!({"readCopiedText":true}))["text"],
        Value::Null
    );
    assert_eq!(
        h.cli(&["clipboard", "copy", item["id"].as_str().unwrap()])["ok"],
        true
    );
    assert_eq!(
        h.probe("clipboard-fixture", json!({"readCopiedText":true}))["text"],
        "Synthetic clipboard text Å"
    );
}

#[test]
fn return_on_a_calculator_answer_copies_it_without_a_log_entry() {
    let _serial = HOST_SCENARIOS.lock().unwrap();
    let h = host(json!({}));
    fixture(&h, "Synthetic clipboard text");
    h.wait(|s| s["clipboardCount"] == 1);
    assert_eq!(h.rpc(&json!({"op":"show","mode":"commands","query":"120 * 1.5"}))["ok"], true);
    h.wait(|s| s["nativeUI"]["selectedId"] == "system.calculator");
    let _ = h.probe("key-event", json!({"code":36,"chars":"\r","flags":0}));
    let end = Instant::now() + Duration::from_secs(4);
    while h.probe("clipboard-fixture", json!({"readCopiedText":true}))["text"] != "180" {
        assert!(Instant::now() < end, "{}", h.rpc(&json!({"op":"status"})));
        thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(h.rpc(&json!({"op":"logs"}))["result"], json!([]));
}

#[test]
fn test_native_capture_skips_text_above_max_text_bytes_without_changing_history() {
    let _serial = HOST_SCENARIOS.lock().unwrap();
    let h = host(json!({"maxTextBytes": 1}));
    fixture(&h, "x");
    h.wait(|s| s["clipboardCount"] == 1);
    let before_items = items(&h);
    assert_eq!(before_items[0]["text"], "x");
    let history = h.profile.join("clipboard.json");
    let before_bytes = fs::read(&history).unwrap();
    let assets = h.profile.join("clipboard-assets");
    assert!(!assets.exists());

    fixture(&h, "Synthetic clipboard text Å");
    let input = h.probe("clipboard-fixture", json!({"readHistoryText":true}));
    assert_eq!(input["namedBoard"], true);
    assert_eq!(input["text"], "Synthetic clipboard text Å");
    h.wait(|s| s["clipboardCount"] == 1);
    assert_eq!(items(&h), before_items);
    assert_eq!(fs::read(&history).unwrap(), before_bytes);
    assert!(!assets.exists());
}

#[test]
fn test_cli_import_export_search_copy_paste_delete_clear() {
    let _serial = HOST_SCENARIOS.lock().unwrap();
    let h = host(json!({}));
    let values = json!([{"id":"raycast-clip", "text":"Synthetic CLI Å", "date":chrono::DateTime::<chrono::Utc>::from(std::time::SystemTime::now()).format("%Y-%m-%dT%H:%M:%SZ").to_string(), "source":"fixture"}]);
    let file = h.base.join("import.json");
    fs::write(&file, serde_json::to_vec(&values).unwrap()).unwrap();
    assert_eq!(
        h.cli(&["clipboard", "import", &format!("@{}", file.display())])["result"]["accepted"],
        1
    );
    assert_eq!(
        h.cli(&["clipboard", "list", "cli å"])["result"][0]["id"],
        "raycast-clip"
    );
    assert_eq!(
        h.cli(&["clipboard", "export"])["result"],
        h.cli(&["clipboard", "list"])["result"]
    );
    assert_eq!(
        h.cli(&["clipboard", "copy", "raycast-clip"])["result"]["state"],
        "copied"
    );
    thread::sleep(Duration::from_millis(500));
    assert_eq!(
        items(&h)
            .as_array()
            .unwrap()
            .iter()
            .map(|c| c["id"].clone())
            .collect::<Vec<_>>(),
        vec![json!("raycast-clip")]
    );
    assert_eq!(h.rpc(&json!({"op":"show", "mode":"clipboard"}))["ok"], true);
    h.settled(|s| s["nativeUI"]["visible"] == true);
    for title in ["Resume Recording", "Pause Recording"] {
        h.probe("key-event", json!({"code":35,"chars":"P","flags":(1 << 20) | (1 << 17)}));
        h.settled(|_| true);
        h.probe("key-event", json!({"code":40,"chars":"k","flags":1 << 20}));
        h.settled(|_| true);
        let menu = h.probe("read", json!({}))["actionLabels"].to_string();
        assert!(menu.contains(title), "{menu}");
        h.probe("key-event", json!({"code":53,"chars":"","flags":0}));
        h.settled(|_| true);
    }
    assert_eq!(
        h.cli(&["clipboard", "paste", "raycast-clip"])["result"]["state"],
        "copied"
    );
    h.wait(|s| s["snippetRequestsRunning"] == 0);
    let trace = fs::read_to_string(h.base.join("workspace-trace.jsonl")).unwrap();
    assert!(trace.contains("snippet-post"));
    assert!(!trace.contains("unexpected-general"));
    assert_eq!(
        h.cli(&["clipboard", "delete", "raycast-clip"])["result"]["count"],
        0
    );
    assert_eq!(h.cli(&["clipboard", "clear"])["result"]["count"], 0);
}

#[test]
fn test_live_import_retains_file_metadata_deduplicates_and_rejects_unsafe_data_file() {
    let _serial = HOST_SCENARIOS.lock().unwrap();
    let h = host(json!({}));
    let date = chrono::DateTime::<chrono::Utc>::from(std::time::SystemTime::now())
        .format("%Y-%m-%dT%H:%M:%SZ")
        .to_string();
    let values = json!([
        {"id":"raycast-fixture-text", "text":"test imported text", "date":date, "source":"fixture"},
        {"id":"raycast-fixture-file", "text":"Files: fixture.txt", "date":date, "source":"fixture", "contentType":"files", "fileURLs":["file:///nonexistent/fixture.txt"]}
    ]);
    assert_eq!(h.rpc(&json!({"op":"clipboard.import", "items":values}))["ok"], true);
    let replay = h.rpc(&json!({"op":"clipboard.import", "items":values}));
    assert_eq!(replay["ok"], true, "{replay}");
    assert_eq!(replay["result"]["deduplicated"], 2);
    let imported_items = h.cli(&["clipboard", "list"])["result"].clone();
    let file = imported_items
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["id"] == "raycast-fixture-file")
        .unwrap();
    assert_eq!(file["fileURLs"], values[1]["fileURLs"]);
    let history = h.profile.join("clipboard.json");
    let before = fs::read(&history).unwrap();
    let unsafe_value = json!([{"id":"raycast-fixture-unsafe", "text":"invalid", "date":date, "source":"fixture", "dataFile":"../private"}]);
    let refused = h.rpc(&json!({"op":"clipboard.import", "items":unsafe_value}));
    assert_eq!(refused["ok"], false, "{refused}");
    assert_eq!(fs::read(history).unwrap(), before);
}

fn settings_probe(h: &Bridge, action: &str, mut fields: Value) -> Value {
    fields["op"] = json!("native.test");
    fields["surface"] = json!("settings");
    fields["action"] = json!(action);
    let response = h.rpc(&fields);
    assert_eq!(response["ok"], true, "{response}");
    response["result"].clone()
}
#[test]
fn test_native_preferences_save_is_revision_guarded_and_validated() {
    let _serial = HOST_SCENARIOS.lock().unwrap();
    let h = host(json!({}));
    assert_eq!(h.rpc(&json!({"op":"show", "mode":"settings"}))["ok"], true);
    h.wait(|s| {
        s["managementUI"]["visible"] == true
            && s["managementUI"]["revision"] == s["managementUI"]["appliedRevision"]
    });
    settings_probe(&h, "clipboard-preferences", json!({}));
    h.wait(|s| s["managementUI"]["tab"] == "clipboard");
    thread::sleep(Duration::from_millis(50));
    let view = settings_probe(&h, "screenshot", json!({}));
    let output = runtime_host::root().join("rust-native/.build/clipboard-evidence");
    fs::create_dir_all(&output).unwrap();
    fs::copy(
        h.profile.join("native-settings-probe.png"),
        output.join("preferences-light.png"),
    )
    .unwrap();
    fs::write(
        output.join("preferences-light.json"),
        serde_json::to_vec_pretty(&view).unwrap(),
    )
    .unwrap();
    let before: Value = serde_json::from_slice(&fs::read(&h.config).unwrap()).unwrap();
    settings_probe(&h, "clipboard-preferences-save", json!({"limit":0}));
    thread::sleep(Duration::from_millis(150));
    assert_eq!(
        serde_json::from_slice::<Value>(&fs::read(&h.config).unwrap()).unwrap(),
        before
    );
    settings_probe(
        &h,
        "clipboard-preferences-save",
        json!({"limit":12, "retentionDays":7, "excludedApps":["dev.fixture.private"]}),
    );
    h.wait(|s| {
        s["configurationRevision"].as_u64().unwrap() > 0 && s["configurationUpdating"] == false
    });
    let actual: Value = serde_json::from_slice(&fs::read(&h.config).unwrap()).unwrap();
    assert_eq!(actual["clipboard"]["limit"], 12);
    assert_eq!(actual["clipboard"]["retentionDays"], 7);
    assert_eq!(
        actual["clipboard"]["excludedApps"],
        json!(["dev.fixture.private"])
    );
    for enabled in [false, true] {
        let revision = h.rpc(&json!({"op":"status"}))["result"]["configurationRevision"]
            .as_u64()
            .unwrap();
        settings_probe(&h, "clipboard-preferences-save", json!({"enabled":enabled}));
        h.wait(|status| {
            status["configurationRevision"].as_u64().is_some_and(|current| current > revision)
                && status["configurationUpdating"] == false
                && status["clipboardEnabled"] == enabled
                && status["managementUI"]["revision"] == status["managementUI"]["appliedRevision"]
        });
        let persisted: Value = serde_json::from_slice(&fs::read(&h.config).unwrap()).unwrap();
        let mut expected = actual.clone();
        expected["clipboard"]["enabled"] = json!(enabled);
        assert_eq!(persisted, expected);
    }
}

const SOURCES: &[&str] = &[
    "rust-native/tests/clipboard_history_host_process.rs",
    "rust-native/tests/support/runtime_host.rs",
    "rust-native/tests/support/native_bridge.rs",
    "rust-native/tests/support/status_rpc.rs",
    "rust-native/tests/support/native_probe.rs",
    "rust-native/tests/support/child_output.rs",
    "rust-native/tests/fixtures/workspace_sdk.rs",
    "rust-native/tests/fixtures/snippet_effects_sdk.rs",
    "rust-native/tests/fixtures/clipboard_history_sdk.rs",
    "rust-native/tests/fixtures/clipboard_history_fixture.rs",
    "rust-native/Cargo.toml",
    "rust-native/Cargo.lock",
    "rust/Cargo.toml",
    "rust/Cargo.lock",
    "rust-toolchain.toml",
    "rust-native/src/runtime.rs",
    "rust-native/src/runtime_clipboard.rs",
    "config/default.json",
];
fn binding(h: &Bridge, original: &std::path::Path, private: &std::path::Path) {
    if let Some(directory) = std::env::var_os("RUYCAST_NATIVE_EVIDENCE_DIR") {
        let directory = PathBuf::from(directory);
        fs::create_dir_all(&directory).unwrap();
        let sources = SOURCES
            .iter()
            .map(|name| {
                (
                    *name,
                    format!(
                        "{:x}",
                        Sha256::digest(fs::read(runtime_host::root().join(name)).unwrap())
                    ),
                )
            })
            .collect::<BTreeMap<_, _>>();
        let loaded = format!("{:x}", Sha256::digest(fs::read(private).unwrap()));
        let mut artifacts = BTreeMap::new();
        let mut roles = BTreeMap::new();
        for (role, path) in [
            ("host", h.settings.host.as_path()),
            ("cli", h.settings.cli.as_path()),
            ("sdk", original),
        ] {
            let (path, sha) = runtime_host::bind_artifact(path, role);
            if role == "sdk" {
                assert_eq!(sha, loaded);
            }
            roles.insert(role, path.clone());
            artifacts.insert(path, sha);
        }
        fs::write(directory.join("clipboard-history-bindings.json"), serde_json::to_vec_pretty(&json!({
            "schema":"ruycast.clipboard-history-bindings.v1", "sources":sources, "artifacts":artifacts,
            "artifactRoles":roles, "sdkCopyHashChecked":true,
            "retiredPythonSource":{"path":"rust-native/tests/clipboard_history_process.py", "sha256":"72798c56f799ebc73893de1e53345ead4d2bc82125e1a76be47bd0b529752066", "role":"historical-original-case-source-only"},
            "scope":"Owned hidden/offscreen host and named boards; no general clipboard, desktop capture, activation or physical input"
        })).unwrap()).unwrap();
    }
}
fn capture(h: &Bridge, name: &str) -> Value {
    h.settled(|_| true);
    let value = h.probe("screenshot", json!({}));
    for field in ["windowShown", "windowKey", "windowMain"] {
        assert_eq!(value[field], false);
    }
    let output = runtime_host::root().join("rust-native/.build/clipboard-evidence");
    fs::create_dir_all(&output).unwrap();
    fs::copy(
        h.profile.join("native-probe.png"),
        output.join(format!("{name}.png")),
    )
    .unwrap();
    fs::write(
        output.join(format!("{name}.json")),
        serde_json::to_vec_pretty(&value).unwrap(),
    )
    .unwrap();
    value
}
struct PreviewHold(PathBuf);
impl Drop for PreviewHold {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}
#[test]
fn test_native_text_image_empty_error_busy_light_dark_narrow_wide() {
    let _serial = HOST_SCENARIOS.lock().unwrap();
    let mut hosts = Vec::new();
    for (width, theme) in [(600, "light"), (760, "dark")] {
        let h = host_options(json!({}), width, theme);
        assert_eq!(h.rpc(&json!({"op":"show", "mode":"clipboard"}))["ok"], true);
        h.settled(|s| s["nativeUI"]["visible"] == true);
        capture(&h, &format!("empty-{width}-{theme}"));
        fixture(&h, "Synthetic clipboard text\nOne deliberate second line.");
        h.wait(|s| s["clipboardCount"] == 1);
        let text = capture(&h, &format!("text-{width}-{theme}"));
        let screen = text["screenText"].as_array().unwrap();
        assert!(screen.contains(&json!(
            "Synthetic clipboard text\nOne deliberate second line."
        )));
        assert!(!screen.contains(&json!("Clipboard is empty")));
        assert!(screen.contains(&json!("Search clipboard…")));
        let hold = PreviewHold(h.profile.join("clipboard-preview-hold"));
        fs::write(&hold.0, "own fixture").unwrap();
        fixture_payload(&h, json!({"Image":png()}));
        h.wait(|s| s["clipboardCount"] == 2);
        h.probe("query", json!({"query":"Image"}));
        h.settled(|_| true);
        let end = Instant::now() + Duration::from_secs(3);
        let entered = h.profile.join("clipboard-preview-entered");
        while !entered.exists() && Instant::now() < end {
            thread::sleep(Duration::from_millis(10));
        }
        assert!(entered.exists());
        let busy = capture(&h, &format!("busy-{width}-{theme}"));
        assert!(busy["screenText"]
            .as_array()
            .unwrap()
            .contains(&json!("Loading preview…")));
        fs::remove_file(&hold.0).unwrap();
        thread::sleep(Duration::from_millis(150));
        capture(&h, &format!("image-{width}-{theme}"));
        let image = items(&h)[0].clone();
        fs::remove_file(h.profile.join(image["dataFile"].as_str().unwrap())).unwrap();
        h.probe("query", json!({"query":"no-match"}));
        h.settled(|_| true);
        h.probe("query", json!({"query":"Image"}));
        h.settled(|_| true);
        thread::sleep(Duration::from_millis(150));
        let error = capture(&h, &format!("error-{width}-{theme}"));
        assert!(error["screenText"].as_array().unwrap().iter().any(|t| t
            .as_str()
            .unwrap()
            .to_lowercase()
            .contains("unavailable")));
        hosts.push(h);
    }
}

fn control(h: &Bridge, operation: &str) {
    h.probe("clipboard-control", json!({"operation":operation}));
    h.settled(|_| true);
}
fn words(view: &Value) -> Vec<String> {
    view["screenText"].as_array().unwrap().iter().filter_map(|text| text.as_str().map(str::to_owned)).collect()
}
fn until(h: &Bridge, ready: impl Fn(&Value) -> bool) -> Value {
    let end = Instant::now() + Duration::from_secs(30);
    loop {
        let now = items(h);
        if ready(&now) {
            return now;
        }
        assert!(Instant::now() < end, "{now}");
        thread::sleep(Duration::from_millis(50));
    }
}
#[test]
fn an_image_that_crashes_its_reader_leaves_the_app_running_and_is_not_read_again() {
    let _serial = HOST_SCENARIOS.lock().unwrap();
    let mut h = host_with(json!({}), 760, "light", &["RUYCAST_NATIVE_TEST_RECOGNIZE", "RUYCAST_NATIVE_TEST_IMAGE_CRASH"]);
    fixture_payload(&h, json!({"Image":ruycast_native::clipboard_image::drawn_for_test("Invoice 2041")}));
    let read = until(&h, |items| items[0]["recognizedText"].is_string());
    assert_eq!(read[0]["recognizedText"], "", "read once, without a result");
    let end = Instant::now() + Duration::from_secs(3);
    while h.profile.join("clipboard-reading").exists() {
        assert!(Instant::now() < end);
        thread::sleep(Duration::from_millis(20));
    }
    fixture(&h, "still running");
    until(&h, |items| items.as_array().unwrap().len() == 2);
    // A clean quit ends undo: the image of a deleted item does not stay.
    let id = read[0]["id"].as_str().unwrap();
    assert_eq!(h.rpc(&json!({"op":"clipboard.delete","id":id}))["ok"], true);
    let asset = h.profile.join(read[0]["dataFile"].as_str().unwrap());
    assert!(asset.exists());
    assert_eq!(h.rpc(&json!({"op":"quit"}))["ok"], true);
    h.wait_exit(Duration::from_secs(4), false);
    assert!(!asset.exists());
}
#[test]
fn undo_brings_back_an_item_that_was_searched_for() {
    let _serial = HOST_SCENARIOS.lock().unwrap();
    let h = host(json!({}));
    for text in ["own first", "own second", "other"] { fixture(&h, text); }
    let before = until(&h, |items| items.as_array().unwrap().len() == 3);
    let key = |code: u32, flags: u64, chars: &str| { h.probe("key-event", json!({"code":code,"flags":flags,"chars":chars})); };
    let shown = |input: &str, rows: usize| {
        let end = Instant::now() + Duration::from_secs(4);
        loop {
            let now = h.probe("read", json!({}));
            if now["input"] == input && now["rows"] == rows { break; }
            assert!(Instant::now() < end, "{input} {rows}: {now}");
            thread::sleep(Duration::from_millis(20));
        }
        h.settled(|_| true);
    };
    for (word, left) in [("other", 0), ("own", 1)] {
        assert_eq!(h.rpc(&json!({"op":"show", "mode":"clipboard"}))["ok"], true);
        shown("", 3);
        for letter in word.chars() { key(0, 0, &letter.to_string()); }
        shown(word, left + 1);
        key(7, 1 << 18, "x");
        until(&h, |items| items.as_array().unwrap().len() == 2);
        shown(word, left);
        key(6, 1 << 20, "z");
        assert_eq!(until(&h, |items| items.as_array().unwrap().len() == 3), before);
        shown(word, left + 1);
    }
}
/// Presses ⌘C twice, as an app does it: every press writes the text.
fn copy_twice(h: &Bridge, text: &str) {
    // Selecting something else takes longer than the presses of one series.
    thread::sleep(Duration::from_millis(600));
    for second in [false, true] {
        assert_eq!(h.probe("clipboard-fixture", json!({"pressCopy":true}))["second"], second);
        h.probe("clipboard-fixture", json!({"payload":{"Text":text},"defer":true}));
    }
}
fn texts(items: &Value) -> Vec<&str> {
    items.as_array().unwrap().iter().map(|item| item["text"].as_str().unwrap()).collect()
}
#[test]
fn copying_twice_adds_to_the_copy_before_it_and_undo_takes_it_apart() {
    let _serial = HOST_SCENARIOS.lock().unwrap();
    let h = host(json!({"joinCopies":true}));
    let board = |expected: &str| {
        let end = Instant::now() + Duration::from_secs(4);
        loop {
            let now = h.probe("clipboard-fixture", json!({"readHistoryText":true}));
            if now["text"] == expected { break; }
            assert!(Instant::now() < end, "{expected:?}: {now}");
            thread::sleep(Duration::from_millis(20));
        }
    };
    fixture(&h, "own one");
    until(&h, |items| texts(items) == ["own one"]);
    copy_twice(&h, "own two");
    board("own one\nown two");
    until(&h, |items| texts(items) == ["own one\nown two"]);
    copy_twice(&h, "own three");
    board("own one\nown two\nown three");
    until(&h, |items| texts(items) == ["own one\nown two\nown three"]);
    assert_eq!(h.rpc(&json!({"op":"show", "mode":"clipboard"}))["ok"], true);
    h.settled(|_| true);
    h.probe("key-event", json!({"code":6,"flags":1 << 20,"chars":"z"}));
    until(&h, |items| texts(items) == ["own three", "own one\nown two"]);
    board("own three");
    // Private text is never joined, not as the first and not as the second.
    fixture_fields(&h, json!({"Text":"own secret"}), json!({"private":"org.nspasteboard.ConcealedType"}));
    copy_twice_unjoined(&h, "own four");
    until(&h, |items| texts(items) == ["own four", "own three", "own one\nown two"]);
    board("own four");
}
/// The same two presses where nothing may be joined.
fn copy_twice_unjoined(h: &Bridge, text: &str) {
    for _ in 0..2 {
        assert_eq!(h.probe("clipboard-fixture", json!({"pressCopy":true}))["second"], false);
        h.probe("clipboard-fixture", json!({"payload":{"Text":text},"defer":true}));
    }
    thread::sleep(Duration::from_millis(900));
}
/// A click in the preview gives it the keyboard; the launcher still gets the
/// keys that are not for the text.
#[test]
fn keys_reach_the_launcher_after_a_click_in_the_preview() {
    let _serial = HOST_SCENARIOS.lock().unwrap();
    let h = host(json!({}));
    for text in ["own first", "own second", "other"] { fixture(&h, text); }
    until(&h, |items| items.as_array().unwrap().len() == 3);
    let key = |code: u32, flags: u64, chars: &str| { h.probe("key-event", json!({"code":code,"flags":flags,"chars":chars})); };
    let click = || assert_eq!(h.probe("clipboard-keyboard", json!({"take":true}))["focused"], true);
    let preview = || h.probe("clipboard-keyboard", json!({}));
    let shown = |what: &str, ready: &dyn Fn(&Value) -> bool| {
        let end = Instant::now() + Duration::from_secs(4);
        loop {
            let now = h.probe("read", json!({}));
            if ready(&now) { break; }
            assert!(Instant::now() < end, "{what}: {now}");
            thread::sleep(Duration::from_millis(20));
        }
        h.settled(|_| true);
    };
    let open = || {
        assert_eq!(h.rpc(&json!({"op":"show", "mode":"clipboard"}))["ok"], true);
        shown("opened", &|now| now["input"] == "" && now["rows"] == 3 && now["selectedRow"] == 0);
    };
    let words = |text: &'static str| move |now: &Value| now["screenText"].as_array().unwrap().iter().any(|line| line == text);
    open();
    // The text keeps its own keys: Command-A, and Shift with an arrow.
    click();
    key(0, 1 << 20, "a");
    assert_eq!(preview(), json!({"focused":true,"selected":"other"}));
    key(123, 1 << 17, "\u{f702}");
    assert_eq!(preview(), json!({"focused":true,"selected":"othe"}));
    // The arrows choose another item, also with something selected.
    key(125, 0, "\u{f701}");
    shown("down", &|now| now["selectedRow"] == 1 && now["responderSearch"] == true && words("own second")(now));
    click();
    key(126, 0, "\u{f700}");
    shown("up", &|now| now["selectedRow"] == 0 && words("other")(now));
    // Typing searches, and goes on behind what was typed before.
    for letter in ["o", "w", "n"] {
        click();
        key(0, 0, letter);
    }
    shown("typing", &|now| now["input"] == "own" && now["rows"] == 2);
    // The caret stays where it was, and so do the shortcuts for the field.
    key(123, 0, "\u{f702}");
    click();
    key(0, 0, "x");
    shown("caret", &|now| now["input"] == "owxn");
    click();
    key(51, 1 << 20, "\u{7f}");
    shown("Command-Delete", &|now| now["input"] == "n");
    click();
    key(0, 1 << 20, "a");
    assert_eq!(preview()["focused"], true, "Command-A stays with the text");
    // Back in the field, where the caret stood before the "n".
    key(124, 0, "\u{f703}");
    key(51, 0, "\u{7f}");
    shown("Delete", &|now| now["input"] == "" && now["rows"] == 3 && now["selectedRow"] == 0 && words("other")(now));
    // Command-C copies from the preview; Command-V pastes in the search field.
    // Both use the board of this test, not the clipboard of the Mac.
    click();
    key(0, 1 << 20, "a");
    key(8, 1 << 20, "c");
    assert_eq!(preview(), json!({"focused":true,"selected":"other"}));
    key(9, 1 << 20, "v");
    shown("Command-V", &|now| now["input"] == "other" && now["rows"] == 1);
    for _ in 0..5 { key(51, 0, "\u{7f}"); }
    shown("empty again", &|now| now["input"] == "" && now["rows"] == 3 && now["selectedRow"] == 0);
    // The same on a Russian keyboard, where the key alone gives another letter.
    let russian = |code: u32, chars: &str, alone: &str| { h.probe("key-event", json!({"code":code,"flags":1 << 20,"chars":chars,"alone":alone})); };
    click();
    russian(0, "a", "ф");
    russian(8, "c", "с");
    assert_eq!(preview(), json!({"focused":true,"selected":"other"}));
    russian(9, "v", "м");
    shown("Russian Command-V", &|now| now["input"] == "other" && now["rows"] == 1);
    for _ in 0..5 { key(51, 0, "\u{7f}"); }
    shown("empty once more", &|now| now["input"] == "" && now["rows"] == 3 && now["selectedRow"] == 0);
    // Control-N and Control-P walk through the list.
    click();
    key(45, 1 << 18, "n");
    shown("Control-N", &|now| now["selectedRow"] == 1 && words("own second")(now));
    click();
    key(35, 1 << 18, "p");
    shown("Control-P", &|now| now["selectedRow"] == 0 && words("other")(now));
    // A removal and its undo.
    click();
    key(7, 1 << 18, "x");
    shown("deleted", &|now| now["rows"] == 2 && words("own second")(now));
    click();
    key(6, 1 << 20, "z");
    shown("undone", &|now| now["rows"] == 3);
    for letter in ["o", "w", "n"] { key(0, 0, letter); }
    shown("typed again", &|now| now["input"] == "own" && now["rows"] == 2);
    // Typing with the actions menu open searches the menu, as always, also
    // when there is a click between two letters.
    key(40, 1 << 20, "k");
    shown("menu", &|now| now["actionsVisible"] == true);
    click();
    key(0, 0, "d");
    key(0, 0, "e");
    click();
    key(0, 0, "l");
    shown("menu search", &|now| now["input"] == "own" && now["actionLabels"].as_array().unwrap().iter().all(|label| label.as_str().unwrap().contains("Del")));
    key(53, 0, "\u{1b}");
    shown("menu closed", &|now| now["actionsVisible"] == false);
    click();
    key(53, 0, "\u{1b}");
    h.settled(|s| s["nativeUI"]["visible"] == false);
    // Return pastes the selected item.
    open();
    click();
    let posts = || fs::read_to_string(h.base.join("workspace-trace.jsonl")).unwrap_or_default().matches("snippet-post").count();
    let before = posts();
    key(36, 0, "\r");
    let end = Instant::now() + Duration::from_secs(4);
    while posts() == before {
        assert!(Instant::now() < end, "Return did not paste");
        thread::sleep(Duration::from_millis(20));
    }
    h.settled(|s| s["nativeUI"]["visible"] == false);
}
#[test]
fn pins_filters_edits_undo_and_text_in_images_in_the_real_view() {
    let _serial = HOST_SCENARIOS.lock().unwrap();
    for (width, theme) in [(600, "dark"), (760, "light"), (760, "graphite")] {
        let mut h = host_reading(json!({}), width, theme, true);
        let shot = |h: &Bridge, name: &str| capture(h, &format!("view-{name}-{width}-{theme}"));
        fixture(&h, "Kind regards,\nThe project team\nwith a second line that is much longer than the pane is wide, so that it has to wrap");
        fixture(&h, "https://example.org/a/long/address?with=several&parts=of-it#and-a-fragment");
        fixture(&h, "#D9662B");
        fixture_payload(&h, json!({"Files":["file:///synthetic/Quarterly%20report.pdf","file:///synthetic/Budget.xlsx"]}));
        fixture_payload(&h, json!({"Image":ruycast_native::clipboard_image::drawn_for_test("Invoice 2041")}));
        let read = until(&h, |items| items[0]["recognizedText"].is_string());
        assert!(read[0]["recognizedText"].as_str().unwrap().contains("2041"), "{read}");
        assert_eq!(h.rpc(&json!({"op":"clipboard.list","query":"invoice 2041"}))["result"].as_array().unwrap().len(), 1);
        assert_eq!(h.rpc(&json!({"op":"show", "mode":"clipboard"}))["ok"], true);
        h.settled(|s| s["nativeUI"]["visible"] == true);
        thread::sleep(Duration::from_millis(200));
        let image = words(&shot(&h, "image"));
        assert!(image.iter().any(|text| text.contains("2041")) && image.contains(&"Text in this image".into()), "{image:?}");
        for (name, expected) in [("files", "/synthetic/Budget.xlsx"), ("color", "#D9662B"), ("link", "Type  Link"), ("text", "Kind regards,")] {
            h.probe("key-event", json!({"code":125,"chars":"\u{f701}","flags":0}));
            h.settled(|_| true);
            let seen = words(&shot(&h, name));
            assert!(seen.iter().any(|text| text.contains(expected)), "{name}: {seen:?}");
        }
        // The text moves to the top once it is pinned.
        control(&h, "pin");
        until(&h, |items| items.as_array().unwrap().last().unwrap()["pinned"] == true);
        control(&h, "choose");
        let pinned = words(&shot(&h, "pinned"));
        assert!(pinned.contains(&"Type  Text, pinned".into()) && pinned.contains(&"Chosen  1 of 1".into()), "{pinned:?}");
        control(&h, "choose");
        control(&h, "filter:Links");
        assert!(words(&shot(&h, "filter")).contains(&"Links ▾".into()));
        control(&h, "filter:Files");
        control(&h, "filter:All");
        // The button in the bar pastes the item that is selected.
        let posts = || fs::read_to_string(h.base.join("workspace-trace.jsonl")).unwrap_or_default().matches("snippet-post").count();
        let before = posts();
        h.probe("bar-primary", json!({}));
        let end = Instant::now() + Duration::from_secs(4);
        while posts() == before {
            assert!(Instant::now() < end, "the bar did not paste");
            thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(h.rpc(&json!({"op":"show", "mode":"clipboard"}))["ok"], true);
        h.settled(|s| s["nativeUI"]["visible"] == true);
        thread::sleep(Duration::from_millis(200));
        // Clearing spares the pin, and undo brings everything back in place.
        let before = items(&h);
        control(&h, "clear");
        assert_eq!(items(&h).as_array().unwrap().len(), 1);
        let notice = h.probe("notice-screenshot", json!({}));
        assert_eq!((&notice["undo"], notice["text"].as_str()), (&json!(true), Some("4 items deleted. 1 pinned item stays.")));
        let output = runtime_host::root().join("rust-native/.build/clipboard-evidence");
        fs::copy(h.profile.join("native-notice-probe.png"), output.join(format!("view-notice-{width}-{theme}.png"))).unwrap();
        h.probe("key-event", json!({"code":6,"chars":"z","flags":1048576}));
        assert_eq!(until(&h, |items| items.as_array().unwrap().len() == 5), before);
        control(&h, "edit");
        shot(&h, "edit");
        assert_eq!(h.rpc(&json!({"op":"quit"}))["ok"], true);
        h.wait_exit(Duration::from_secs(4), false);
    }
}
