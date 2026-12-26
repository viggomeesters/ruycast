//! Script folder, links and assistants against a hidden host and the real CLI.
#![cfg(feature = "test-tools")]
#[allow(dead_code)]
#[path = "support/native_actions.rs"]
mod actions;
use actions::{
    native_bridge::{
        runtime_host::{default_config, Config},
        Bridge,
    },
    *,
};
use serde_json::{json, Value};
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    os::unix::fs::PermissionsExt,
    path::PathBuf,
    process::Stdio,
    time::{Duration, Instant},
};

const ID: &str = "scripts/mark.sh";
#[track_caller]
fn until(what: &str, mut ready: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(4);
    while !ready() {
        assert!(Instant::now() < end, "{what}");
        std::thread::sleep(Duration::from_millis(15));
    }
}
/// A script that adds a line to `ran` each time it runs.
fn write(h: &Bridge, header: &str) -> PathBuf {
    let folder = h.profile.join("scripts");
    fs::create_dir_all(&folder).unwrap();
    fs::set_permissions(&folder, fs::Permissions::from_mode(0o700)).unwrap();
    let path = folder.join("mark.sh");
    fs::write(&path, format!("#!/bin/sh\n# ruycast: title = Mark it\n{header}printf '%s\\n' \"$*\" >> {:?}\nprintf 'marked %s' \"$1\"\n", h.base.join("ran"))).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
    path
}
fn ran(h: &Bridge) -> Vec<String> {
    fs::read_to_string(h.base.join("ran")).unwrap_or_default().lines().map(str::to_owned).collect()
}
#[track_caller]
fn known(h: &Bridge) -> Option<Value> {
    let commands = h.rpc(&json!({"op":"commands"}));
    commands["result"].as_array().unwrap().iter().find(|c| c["id"] == ID).cloned()
}
#[track_caller]
fn listed(h: &Bridge) -> Value {
    until("the script did not appear by itself", || known(h).is_some());
    known(h).unwrap()
}
#[track_caller]
fn outside(h: &Bridge, fields: Value) -> Value {
    let mut request = json!({"op":"outside.fixture"});
    request.as_object_mut().unwrap().extend(fields.as_object().unwrap().clone());
    let reply = h.rpc(&request);
    assert_eq!(reply["ok"], true, "{reply}");
    reply["result"].clone()
}
#[track_caller]
fn question(h: &Bridge) -> Value {
    let end = Instant::now() + Duration::from_secs(4);
    loop {
        let asked = outside(h, json!({}));
        if !asked.is_null() {
            return asked;
        }
        assert!(Instant::now() < end, "nothing was asked: {} {}", h.probe("read", json!({})), h.rpc(&json!({"op":"logs"})));
        std::thread::sleep(Duration::from_millis(15));
    }
}
#[track_caller]
fn answer(h: &Bridge, allowed: bool) {
    question(h);
    outside(h, json!({"allowed":allowed}));
    until("the answer was not taken", || outside(h, json!({})).is_null());
}
#[track_caller]
fn quiet(h: &Bridge) {
    h.settled(|_| true);
    std::thread::sleep(Duration::from_millis(150));
    h.wait(|s| s["scriptsRunning"] == 0);
}
/// The first key that is certainly for the launcher.
#[track_caller]
fn take_part(h: &Bridge) {
    std::thread::sleep(Duration::from_millis(1100));
    key(h, 125, 0, "\u{f701}", false);
    h.settled(|_| true);
}
#[track_caller]
fn save(h: &Bridge, change: impl FnOnce(&mut Value)) {
    let mut config = config(h);
    change(&mut config);
    h.replace(&config, None);
    let reply = h.rpc(&json!({"op":"reload"}));
    assert_eq!(reply["ok"], true, "{reply}");
}

#[test]
fn a_script_appears_by_itself_and_runs_only_after_its_exact_bytes_are_approved() {
    let mut h = Bridge::new(Config::current(), false);
    h.start();
    h.settled(|_| true);
    write(&h, "");
    assert_eq!(listed(&h)["title"], "Mark it");
    show(&h, "Mark it");
    key(&h, 36, 0, "\r", false);
    let asked = question(&h);
    assert!(asked["title"].as_str().unwrap().contains("Allow “Mark it”"), "{asked}");
    assert!(asked["detail"].as_str().unwrap().contains("mark.sh"));
    answer(&h, false);
    quiet(&h);
    assert!(ran(&h).is_empty());
    show(&h, "Mark it");
    key(&h, 36, 0, "\r", false);
    answer(&h, true);
    until("the approved script did not run", || ran(&h).len() == 1);
    quiet(&h);
    // Approved now: no question, from the launcher and from the terminal.
    let reply = h.cli(&["run", ID]);
    assert_eq!(reply["result"]["stdout"], "marked ", "{reply}");
    let before = known(&h).unwrap()["boundFiles"][0]["digest"].clone();
    write(&h, "# ruycast: subtitle = Changed\n");
    until("the change was not seen", || known(&h).is_some_and(|c| c["boundFiles"][0]["digest"] != before));
    show(&h, "Mark it");
    key(&h, 36, 0, "\r", false);
    question(&h);
    answer(&h, false);
    quiet(&h);
    assert_eq!(ran(&h).len(), 2);
    // Approval belongs to this Mac's profile and names the file.
    let kept: Vec<_> = fs::read_dir(h.base.join("Library/Application Support/Ruycast")).unwrap().flatten().map(|item| item.path()).filter(|path| path.extension().is_some_and(|ending| ending == "json")).collect();
    assert_eq!(kept.len(), 1, "one file for this profile, outside it");
    assert!(!h.profile.join("trust.json").exists());
    let approvals = fs::read_to_string(&kept[0]).unwrap();
    assert!(approvals.contains("mark.sh"));
    assert_eq!(h.cli(&["scripts", "approve", "mark.sh"])["ok"], true);
    assert_eq!(h.cli(&["run", ID])["ok"], true);
    // A command of the user's own cannot run the file around its approval.
    save(&h, |value| value["commands"].as_array_mut().unwrap().push(json!({"id":"own.sh","title":"Own way","kind":"script","target":"/bin/sh","arguments":["~/p/scripts/mark.sh"]})));
    let bound = || h.rpc(&json!({"op":"commands"}))["result"].as_array().unwrap().iter().find(|c| c["id"] == "own.sh").map(|c| c["boundFiles"][0]["digest"].clone()).filter(Value::is_string);
    until("the command was not bound to the file", || bound().is_some());
    // The binding of these bytes, not of the change before: Ruycast refuses a
    // Return when the file changed after its row was shown.
    let before = bound();
    write(&h, "# ruycast: subtitle = Changed again\n");
    until("the binding was not seen", || bound().is_some_and(|digest| Some(digest) != before));
    show(&h, "Own way");
    key(&h, 36, 0, "\r", false);
    let asked = question(&h);
    assert!(asked["title"].as_str().unwrap().contains("Allow") && asked["detail"].as_str().unwrap().contains("Runs: \"/bin/sh\""), "{asked}");
    answer(&h, false);
    assert_eq!(ran(&h).len(), 3);
    save(&h, |value| { value["commands"].as_array_mut().unwrap().pop(); });
    listed(&h);
    // A file others can change is no command at all, whatever was approved.
    fs::set_permissions(h.profile.join("scripts/mark.sh"), fs::Permissions::from_mode(0o722)).unwrap();
    until("an unsafe script stayed", || known(&h).is_none());
    assert_eq!(h.rpc(&json!({"op":"execute","id":ID}))["ok"], false);
}

