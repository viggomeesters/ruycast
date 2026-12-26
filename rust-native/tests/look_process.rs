//! Every screen once, in each theme and with Increase Contrast, against the
//! rules of docs/DESIGN.md. With an evidence directory it also makes pictures.
#![cfg(feature = "test-tools")]
#[allow(dead_code)]
#[path = "support/native_bridge.rs"]
mod native_bridge;
use native_bridge::{
    runtime_host::{default_config, Config},
    Bridge,
};
use ruycast_native::layout_rules::{self, Frame};
use serde_json::{json, Value};
use std::{
    cell::RefCell,
    fs,
    os::unix::fs::PermissionsExt,
    path::PathBuf,
    thread,
    time::{Duration, Instant},
};

const COMMAND: u64 = 1 << 20;
const OPTION: u64 = 1 << 19;
const CONTROL: u64 = 1 << 18;

const REPORT: &str = "Three orders are waiting for an answer.\nThe export of this month is ready to be sent.\n\n";
fn choices() -> Value {
    let item = |id: u32, title: &str, subtitle: &str| json!({"id":id.to_string(),"title":title,"subtitle":subtitle,"value":id.to_string()});
    json!({"ok":true,"detail":REPORT,"choices":{"title":"Projects of this quarter","placeholder":"Search projects…","items":[
        item(1, "Bakery website", "In progress"), item(2, "A project with a name that is far too long for one row of the launcher window", "Waiting for review by someone else"),
        item(3, "Archive", ""),
    ]}})
}
struct Tour {
    host: Bridge,
    name: String,
    broken: RefCell<Vec<String>>,
}
impl Tour {
    fn new(theme: &str, contrast: bool) -> Self {
        let mut host = Bridge::new(Config::current(), false);
        host.env.insert("RUYCAST_NATIVE_TEST_SYSTEM_SEARCH".into(), "owned".into());
        if contrast {
            host.env.insert("RUYCAST_NATIVE_TEST_MORE_CONTRAST".into(), "1".into());
        }
        let mut config = default_config();
        config["theme"] = json!(theme);
        config["favorites"] = json!(["own.link", "own.script"]);
        config["commands"].as_array_mut().unwrap().extend([
            json!({"id":"own.link","title":"Team calendar","kind":"url","target":"https://example.com/calendar?day={argument name=\"Day\"}","aliases":["cal"],"hotkey":"cmd+shift+9"}),
            json!({"id":"own.script","title":"Convert the exported spreadsheet of this month to the format of the bookkeeper","kind":"script","target":"/usr/bin/true","aliases":["convert"]}),
            json!({"id":"own.folder","title":"Projects","kind":"path","target":"~/Applications","aliases":[]}),
            json!({"id":"own.snippet","title":"Best regards","kind":"snippet","target":"Best regards,\n{argument name=\"Name\"}","keyword":";br","aliases":[]}),
            json!({"id":"own.pick","title":"Pick a project","kind":"script","target":"/bin/echo","arguments":[choices().to_string()],"aliases":[]}),
            json!({"id":"own.report","title":"Weekly report","kind":"script","target":"/bin/echo","arguments":[json!({"ok":true,"detail":REPORT.repeat(12)}).to_string()],"aliases":[]}),
            json!({"id":"own.issue","title":"File an issue","kind":"url","target":"https://example.com/{argument name=\"Project\"}/{argument name=\"Priority\" options=\"Low,High\" optional}?key={argument name=\"Token\" type=\"password\"}","aliases":[]}),
            json!({"id":"own.asks","title":"Clean up the exports","kind":"script","target":"/usr/bin/true","arguments":vec!["Exports of the bookkeeper, one folder for each month of the year"; 9],"confirm":true,"aliases":[]}),
        ]);
        Self::with(host, &config, format!("{theme}{}", if contrast { "-contrast" } else { "" }))
    }
    fn with(mut host: Bridge, config: &Value, name: String) -> Self {
        host.replace(config, None);
        host.start();
        host.settled(|_| true);
        Self { host, name, broken: RefCell::default() }
    }
    fn send(&self, request: Value) -> Value {
        let reply = self.host.rpc(&request);
        assert_eq!(reply["ok"], true, "{request}: {reply}");
        reply["result"].clone()
    }
    fn key(&self, code: u32, flags: u64, chars: &str) {
        self.host.probe("key-event", json!({"code":code,"flags":flags,"chars":chars}));
    }
    fn wait(&self, management: bool, what: &str, wanted: impl Fn(&Value) -> bool) -> Value {
        let deadline = Instant::now() + Duration::from_secs(6);
        loop {
            let value = self.host.probe("read", if management { json!({"surface":"settings"}) } else { json!({}) });
            if wanted(&value) {
                return value;
            }
            assert!(Instant::now() < deadline, "{what}: {value}");
            thread::sleep(Duration::from_millis(15));
        }
    }
    fn judge(&self, screen: &str, layout: &Value, file: &str) {
        self.judge_with(screen, layout, file, &[]);
    }
    fn judge_with(&self, screen: &str, layout: &Value, file: &str, expected: &[&str]) {
        self.broken.borrow_mut().extend(layout_rules::violations(layout, expected).into_iter().map(|broken| format!("{screen} in {}: {broken}", self.name)));
        if let Some(evidence) = std::env::var_os("RUYCAST_NATIVE_EVIDENCE_DIR") {
            let directory = PathBuf::from(evidence).join("look");
            fs::create_dir_all(&directory).unwrap();
            fs::copy(self.host.profile.join(file), directory.join(format!("{screen}-{}.png", self.name))).unwrap();
        }
    }
    fn look(&self, screen: &str, management: bool) {
        self.look_for(screen, management, &[]);
    }
    /// The same for a screen that must show the named parts.
    fn look_for(&self, screen: &str, management: bool, expected: &[&str]) -> Value {
        self.host.settled(|_| true);
        let fields = if management { json!({"surface":"settings"}) } else { json!({}) };
        self.host.probe("screenshot", fields.clone());
        let layout = self.host.probe("launcher-layout-read", fields);
        self.judge_with(screen, &layout, if management { "native-settings-probe.png" } else { "native-probe.png" }, expected);
        layout
    }
    /// Runs the first result of `query`.
    fn run(&self, query: &str, id: &str) {
        self.show("commands", query);
        self.host.wait(|status| status["nativeUI"]["selectedId"] == id);
        self.key(36, 0, "\r");
    }
    fn narrow(&self, width: f64) {
        self.host.probe("palette-geometry", json!({"visible":[-20000., -20000., width + 48., 900.],"clipboard":false}));
    }
    fn show(&self, mode: &str, query: &str) {
        self.send(json!({"op":"show","mode":mode,"query":query}));
        self.host.wait(|status| status["nativeUI"]["visible"] == true && status["nativeUI"]["systemSearchBusy"] == false);
        self.wait(false, mode, |view| view["modelQuery"] == query);
    }
    fn launcher(&self) {
        self.show("commands", "");
        self.look("launcher-home", false);
        self.show("commands", "s");
        self.look("launcher-search", false);
        self.show("commands", "team calendar");
        self.key(40, COMMAND, "k");
        self.wait(false, "the menu", |view| view["actionsVisible"] == true);
        self.look("menu", false);
        self.key(53, 0, "");
        self.show("commands", "projects");
        self.key(31, COMMAND, "o");
        self.wait(false, "a submenu", |view| view["actionsVisible"] == true);
        self.look("submenu", false);
        let height = |tour: &Self| {
            tour.host.settled(|_| true);
            tour.host.probe("launcher-layout-read", json!({}))["window"][3].as_f64().unwrap()
        };
        let small = height(self);
        self.host.probe("menu-type", json!({"text":"no such app"}));
        assert_eq!(height(self), small, "typing in a submenu moves nothing");
        self.key(53, 0, "");
        assert!(height(self) > small, "a submenu takes only the room it needs");
        self.key(31, COMMAND, "o");
        self.wait(false, "the submenu again", |view| view["actionsVisible"] == true);
        assert_eq!(height(self), small);
        self.key(53, 0, "");
        self.key(53, 0, "");
        for scope in ["windows", "files", "menus", "tabs", "shortcuts", "processes", "snippets", "quicklinks"] {
            self.show(scope, if scope == "files" { "Fixture" } else { "" });
            self.look(&format!("launcher-{scope}"), false);
        }
        for state in ["stalled", "stuck", "building", "off"] {
            self.send(json!({"op":"system.fixture","action":"file-index","state":state}));
            self.show("files", "");
            self.host.wait(|status| status["fileIndex"] == state);
            for (query, name, words) in [("Fixture", "rows", "Fixture Folder"), ("nowhere", "empty", if state == "building" { "Not in the index yet" } else { "Open Spotlight Settings" })] {
                self.show("files", query);
                self.look_for(&format!("launcher-files-{state}-{name}"), false, &[words]);
            }
        }
        self.send(json!({"op":"system.fixture","action":"file-index","state":"working"}));
        let now = ruycast_native::clipboard_history::now();
        self.send(json!({"op":"clipboard.import","items":[
            {"id":"raycast-look-1","text":"Call the bakery about the order for Friday and ask whether the cake can be ready before noon","source":"Notes","date":now},
            {"id":"raycast-look-2","text":"https://example.com/calendar","source":"Safari","date":now},
            {"id":"raycast-look-3","text":"#8250DF","source":"Preview","date":now},
        ]}));
        self.send(json!({"op":"show","mode":"clipboard"}));
        self.wait(false, "clipboard", |view| view["rows"] == 3);
        self.look("clipboard", false);
    }
    /// What a script gives back: a list to choose from, and text.
    fn results(&self) {
        for width in [760., 600., 480.] {
            self.run("pick a project", "own.pick");
            self.wait(false, "the choices", |view| view["scriptResult"].is_object() && view["rows"] == 3);
            self.narrow(width);
            let layout = self.look_for(&format!("script-choices-{width}"), false, &["Projects of", "Search projects…", "Bakery website", "In progress", "Actions"]);
            let (heading, first) = (Frame::of(&layout["headingFrame"]), Frame::of(&layout["firstRow"]));
            assert!(layout["width"] == width && layout["heading"] == "Projects of this quarter", "{layout}");
            assert!(!heading.overlaps(first) && heading.y >= first.top(), "the title lies on the first choice at {width} in {}: {layout}", self.name);
            self.key(53, 0, "");
        }
        self.run("weekly report", "own.report");
        self.wait(false, "the report", |view| view["resultPanel"]["detailVisible"] == true);
        self.look_for("script-detail", false, &["Three orders are waiting", "Actions"]);
        self.key(53, 0, "");
    }
    /// The fields in the search row, from empty to filled in.
    fn arguments(&self) {
        let open = || {
            self.run("file an issue", "own.issue");
            self.wait(false, "the arguments", |view| view["arguments"]["visible"] == true && view["arguments"]["enabled"] == true);
        };
        let fields = ["File an issue", "Project", "Token", "Run"];
        open();
        self.look_for("arguments-empty", false, &fields);
        self.host.probe("argument-type", json!({"index":0,"text":"Bakery website"}));
        self.key(36, 0, "\r");
        self.wait(false, "the missing value", |view| view["screenText"].to_string().contains("Enter Token."));
        self.look_for("arguments-missing", false, &["File an issue", "Project", "Token", "Enter Token."]);
        self.host.probe("argument-type", json!({"index":2,"text":"own-key"}));
        let read = self.wait(false, "the password", |view| view["arguments"]["values"][2] == "own-key");
        assert_eq!(read["arguments"]["secure"], json!([false, false, true]));
        assert!(!read["screenText"].to_string().contains("own-key"), "a password is not shown");
        self.look_for("arguments-filled", false, &fields);
        self.key(53, 0, "");
        for width in [600., 480.] {
            open();
            self.narrow(width);
            self.look_for(&format!("arguments-{width}"), false, &["Project", "Token", "Run"]);
            self.key(53, 0, "");
        }
    }
    /// Before a new script runs, and before a command that is set to ask. The
    /// dialog is drawn without a window on screen.
    fn questions(&self) {
        let folder = self.host.profile.join("scripts");
        fs::create_dir_all(&folder).unwrap();
        fs::set_permissions(&folder, fs::Permissions::from_mode(0o700)).unwrap();
        let script = folder.join("tidy.sh");
        fs::write(&script, "#!/bin/sh\n# ruycast: title = Tidy the desktop\nprintf done\n").unwrap();
        fs::set_permissions(&script, fs::Permissions::from_mode(0o700)).unwrap();
        self.host.wait(|_| self.host.rpc(&json!({"op":"commands"}))["result"].as_array().is_some_and(|all| all.iter().any(|command| command["id"] == "scripts/tidy.sh")));
        for (query, id, screen, expected) in [
            ("tidy the desktop", "scripts/tidy.sh", "question-allow", ["Allow “Tidy the desktop” to run?", "This script is new", "Allow and Run", "Cancel"]),
            ("clean up the exports", "own.asks", "question-confirm", ["Run “Clean up the exports”?", "set to ask before it runs", "Run", "Cancel"]),
        ] {
            self.run(query, id);
            let deadline = Instant::now() + Duration::from_secs(4);
            let asked = loop {
                let asked = self.send(json!({"op":"outside.fixture"}));
                if asked.is_object() {
                    break asked;
                }
                assert!(Instant::now() < deadline, "no question for {id}");
                thread::sleep(Duration::from_millis(15));
            };
            let shown = self.host.probe("question-screenshot", asked);
            assert_eq!((&shown["windowShown"], &shown["spacePresses"], &shown["runEnabled"]), (&json!(false), &json!("Cancel"), &json!(false)));
            self.judge_with(screen, &shown["layout"], "native-question-probe.png", &expected);
            self.send(json!({"op":"outside.fixture","allowed":false}));
            let deadline = Instant::now() + Duration::from_secs(4);
            while !self.send(json!({"op":"outside.fixture"})).is_null() {
                assert!(Instant::now() < deadline, "the answer was not taken");
                thread::sleep(Duration::from_millis(15));
            }
        }
    }
    fn forms(&self) {
        for (query, form, code, flags, chars) in [
            ("team calendar", "form-quicklink", 14, COMMAND, "e"),
            ("best regards", "form-snippet", 14, COMMAND, "e"),
            ("convert the", "form-script", 14, COMMAND, "e"),
            ("team calendar", "form-aliases", 43, COMMAND | OPTION, ","),
            ("team calendar", "question-remove", 7, CONTROL, "x"),
        ] {
            self.show("commands", query);
            self.key(code, flags, chars);
            self.wait(false, form, |view| view["formVisible"] == true);
            self.look(form, false);
            self.host.probe("cancel-editor", json!({}));
            self.wait(false, "no form", |view| view["formVisible"] == false);
        }
        self.show("commands", "best regards");
        self.key(7, CONTROL, "x");
        self.wait(false, "a question", |view| view["formVisible"] == true);
        self.host.probe("save-editor", json!({}));
        self.host.wait(|status| status["configurationUpdating"] == false);
        let deadline = Instant::now() + Duration::from_secs(4);
        while self.host.probe("notice-read", json!({}))["present"] != true {
            assert!(Instant::now() < deadline, "no notice");
            thread::sleep(Duration::from_millis(15));
        }
        let notice = self.host.probe("notice-screenshot", json!({}));
        self.judge("notice-undo", &notice["layout"], "native-notice-probe.png");
    }
    fn settings(&self) {
        self.send(json!({"op":"show","mode":"settings"}));
        for tab in ["dashboard", "general", "commands", "snippets", "quicklinks", "clipboard", "advanced"] {
            self.host.probe("library-tab", json!({"surface":"settings","tab":tab}));
            self.host.wait(|status| status["managementUI"]["tab"] == tab && status["managementUI"]["revision"] == status["managementUI"]["appliedRevision"]);
            self.host.probe("dashboard-size", json!({"surface":"settings","width":760,"height":650}));
            self.look(&format!("settings-{tab}"), true);
        }
        self.send(json!({"op":"show","mode":"welcome"}));
        self.host.wait(|status| status["managementUI"]["tab"] == "welcome" && status["managementUI"]["revision"] == status["managementUI"]["appliedRevision"]);
        self.look("guide", true);
        self.send(json!({"op":"execute","id":"builtin.system-monitor"}));
        for (index, page) in ["info", "cpu", "memory", "disk", "power", "network"].into_iter().enumerate() {
            let deadline = Instant::now() + Duration::from_secs(8);
            while self.host.rpc(&json!({"op":"native.test","action":"monitor-read"}))["result"]["history"].as_u64().is_none_or(|n| n < 3) {
                assert!(Instant::now() < deadline, "no monitor");
                thread::sleep(Duration::from_millis(30));
            }
            self.host.probe("monitor-control", json!({"index":index}));
            thread::sleep(Duration::from_millis(60));
            let read = self.host.probe("monitor-screenshot", json!({}));
            for layout in read["layouts"].as_array().unwrap() {
                self.judge(&format!("monitor-{page}"), layout, "native-monitor-probe.png");
            }
        }
    }
}
fn tour(contrast: bool) {
    let mut broken = vec![];
    for theme in ["light", "dark", "graphite"] {
        let tour = Tour::new(theme, contrast);
        tour.launcher();
        tour.results();
        tour.arguments();
        tour.questions();
        tour.forms();
        tour.settings();
        broken.extend(tour.broken.take());
    }
    assert!(broken.is_empty(), "{} broken:\n{}", broken.len(), broken.join("\n"));
}
/// The pictures of docs/screenshots, of invented commands only. With
/// `ruycast-build pictures` they are made again; docs/VISUALS.md shows them.
#[test]
fn the_pictures_in_the_guides_follow_the_design() {
    for theme in ["light", "dark"] {
        let mut config = default_config();
        config["theme"] = json!(theme);
        config["favorites"] = json!(["own.calendar", "own.trains"]);
        config["commands"].as_array_mut().unwrap().extend([
            json!({"id":"own.calendar","title":"Team calendar","kind":"url","target":"https://example.com/calendar","aliases":["cal"],"hotkey":"cmd+shift+9"}),
            json!({"id":"own.trains","title":"Plan a train trip","kind":"url","target":"https://example.com/trains?from={argument name=\"From\"}&to={argument name=\"To\"}&class={argument name=\"Class\" options=\"Second, First\" default=\"Second\"}","aliases":["train"]}),
            json!({"id":"own.invitation","title":"Meeting invitation","kind":"snippet","target":"Hello {argument name=\"Name\"},\nDoes this time work for you?","keyword":";inv","aliases":[]}),
            json!({"id":"own.notes","title":"Meeting notes","kind":"path","target":"~/Applications","aliases":["notes"]}),
            json!({"id":"own.room","title":"Book a meeting room","kind":"url","target":"https://example.com/rooms","aliases":["room"],"hotkey":"cmd+shift+8"}),
            json!({"id":"own.join","title":"Join the weekly meeting","kind":"url","target":"https://example.com/weekly","aliases":[]}),
            json!({"id":"own.agenda","title":"Print the meeting agenda","kind":"script","target":"/usr/bin/true","aliases":[]}),
            json!({"id":"own.timer","title":"Start a meeting timer","kind":"script","target":"/usr/bin/true","aliases":["timer"]}),
        ]);
        let mut host = Bridge::new(Config::current(), false);
        // The clipboard shows yesterday's hours, written the same on every Mac.
        host.region = Some("en_GB");
        host.env.insert("TZ".into(), "UTC".into());
        let tour = Tour::with(host, &config, format!("guide-{theme}"));
        tour.show("commands", "");
        tour.look("launcher-home", false);
        tour.show("commands", "meeting");
        // The launcher selects a query that it did not see typed.
        tour.host.probe("end-of-text", json!({}));
        tour.look("launcher-results", false);
        tour.key(40, COMMAND, "k");
        tour.wait(false, "the menu", |view| view["actionsVisible"] == true);
        tour.look("launcher-actions", false);
        tour.key(53, 0, "");
        tour.show("commands", "plan a train");
        tour.key(36, 0, "\r");
        tour.wait(false, "the arguments", |view| view["arguments"]["visible"] == true && view["arguments"]["enabled"] == true);
        for (index, text) in ["Amsterdam", "Berlin"].iter().enumerate() {
            tour.host.probe("argument-type", json!({"index":index,"text":text}));
        }
        tour.look("launcher-arguments", false);
        tour.key(53, 0, "");
        tour.wait(false, "no arguments", |view| view["arguments"]["visible"] == false);
        let now = chrono::DateTime::parse_from_rfc3339(&ruycast_native::clipboard_history::now()).unwrap();
        let yesterday = (now - chrono::TimeDelta::days(1)).format("%Y-%m-%d").to_string();
        let copied: Vec<_> = [
            ("09:12", "Bring the projector and two extension cords to the meeting room on the second floor.", "Notes"),
            ("10:03", "https://example.com/agenda", "Safari"),
            ("10:26", "Thank you for the quick reply. Thursday at ten works for me.", "Mail"),
            ("11:40", "Room 2.14, next to the stairs", "Notes"),
            ("13:05", "1520 × 980", "Preview"),
            ("14:18", "https://example.com/meeting-notes", "Safari"),
            ("15:31", "git switch --create new-colors", "Terminal"),
            ("16:20", "#8250DF", "Preview"),
        ]
        .iter()
        .enumerate()
        .map(|(index, (time, text, source))| json!({"id":format!("raycast-guide-{index}"),"text":text,"source":source,"date":format!("{yesterday}T{time}:00Z")}))
        .collect();
        tour.send(json!({"op":"clipboard.import","items":copied}));
        tour.send(json!({"op":"show","mode":"clipboard"}));
        tour.wait(false, "clipboard", |view| view["rows"] == copied.len());
        tour.look_for("clipboard", false, &["Yesterday at 16:20"]);
        tour.send(json!({"op":"show","mode":"settings"}));
        tour.host.probe("library-tab", json!({"surface":"settings","tab":"quicklinks"}));
        tour.host.wait(|status| status["managementUI"]["tab"] == "quicklinks" && status["managementUI"]["revision"] == status["managementUI"]["appliedRevision"]);
        tour.host.probe("dashboard-size", json!({"surface":"settings","width":760,"height":560}));
        tour.look("settings", true);
        config["showSuggestions"] = json!(false);
        tour.host.replace(&config, None);
        tour.send(json!({"op":"reload"}));
        tour.show("commands", "");
        tour.look("launcher-empty", false);
        let broken = tour.broken.take();
        assert!(broken.is_empty(), "{}", broken.join("\n"));
    }
}
#[test]
fn every_screen_follows_the_design_in_every_theme() {
    tour(false);
}
#[test]
fn every_screen_follows_the_design_with_increased_contrast() {
    tour(true);
}
