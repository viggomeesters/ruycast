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
use ruycast_native::layout_rules;
use serde_json::{json, Value};
use std::{
    cell::RefCell,
    fs,
    path::PathBuf,
    thread,
    time::{Duration, Instant},
};

const COMMAND: u64 = 1 << 20;
const OPTION: u64 = 1 << 19;
const CONTROL: u64 = 1 << 18;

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
        ]);
        host.replace(&config, None);
        host.start();
        host.settled(|_| true);
        Self { host, name: format!("{theme}{}", if contrast { "-contrast" } else { "" }), broken: RefCell::default() }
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
        self.broken.borrow_mut().extend(layout_rules::violations(layout, &[]).into_iter().map(|broken| format!("{screen} in {}: {broken}", self.name)));
        if let Some(evidence) = std::env::var_os("RUYCAST_NATIVE_EVIDENCE_DIR") {
            let directory = PathBuf::from(evidence).join("look");
            fs::create_dir_all(&directory).unwrap();
            fs::copy(self.host.profile.join(file), directory.join(format!("{screen}-{}.png", self.name))).unwrap();
        }
    }
    fn look(&self, screen: &str, management: bool) {
        self.host.settled(|_| true);
        let fields = if management { json!({"surface":"settings"}) } else { json!({}) };
        self.host.probe("screenshot", fields.clone());
        self.judge(screen, &self.host.probe("launcher-layout-read", fields), if management { "native-settings-probe.png" } else { "native-probe.png" });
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
        self.key(53, 0, "");
        self.key(53, 0, "");
        for scope in ["windows", "files", "menus", "tabs", "shortcuts", "processes", "snippets", "quicklinks"] {
            self.show(scope, if scope == "files" { "Fixture" } else { "" });
            self.look(&format!("launcher-{scope}"), false);
        }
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
        tour.forms();
        tour.settings();
        broken.extend(tour.broken.take());
    }
    assert!(broken.is_empty(), "{} broken:\n{}", broken.len(), broken.join("\n"));
}
#[test]
fn every_screen_follows_the_design_in_every_theme() {
    tour(false);
}
#[test]
fn every_screen_follows_the_design_with_increased_contrast() {
    tour(true);
}