#[test]
fn a_script_that_writes_its_data_in_the_folder_asks_once_and_one_that_cannot_be_checked_says_why() {
    let mut h = Bridge::new(Config::current(), false);
    write(&h, "");
    let folder = h.profile.join("scripts");
    fs::write(folder.join("own.sh"), "echo \"$1\" >> \"$1\"\necho ran\n").unwrap();
    fs::write(folder.join("log.csv"), "").unwrap();
    std::os::unix::fs::symlink(folder.join("own.sh"), folder.join("way.sh")).unwrap();
    fs::File::create(folder.join("huge.sh")).unwrap().set_len(300 << 20).unwrap();
    let mut value = default_config();
    let own = |id: &str, file: &str| json!({"id":id,"title":id,"kind":"script","target":"/bin/sh","arguments":[folder.join(file),folder.join("log.csv")]});
    value["commands"].as_array_mut().unwrap().extend([own("own.log", "own.sh"), own("own.link", "way.sh"), own("own.huge", "huge.sh")]);
    h.replace(&value, None);
    h.start();
    h.settled(|_| true);
    show(&h, "own.log");
    key(&h, 36, 0, "\r", false);
    answer(&h, true);
    let written = || fs::read_to_string(folder.join("log.csv")).unwrap().lines().count();
    until("the own command did not run", || written() == 1);
    quiet(&h);
    for (id, count) in [("own.log", 2), ("own.log", 3), ("own.link", 4)] {
        assert_eq!(h.cli(&["run", id])["result"]["stdout"], "ran\n", "{id}");
        assert_eq!(written(), count);
    }
    let reply = h.rpc(&json!({"op":"execute","id":"own.huge"}));
    assert!(reply["ok"] == false && reply["error"].as_str().unwrap().contains("256 MiB"), "{reply}");
    assert!(outside(&h, json!({})).is_null(), "no question that cannot be answered");
}

