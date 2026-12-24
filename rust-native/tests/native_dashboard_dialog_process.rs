//! Hidden Settings dashboard with an owned save-dialog fixture.
#![cfg(feature = "test-tools")]
#[allow(dead_code)]
#[path = "support/native_bridge.rs"]
mod native_bridge;
use native_bridge::{
    runtime_host::{default_config, Config},
    Bridge,
};
use serde_json::{json, Value};
use std::{
    collections::BTreeSet,
    fs,
    os::unix::fs::PermissionsExt,
    thread,
    time::{Duration, Instant},
};
fn host() -> Bridge {
    host_with_theme(None)
}
fn host_with_theme(theme: Option<&str>) -> Bridge {
    host_with_data(theme, None, None)
}
fn host_with_data(theme: Option<&str>, initial: Option<Value>, counts: Option<Value>) -> Bridge {
    let mut h = Bridge::new(Config::current(), false);
    if let Some(initial) = initial {
        fs::write(
            h.profile.join("analytics.json"),
            serde_json::to_vec(&initial).unwrap(),
        )
        .unwrap();
    }
    if let Some(counts) = counts {
        fs::write(
            h.profile.join("usage.json"),
            serde_json::to_vec(&counts).unwrap(),
        )
        .unwrap();
    }
    let mut cfg = default_config();
    if let Some(theme) = theme {
        cfg["theme"] = json!(theme);
    }
    cfg["commands"].as_array_mut().unwrap().extend([
        json!({"id":"analytics.fixture","title":"Own analytics fixture","kind":"script","target":"/usr/bin/true"}),
        json!({"id":"analytics.long","title":"A command with a name that is much longer than any column on this page can show","kind":"snippet","target":"Text"}),
        json!({"id":"analytics.failure","title":"Own failure fixture","kind":"script","target":"/usr/bin/false"}),
    ]);
    h.replace(&cfg, None);
    h.start();
    settled(&h, |_| true);
    h
}
fn capture(h: &Bridge, name: &str) {
    let v = probe(h, "dashboard-screenshot", json!({}));
    if let Some(folder) = std::env::var_os("RUYCAST_NATIVE_EVIDENCE_DIR") {
        let folder = std::path::PathBuf::from(folder);
        fs::create_dir_all(&folder).unwrap();
        fs::copy(
            h.profile.join("native-dashboard-probe.png"),
            folder.join(format!("{name}.png")),
        )
        .unwrap();
        fs::write(
            folder.join(format!("{name}.json")),
            serde_json::to_vec_pretty(&v).unwrap(),
        )
        .unwrap();
    }
}
#[test]
fn dashboard_shows_nearest_rank_for_two_real_samples() {
    let h = host();
    open(&h);
    for _ in 0..2 {
        assert_eq!(h.rpc(&json!({"op":"execute","id":"analytics.fixture"}))["ok"], true);
    }
    let data = h.rpc(&json!({"op":"analytics"}));
    let commands = data["result"]["commands"].as_object().unwrap();
    let metric = commands.values().find(|v| v["attempts"] == 2).unwrap();
    let mut samples: Vec<f64> = metric["timing"]["samples"].as_array().unwrap().iter().map(|v| v.as_f64().unwrap()).collect();
    samples.sort_by(f64::total_cmp);
    assert_eq!(samples.len(), 2);
    let value = samples[1];
    let expected = if value < 1.0 { format!("{value:.2} ms") } else { format!("{value:.1} ms") };
    let view = wait(&h, |v| v["surface"]["commands"].as_array().unwrap().iter().any(|row| row["name"] == "Own analytics fixture" && row["uses"] == 2));
    let row = view["surface"]["commands"].as_array().unwrap().iter().find(|row| row["name"] == "Own analytics fixture").unwrap();
    assert_eq!(row["p95"], expected);
    let rendered = probe(&h, "dashboard-screenshot", json!({}));
    assert!(rendered["accessibility"].as_array().unwrap().contains(&json!(expected)));
    assert!(rendered["accessibility"].as_array().unwrap().contains(&json!(format!("{expected} p95"))));
    capture(&h, "two-sample-p95");
}
#[test]
fn populated_paused_errors_confirmation_roles_values_and_local_key_loop() {
    for theme in ["light", "dark"] {
        let h = host_with_data(Some(theme), None, Some(json!({"analytics.fixture":42})));
        open(&h);
        assert_eq!(
            h.rpc(&json!({"op":"execute","id":"analytics.fixture"}))["ok"],
            true
        );
        assert_eq!(
            h.rpc(&json!({"op":"execute","id":"analytics.failure"}))["ok"],
            false
        );
        let v = wait(&h, |v| {
            v["surface"]["commands"].as_array().unwrap().len() == 2
                && v["surface"]["errors"].as_array().unwrap().len() == 1
        });
        assert_eq!(v["surface"]["prior_successes"], 42);
        assert_eq!(v["surface"]["uses"], 44);
        assert_eq!(v["buttons"][1]["role"], "AXCheckBox");
        assert_eq!(v["buttons"][1]["axValue"], "1");
        assert!(v["bars"]
            .as_array()
            .unwrap()
            .iter()
            .all(|b| b["role"] == "AXValueIndicator"));
        for (width, height) in [(680, 480), (980, 680)] {
            probe(&h, "dashboard-size", json!({"width":width,"height":height}));
            capture(&h, &format!("populated-{theme}-{width}-{height}"));
        }
        probe(&h, "dashboard-focus", json!({"index":0}));
        assert_eq!(read(&h)["focused"], "Refresh");
        probe(&h, "dashboard-next-focus", json!({}));
        assert_eq!(read(&h)["focused"], "Collect Statistics");
        click(&h, 0);
        wait(&h, |v| v["surface"]["busy"] == false);
        assert_eq!(read(&h)["focused"], "Collect Statistics");
        click(&h, 1);
        wait(&h, |v| {
            v["surface"]["busy"] == false && v["surface"]["enabled"] == false
        });
        capture(&h, &format!("paused-{theme}"));
        click(&h, 3);
        let v = wait(&h, |v| v["surface"]["confirming_reset"] == true);
        assert_eq!(v["focused"], "Cancel");
        capture(&h, &format!("confirmation-{theme}"));
        let before = h.rpc(&json!({"op":"analytics"}))["result"]["totalAttempts"].clone();
        probe(
            &h,
            "key-event",
            json!({"code":36,"flags":1 << 20,"chars":"\r"}),
        );
        settled(&h, |_| true);
        assert_eq!(
            h.rpc(&json!({"op":"analytics"}))["result"]["totalAttempts"],
            before
        );
        probe(&h, "key-event", json!({"code":53,"flags":0,"chars":""}));
        wait(&h, |v| v["surface"]["confirming_reset"] == false);
    }
    let h = host_with_data(None, Some(json!({"corrupt":"fixture"})), None);
    open(&h);
    let v = wait(&h, |v| !v["surface"]["storage_error"].is_null());
    assert!(v["surface"]["storage_error"]
        .as_str()
        .unwrap()
        .contains("could not be read"));
    probe(&h, "dashboard-size", json!({"width":680,"height":480}));
    capture(&h, "corrupt-data-error");
}
#[test]
fn actual_dashboard_renders_themes_widths_and_preserves_scroll() {
    for theme in ["light", "dark"] {
        let h = host_with_theme(Some(theme));
        assert_eq!(h.rpc(&json!({"op":"show","query":"Own analytics fixture"}))["ok"], true);
        h.settled(|status| status["nativeUI"]["visible"] == true
            && status["nativeUI"]["selectedId"] == "analytics.fixture");
        h.probe("key-event", json!({"code":36,"flags":0,"chars":"\r"}));
        h.wait(|status| status["nativeUI"]["visible"] == false);
        assert_eq!(h.cli(&["run", "analytics.fixture"])["ok"], true);
        let failure = h.cli_output(&["run", "analytics.failure"]);
        assert_eq!(failure.status.code(), Some(1));
        assert_eq!(serde_json::from_slice::<Value>(&failure.stdout).unwrap()["ok"], false);
        open(&h);
        let populated = wait(&h, |v| {
            let surface = &v["surface"];
            surface["uses"] == 3 && surface["successes"] == 2 && surface["failures"] == 1
        });
        assert_eq!(populated["surface"]["commands"].as_array().unwrap().len(), 2);
        for width in [680, 980] {
            probe(&h, "dashboard-size", json!({"width":width,"height":480}));
            let v = probe(&h, "dashboard-screenshot", json!({}));
            assert_eq!(v["width"].as_f64().unwrap(), f64::from(width));
            let accessibility = v["accessibility"].as_array().unwrap();
            assert!(accessibility.contains(&json!("Keep Recent Activity")));
            assert!(accessibility.contains(&json!("Own analytics fixture")));
            assert!(accessibility.contains(&json!("Own failure fixture")));
            if let Some(folder) = std::env::var_os("RUYCAST_NATIVE_EVIDENCE_DIR") {
                let path = std::path::PathBuf::from(folder);
                let out = path.parent().unwrap().join("dashboard");
                fs::create_dir_all(&out).unwrap();
                fs::copy(
                    h.profile.join("native-dashboard-probe.png"),
                    out.join(format!("{theme}-{width}.png")),
                )
                .unwrap();
                fs::write(
                    out.join(format!("{theme}-{width}.json")),
                    serde_json::to_vec_pretty(&v).unwrap(),
                )
                .unwrap();
            }
            probe(&h, "dashboard-scroll", json!({"y":200}));
            let before = read(&h)["scrollY"].clone();
            click(&h, 0);
            wait(&h, |v| v["surface"]["busy"] == false);
            assert_eq!(read(&h)["scrollY"], before);
        }
    }
}
fn focus_on(h: &Bridge, index: u32, title: &str) {
    probe(h, "dashboard-focus", json!({"index":index}));
    assert_eq!(read(h)["focused"], title);
}
#[test]
fn the_keyboard_stays_where_it_is_when_the_page_changes() {
    let h = host_with_data(None, Some(history(20)), None);
    open(&h);
    for (index, title) in [(2, "Export Diagnostics…"), (1, "Collect Statistics"), (3, "Reset Analytics…")] {
        focus_on(&h, index, title);
        let uses = read(&h)["surface"]["uses"].as_i64().unwrap();
        assert_eq!(h.rpc(&json!({"op":"execute","id":"analytics.fixture"}))["ok"], true);
        wait(&h, |v| v["surface"]["uses"].as_i64().unwrap() > uses);
        assert_eq!(read(&h)["focused"], title);
    }
    // Turning it off and on again: the switch is off while it saves.
    focus_on(&h, 1, "Collect Statistics");
    for enabled in [false, true] {
        click(&h, 1);
        wait(&h, |v| v["surface"]["busy"] == false && v["surface"]["enabled"] == enabled);
        assert_eq!(read(&h)["focused"], "Collect Statistics");
        assert_eq!(read(&h)["buttons"][1]["value"], i32::from(enabled));
    }
    assert_eq!(read(&h)["surface"]["insights"]["week"]["paused"], true);
    assert_eq!(read(&h)["surface"]["insights"]["unusedCommands"], 0);
    click(&h, 3);
    wait(&h, |v| v["focused"] == "Cancel");
    assert_eq!(h.rpc(&json!({"op":"execute","id":"analytics.fixture"}))["ok"], true);
    thread::sleep(Duration::from_millis(100));
    assert_eq!(read(&h)["focused"], "Cancel");
    click(&h, 5);
    wait(&h, |v| v["focused"] == "Reset Analytics…");
    click(&h, 3);
    wait(&h, |v| v["focused"] == "Cancel");
    probe(&h, "dashboard-next-focus", json!({}));
    assert_eq!(read(&h)["focused"], "Reset Analytics");
    click(&h, 4);
    wait(&h, |v| v["surface"]["busy"] == false && v["focused"] == "Reset Analytics…");
}
use ruycast_native::layout_rules::check;
#[test]
fn an_unused_profile_gets_one_helpful_line_and_no_empty_charts() {
    let h = host();
    let v = open(&h);
    assert!(v["bars"].as_array().unwrap().is_empty(), "{v}");
    let text = v["text"].as_array().unwrap();
    assert!(text.contains(&json!("Nothing to show yet")));
    assert_eq!(text.iter().filter(|t| t.as_str().is_some_and(|t| t.starts_with("Nothing recorded"))).count(), 1);
    check(&v["layout"], &["Nothing to show yet", "Refresh", "Nothing recorded", "Collect Statistics", "Open Launcher"]);
    capture(&h, "unused");
    probe(&h, "dashboard-suggestion", json!({"index":0}));
    let shown = |h: &Bridge| h.rpc(&json!({"op":"status"}))["result"]["nativeUI"]["visible"] == true;
    let deadline = Instant::now() + Duration::from_secs(3);
    while !shown(&h) {
        assert!(Instant::now() < deadline, "the launcher did not open");
        thread::sleep(Duration::from_millis(10));
    }
    click(&h, 1);
    wait(&h, |v| v["surface"]["busy"] == false && v["text"].as_array().unwrap().contains(&json!("Statistics are off")));
    probe(&h, "dashboard-suggestion", json!({"index":0}));
    wait(&h, |v| v["surface"]["busy"] == false && v["surface"]["enabled"] == true);
}
/// Usage over some days, with a row for every kind of figure.
fn history(days: i64) -> Value {
    let now = ruycast_native::activity::now();
    // Summer time may start or end in between.
    let clock_change = if days > 1 { 3600. } else { 0. };
    let mut document = serde_json::to_value(ruycast_native::analytics::Document::new(now - (days - 1) as f64 * 86_400. - clock_change)).unwrap();
    document["retentionDays"] = json!(90);
    document["legacyImported"] = json!(true);
    let mut total = 0;
    let today = std::process::Command::new("/bin/date").arg("+%Y-%m-%d").output().unwrap().stdout;
    let today: chrono::NaiveDate = String::from_utf8(today).unwrap().trim().parse().unwrap();
    for offset in 0..days {
        let uses = 3 + (offset * 7) % 23;
        let day = today - chrono::Duration::days(offset);
        document["days"][day.to_string()] = json!({"uses":uses,"successes":uses,"failures":0});
        total += uses;
    }
    for (id, part, source) in [("app.finder", 5, "launcher"), ("window.left-half", 3, "hotkey"), ("analytics.fixture", 2, "launcher"), ("analytics.long", 1, "snippet")] {
        let uses = total * part / 11;
        document["commands"][ruycast_native::analytics::command_key(id)] = json!({"attempts":uses,"successes":uses,"failures":0,"priorSuccesses":0,
            "lastUsed":document["updatedAt"],"sources":{source:uses},"timing":{"count":1,"totalMS":4.0,"maxMS":4.0,"samples":[4.0]}});
    }
    for name in ["totalAttempts", "totalSuccesses"] {
        document[name] = json!(total);
    }
    document
}
#[test]
fn overview_shows_the_week_and_its_suggestions_lead_to_the_command() {
    for (theme, days) in [("dark", 90), ("light", 1), ("graphite", 20)] {
        let h = host_with_data(Some(theme), Some(history(days)), None);
        let v = open(&h);
        let insights = &v["surface"]["insights"];
        assert_eq!(insights["week"]["previous"].is_null(), days == 1, "{insights}");
        let shown = v["surface"]["trend"].as_array().unwrap().len() as i64;
        assert!((days.max(14)..=days.max(14) + 1).contains(&shown), "{shown} of {days}");
        assert_eq!(insights["topCommands"][0]["name"], "Finder");
        assert_eq!(h.rpc(&json!({"op":"analytics"}))["insights"], *insights);
        let text = v["text"].to_string();
        assert!(text.contains("seconds saved for each successful use") && text.contains("10 per script"));
        for (width, height) in [(680, 480), (760, 650), (1100, 760)] {
            probe(&h, "dashboard-size", json!({"width":width,"height":height}));
            check(&read(&h)["layout"], &["Most Used", "Time Saved", "Finder", "Technical Details", "Keep Recent Activity"]);
            check(&probe(&h, "launcher-layout-read", json!({})), &["Dashboard", "Last 7 Days", "Refresh"]);
            capture(&h, &format!("overview-{theme}-{days}-{width}"));
        }
        let suggestions = v["suggestions"].as_array().unwrap();
        if days == 1 {
            continue;
        }
        assert_eq!(suggestions[0], "Record Hotkey… for Finder");
        probe(&h, "dashboard-suggestion", json!({"index":suggestions.len() - 1}));
        settled(&h, |s| s["managementUI"]["tab"] == "commands");
        let library = probe(&h, "library-read", json!({}));
        assert_eq!(library["filter"], "unused");
        let ids: Vec<_> = library["rows"].as_array().unwrap().iter().filter(|r| r["group"] == false).map(|r| r["id"].as_str().unwrap()).collect();
        assert!(ids.contains(&"app.safari") && !ids.contains(&"app.finder"), "{ids:?}");
        assert_eq!(ids.len() as i64, insights["unusedCommands"].as_i64().unwrap());
        open(&h);
        probe(&h, "dashboard-suggestion", json!({"index":0}));
        settled(&h, |s| s["managementUI"]["tab"] == "commands" && s["managementUI"]["editorOpen"] == true);
        assert!(!probe(&h, "library-read", json!({}))["editorToken"].is_null());
    }
}
fn settled(h: &Bridge, predicate: impl Fn(&Value) -> bool) {
    h.wait(|s| {
        s["configurationUpdating"] != true
            && s["managementUI"]["revision"].as_u64().unwrap_or(0) > 0
            && s["managementUI"]["revision"] == s["managementUI"]["appliedRevision"]
            && predicate(s)
    });
}
fn probe(h: &Bridge, action: &str, mut fields: Value) -> Value {
    let request = fields.as_object_mut().unwrap();
    request.insert("op".into(), json!("native.test"));
    request.insert("surface".into(), json!("settings"));
    request.insert("action".into(), json!(action));
    let response = h.rpc(&fields);
    assert_eq!(response["ok"], true, "{response}");
    response["result"].clone()
}
fn read(h: &Bridge) -> Value {
    probe(h, "dashboard-read", json!({}))
}
fn open(h: &Bridge) -> Value {
    assert_eq!(h.rpc(&json!({"op":"show","mode":"analytics"}))["ok"], true);
    settled(h, |s| {
        s["managementUI"]["visible"] == true && s["managementUI"]["tab"] == "dashboard"
    });
    read(h)
}
fn click(h: &Bridge, index: u32) {
    probe(h, "dashboard-control", json!({"index":index}));
}
fn wait(h: &Bridge, predicate: impl Fn(&Value) -> bool) -> Value {
    let end = Instant::now() + Duration::from_secs(5);
    loop {
        let v = read(h);
        if predicate(&v) {
            return v;
        }
        assert!(Instant::now() < end, "dashboard did not settle: {v}");
        thread::sleep(Duration::from_millis(20));
    }
}
fn entries(path: &std::path::Path) -> BTreeSet<std::ffi::OsString> {
    fs::read_dir(path)
        .unwrap()
        .map(|v| v.unwrap().file_name())
        .collect()
}
#[test]
fn standard_builtin_cli_native_sources_usage_logs_and_override() {
    let h = host();
    let rows = h.rpc(&json!({"op":"search","query":"dashboard"}))["result"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["id"].clone())
        .collect::<Vec<_>>();
    assert_eq!(rows, vec![json!("builtin.dashboard")]);
    assert_eq!(
        h.rpc(&json!({"op":"execute","id":"analytics","dryRun":true}))["dryRun"],
        true
    );
    assert_eq!(h.rpc(&json!({"op":"execute","id":"analytics"}))["ok"], true);
    settled(&h, |s| s["managementUI"]["tab"] == "dashboard");
    let d = h.rpc(&json!({"op":"analytics"}))["result"].clone();
    assert_eq!(d["totalAttempts"], 1);
    assert_eq!(d["totalSuccesses"], 1);
    assert_eq!(
        h.rpc(&json!({"op":"usage"}))["result"]["builtin.dashboard"],
        1
    );
    let logs = h.rpc(&json!({"op":"logs","limit":100}))["result"].clone();
    assert!(logs
        .as_array()
        .unwrap()
        .iter()
        .any(|r| r["commandID"] == "builtin.dashboard"
            && r["source"] == "cli"
            && r["phase"] == "command.finish"));
    h.rpc(&json!({"op":"show","query":"dashboard"}));
    h.wait(|s| s["nativeUI"]["visible"] == true);
    h.probe("key-event", json!({"code":36,"flags":0,"chars":"\r"}));
    settled(&h, |s| {
        s["managementUI"]["tab"] == "dashboard" && s["nativeUI"]["visible"] == false
    });
    assert_eq!(
        h.rpc(&json!({"op":"usage"}))["result"]["builtin.dashboard"],
        2
    );
    let d = h.rpc(&json!({"op":"analytics"}))["result"].clone();
    assert_eq!(d["totalAttempts"], 2);
    assert_eq!(d["totalSuccesses"], 2);
    let mut cfg: Value = serde_json::from_slice(&fs::read(&h.config).unwrap()).unwrap();
    cfg["commands"].as_array_mut().unwrap().push(json!({"id":"own.dashboard","title":"Own dashboard","kind":"builtin","target":"analytics","aliases":["myactivity"],"enabled":false}));
    h.replace(&cfg, None);
    assert_eq!(h.rpc(&json!({"op":"reload"}))["ok"], true);
    settled(&h, |_| true);
    assert_eq!(
        h.rpc(&json!({"op":"search","query":"dashboard"}))["result"],
        json!([])
    );
    assert_eq!(
        h.rpc(&json!({"op":"execute","id":"myactivity"}))["ok"],
        false
    );
}
#[test]
fn builtin_input_validation_and_native_prompt_do_not_log_private_values() {
    let h = host();
    let mut cfg: Value = serde_json::from_slice(&fs::read(&h.config).unwrap()).unwrap();
    cfg["commands"].as_array_mut().unwrap().push(json!({"id":"own.prompted-dashboard","title":"Prompted analytics","kind":"builtin","target":"analytics","aliases":["promptactivity"],"inputPrompt":"Reason"}));
    h.replace(&cfg, None);
    assert_eq!(h.rpc(&json!({"op":"reload"}))["ok"], true);
    settled(&h, |_| true);
    assert_eq!(
        h.rpc(&json!({"op":"execute","id":"promptactivity","dryRun":true}))["dryRun"],
        true
    );
    for values in [json!({}), json!({"input":" \n\t"}), json!({"input":2})] {
        assert_eq!(
            h.rpc(&json!({"op":"execute","id":"promptactivity","values":values}))["ok"],
            false
        );
    }
    assert_eq!(
        h.rpc(&json!({"op":"analytics"}))["result"]["totalAttempts"],
        0
    );
    h.rpc(&json!({"op":"show","query":"promptactivity"}));
    h.wait(|s| s["nativeUI"]["visible"] == true);
    h.probe("key-event", json!({"code":36,"flags":0,"chars":"\r"}));
    h.wait(|s| s["nativeUI"]["editorOpen"] == true);
    assert_eq!(h.probe("read", json!({}))["runInputInline"], true);
    assert_eq!(
        h.rpc(&json!({"op":"analytics"}))["result"]["totalAttempts"],
        0
    );
    h.probe(
        "run-inline-type",
        json!({"text":"PRIVATE dashboard reason"}),
    );
    h.probe("key-event", json!({"code":36,"flags":0,"chars":"\r"}));
    settled(&h, |s| {
        s["managementUI"]["tab"] == "dashboard" && s["nativeUI"]["visible"] == false
    });
    assert_eq!(
        h.rpc(&json!({"op":"analytics"}))["result"]["totalAttempts"],
        1
    );
    assert!(!serde_json::to_string(&h.rpc(&json!({"op":"logs"})))
        .unwrap()
        .contains("PRIVATE"));
}
#[test]
fn management_routing_controls_custom_retention_and_reset() {
    let h = host();
    let v = open(&h);
    let palette = h.rpc(&json!({"op":"native.test","action":"read"}));
    assert_eq!(palette["ok"], true, "{palette}");
    assert_eq!(palette["result"]["windowShown"], false);
    assert_eq!(v["visible"], true);
    assert_eq!(v["surface"]["hours"].as_array().unwrap().len(), 24);
    assert!(v["text"].as_array().unwrap().contains(&json!("Last 7 Days")));
    assert_eq!(probe(&h, "read", json!({}))["windowShown"], false);
    click(&h, 1);
    wait(&h, |v| {
        v["surface"]["busy"] == false && v["surface"]["enabled"] == false
    });
    assert_eq!(
        h.rpc(&json!({"op":"analytics"}))["result"]["enabled"],
        false
    );
    assert_eq!(
        h.rpc(&json!({"op":"analytics.settings","retentionDays":14}))["ok"],
        true
    );
    assert_eq!(
        h.rpc(&json!({"op":"execute","id":"analytics.fixture"}))["ok"],
        true
    );
    let v = wait(&h, |v| v["surface"]["retention_days"] == 14);
    assert!(v["text"].as_array().unwrap().contains(&json!("14 days")));
    probe(&h, "dashboard-retention", json!({"days":7}));
    wait(&h, |v| {
        v["surface"]["busy"] == false && v["surface"]["retention_days"] == 7
    });
    let before = fs::read(&h.config).unwrap();
    click(&h, 3);
    wait(&h, |v| v["surface"]["confirming_reset"] == true);
    click(&h, 5);
    wait(&h, |v| v["surface"]["confirming_reset"] == false);
    click(&h, 3);
    wait(&h, |v| v["surface"]["confirming_reset"] == true);
    click(&h, 4);
    wait(&h, |v| {
        v["surface"]["busy"] == false && v["surface"]["confirming_reset"] == false
    });
    assert_eq!(fs::read(&h.config).unwrap(), before);
}
#[test]
fn repeated_confirmation_retires_old_queued_reset_callback() {
    let h = host();
    open(&h);
    assert_eq!(
        h.rpc(&json!({"op":"execute","id":"analytics.fixture"}))["ok"],
        true
    );
    click(&h, 3);
    let first = wait(&h, |v| v["surface"]["confirming_reset"] == true);
    probe(&h, "dashboard-retain", json!({"index":4}));
    click(&h, 5);
    wait(&h, |v| v["surface"]["confirming_reset"] == false);
    click(&h, 3);
    let second = wait(&h, |v| v["surface"]["confirming_reset"] == true);
    assert_ne!(
        first["surface"]["confirmation_token"],
        second["surface"]["confirmation_token"]
    );
    let before = h.rpc(&json!({"op":"analytics"}))["result"]["totalAttempts"].clone();
    probe(&h, "dashboard-stale", json!({}));
    assert_eq!(
        h.rpc(&json!({"op":"analytics"}))["result"]["totalAttempts"],
        before
    );
    assert_eq!(read(&h)["surface"]["confirming_reset"], true);
    click(&h, 4);
    wait(&h, |v| {
        v["surface"]["busy"] == false && v["surface"]["confirming_reset"] == false
    });
    assert_eq!(
        h.rpc(&json!({"op":"analytics"}))["result"]["totalAttempts"],
        0
    );
}
#[test]
fn owned_save_dialog_takes_current_data_and_cancel_writes_nothing() {
    let h = host();
    open(&h);
    click(&h, 2);
    let d = read(&h);
    assert_eq!(d["fixtureDialog"], true);
    assert_eq!(d["dialogOpen"], true);
    let before = entries(&h.base);
    assert_eq!(
        probe(
            &h,
            "dashboard-dialog-complete",
            json!({"serial":d["dialogSerial"],"token":d["surface"]["token"],"accepted":false})
        )["accepted"],
        true
    );
    assert_eq!(entries(&h.base), before);
    click(&h, 2);
    let d = read(&h);
    assert_eq!(
        h.rpc(&json!({"op":"analytics.reset","confirmed":true}))["ok"],
        true
    );
    assert_eq!(
        h.rpc(&json!({"op":"analytics.settings","retentionDays":14}))["ok"],
        true
    );
    assert_eq!(
        h.rpc(&json!({"op":"execute","id":"analytics.fixture"}))["ok"],
        true
    );
    assert_eq!(read(&h)["dialogOpen"], true);
    let output = h.base.join("diagnostics.json");
    assert_eq!(
        probe(
            &h,
            "dashboard-dialog-complete",
            json!({"serial":d["dialogSerial"],"token":d["surface"]["token"],"accepted":true,"path":output})
        )["accepted"],
        true
    );
    wait(&h, |v| {
        v["surface"]["busy"] == false && v["surface"]["message"] == "Diagnostics exported"
    });
    let raw = fs::read_to_string(&output).unwrap();
    let result: Value = serde_json::from_str(&raw).unwrap();
    assert_eq!(result["attempts"], 1);
    assert_eq!(result["successes"], 1);
    assert_eq!(
        fs::metadata(&output).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert!(!raw.contains(h.base.to_str().unwrap()));
}
#[test]
fn retired_controls_and_dialog_cannot_mutate_a_reopened_dashboard() {
    let h = host();
    let token = open(&h)["surface"]["token"].clone();
    probe(&h, "dashboard-retain", json!({"index":1}));
    click(&h, 2);
    let d = read(&h);
    probe(&h, "library-tab", json!({"tab":"commands"}));
    settled(&h, |s| s["managementUI"]["tab"] == "commands");
    assert_eq!(read(&h)["dialogOpen"], false);
    assert_ne!(open(&h)["surface"]["token"], token);
    let before = h.rpc(&json!({"op":"analytics"}))["result"].clone();
    probe(&h, "dashboard-stale", json!({}));
    let output = h.base.join("stale-export.json");
    assert_eq!(
        probe(
            &h,
            "dashboard-dialog-complete",
            json!({"serial":d["dialogSerial"],"token":token,"accepted":true,"path":output})
        )["accepted"],
        false
    );
    assert_eq!(h.rpc(&json!({"op":"analytics"}))["result"], before);
    assert!(!output.exists());
}
