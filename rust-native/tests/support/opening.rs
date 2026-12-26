//! Openings of the launcher and the clipboard history in an owned hidden host
//! with a profile as large as one in daily use. No window is shown, and no key,
//! app or clipboard of the Mac is touched.
use super::{
    actions::native_bridge::{runtime_host::default_config, Bridge},
    emit, host,
};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    fs,
    os::unix::fs::{DirBuilderExt, PermissionsExt},
    thread,
    time::{Duration, Instant},
};

const IMAGE: &[u8] = include_bytes!("../../../assets/app-icon.png");
/// Control and Option, as Carbon counts them.
const KEYS: u32 = 6144;

/// Something to open, with the key that does it.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Kind {
    Launcher,
    /// The same, right after the clipboard history was open.
    LauncherAfterClipboard,
    Clipboard,
    /// Views of Ruycast that open with the hotkey of their command.
    Snippets,
    Files,
}
impl Kind {
    /// The kinds that are named, separated by commas, or all of them.
    pub fn named(names: &str) -> Vec<Self> {
        if names.is_empty() {
            return Self::ROUND.to_vec();
        }
        let known = Self::ROUND.map(|kind| format!("{kind:?}"));
        names.split(',').map(|name| {
            let at = known.iter().position(|known| known == name.trim());
            Self::ROUND[at.unwrap_or_else(|| panic!("OPENING_KIND {name:?} is none of {}", known.join(", ")))]
        }).collect()
    }
    pub const ROUND: [Self; 5] = [Self::Launcher, Self::Clipboard, Self::LauncherAfterClipboard, Self::Snippets, Self::Files];
    fn code(self) -> u32 {
        match self {
            Self::Launcher | Self::LauncherAfterClipboard => 49,
            Self::Clipboard => 9,
            Self::Snippets => 1,
            Self::Files => 3,
        }
    }
    pub fn surface(self) -> &'static str {
        match self {
            Self::Launcher | Self::LauncherAfterClipboard => "launcher",
            Self::Clipboard => "clipboard",
            Self::Snippets => "scope",
            Self::Files => "search",
        }
    }
}

fn private(path: &std::path::Path, bytes: &[u8]) {
    fs::write(path, bytes).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o600)).unwrap();
}

/// A host with about 390 commands, `apps` found apps and `clips` copied items.
pub fn large_profile(apps: usize, clips: usize) -> Bridge {
    let mut h = host(&[], false, true, true, None);
    let mut config = default_config();
    let commands = config["commands"].as_array_mut().unwrap();
    for (count, kind) in [(150, "url"), (121, "snippet"), (64, "script"), (17, "app"), (11, "path")] {
        for n in 0..count {
            let target = match kind {
                "url" => format!("https://example.invalid/section/{n}/overview?project={n}"),
                "snippet" => format!("Kind regards, text {n}\n").repeat(1 + n % 12),
                "script" => "/usr/bin/true".into(),
                "app" => format!("dev.fixture.configured-{n}"),
                _ => format!("/synthetic/folder/{n}"),
            };
            commands.push(json!({"id":format!("own.{kind}.{n}"),"title":format!("Project {n} {kind} overview"),"kind":kind,"target":target,"aliases":[format!("{kind}{n}")]}));
        }
    }
    commands.retain(|command| command["target"] != "snippets");
    commands.push(json!({"id":"builtin.snippets","title":"Search Snippets","kind":"builtin","target":"snippets","aliases":[],"hotkey":"ctrl+alt+s"}));
    commands.push(json!({"id":"builtin.search-files","title":"Search Files","kind":"builtin","target":"search-files","aliases":[],"hotkey":"ctrl+alt+f"}));
    config["favorites"] = json!(["own.url.3", "own.snippet.5", "own.script.7", "own.app.2"]);
    h.replace(&config, None);
    for n in 0..apps {
        let contents = h.applications.join(format!("Fixture App {n}.app/Contents"));
        fs::create_dir_all(&contents).unwrap();
        fs::write(contents.join("Info.plist"), format!("<?xml version=\"1.0\"?><plist version=\"1.0\"><dict><key>CFBundleIdentifier</key><string>dev.fixture.found-{n}</string><key>CFBundlePackageType</key><string>APPL</string><key>CFBundleDisplayName</key><string>Fixture App {n}</string></dict></plist>")).unwrap();
    }
    let assets = h.profile.join("clipboard-assets");
    fs::DirBuilder::new().mode(0o700).create(&assets).unwrap();
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64;
    let date = |ago: i64| chrono::DateTime::from_timestamp(now - ago, 0).unwrap().to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let items: Vec<_> = (0..clips).map(|n| {
        let id = format!("{n:08x}-1111-4111-8111-111111111111");
        let mut item = json!({"id":id,"date":date(n as i64 * 420),"source":"dev.fixture.source","text":match n % 10 {
            0 => format!("Long text {n}: ").repeat(4000),
            1..=3 => format!("A paragraph about item {n}. ").repeat(40),
            4 => format!("https://example.invalid/copied/{n}"),
            _ => format!("Short text {n}"),
        }});
        if n % 20 == 6 {
            private(&assets.join(format!("{id}.png")), IMAGE);
            item["text"] = json!("Image");
            item["contentType"] = json!("image");
            item["recognizedText"] = json!("Words in the picture");
            item["dataFile"] = json!(format!("clipboard-assets/{id}.png"));
        }
        item
    }).collect();
    private(&h.profile.join("clipboard.json"), &serde_json::to_vec(&items).unwrap());
    let stamp = now as f64;
    let used: serde_json::Map<_, _> = (0..140).map(|n| (format!("own.url.{n}"), json!(stamp - n as f64 * 900.))).collect();
    private(&h.profile.join("search-ranking.json"), &serde_json::to_vec(&json!({"schema":1,"entries":used})).unwrap());
    let log: Vec<_> = (0..480).map(|n| json!({"date":date((480 - n) * 60),"traceID":format!("trace-{n}"),"commandID":format!("own.url.{}", n % 150),"source":"launcher","phase":"command.finish","success":true,"durationMS":12.5,"code":"success"})).collect();
    private(&h.profile.join("command-log.json"), &serde_json::to_vec(&json!({"schema":1,"entries":log})).unwrap());
    h.start();
    h.settled(|s| s["keyboardGeneration"].as_u64().unwrap_or(0) > 0 && s["discoveredApps"].as_u64().unwrap_or(0) >= apps as u64);
    h
}