#[test]
fn arguments_open_a_form_and_the_result_follows_the_header() {
    let mut h = Bridge::new(Config::current(), false);
    write(&h, "# ruycast: subtitle = Adds a line\n# ruycast: icon = hand.wave\n# ruycast: argument = Who\n# ruycast: argument = Tone; type=choice; options=warm, short\n# ruycast: output = detail\n");
    h.start();
    h.settled(|_| true);
    listed(&h);
    assert_eq!(h.cli(&["scripts", "approve", ID])["ok"], true);
    for (values, reason) in [(json!({}), "Enter Who"), (json!({"Who":"a","Tone":"loud"}), "one of"), (json!({"Who":"a","Tone":"warm","X":"1"}), "Unknown argument")] {
        let reply = h.rpc(&json!({"op":"execute","id":ID,"values":values}));
        assert!(reply["error"].as_str().unwrap().contains(reason), "{reply}");
    }
    let reply = h.cli(&["run", ID, "--input", r#"{"Who":"a; $(id)","Tone":"short"}"#]);
    assert_eq!(reply["result"]["stdout"], "marked a; $(id)", "{reply}");
    assert_eq!(ran(&h), ["a; $(id) short"]);
    show(&h, "Mark it");
    view(&h, |v| text_contains(v, "Adds a line") && text_contains(v, "Script"));
    h.capture("script-folder-row");
    key(&h, 36, 0, "\r", false);
    let row = view(&h, |v| v["arguments"]["names"] == json!(["Who", "Tone"]) && v["arguments"]["enabled"] == true);
    assert_eq!(row["arguments"]["values"], json!(["", ""]), "a choice that has to be made is not made for you");
    // ⌘Return gives the form.
    key(&h, 36, CMD, "\r", false);
    let form = view(&h, |v| v["formVisible"] == true);
    assert!(text_contains(&form, "Who") && text_contains(&form, "Tone"), "{form}");
    h.capture("script-folder-form");
}

#[test]
fn only_a_required_input_is_marked_and_an_optional_one_may_stay_empty() {
    let mut h = Bridge::new(Config::current(), false);
    write(&h, "# ruycast: argument = Who\n# ruycast: argument = Note; optional\n");
    h.start();
    h.settled(|_| true);
    listed(&h);
    assert_eq!(h.cli(&["scripts", "approve", ID])["ok"], true);
    show(&h, "Mark it");
    key(&h, 36, 0, "\r", false);
    view(&h, |v| v["arguments"]["names"] == json!(["Who", "Note (optional)"]) && v["arguments"]["enabled"] == true);
    key(&h, 36, CMD, "\r", false);
    view(&h, |v| v["formVisible"] == true);
    h.settled(|_| true);
    h.probe("save-editor", json!({}));
    view(&h, |v| text_contains(v, "Fill in the marked fields."));
    let help = |name: &str| h.probe("form-focus", json!({"name":name}))["help"].clone();
    assert_eq!(help("Who"), "Enter a value.");
    assert!(help("Note (optional)").is_null());
    h.probe("template-type", json!({"index":0,"text":"Ada"}));
    view(&h, |v| !text_contains(v, "Fill in the marked fields."));
    assert!(help("Who").is_null());
    h.probe("save-editor", json!({}));
    until("the script did not run without its optional input", || ran(&h) == ["Ada"] || ran(&h) == ["Ada "]);
}

#[test]
fn a_link_asks_unless_the_command_allows_links_and_can_never_approve_a_script() {
    let mut h = Bridge::new(Config::current(), false);
    write(&h, "# ruycast: argument = Who; optional\n");
    h.start();
    h.settled(|_| true);
    listed(&h);
    let run = "ruycast://run/scripts/mark.sh?Who=A%20B";
    let refused = |link: &str| {
        outside(&h, json!({"link":link}));
        quiet(&h);
        assert!(outside(&h, json!({})).is_null() && ran(&h).is_empty(), "{link}");
    };
    refused(run);
    assert_eq!(h.cli(&["scripts", "approve", ID])["ok"], true);
    refused("ruycast://run/builtin.reload-config");
    refused("ruycast://open?scope=settings");
    assert_eq!(h.rpc(&json!({"op":"status"}))["result"]["managementUI"]["visible"], false);
    refused("ruycast://run/scripts/mark.sh?Other=1");
    std::thread::sleep(Duration::from_secs(10));
    outside(&h, json!({"link":run}));
    let asked = question(&h);
    let detail = asked["detail"].as_str().unwrap();
    assert!(asked["title"] == "Run “Mark it”?" && detail.contains("outside Ruycast") && detail.contains("Who: \"A B\""), "{asked}");
    answer(&h, true);
    until("the confirmed link did not run", || ran(&h) == ["A B"]);
    quiet(&h);
    assert_eq!(h.cli(&["links", "allow", ID])["ok"], true);
    outside(&h, json!({"link":run}));
    until("the allowed link did not run", || ran(&h).len() == 2);
    quiet(&h);
    // The limit counts every link, so this burst is cut off.
    for _ in 0..10 {
        outside(&h, json!({"link":run}));
        quiet(&h);
    }
    let count = ran(&h).len();
    assert!((2..=5).contains(&count), "{:?}", ran(&h));
    // The permission was for the script as it was, and an option is no text.
    std::thread::sleep(Duration::from_secs(10));
    let before = known(&h).unwrap()["boundFiles"][0]["digest"].clone();
    write(&h, "# ruycast: argument = Who; optional\n# ruycast: confirm = true\n");
    until("the change was not seen", || known(&h).is_some_and(|c| c["boundFiles"][0]["digest"] != before));
    assert_eq!(h.cli(&["scripts", "approve", ID])["ok"], true);
    outside(&h, json!({"link":"ruycast://run/scripts/mark.sh?Who=--all"}));
    quiet(&h);
    assert!(outside(&h, json!({})).is_null());
    assert_eq!(h.cli(&["links", "allow", ID])["ok"], true);
    outside(&h, json!({"link":run}));
    let asked = question(&h);
    assert!(asked["detail"].as_str().unwrap().contains("outside Ruycast"), "an allowed link that must ask says it is one: {asked}");
    answer(&h, false);
    quiet(&h);
    // After Cancel the page does not get another try.
    outside(&h, json!({"link":run}));
    quiet(&h);
    assert!(outside(&h, json!({})).is_null() && ran(&h).len() == count);
}

#[test]
fn a_link_cannot_make_the_next_return_run_something() {
    let mut h = Bridge::new(Config::current(), false);
    write(&h, "");
    let mut value = default_config();
    value["fallbacks"] = json!(["own.fall"]);
    let ran_with = |id: &str, prompt: bool| {
        let mut command = json!({"id":id,"title":format!("Title {id}"),"kind":"script","target":env!("CARGO_BIN_EXE_private-results-fixture"),"aliases":[format!("alias-{id}")],"arguments":["fake","write",h.base.join("marker"),"x"],"timeout":3});
        if prompt { command["inputPrompt"] = json!("Text"); }
        command
    };
    value["commands"].as_array_mut().unwrap().extend([ran_with("own.plain", false), ran_with("own.fall", true)]);
    h.replace(&value, None);
    h.start();
    h.settled(|_| true);
    let marker = h.base.join("marker");
    let link = |query: &str| {
        outside(&h, json!({"link":format!("ruycast://search?query={query}")}));
        view(&h, |v| v["input"] == query.replace("%20", " "));
    };
    let nothing = |why: &str| {
        std::thread::sleep(Duration::from_millis(200));
        h.settled(|_| true);
        assert!(!marker.exists() && probe(&h, "read")["formVisible"] == false, "{why}");
    };
    // Return and ⌘Return that were meant for the browser.
    h.settled(|_| true);
    link("Title%20own.plain");
    for flags in [0, CMD] { key(&h, 36, flags, "\r", false); }
    nothing("Return right after the link");
    let shown = probe(&h, "read");
    assert!(shown["selectedId"].is_null() && text_contains(&shown, "Opened by a link"), "{shown}");
    std::thread::sleep(Duration::from_millis(1100));
    key(&h, 36, 0, "\r", false);
    nothing("Return without taking part");
    // Text of a link never becomes the input of a fallback or an alias.
    link("nothing%20like%20this");
    std::thread::sleep(Duration::from_millis(1100));
    key(&h, 36, 0, "\r", false);
    nothing("fallback");
    link("alias-own.fall%20evil");
    std::thread::sleep(Duration::from_millis(1100));
    h.probe("query", json!({"query":"alias-own.fall evil!"}));
    view(&h, |v| v["input"] == "alias-own.fall evil!");
    nothing("inline capture after one more character");
    // Choosing a row is taking part.
    link("Title%20own.plain");
    std::thread::sleep(Duration::from_millis(1100));
    key(&h, 125, 0, "\u{f701}", false);
    view(&h, |v| v["selectedId"] == "own.plain");
    key(&h, 36, 0, "\r", false);
    until("the chosen row did not run", || marker.exists());
}

/// The same for a view without rows, whose button has a key of its own.
#[test]
fn a_link_cannot_make_the_next_return_press_the_button_of_an_empty_list() {
    let mut h = Bridge::new(Config::current(), false);
    h.env.insert("RUYCAST_NATIVE_TEST_SYSTEM_SEARCH".into(), "owned".into());
    let mut value = default_config();
    value["commands"].as_array_mut().unwrap().retain(|command| command["kind"] != "snippet");
    h.replace(&value, None);
    h.start();
    h.settled(|_| true);
    assert_eq!(h.rpc(&json!({"op":"system.fixture","action":"window-variant","variant":"denied"}))["ok"], true);
    let opened = |h: &Bridge| h.probe("settings-read", json!({}))["opened"].as_array().unwrap().len();
    for (link, title, button) in [
        ("open?scope=snippets", "No snippets yet", "New Snippet"),
        ("open?scope=snippets&query=zzqx", "No snippets found", "Clear Search"),
        ("search?query=zzqx", "No commands found", "Clear Search"),
        ("open?scope=windows", "Could not show windows", "Open Accessibility Settings"),
    ] {
        let before = opened(&h);
        outside(&h, json!({"link":format!("ruycast://{link}")}));
        let shown = view(&h, |v| text_contains(v, title));
        assert!(text_contains(&shown, button), "{link}: {shown}");
        // The notice of the link is not what is wrong with the list.
        assert_eq!(text_contains(&shown, "Could not show"), title.starts_with("Could not"), "{link}: {shown}");
        let input = shown["input"].clone();
        for wait in [0, 1100] {
            std::thread::sleep(Duration::from_millis(wait));
            for flags in [0, CMD] { key(&h, 36, flags, "\r", false); }
            std::thread::sleep(Duration::from_millis(150));
            h.settled(|_| true);
            let after = probe(&h, "read");
            assert!(text_contains(&after, title) && after["formVisible"] == false && after["input"] == input, "{link} after {wait}: {after}");
            assert_eq!(opened(&h), before, "{link}: System Settings opened");
        }
        // ⌘Return did not count as taking part; a click does, and works.
        h.probe("empty-press", json!({}));
        match button {
            "New Snippet" => { view(&h, |v| v["formVisible"] == true); probe(&h, "cancel-editor"); }
            "Clear Search" => { view(&h, |v| v["input"] == ""); }
            _ => until("System Settings did not open", || opened(&h) == before + 1),
        }
    }
    // A click in the first moment may belong to the page with the link.
    outside(&h, json!({"link":"ruycast://search?query=zzqx"}));
    view(&h, |v| text_contains(v, "No commands found"));
    h.probe("empty-press", json!({}));
    std::thread::sleep(Duration::from_millis(150));
    assert_eq!(probe(&h, "read")["input"], "zzqx");
}

#[test]
fn a_link_leaves_an_open_draft_alone() {
    let h = host();
    show(&h, "finder");
    alias(&h);
    for link in ["ruycast://open", "ruycast://search?query=x", "ruycast://run/app.safari"] {
        outside(&h, json!({"link":link}));
        std::thread::sleep(Duration::from_millis(150));
        let now = probe(&h, "read");
        assert!(now["formVisible"] == true && now["input"] == "finder", "{link}: {now}");
        assert!(outside(&h, json!({})).is_null());
    }
}

struct Client {
    child: std::process::Child,
    input: std::process::ChildStdin,
    output: BufReader<std::process::ChildStdout>,
    serial: u64,
}
impl Client {
    fn new(h: &Bridge) -> Self {
        let mut child = h.command(&h.settings.cli).arg("mcp").stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        let (input, output) = (child.stdin.take().unwrap(), BufReader::new(child.stdout.take().unwrap()));
        Self { child, input, output, serial: 0 }
    }
    fn send(&mut self, method: &str, params: Value) {
        self.serial += 1;
        writeln!(self.input, "{}", json!({"jsonrpc":"2.0","id":self.serial,"method":method,"params":params})).unwrap();
    }
    fn reply(&mut self) -> Value {
        let mut line = String::new();
        self.output.read_line(&mut line).unwrap();
        let reply: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(reply["id"], self.serial, "{reply}");
        reply
    }
    fn ask(&mut self, method: &str, params: Value) -> Value {
        self.send(method, params);
        self.reply()
    }
}
#[test]
fn an_assistant_sees_and_runs_only_what_is_allowed() {
    let mut h = Bridge::new(Config::current(), false);
    write(&h, "# ruycast: argument = Who\n");
    let mut value = default_config();
    value["commands"].as_array_mut().unwrap().extend([
        json!({"id":"snippet.sig","title":"Signature","kind":"snippet","target":"Regards, {argument name=\"Who\"}"}),
        json!({"id":"snippet.private","title":"Private","kind":"snippet","target":"PRIVATE TEXT"}),
        json!({"id":"link.clip","title":"Clip","kind":"url","target":"https://a.invalid/{clipboard}"}),
        json!({"id":"builtin.kill","title":"Kill","kind":"builtin","target":"kill-process"}),
    ]);
    h.replace(&value, None);
    h.start();
    h.settled(|_| true);
    listed(&h);
    let mut client = Client::new(&h);
    let opened = client.ask("initialize", json!({"protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"test","version":"1"}}));
    assert_eq!(opened["result"]["serverInfo"]["name"], "ruycast");
    assert_eq!(client.ask("tools/list", json!({}))["result"]["tools"], json!([]), "nothing is offered by default");
    for (name, arguments) in [("scripts_mark_sh", json!({"Who":"x"})), ("ruycast_search", json!({"query":"a"})), ("snippet_private", json!({}))] {
        assert!(client.ask("tools/call", json!({"name":name,"arguments":arguments}))["error"].is_object(), "{name}");
    }
    // The app checks too: this client is not the only way to its socket.
    for id in [ID, "snippet.private", "link.clip", "builtin.kill"] {
        assert_eq!(h.rpc(&json!({"op":"mcp.call","id":id,"values":{}}))["ok"], false, "{id}");
    }
    assert_eq!(h.rpc(&json!({"op":"mcp.search","query":"private"}))["ok"], false);
    // Allowed, but the script is not approved yet: not even its title is told.
    for id in [ID, "snippet.sig"] {
        assert_eq!(h.cli(&["mcp", "allow", id])["ok"], true);
    }
    for (id, reason) in [("link.clip", "reads the clipboard"), ("builtin.kill", "built-in command")] {
        let refused = h.cli_output(&["mcp", "allow", id]);
        assert!(refused.status.code() == Some(1) && String::from_utf8_lossy(&refused.stdout).contains(reason), "{refused:?}");
        // The app refuses as well when the permission is there after all.
        use rustcast_core::trust;
        let commands = rustcast_core::validate(&config(&h)).unwrap().commands;
        let command = commands.iter().find(|command| command.id == id).unwrap();
        trust::permit(&trust::file(&h.base, &h.profile), trust::Caller::Mcp, id, Some(trust::identity(command, &commands).unwrap()), |path, bytes| fs::write(path, bytes).map_err(|error| error.to_string())).unwrap();
    }
    assert!(!config(&h).to_string().contains("allowMcp"), "permissions stay out of the configuration");
    for id in ["link.clip", "builtin.kill"] {
        assert_eq!(h.rpc(&json!({"op":"mcp.call","id":id,"values":{}}))["ok"], false, "{id}");
    }
    let offered = |client: &mut Client| {
        let tools = client.ask("tools/list", json!({}))["result"]["tools"].clone();
        tools.as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap().rsplit_once('_').unwrap().0.to_owned()).collect::<Vec<_>>()
    };
    assert_eq!(offered(&mut client), ["snippet_sig"]);
    let new = h.rpc(&json!({"op":"mcp.call","id":ID,"values":{"Who":"x"}}));
    assert!(new["error"].as_str().unwrap().contains("approve"), "{new}");
    assert_eq!(h.cli(&["scripts", "approve", ID])["ok"], true);
    assert_eq!(offered(&mut client), ["snippet_sig", "scripts_mark_sh"]);
    let tools = client.ask("tools/list", json!({}))["result"]["tools"].clone();
    let name = |at: usize| tools[at]["name"].as_str().unwrap().to_owned();
    let call = json!({"name":name(1),"arguments":{"Who":"x"}});
    assert_eq!(client.ask("tools/call", call.clone())["result"], json!({"content":[{"type":"text","text":"marked x"}],"isError":false}));
    let option = client.ask("tools/call", json!({"name":name(1),"arguments":{"Who":"-rf"}}));
    assert!(option["result"]["isError"] == true && option.to_string().contains("dash"), "{option}");
    let text = client.ask("tools/call", json!({"name":name(0),"arguments":{"Who":"me"}}));
    assert_eq!(text["result"]["content"][0]["text"], "Regards, me");
    // A command that is marked to ask waits for the person at the screen.
    save(&h, |value| {
        value["commands"].as_array_mut().unwrap().push(json!({"id":ID,"title":"Mark it","kind":"script","target":"~/x","confirm":true}));
        for command in value["commands"].as_array_mut().unwrap() {
            if command["id"] == "snippet.sig" { command["target"] = json!("Something else"); }
        }
    });
    // Both are not the commands that were allowed any more.
    assert_eq!(offered(&mut client), Vec::<String>::new());
    let changed = h.rpc(&json!({"op":"mcp.call","id":"snippet.sig","values":{}}));
    assert!(changed["error"].as_str().unwrap().contains("changed after"), "{changed}");
    for id in [ID, "read-tools"] {
        assert_eq!(h.cli(&["mcp", "allow", id])["ok"], true);
    }
    let long = client.ask("tools/call", json!({"name":name(1),"arguments":{"Who":"y".repeat(5000)}}));
    assert!(long.to_string().contains("too long"), "{long}");
    client.send("tools/call", call.clone());
    assert!(question(&h)["detail"].as_str().unwrap().contains("assistant"));
    answer(&h, false);
    assert!(client.reply()["result"].to_string().contains("Cancelled"));
    client.send("tools/call", call.clone());
    answer(&h, true);
    assert_eq!(client.reply()["result"]["content"][0]["text"], "marked x");
    // A cancelled call takes its question along.
    client.send("tools/call", call.clone());
    question(&h);
    writeln!(client.input, "{}", json!({"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":client.serial}})).unwrap();
    until("the question outlived its caller", || outside(&h, json!({})).is_null());
    assert_eq!(ran(&h), ["x", "x"]);
    // A view that an assistant opens waits for the person too.
    assert_eq!(h.cli(&["mcp", "allow", "builtin.snippets"])["ok"], true);
    let mut call = std::os::unix::net::UnixStream::connect(h.profile.join("control.sock")).unwrap();
    writeln!(call, "{}", json!({"op":"mcp.call","id":"builtin.snippets","values":{}})).unwrap();
    answer(&h, true);
    let mut reply = String::new();
    BufReader::new(call).read_line(&mut reply).unwrap();
    assert!(reply.contains(r#""ok":true"#), "{reply}");
    let shown = view(&h, |v| text_contains(v, "Search snippets") || text_contains(v, "Snippets"));
    assert!(shown["selectedId"].is_null() && text_contains(&shown, "Opened by a link"), "{shown}");
    key(&h, 53, 0, "", false);
    let found = client.ask("tools/call", json!({"name":"ruycast_search","arguments":{"query":"private"}})).to_string();
    assert!(found.contains("snippet.private") && !found.contains("PRIVATE TEXT"), "{found}");
    drop(client.input);
    let end = Instant::now() + Duration::from_secs(3);
    while client.child.try_wait().unwrap().is_none() {
        assert!(Instant::now() < end, "the server outlived its client");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn a_script_in_the_configuration_asks_like_one_in_the_folder() {
    let mut h = Bridge::new(Config::current(), false);
    h.env.insert("RUYCAST_NATIVE_TEST_SYSTEM_SEARCH".into(), "owned".into());
    let log = h.base.join("ran");
    let run = format!("IFS= read -r token; printf '%s\\n' \"stdin $token\" \"$@\" >> {log:?}; printf done");
    let mut config = default_config();
    config["commands"].as_array_mut().unwrap().extend([
        json!({"id":"own.ask","title":"Ask me","kind":"script","target":"/bin/sh","arguments":["-c", run, "sh",
            "{argument name=\"Token\" type=\"password\"}", "to={argument name=\"Name\" remember | uppercase}",
            "{argument name=\"Tone\" options=\"warm, short\" default=\"warm\"}", "{print $1}"]}),
        json!({"id":"own.old","title":"As before","kind":"script","target":"/bin/sh","arguments":["-c", format!("printf '%s\\n' \"$@\" >> {log:?}"), "sh", "{input}", "{Name} {date}"],"inputPrompt":"Text"}),
        json!({"id":"own.reads","title":"Read it","kind":"script","target":"/bin/sh","arguments":["-c", format!("printf '%s\\n' \"$@\" >> {log:?}"), "sh", "{selection}", "{snippet name=\"Sign off\"}", "{argument name=\"Name\"}"]}),
        json!({"id":"own.sign","title":"Sign off","kind":"snippet","target":"Regards, Ada"}),
    ]);
    h.replace(&config, None);
    h.start();
    h.settled(|_| true);
    show(&h, "Ask me");
    key(&h, 36, 0, "\r", false);
    let asked = view(&h, |v| v["arguments"]["visible"] == true && v["arguments"]["enabled"] == true);
    assert_eq!(asked["arguments"]["names"], json!(["Token", "Name", "Tone"]));
    h.probe("argument-type", json!({"index":0,"text":"own-secret-key"}));
    h.probe("argument-type", json!({"index":1,"text":"{uuid} ada"}));
    key(&h, 36, 0, "\r", false);
    until("the script did not run", || ran(&h).len() == 4);
    assert_eq!(ran(&h), ["stdin own-secret-key", "to={UUID} ADA", "warm", "{print $1}"]);
    quiet(&h);
    assert_eq!(h.cli(&["arguments", "list"])["result"], json!([{"id":"own.ask","arguments":["Name"]}]));
    // The same checks on the command line, and the password from a pipe.
    let error = h.rpc(&json!({"op":"execute","id":"own.ask","values":{"Name":"a","Token":"own-secret-key"}}))["error"].to_string();
    assert!(error.contains("--secrets") && !error.contains("own-secret-key"), "{error}");
    let mut child = h.command(&h.settings.cli).args(["run", "own.ask", "--input", r#"{"Name":"b","Tone":"short"}"#, "--secrets"]).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    child.stdin.take().unwrap().write_all(b"piped-secret\n").unwrap();
    assert!(child.wait_with_output().unwrap().status.success());
    assert_eq!(ran(&h)[4..], ["stdin piped-secret", "to=B", "short", "{print $1}"]);
    // A link fills in what it may; the password is typed.
    outside(&h, json!({"link":"ruycast://run/own.ask?Name=Eve&Token=from-a-link"}));
    quiet(&h);
    assert!(probe(&h, "read")["arguments"]["visible"] == false, "a link never carries a password");
    outside(&h, json!({"link":"ruycast://run/own.ask?Name=Eve"}));
    let shown = view(&h, |v| v["arguments"]["visible"] == true && v["arguments"]["enabled"] == true);
    assert_eq!(shown["arguments"]["values"][1], "Eve");
    key(&h, 53, 0, "", false);
    quiet(&h);
    // Older scripts keep their braces.
    assert_eq!(h.cli(&["run", "own.old", "--input", r#"{"input":"typed"}"#])["ok"], true);
    assert_eq!(ran(&h)[8..], ["typed", "{Name} {date}"]);
    // Selected text and snippets are read here, never for a link.
    assert_eq!(h.rpc(&json!({"op":"system.fixture","action":"select-text","text":"chosen {input}"}))["ok"], true);
    show(&h, "Read it");
    key(&h, 36, 0, "\r", false);
    // One plain text has the whole search row.
    view(&h, |v| v["runInputInline"] == true);
    h.probe("run-inline-type", json!({"text":"{selection}"}));
    key(&h, 36, 0, "\r", false);
    until("the script did not read", || ran(&h).len() == 13);
    assert_eq!(ran(&h)[10..], ["chosen {input}", "Regards, Ada", "{selection}"]);
    quiet(&h);
    outside(&h, json!({"link":"ruycast://run/own.reads?Name=Eve"}));
    quiet(&h);
    assert!(outside(&h, json!({})).is_null() && ran(&h).len() == 13);
    // Assistants get the script without a password or text of this Mac.
    save(&h, |config| config["commands"].as_array_mut().unwrap().push(json!({"id":"own.tool","title":"Tool","kind":"script","target":"/bin/echo","arguments":["{argument name=\"Name\"}"]})));
    for (id, allowed) in [("own.ask", false), ("own.reads", false), ("own.tool", true)] {
        assert_eq!(h.cli_output(&["mcp", "allow", id]).status.success(), allowed, "{id}");
    }
    let tools = h.rpc(&json!({"op":"mcp.tools"}))["result"]["tools"].clone();
    assert_eq!(tools.as_array().unwrap().iter().map(|tool| &tool["id"]).collect::<Vec<_>>(), [&json!("own.tool")], "{tools}");
}

/// `sh -c` that writes down its argument and then does as it is told.
fn teller(h: &Bridge, id: &str, does: &str) -> Value {
    json!({"id":id,"title":format!("Title {id}"),"kind":"script","target":"/bin/sh","arguments":["-c", format!("printf '%s\\n' \"{id} $1\" >> {:?}; {does}", h.base.join("ran")), "sh", "{input}"]})
}
const LISTS: &str = r#"case "$1" in second*) printf '{"ok":true}' ;; *) printf '{"ok":true,"choices":{"title":"Pick","placeholder":"","items":[{"id":"1","title":"One","subtitle":"","value":"%s"},{"id":"2","title":"Two","subtitle":"","value":"%s"}]}}' "${1:+second }one" "${1:+second }two" ;; esac"#;
#[test]
fn what_a_link_started_waits_for_the_person_in_every_shape() {
    let mut h = Bridge::new(Config::current(), false);
    let mut value = default_config();
    value["commands"].as_array_mut().unwrap().extend([
        teller(&h, "own.pick", LISTS),
        teller(&h, "own.report", r#"printf '{"ok":true,"detail":"A long report"}'"#),
        teller(&h, "own.breaks", "exit 3"),
    ]);
    h.replace(&value, None);
    h.start();
    h.settled(|_| true);
    for id in ["own.pick", "own.report", "own.breaks", "builtin.snippets"] {
        assert_eq!(h.cli(&["links", "allow", id])["ok"], true);
    }
    // Keys that were meant for the app with the link, also a second later.
    let ignored = |runs: usize| {
        for wait in [0, 1100] {
            std::thread::sleep(Duration::from_millis(wait));
            for flags in [0, CMD] { key(&h, 36, flags, "\r", false); }
            key(&h, 40, CMD, "k", false);
            std::thread::sleep(Duration::from_millis(150));
            quiet(&h);
            let now = probe(&h, "read");
            assert!(ran(&h).len() == runs && now["actionsVisible"] == false, "after {wait}: {:?} {now}", ran(&h));
        }
    };
    let list = |chosen: Value| view(&h, |v| v["scriptResult"]["rows"].as_array().is_some_and(|rows| rows.len() == 2) && v["scriptResult"]["busy"] == false && v["scriptResult"]["selection"] == chosen);
    outside(&h, json!({"link":"ruycast://run/own.pick"}));
    let shown = list(Value::Null);
    assert!(text_contains(&shown, "Opened by a link"), "{shown}");
    ignored(1);
    // An arrow in the first second may still be for the other app.
    outside(&h, json!({"link":"ruycast://run/own.pick"}));
    until("the list did not come again", || ran(&h).len() == 2);
    list(Value::Null);
    key(&h, 125, 0, "\u{f701}", false);
    quiet(&h);
    list(Value::Null);
    take_part(&h);
    list(json!(0));
    key(&h, 36, 0, "\r", false);
    until("the choice did not run", || ran(&h).len() == 3);
    // The list that follows is from the link as well.
    list(Value::Null);
    ignored(3);
    take_part(&h);
    key(&h, 125, 0, "\u{f701}", false);
    list(json!(1));
    key(&h, 36, 0, "\r", false);
    until("the second choice did not run", || ran(&h).len() == 4);
    assert_eq!(ran(&h), ["own.pick ", "own.pick ", "own.pick one", "own.pick second two"]);
    quiet(&h);
    // ⌘R is nothing until then either; the list it brings waits again.
    outside(&h, json!({"link":"ruycast://run/own.pick"}));
    until("the list did not come", || ran(&h).len() == 5);
    list(Value::Null);
    std::thread::sleep(Duration::from_millis(1100));
    key(&h, 15, CMD, "r", false);
    ignored(5);
    take_part(&h);
    list(json!(0));
    key(&h, 15, CMD, "r", false);
    until("the list was not loaded again", || ran(&h).len() == 6);
    list(Value::Null);
    ignored(6);
    outside(&h, json!({"link":"ruycast://run/own.report"}));
    view(&h, |v| text_contains(v, "A long report"));
    ignored(7);
    key(&h, 53, 0, "", false);
    // Something that opens at once.
    std::thread::sleep(Duration::from_secs(8));
    outside(&h, json!({"link":"ruycast://run/builtin.snippets"}));
    let shown = view(&h, |v| text_contains(v, "Opened by a link"));
    assert!(shown["selectedId"].is_null(), "{shown}");
    // A failure while the launcher is open does not get its Return either.
    show(&h, "Title own.breaks");
    outside(&h, json!({"link":"ruycast://run/own.breaks"}));
    view(&h, |v| text_contains(v, "Script exited with status 3"));
    ignored(8);
    assert!(text_contains(&probe(&h, "read"), "Script exited with status 3"));
}
#[test]
fn a_configured_script_goes_on_with_the_values_it_began_with() {
    let mut h = Bridge::new(Config::current(), false);
    let log = h.base.join("ran");
    let does = format!(r#"IFS= read -r token; printf '%s\n' "$token|$1|$2" >> {log:?}; set -- "$2"; {LISTS}"#);
    let mut value = default_config();
    let script = |prompt: Option<&str>| {
        let mut command = json!({"id":"own.steps","title":"Own steps","kind":"script","target":"/bin/sh","arguments":["-c", does, "sh", "{argument name=\"Who\" | uppercase}", "{input}", "{argument name=\"Token\" type=\"password\"}"]});
        if let Some(prompt) = prompt { command["inputPrompt"] = json!(prompt); }
        command
    };
    value["commands"].as_array_mut().unwrap().push(script(None));
    h.replace(&value, None);
    h.start();
    h.settled(|_| true);
    let choose = |rows: usize| {
        view(&h, |v| v["scriptResult"]["rows"].as_array().is_some_and(|all| all.len() == 2) && v["scriptResult"]["busy"] == false && v["scriptResult"]["selection"] == 0);
        assert_eq!(ran(&h).len(), rows);
        key(&h, 36, 0, "\r", false);
        until("the choice did not run", || ran(&h).len() == rows + 1);
    };
    show(&h, "Own steps");
    key(&h, 36, 0, "\r", false);
    view(&h, |v| v["arguments"]["visible"] == true && v["arguments"]["enabled"] == true);
    h.probe("argument-type", json!({"index":0,"text":"ada"}));
    h.probe("argument-type", json!({"index":1,"text":"own-secret-key"}));
    key(&h, 36, 0, "\r", false);
    until("the script did not run", || ran(&h).len() == 1);
    choose(1);
    // Reload starts again without a choice.
    view(&h, |v| v["scriptResult"]["busy"] == false && v["scriptResult"]["rows"].as_array().is_some_and(|all| all.len() == 2));
    key(&h, 15, CMD, "r", false);
    until("reload did not run", || ran(&h).len() == 3);
    choose(3);
    assert_eq!(ran(&h), ["own-secret-key|ADA|", "own-secret-key|ADA|one", "own-secret-key|ADA|", "own-secret-key|ADA|one"]);
    quiet(&h);
    for file in fs::read_dir(&h.profile).unwrap().flatten().filter(|file| file.path().is_file()) {
        let bytes = fs::read(file.path()).unwrap();
        assert!(!String::from_utf8_lossy(&bytes).contains("own-secret-key"), "{:?} holds the password", file.file_name());
    }
    assert!(!h.rpc(&json!({"op":"logs"})).to_string().contains("own-secret-key"));
}
#[test]
fn a_changed_command_and_a_choice_of_an_unknown_script_do_not_go_on() {
    let mut h = Bridge::new(Config::current(), false);
    let file = write(&h, "");
    let log = h.base.join("steps");
    let list = h.base.join("list.json");
    fs::write(&list, json!({"ok":true,"choices":{"title":"Pick","placeholder":"","items":[{"id":"1","title":"One","subtitle":"","value":file}]}}).to_string()).unwrap();
    let does = format!(r#"printf '%s\n' "$1|$2" >> {log:?}; if [ -n "$2" ]; then . "$2"; fi; cat {list:?}"#);
    let mut value = default_config();
    value["commands"].as_array_mut().unwrap().push(json!({"id":"own.steps","title":"Own steps","kind":"script","target":"/bin/sh","arguments":["-c", does, "sh", "{argument name=\"Token\"}", "{input}"]}));
    h.replace(&value, None);
    h.start();
    h.settled(|_| true);
    listed(&h);
    let steps = || fs::read_to_string(&log).unwrap_or_default().lines().count();
    let open = |before: usize| {
        show(&h, "Own steps");
        key(&h, 36, 0, "\r", false);
        view(&h, |v| v["runInputInline"] == true || v["arguments"]["visible"] == true && v["arguments"]["enabled"] == true);
        if probe(&h, "read")["runInputInline"] == true {
            h.probe("run-inline-type", json!({"text":"first"}));
        } else {
            h.probe("argument-type", json!({"index":0,"text":"first"}));
        }
        key(&h, 36, 0, "\r", false);
        until("the script did not run", || steps() == before + 1);
        view(&h, |v| v["scriptResult"]["busy"] == false && v["scriptResult"]["selection"] == 0);
    };
    // The chosen value names a file of the folder that nobody approved.
    open(0);
    key(&h, 36, 0, "\r", false);
    view(&h, |v| text_contains(v, "This script is new or was changed"));
    quiet(&h);
    assert_eq!((steps(), ran(&h).len()), (1, 0));
    key(&h, 53, 0, "", false);
    // Edited while its list is open: the values of before are for another command.
    open(1);
    save(&h, |value| {
        let own = value["commands"].as_array_mut().unwrap().iter_mut().find(|c| c["id"] == "own.steps").unwrap();
        own["arguments"][1] = json!(format!("printf 'changed %s\\n' \"$1\" >> {log:?}"));
    });
    key(&h, 36, 0, "\r", false);
    quiet(&h);
    for (code, text) in [(36, "\r"), (15, "r")] {
        key(&h, code, if code == 15 { CMD } else { 0 }, text, false);
        quiet(&h);
    }
    assert!(!fs::read_to_string(&log).unwrap().contains("changed") && steps() == 2, "{}", fs::read_to_string(&log).unwrap());
}
#[test]
fn text_shortcuts_work_in_a_password_row_of_a_link() {
    let mut h = Bridge::new(Config::current(), false);
    let mut value = default_config();
    value["commands"].as_array_mut().unwrap().push(json!({"id":"own.ask","title":"Ask me","kind":"script","target":"/bin/sh","arguments":["-c", format!("echo ran >> {:?}", h.base.join("ran")), "sh", "{argument name=\"Token\" type=\"password\"}", "{argument name=\"Name\"}"]}));
    h.replace(&value, None);
    h.start();
    h.settled(|_| true);
    assert_eq!(h.cli(&["links", "allow", "own.ask"])["ok"], true);
    outside(&h, json!({"link":"ruycast://run/own.ask?Name=Eve"}));
    view(&h, |v| v["arguments"]["visible"] == true && v["arguments"]["enabled"] == true);
    let waits = || text_contains(&probe(&h, "read"), "Opened by a link");
    let taken = |code, text: &str| {
        key(&h, code, CMD, text, false);
        h.settled(|_| true);
        probe(&h, "read")["keyEventHandled"] == true
    };
    // In the first second they are for the other app.
    assert!(taken(9, "v") && waits());
    std::thread::sleep(Duration::from_millis(1100));
    taken(0, "a");
    assert!(waits(), "choosing all text is not taking part");
    for (code, text) in [(36, "\r"), (40, "k"), (15, "r")] {
        assert!(taken(code, text) && waits(), "{text}");
    }
    key(&h, 36, 0, "\r", false);
    quiet(&h);
    let shown = probe(&h, "read");
    assert!(waits() && shown["arguments"]["visible"] == true && shown["actionsVisible"] == false && ran(&h).is_empty(), "{shown}");
    // `guest_key` says the same for Paste; here nothing may read the clipboard.
    key(&h, 124, 0, "\u{f703}", false);
    view(&h, |v| !text_contains(v, "Opened by a link"));
    h.probe("argument-type", json!({"index":0,"text":"own-secret-key"}));
    key(&h, 36, 0, "\r", false);
    until("the script did not run", || ran(&h).len() == 1);
}
#[test]
fn a_page_that_a_link_opens_does_nothing_with_the_next_return() {
    let mut h = Bridge::new(Config::current(), false);
    h.env.insert("RUYCAST_NATIVE_TEST_SYSTEM_SEARCH".into(), "owned".into());
    h.start();
    h.settled(|_| true);
    let settings = |action: &str, fields: Value| {
        let mut request = json!({"op":"native.test","surface":"settings","action":action});
        request.as_object_mut().unwrap().extend(fields.as_object().unwrap().clone());
        let reply = h.rpc(&request);
        assert_eq!(reply["ok"], true, "{reply}");
        reply["result"].clone()
    };
    let press = |code: u32, flags: u64, chars: &str| { settings("key-event", json!({"code":code,"flags":flags,"chars":chars})); h.settled(|_| true); };
    let visible = |wanted: bool| h.settled(|s| s["managementUI"]["visible"] == wanted);
    let close = || { settings("window-close", json!({})); visible(false); };
    for id in ["builtin.settings", "builtin.dashboard", "builtin.system-monitor"] {
        assert_eq!(h.cli(&["links", "allow", id])["ok"], true);
    }
    let before = config(&h);
    let returns = || {
        for wait in [0, 1100] {
            std::thread::sleep(Duration::from_millis(wait));
            for flags in [0, CMD] { press(36, flags, "\r"); }
            press(40, CMD, "k");
        }
        std::thread::sleep(Duration::from_millis(150));
        h.settled(|_| true);
    };
    // The page that was open last comes back: a list, and then the guide.
    assert_eq!(h.rpc(&json!({"op":"show","mode":"settings"}))["ok"], true);
    visible(true);
    settings("library-tab", json!({"tab":"commands"}));
    h.settled(|_| true);
    close();
    outside(&h, json!({"link":"ruycast://run/builtin.settings"}));
    visible(true);
    returns();
    let shown = settings("read", json!({}));
    assert!(shown["selectedId"].is_null() && shown["formVisible"] == false && shown["actionsVisible"] == false, "{shown}");
    press(125, 0, "\u{f701}");
    until("an arrow chose nothing", || !settings("read", json!({}))["selectedId"].is_null());
    close();
    assert_eq!(h.rpc(&json!({"op":"show","mode":"welcome"}))["ok"], true);
    visible(true);
    let step = || settings("settings-read", json!({}))["surface"]["guide"]["step"].clone();
    until("the guide did not open", || step() == 0);
    outside(&h, json!({"link":"ruycast://run/builtin.settings"}));
    quiet(&h);
    returns();
    assert_eq!(step(), 0);
    press(48, 0, "\t");
    press(36, 0, "\r");
    until("the guide does not go on for the person", || step() != 0);
    close();
    // The dashboard, with the button for a reset in focus.
    assert_eq!(h.rpc(&json!({"op":"show","mode":"analytics"}))["ok"], true);
    visible(true);
    settings("dashboard-focus", json!({"index":3}));
    outside(&h, json!({"link":"ruycast://run/builtin.dashboard"}));
    quiet(&h);
    let dashboard = settings("dashboard-read", json!({}))["surface"].clone();
    returns();
    let after = settings("dashboard-read", json!({}))["surface"].clone();
    for field in ["enabled", "confirming_reset", "confirmingReset", "retention_days", "retentionDays"] {
        assert_eq!(dashboard[field], after[field], "{field}");
    }
    close();
    outside(&h, json!({"link":"ruycast://run/builtin.system-monitor"}));
    until("the monitor did not open", || h.rpc(&json!({"op":"native.test","action":"monitor-read"}))["ok"] == true);
    let state = |h: &Bridge| { let read = h.probe("monitor-read", json!({})); json!([read["tab"], read["active"], read["shown"]]) };
    let monitor = state(&h);
    for flags in [0, CMD] { h.probe("monitor-return", json!({"flags":flags})); }
    quiet(&h);
    assert_eq!(state(&h), monitor);
    assert_eq!(config(&h), before);
}
#[test]
fn return_waits_until_every_source_has_answered() {
    let mut h = Bridge::new(Config::current(), false);
    h.env.insert("RUYCAST_NATIVE_TEST_SYSTEM_SEARCH".into(), "owned".into());
    let mut value = default_config();
    let mut fall = teller(&h, "own.fall", "true");
    fall["inputPrompt"] = json!("Text");
    value["commands"].as_array_mut().unwrap().push(fall);
    value["fallbacks"] = json!(["own.fall"]);
    h.replace(&value, None);
    h.start();
    h.settled(|_| true);
    assert_eq!(h.rpc(&json!({"op":"system.fixture","action":"delay","milliseconds":1500}))["ok"], true);
    assert_eq!(h.rpc(&json!({"op":"show","query":"nothing like it"}))["ok"], true);
    let early = view(&h, |v| v["input"] == "nothing like it" && v["rows"].as_u64() > Some(0));
    assert!(early["selectedId"].is_null(), "{early}");
    key(&h, 36, 0, "\r", false);
    std::thread::sleep(Duration::from_millis(200));
    assert!(ran(&h).is_empty(), "a Return before the last answer");
    view(&h, |v| v["selectedId"] == "system.fallback:own.fall");
    assert!(ran(&h).is_empty(), "the early Return is not kept");
    key(&h, 36, 0, "\r", false);
    until("the fallback did not run", || ran(&h) == ["own.fall nothing like it"]);
}

#[test]
fn text_that_names_a_file_of_the_folder_needs_the_same_approval() {
    let mut h = Bridge::new(Config::current(), false);
    h.env.insert("RUYCAST_NATIVE_TEST_SYSTEM_SEARCH".into(), "owned".into());
    let file = write(&h, "");
    let mut config = default_config();
    config["commands"].as_array_mut().unwrap().extend([
        json!({"id":"own.selected","title":"Run selected","kind":"script","target":"/bin/sh","arguments":["{selection | trim}"]}),
        json!({"id":"own.kept","title":"Run kept","kind":"script","target":"/bin/sh","arguments":["{snippet name=\"Kept\"}"]}),
        json!({"id":"own.path","title":"Kept","kind":"snippet","target":file}),
    ]);
    h.replace(&config, None);
    h.start();
    h.settled(|_| true);
    listed(&h);
    assert_eq!(h.rpc(&json!({"op":"system.fixture","action":"select-text","text":format!(" {} ", file.display())}))["ok"], true);
    let selected = |h: &Bridge| h.cli_output(&["run", "own.selected"]);
    let refused = selected(&h);
    assert!(refused.status.code() == Some(1) && String::from_utf8_lossy(&refused.stdout).contains("scripts approve"), "{refused:?}");
    show(&h, "Run selected");
    key(&h, 36, 0, "\r", false);
    view(&h, |v| text_contains(v, "This script is new or was changed"));
    quiet(&h);
    assert!(ran(&h).is_empty());
    // The text of a snippet is known before the run, so this one can ask.
    show(&h, "Run kept");
    key(&h, 36, 0, "\r", false);
    let asked = question(&h);
    assert!(asked["title"].as_str().unwrap().contains("Allow") && asked["detail"].as_str().unwrap().contains("mark.sh"), "{asked}");
    answer(&h, false);
    quiet(&h);
    assert!(ran(&h).is_empty());
    show(&h, "Run kept");
    key(&h, 36, 0, "\r", false);
    answer(&h, true);
    until("the approved snippet did not run", || ran(&h).len() == 1);
    quiet(&h);
    // Approved bytes run however they are named, changed ones do not.
    assert!(selected(&h).status.success());
    assert_eq!(ran(&h).len(), 2);
    write(&h, "# ruycast: subtitle = Changed\n");
    assert_eq!(selected(&h).status.code(), Some(1));
    assert_eq!(ran(&h).len(), 2);
}

#[test]
fn a_password_argument_is_only_typed_in_ruycast_and_never_shown_in_the_question() {
    let mut h = Bridge::new(Config::current(), false);
    h.start();
    h.settled(|_| true);
    const READ: &str = "IFS= read -r token; printf 'stdin %s\\n' \"$token\" >> \"$(dirname \"$0\")/../../ran\"\n";
    let header = |more: &str| format!("# ruycast: argument = Name; remember\n# ruycast: argument = Token; type=password\n{more}{READ}");
    let script = |more: &str| {
        let before = known(&h).map(|c| c["boundFiles"][0]["digest"].clone());
        write(&h, &header(more));
        until("the change was not seen", || known(&h).is_some_and(|c| Some(&c["boundFiles"][0]["digest"]) != before.as_ref()));
    };
    script("");
    let refused = h.cli(&["scripts", "check", "mark.sh"]);
    assert_eq!(refused["ok"], true, "{refused}");
    assert_eq!(h.cli(&["scripts", "approve", "mark.sh"])["ok"], true);
    show(&h, "Mark it");
    key(&h, 36, 0, "\r", false);
    view(&h, |v| v["arguments"]["names"] == json!(["Name", "Token"]) && v["arguments"]["enabled"] == true);
    h.probe("argument-type", json!({"index":0,"text":"own name"}));
    h.probe("argument-type", json!({"index":1,"text":"own-secret-key"}));
    key(&h, 36, 0, "\r", false);
    until("the script did not run", || ran(&h).len() == 2);
    assert_eq!(ran(&h), ["stdin own-secret-key", "own name"], "a password is no argument");
    quiet(&h);
    // The command line refuses it as well, and takes it from a pipe.
    for input in [r#"{"Name":"Ada","Token":"own-secret-key"}"#, r#"{"Name":"Ada"}"#] {
        let error = h.rpc(&json!({"op":"execute","id":ID,"values":serde_json::from_str::<Value>(input).unwrap()}))["error"].to_string();
        assert!(error.contains("Token is a password") && error.contains("--secrets") && !error.contains("own-secret-key"), "{error}");
    }
    let dry = h.rpc(&json!({"op":"execute","id":ID,"dryRun":true,"values":{"Token":"own-secret-key"}}));
    assert!(dry["error"].as_str().unwrap().contains("--secrets"), "{dry}");
    assert_eq!(h.rpc(&json!({"op":"execute","id":ID,"dryRun":true,"values":{}}))["ok"], true);
    let mut run = h.command(&h.settings.cli).args(["run", ID, "--input", r#"{"Name":"Ada"}"#, "--secrets"]).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    run.stdin.take().unwrap().write_all(b"piped-secret\n").unwrap();
    assert!(run.wait_with_output().unwrap().status.success());
    assert_eq!(ran(&h)[2..], ["stdin piped-secret", "Ada"]);
    // An assistant is not offered what it cannot run.
    let refused = h.cli_output(&["mcp", "allow", ID]);
    assert!(refused.status.code() == Some(1) && String::from_utf8_lossy(&refused.stdout).contains("password"), "{refused:?}");
    assert_eq!(h.rpc(&json!({"op":"mcp.tools"}))["result"]["tools"], json!([]));
    // Changed: the question names the argument, not its value.
    script("# ruycast: subtitle = Changed\n");
    show(&h, "Mark it");
    key(&h, 36, 0, "\r", false);
    let shown = view(&h, |v| v["arguments"]["visible"] == true && v["arguments"]["enabled"] == true);
    assert_eq!(shown["arguments"]["values"], json!(["own name", ""]));
    h.probe("argument-type", json!({"index":0,"text":"never run"}));
    h.probe("argument-type", json!({"index":1,"text":"own-secret-key"}));
    key(&h, 36, 0, "\r", false);
    let asked = question(&h)["detail"].as_str().unwrap().to_owned();
    assert!(asked.contains("Token: (hidden)") && !asked.contains("own-secret-key"), "{asked}");
    answer(&h, false);
    quiet(&h);
    assert_eq!(h.cli(&["scripts", "approve", "mark.sh"])["ok"], true);
    // A link fills in the rest and the password is typed; then it still asks.
    outside(&h, json!({"link":"ruycast://run/scripts/mark.sh?Name=Ada&Token=from-a-link"}));
    quiet(&h);
    assert!(outside(&h, json!({})).is_null() && probe(&h, "read")["arguments"]["visible"] == false);
    show(&h, "Mark it");
    key(&h, 36, 0, "\r", false);
    let shown = view(&h, |v| v["arguments"]["visible"] == true && v["arguments"]["enabled"] == true);
    assert_eq!(shown["arguments"]["values"], json!(["own name", ""]), "a run that was cancelled leaves no value");
    key(&h, 53, 0, "", false);
    view(&h, |v| v["arguments"]["visible"] == false);
    outside(&h, json!({"link":"ruycast://run/scripts/mark.sh?Name=Ada"}));
    let shown = view(&h, |v| v["arguments"]["visible"] == true && v["arguments"]["enabled"] == true);
    assert_eq!((&shown["arguments"]["values"], &shown["arguments"]["focus"]), (&json!(["Ada", ""]), &json!(1)));
    // Letters on their way to the other app are no password, and its Return
    // does not run this, not even after a second.
    key(&h, 1, 0, "s", false);
    assert_eq!(probe(&h, "read")["arguments"]["values"][1], "");
    h.probe("argument-type", json!({"index":1,"text":"own-secret-key"}));
    for wait in [0, 1100] {
        std::thread::sleep(Duration::from_millis(wait));
        for flags in [0, CMD] { key(&h, 36, flags, "\r", false); }
        std::thread::sleep(Duration::from_millis(150));
        assert!(outside(&h, json!({})).is_null() && ran(&h).len() == 4, "after {wait}");
    }
    take_part(&h);
    key(&h, 36, 0, "\r", false);
    let asked = question(&h)["detail"].as_str().unwrap().to_owned();
    assert!(asked.contains("outside Ruycast") && asked.contains("Name: \"Ada\"") && !asked.contains("own-secret-key"), "{asked}");
    answer(&h, true);
    until("the confirmed link did not run", || ran(&h).len() == 6);
    quiet(&h);
    // Values stay while the file cannot be used, and go with `remember`.
    let stored = || h.cli(&["arguments", "list"])["result"].clone();
    assert_eq!(stored(), json!([{"id":ID,"arguments":["Name"]}]));
    let file = h.profile.join("scripts/mark.sh");
    fs::set_permissions(&file, fs::Permissions::from_mode(0o777)).unwrap();
    until("the file was still used", || known(&h).is_none());
    assert_eq!(stored(), json!([{"id":ID,"arguments":["Name"]}]));
    fs::set_permissions(&file, fs::Permissions::from_mode(0o700)).unwrap();
    listed(&h);
    write(&h, "# ruycast: argument = Name\n");
    until("a value outlived its remember", || stored() == json!([]));
}