/// The latest opening that was measured.
fn latest(h: &Bridge) -> Value {
    let report = h.rpc(&json!({"op":"performance"}));
    let runs = report["result"]["completedRuns"].as_array().unwrap();
    runs.iter().rev().find(|run| run["kind"] == "paletteOpen").cloned().unwrap_or_default()
}
/// Opens it, waits without asking anything meanwhile, and closes it again.
pub fn open(h: &Bridge, kind: Kind) -> Value {
    assert_eq!(emit(h, kind.code(), KEYS, json!({})), json!([0]));
    thread::sleep(Duration::from_millis(250));
    h.settled(|s| s["nativeUI"]["visible"] == true);
    let run = latest(h);
    let until = Instant::now() + Duration::from_secs(5);
    while h.rpc(&json!({"op":"status"}))["result"]["nativeUI"]["visible"] == true {
        assert!(Instant::now() < until, "{kind:?} did not close");
        super::actions::key(h, 53, 0, "\u{1b}", false);
        h.settled(|_| true);
    }
    assert_eq!((&run["outcome"], &run["opening"]["surface"]), (&json!("ready"), &json!(kind.surface())), "{kind:?}: {run}");
    run
}
/// One opening in phases, in milliseconds. Every phase ends where the next begins.
fn phases(run: &Value) -> Vec<(&'static str, f64)> {
    let point = |name: &str| run["pointsMS"][name].as_f64().unwrap_or(f64::NAN);
    let took = |name: &str| {
        let interval = &run["opening"]["intervalsMS"][name];
        interval[1].as_f64().zip(interval[0].as_f64()).map_or(f64::NAN, |(end, start)| end - start)
    };
    vec![
        ("1 queue", point("ownerStart")),
        ("2 request", point("handled") - point("ownerStart")),
        ("3 view", point("published") - point("handled")),
        ("4 to main", point("appKitStart") - point("published")),
        ("5 layout", took("layout")),
        ("6 rows", took("reconcile")),
        ("7 focus", took("focus")),
        ("total", run["elapsedMS"].as_f64().unwrap()),
    ]
}
/// `rounds` openings of every kind, each after `pause` without any use.
pub fn measure(h: &Bridge, kinds: &[Kind], rounds: usize, pause: Duration) {
    let mut samples: BTreeMap<(Kind, &str), Vec<f64>> = BTreeMap::new();
    let mut last = None;
    for _ in 0..rounds {
        for &kind in kinds {
            if kind == Kind::LauncherAfterClipboard && last != Some(Kind::Clipboard) {
                open(h, Kind::Clipboard);
            }
            last = Some(kind);
            thread::sleep(pause);
            for (phase, took) in phases(&open(h, kind)) {
                samples.entry((kind, phase)).or_default().push(took);
            }
        }
    }
    let check = h.rpc(&json!({"op":"performance.check"}));
    let memory = check["result"].as_array().and_then(|rows| rows.iter().find(|row| row["name"] == "memory")).cloned().unwrap_or_default();
    println!("pause {:.1} s, {rounds} rounds: median / p95 / max in ms; memory {} MB", pause.as_secs_f64(), memory["measured"]);
    for ((kind, phase), mut values) in samples {
        values.sort_by(f64::total_cmp);
        let at = |share: f64| values[((values.len() as f64 * share).ceil() as usize).clamp(1, values.len()) - 1];
        println!("{:<24}{phase:<12}{:>8.2}{:>8.2}{:>8.2}", format!("{kind:?}"), at(0.5), at(0.95), at(1.));
    }
}
