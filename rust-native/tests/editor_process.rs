//! Native editor cases on owned hidden Actions fixtures. Applications open
//! small scoped editors, so full-editor cases use the Documents path command.
#![cfg(feature = "test-tools")]
#[allow(dead_code)]
#[path = "support/native_editor.rs"]
mod native_editor;
use native_editor::{
    actions::{
        self,
        native_bridge::{runtime_host::default_config, Bridge},
        *,
    },
    edit, field,
};
use serde_json::{json, Value};
use std::fs;
fn p(h: &Bridge, action: &str) -> Value {
    actions::probe(h, action)
}
fn press(h: &Bridge, code: u32, flags: u64, chars: &str) {
    key(h, code, flags, chars, false);
}
fn fixture(h: &Bridge, command: Value) {
    let mut cfg = default_config();
    cfg["commands"]
        .as_array_mut()
        .unwrap()
        .push(command.clone());
    h.replace(&cfg, None);
    assert_eq!(h.rpc(&json!({"op":"reload"}))["ok"], true);
    show(h, command["id"].as_str().unwrap());
}
fn text_lower(v: &Value, needle: &str) -> bool {
    v["screenText"]
        .as_array()
        .unwrap()
        .iter()
        .any(|s| s.as_str().unwrap().to_lowercase().contains(needle))
}
#[test]
fn name_alias_and_native_typing_save_and_cancel() {
    let h = host();
    show(&h, "documents");
    let before = fs::read(&h.config).unwrap();
    edit(&h);
    assert!(!p(&h, "read")["screenText"]
        .as_array()
        .unwrap()
        .contains(&json!("Enabled")));
    h.probe("command-type", json!({"text":"Documents Renamed"}));
    field(&h, "aliases", "mydocs, büro");
    h.capture("edit-app");
    press(&h, 36, CMD, "");
    saved(&h);
    assert_eq!(command(&h, "path.documents")["title"], "Documents Renamed");
    assert_eq!(
        command(&h, "path.documents")["aliases"],
        json!(["mydocs", "büro"])
    );
    edit(&h);
    field(&h, "title", "Must not save");
    p(&h, "cancel-editor");
    saved(&h);
    assert_eq!(command(&h, "path.documents")["title"], "Documents Renamed");
    assert_ne!(fs::read(&h.config).unwrap(), before);
}
#[test]
fn validation_preserves_full_draft_and_native_name_focus() {
    let h = host();
    show(&h, "documents");
    edit(&h);
    let before = fs::read(&h.config).unwrap();
    field(&h, "aliases", "safari");
    p(&h, "save-editor");
    view(&h, |v| text_lower(v, "duplicate"));
    assert_eq!(fs::read(&h.config).unwrap(), before);
    h.capture("edit-validation");
    h.probe("command-type", json!({"text":"After rejection"}));
    assert_eq!(p(&h, "command-read")["value"]["title"], "After rejection");
    field(&h, "aliases", "repaired");
    p(&h, "save-editor");
    saved(&h);
    assert_eq!(command(&h, "path.documents")["title"], "After rejection");
}
#[test]
fn external_change_merges_unedited_fields_and_conflict_keeps_draft() {
    let h = host();
    show(&h, "documents");
    edit(&h);
    field(&h, "title", "Local name");
    let mut cfg = config(&h);
    cfg["commands"][3]["aliases"] = json!(["external"]);
    cfg["clipboard"]["limit"] = json!(87);
    h.replace(&cfg, None);
    p(&h, "save-editor");
    saved(&h);
    assert_eq!(command(&h, "path.documents")["aliases"], json!(["external"]));
    assert_eq!(config(&h)["clipboard"]["limit"], 87);
    edit(&h);
    field(&h, "title", "My draft");
    let mut cfg = config(&h);
    cfg["commands"][3]["title"] = json!("Outside");
    h.replace(&cfg, None);
    let before = fs::read(&h.config).unwrap();
    p(&h, "save-editor");
    view(&h, |v| text_contains(v, "changed elsewhere"));
    assert_eq!(fs::read(&h.config).unwrap(), before);
    assert_eq!(p(&h, "command-read")["value"]["title"], "My draft");
}
#[test]
fn script_arguments_are_independent_literal_multiline_values() {
    let h = host();
    let args = [
        "first\nsecond",
        "$(touch /tmp/never-execute)",
        "büro \"quoted\"",
    ];
    fixture(
        &h,
        json!({"id":"script.fixture","title":"Script fixture","kind":"script","target":"/usr/bin/printf","arguments":args,"aliases":[]}),
    );
    edit(&h);
    h.probe("command-scroll", json!({"y":440}));
    h.capture("edit-script-arguments");
    h.probe("editor-layout", json!({"advanced":"toggle"}));
    p(&h, "add-argument");
    h.probe("command-argument", json!({"index":3,"text":"extra\nline"}));
    h.probe("remove-argument", json!({"index":1}));
    field(&h, "timeout", "45.5");
    p(&h, "save-editor");
    saved(&h);
    let cmd = command(&h, "script.fixture");
    assert_eq!(cmd["arguments"], json!([args[0], args[2], "extra\nline"]));
    assert_eq!(cmd["timeout"], 45.5);
}
#[test]
fn snippet_text_output_keyword_preserved() {
    let h = host();
    fixture(
        &h,
        json!({"id":"snippet.fixture","title":"Snippet fixture","kind":"snippet","target":"Old text","aliases":[],"keyword":";old"}),
    );
    edit(&h);
    let text = "Hello [world](https://example.com)\n\nUnicode büro 日本語";
    field(&h, "target", text);
    field(&h, "snippetOutput", "teams");
    field(&h, "keyword", ";new");
    h.capture("edit-snippet-top");
    h.probe("command-scroll", json!({"y":200}));
    h.capture("edit-snippet");
    p(&h, "save-editor");
    saved(&h);
    let cmd = command(&h, "snippet.fixture");
    assert_eq!(cmd["target"], text);
    assert_eq!(cmd["snippetOutput"], "teams");
    assert_eq!(cmd["keyword"], ";new");
}
#[test]
fn snippet_fields_explain_themselves_on_hover_and_to_voiceover() {
    let h = host();
    let mut cfg = default_config();
    cfg["commands"].as_array_mut().unwrap().extend([
        json!({"id":"snippet.fixture","title":"Snippet fixture","kind":"snippet","target":"Text","aliases":[]}),
        json!({"id":"script.fixture","title":"Script fixture","kind":"script","target":"/usr/bin/true","aliases":[]}),
    ]);
    h.replace(&cfg, None);
    assert_eq!(h.rpc(&json!({"op":"reload"}))["ok"], true);
    show(&h, "snippet.fixture");
    edit(&h);
    let layout = h.probe("editor-layout", json!({}));
    let fields = layout["fields"].as_array().unwrap().clone();
    let control = |label: &str| {
        fields
            .iter()
            .find(|f| f["label"] == label && f["help"].is_string())
            .unwrap_or_else(|| panic!("{label} field in {layout}"))
            .clone()
    };
    for (label, phrase) in [
        ("Name", "search results"),
        ("Keyword", "64 characters"),
        ("Aliases", "separated by commas"),
    ] {
        let f = control(label);
        assert!(f["help"].as_str().unwrap().contains(phrase), "{label}: {f}");
        assert_eq!(f["toolTip"], f["help"], "{label}");
    }
    assert_eq!(control("Keyword")["placeholder"], ";sig");
    assert_eq!(control("Aliases")["placeholder"], "sig, signature");
    // Hovering a heading explains its field too.
    for (heading, phrase) in [("Text", "{clipboard}"), ("Output", "Teams"), ("Hotkey", "key combination")] {
        assert!(
            fields.iter().any(|f| f["text"] == heading && f["toolTip"].as_str().is_some_and(|t| t.contains(phrase))),
            "{heading} heading tool tip in {layout}"
        );
    }
    // Snippets ask for values through their placeholders: no input prompt field.
    assert!(!fields.iter().any(|f| f["label"] == "Input prompt" || f["text"] == "Input prompt"), "{layout}");
    assert!(layout["textHelp"].as_str().unwrap().contains("{clipboard}"));
    assert!(layout["outputHelp"].as_str().unwrap().contains("Teams"));
    let record = h.probe("editor-record", json!({}));
    assert!(record["help"].as_str().unwrap().contains("key combination"), "{record}");
    p(&h, "cancel-editor");
    // The reused text view and recorder carry nothing over to another kind.
    show(&h, "script.fixture");
    edit(&h);
    let layout = h.probe("editor-layout", json!({}));
    assert!(layout["textHelp"].is_null(), "{layout}");
    let fields = layout["fields"].as_array().unwrap();
    assert!(!fields.iter().any(|f| f["text"] == "Output"), "{layout}");
    assert!(!fields.iter().any(|f| f["placeholder"] == "sig, signature"), "{layout}");
    let prompt = fields
        .iter()
        .find(|f| f["label"] == "Input prompt" && f["help"].is_string())
        .unwrap_or_else(|| panic!("script input prompt in {layout}"));
    assert!(prompt["help"].as_str().unwrap().contains("{input}"), "{prompt}");
    p(&h, "cancel-editor");
}
#[test]
fn recording_changes_draft_only_and_escape_stops_without_closing() {
    let h = host();
    show(&h, "documents");
    edit(&h);
    let before = fs::read(&h.config).unwrap();
    p(&h, "record");
    view(&h, |v| v["recording"] == true);
    press(&h, 53, 0, "");
    assert_eq!(p(&h, "read")["recording"], false);
    assert_eq!(p(&h, "read")["formVisible"], true);
    p(&h, "record");
    press(&h, 45, CMD, "n");
    assert_eq!(fs::read(&h.config).unwrap(), before);
    assert_eq!(p(&h, "command-read")["value"]["hotkey"], "cmd+n");
    p(&h, "save-editor");
    saved(&h);
    assert_eq!(command(&h, "path.documents")["hotkey"], "cmd+n");
}
#[test]
fn quicklink_domain_and_file_url_normalize() {
    let h = host();
    fixture(
        &h,
        json!({"id":"link.fixture","title":"Link fixture","kind":"url","target":"https://example.com","aliases":[]}),
    );
    edit(&h);
    field(&h, "target", "example.org/path");
    p(&h, "save-editor");
    saved(&h);
    assert_eq!(
        command(&h, "link.fixture")["target"],
        "https://example.org/path"
    );
    edit(&h);
    field(&h, "target", "file:///tmp/hello%20world");
    p(&h, "save-editor");
    saved(&h);
    let cmd = command(&h, "link.fixture");
    assert_eq!(cmd["kind"], "path");
    assert_eq!(cmd["target"], "/tmp/hello world");
}
#[test]
fn noop_save_preserves_explicit_plain_and_empty_optional_fields() {
    let h = host();
    fixture(
        &h,
        json!({"id":"snippet.fixture","title":"Snippet fixture","kind":"snippet","target":"Text","snippetOutput":"plain","inputPrompt":"","aliases":["a,b"]}),
    );
    edit(&h);
    let before = config(&h);
    p(&h, "save-editor");
    saved(&h);
    assert_eq!(config(&h), before);
}
#[test]
fn snippet_undo_is_local_to_the_opened_draft() {
    let h = host();
    let mut cfg = default_config();
    cfg["commands"].as_array_mut().unwrap().extend([json!({"id":"snippet.a","title":"Snippet A","kind":"snippet","target":"First","aliases":[]}),json!({"id":"snippet.b","title":"Snippet B","kind":"snippet","target":"Second","aliases":[]})]);
    h.replace(&cfg, None);
    assert_eq!(h.rpc(&json!({"op":"reload"}))["ok"], true);
    show(&h, "snippet.a");
    edit(&h);
    h.probe("snippet-type", json!({"text":"PRIVATE-DRAFT"}));
    assert_eq!(p(&h, "snippet-undo-state")["canUndo"], true);
    p(&h, "cancel-editor");
    saved(&h);
    show(&h, "snippet.b");
    edit(&h);
    assert_eq!(p(&h, "snippet-undo-state")["canUndo"], false);
    assert_eq!(p(&h, "command-read")["value"]["target"], "Second");
}
#[test]
fn native_composition_and_multiline_escape_routes() {
    let h = host();
    show(&h, "documents");
    edit(&h);
    let before = fs::read(&h.config).unwrap();
    p(&h, "command-ime");
    assert_eq!(p(&h, "read")["formVisible"], true);
    assert_eq!(fs::read(&h.config).unwrap(), before);
    p(&h, "cancel-editor");
    saved(&h);
    for (command, argument) in [
        (
            json!({"id":"snippet.fixture","title":"Snippet","kind":"snippet","target":"Text","aliases":[]}),
            Value::Null,
        ),
        (
            json!({"id":"script.fixture","title":"Script","kind":"script","target":"/usr/bin/printf","arguments":["one"],"aliases":[]}),
            json!(0),
        ),
    ] {
        fixture(&h, command);
        edit(&h);
        h.probe(
            "editor-text-command",
            json!({"marked":true,"argument":argument}),
        );
        assert_eq!(p(&h, "read")["formVisible"], true);
        h.probe(
            "editor-text-command",
            json!({"marked":false,"argument":argument}),
        );
        saved(&h);
    }
}
#[test]
fn alias_form_noop_preserves_literal_comma_alias() {
    let h = host();
    let mut cfg = default_config();
    cfg["commands"][0]["aliases"] = json!(["literal,alias"]);
    h.replace(&cfg, None);
    assert_eq!(h.rpc(&json!({"op":"reload"}))["ok"], true);
    show(&h, "finder");
    alias(&h);
    p(&h, "save-editor");
    saved(&h);
    assert_eq!(
        command(&h, "app.finder")["aliases"],
        json!(["literal,alias"])
    );
}
#[test]
fn full_editor_queued_save_cancel_does_not_publish() {
    let h = host();
    show(&h, "documents");
    edit(&h);
    let before = fs::read(&h.config).unwrap();
    field(&h, "title", "Must not publish");
    p(&h, "schedule-save-cancel");
    assert_eq!(h.rpc(&json!({"op":"native.delay"}))["ok"], true);
    saved(&h);
    assert_eq!(fs::read(&h.config).unwrap(), before);
}
#[test]
fn detached_old_argument_cannot_cancel_a_new_editor() {
    let h = host();
    fixture(
        &h,
        json!({"id":"script.fixture","title":"Script","kind":"script","target":"/usr/bin/printf","arguments":["one"],"aliases":[]}),
    );
    edit(&h);
    p(&h, "retain-argument");
    p(&h, "cancel-editor");
    saved(&h);
    show(&h, "documents");
    edit(&h);
    let token = p(&h, "read")["editorToken"].clone();
    p(&h, "old-text-command");
    assert_eq!(p(&h, "read")["formVisible"], true);
    assert_eq!(p(&h, "read")["editorToken"], token);
}
#[test]
fn long_editor_heading_and_scrolled_fields_in_light_and_dark() {
    let h = host();
    for theme in ["light", "dark"] {
        let mut cfg = default_config();
        cfg["theme"] = json!(theme);
        cfg["commands"][3]["title"] =
            json!(format!("Documents — {}", "Unicode büro 日本語 ".repeat(12)));
        h.replace(&cfg, None);
        assert_eq!(h.rpc(&json!({"op":"reload"}))["ok"], true);
        h.settled(|s| s["theme"] == theme);
        show(&h, "documents");
        edit(&h);
        h.capture(&format!("edit-long-{theme}"));
        let value = h.probe("command-scroll", json!({"y":260}));
        assert!(value["commandScrollY"].as_f64().unwrap() >= 0.0);
        assert!(
            value["commandScrollY"].as_f64().unwrap()
                <= value["commandScrollMaxY"].as_f64().unwrap()
        );
        h.capture(&format!("edit-bottom-{theme}"));
        p(&h, "cancel-editor");
        saved(&h);
    }
}
#[test]
fn placeholders_go_in_at_the_cursor_with_the_sample_to_type_over() {
    let h = host();
    fixture(&h, json!({"id":"link.fixture","title":"Link fixture","kind":"url","target":"https://example.com/","aliases":[]}));
    edit(&h);
    let insert = |text: &str| h.probe("snippet-link", json!({"command":"placeholder","text":text}));
    let first = insert("{argument name=\"Name\"}");
    assert_eq!(first["text"], "https://example.com/{argument name=\"Name\"}", "{first}");
    assert_eq!(first["chosen"], "Name");
    assert_eq!(first["note"], "Asks for Name.");
    let second = insert("City");
    assert_eq!(second["note"], "Asks for City.", "{second}");
    // The popup has the keyboard: the text goes where the cursor was.
    h.probe("key-event", json!({"code":123,"flags":0,"chars":"\u{f702}"}));
    h.probe("form-focus", json!({"name":"Name"}));
    let third = insert("Town and ");
    assert_eq!(third["text"], "https://example.com/{argument name=\"CitTown and y\"}", "{third}");
    field(&h, "target", "https://example.com/{argument name=\"City\"}");
    p(&h, "save-editor");
    saved(&h);
    assert_eq!(command(&h, "link.fixture")["target"], "https://example.com/{argument name=\"City\"}");
    fixture(&h, json!({"id":"snippet.fixture","title":"Snippet fixture","kind":"snippet","target":"Dear reader","aliases":[]}));
    edit(&h);
    h.probe("snippet-link", json!({"command":"selection","location":5,"length":6}));
    let chosen = insert("{clipboard}");
    assert_eq!(chosen["text"], "Dear {clipboard}", "{chosen}");
    assert!(insert(" {snippet}")["note"].as_str().unwrap().contains("needs a name"));
    // One step or two: AppKit joins what follows each other closely.
    for _ in 0..2 {
        if p(&h, "command-read")["value"]["target"] != "Dear reader" {
            h.probe("snippet-link", json!({"command":"undo"}));
        }
    }
    assert_eq!(p(&h, "command-read")["value"]["target"], "Dear reader");
    // A warning is not a refusal: this may be the text that is meant.
    insert("{clipbord}");
    p(&h, "save-editor");
    saved(&h);
    // An argument of a script takes them too, and keeps other braces.
    fixture(&h, json!({"id":"script.fixture","title":"Script fixture","kind":"script","target":"/usr/bin/printf","arguments":["{print $1}"],"aliases":[]}));
    edit(&h);
    h.probe("editor-layout", json!({"advanced":"toggle"}));
    let asked = insert(" {argument name=\"Name\"}");
    assert!(asked["text"].as_str().unwrap().contains("{argument name=\"Name\"}"), "{asked}");
    assert_eq!(asked["chosen"], "Name");
    assert_eq!(asked["note"], "Asks for Name.");
    p(&h, "save-editor");
    saved(&h);
    let kept = command(&h, "script.fixture")["arguments"].to_string();
    assert!(kept.contains("{print $1}") && kept.contains("Name"), "{kept}");
}
#[test]
fn an_old_refusal_does_not_return_and_a_new_one_does() {
    let h = host();
    fixture(&h, json!({"id":"script.fixture","title":"Script","kind":"script","target":"/usr/bin/printf","arguments":["one"],"aliases":[],"hotkey":"ctrl+alt+m"}));
    edit(&h);
    h.probe("editor-layout", json!({"advanced":"toggle"}));
    field(&h, "aliases", "safari");
    let refused = |expected: bool| view(&h, |v| text_contains(v, "Duplicate alias") == expected && text_contains(v, "Check the marked field") == expected);
    p(&h, "save-editor");
    refused(true);
    assert!(h.probe("editor-layout", json!({}))["announced"].as_str().unwrap().contains("Duplicate alias"));
    // Building the page again keeps the mark, and after the repair it is gone
    // for good: also when the page is built again or the window refuses.
    p(&h, "add-argument");
    refused(true);
    field(&h, "aliases", "own");
    h.probe("form-focus", json!({"name":"Name"}));
    h.probe("command-type", json!({"text":"Script two"}));
    refused(false);
    p(&h, "add-argument");
    field(&h, "aliases", "safari");
    refused(false);
    field(&h, "timeout", "soon");
    p(&h, "save-editor");
    view(&h, |v| text_contains(v, "Timeout must be a number"));
    field(&h, "timeout", "12");
    h.probe("form-focus", json!({"name":"Name"}));
    h.probe("command-type", json!({"text":"Script three"}));
    view(&h, |v| !text_contains(v, "Timeout must be") && !text_contains(v, "Duplicate alias"));
    p(&h, "save-editor");
    refused(true);
    p(&h, "cancel-editor");
    saved(&h);
    // Recording another hotkey is a repair too.
    show(&h, "documents");
    edit(&h);
    let record = |code: u32, chars: &str| {
        p(&h, "record");
        view(&h, |v| v["recording"] == true);
        press(&h, code, (1 << 18) | (1 << 19), chars);
    };
    record(46, "m");
    p(&h, "save-editor");
    view(&h, |v| text_contains(v, "⌃ ⌥ M is used by “"));
    let focus = h.probe("form-focus", json!({"name":"Control + Option + m"}));
    assert!(focus["help"].as_str().unwrap().contains("⌃ ⌥ M is used by “"), "{focus}");
    record(45, "n");
    view(&h, |v| !text_contains(v, "is used by") && !text_contains(v, "Check the marked field"));
}
#[test]
fn the_keyboard_never_ends_up_nowhere() {
    let h = host();
    fixture(&h, json!({"id":"script.fixture","title":"Script","kind":"script","target":"/usr/bin/printf","arguments":["one"],"aliases":[],"hotkey":"ctrl+alt+m"}));
    edit(&h);
    h.probe("editor-layout", json!({"advanced":"toggle"}));
    // Also after the window had time to lay itself out.
    let stays = |name: &str| {
        for _ in 0..4 {
            assert_eq!(h.probe("form-focus", json!({}))["focused"], name);
            std::thread::sleep(std::time::Duration::from_millis(60));
            h.settled(|_| true);
        }
    };
    let arguments = || p(&h, "command-read")["value"]["arguments"].clone();
    p(&h, "add-argument");
    stays("Argument 2");
    press(&h, 0, 0, "x");
    assert_eq!(arguments(), json!(["one", "x"]));
    // A refused save gives the keyboard back to what had it.
    field(&h, "aliases", "safari");
    let save = || {
        p(&h, "save-editor");
        view(&h, |v| text_contains(v, "Check the marked field") && v["editorSaving"] == false && v["editorRequestPending"] == false);
    };
    for name in ["Argument 2", "Name", "Aliases", "Target", "Remove argument 1", "Add Argument", "Advanced", "Save"] {
        h.probe("form-focus", json!({"name":name}));
        stays(name);
        save();
        stays(name);
    }
    h.probe("form-focus", json!({"name":"Argument 2"}));
    save();
    press(&h, 0, 0, "y");
    assert_eq!(arguments(), json!(["one", "xy"]));
    // Nothing had it: then it belongs where the repair is.
    field(&h, "aliases", "finder");
    h.probe("form-focus", json!({"nowhere":true}));
    save();
    stays("Aliases");
    // Removing goes on with what took the place, or with the way to add.
    p(&h, "add-argument");
    for (index, next) in [(0, "Argument 1"), (1, "Argument 1"), (0, "Add Argument")] {
        h.probe("remove-argument", json!({"index":index}));
        stays(next);
    }
    assert_eq!(arguments(), json!([]));
}
#[test]
fn tab_leaves_an_argument_and_stays_in_the_link_form() {
    let h = host();
    fixture(&h, json!({"id":"script.fixture","title":"Script","kind":"script","target":"/usr/bin/printf","arguments":["one","two"],"aliases":[]}));
    edit(&h);
    h.probe("editor-layout", json!({"advanced":"toggle"}));
    h.probe("form-focus", json!({"name":"Argument 1"}));
    let next = h.probe("form-focus", json!({"back":false}));
    assert!(["Argument 2", "Remove argument 1"].contains(&next["focused"].as_str().unwrap()), "{next}");
    h.probe("form-focus", json!({"name":"Argument 2"}));
    let before = h.probe("form-focus", json!({"back":true}));
    assert!(["Argument 1", "Remove argument 1"].contains(&before["focused"].as_str().unwrap()), "{before}");
    assert_eq!(p(&h, "command-read")["value"]["arguments"], json!(["one", "two"]), "Tab typed nothing");
    p(&h, "cancel-editor");
    saved(&h);
    fixture(&h, json!({"id":"snippet.fixture","title":"Snippet","kind":"snippet","target":"Text","aliases":[]}));
    edit(&h);
    h.probe("snippet-link", json!({"command":"open"}));
    h.probe("form-focus", json!({"name":"Link text"}));
    for _ in 0..5 {
        let focus = h.probe("form-focus", json!({"back":false}));
        assert!(["Link text", "Link URL", "Cancel", "Save Link"].contains(&focus["focused"].as_str().unwrap()), "{focus}");
    }
    h.probe("snippet-link", json!({"command":"cancel"}));
}
#[test]
fn a_refused_form_marks_its_fields_until_they_are_repaired() {
    let h = host();
    show(&h, "documents");
    edit(&h);
    field(&h, "title", "");
    p(&h, "save-editor");
    view(&h, |v| text_contains(v, "Enter a name.") && text_contains(v, "Check the marked field"));
    h.probe("command-type", json!({"text":"Papers"}));
    view(&h, |v| !text_contains(v, "Enter a name.") && !text_contains(v, "Check the marked field"));
    p(&h, "save-editor");
    saved(&h);
    assert_eq!(command(&h, "path.documents")["title"], "Papers");
}
/// Every kind of form at the widths a launcher can have, in every theme:
/// nothing overlaps, sticks out or is cut off, and each says what it must.
#[test]
fn every_form_fits_at_each_width_and_theme() {
    use sha2::{Digest, Sha256};
    let many = (1..=50).map(|i| format!("Choice {i}")).collect::<Vec<_>>().join(", ");
    let fields = |count: usize| (1..=count).map(|i| format!("{{argument name=\"{}\"}}", ["City", "Date of arrival", "Guests", "Room", "Name of the person who books", "Budget", "Currency", "Language", "Remarks"][i - 1])).collect::<Vec<_>>().join("/");
    let long = "A quicklink with a name that is far too long for one line of any window that Ruycast has";
    let commands = json!([
        {"id":"form.snippet","title":"formsnippet","kind":"snippet","target":"Dear {argument name=\"Name\"},\n\nThank you for your message of {date}.\n{cursor}\n\nKind regards","keyword":";ty","aliases":["thanks"]},
        {"id":"form.url","title":"formurl","kind":"url","target":"https://example.com/search?q={query}","aliases":[],"applicationID":"dev.fixture.a"},
        {"id":"form.long","title":format!("formlong {long}"),"kind":"url","target":format!("https://example.com/{}", "a-long-path/".repeat(12)),"aliases":[],"hotkey":"ctrl+alt+shift+m"},
        {"id":"form.script","title":"formscript","kind":"script","target":"~/bin/own","arguments":["{input}","second\nline"],"inputPrompt":"Text","aliases":[],"timeout":12.5},
        {"id":"form.one","title":"formone","kind":"url","target":format!("https://example.com/{}{{argument name=\"Size\" options=\"Small, Large\"}}", ""),"aliases":[]},
        {"id":"form.three","title":"formthree","kind":"url","target":format!("https://example.com/{}/{{argument name=\"Colour\" options=\"{many}\"}}", fields(2)),"aliases":[]},
        {"id":"form.nine","title":"formnine","kind":"url","target":format!("https://example.com/{}", fields(9)),"aliases":[]},
    ]);
    for width in ["480", "600", "760"] {
        let mut h = Bridge::new(actions::native_bridge::runtime_host::Config::current(), false);
        h.env.insert("RUYCAST_NATIVE_TEST_WIDTH".into(), width.into());
        h.env.insert("RUYCAST_NATIVE_TEST_ICON_FIXTURES".into(), "owned".into());
        let icons = h.profile.join("icon-fixtures");
        fs::create_dir_all(&icons).unwrap();
        for (id, title) in [("dev.fixture.a", "Fixture Browser"), ("dev.fixture.b", "Reader with a long name that has to end somewhere"), ("dev.fixture.c", "Text Editor")] {
            let contents = h.applications.join(format!("{id}.app/Contents"));
            fs::create_dir_all(&contents).unwrap();
            fs::write(contents.join("Info.plist"), format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?><plist version=\"1.0\"><dict><key>CFBundleIdentifier</key><string>{id}</string><key>CFBundlePackageType</key><string>APPL</string><key>CFBundleName</key><string>{title}</string></dict></plist>")).unwrap();
            if id != "dev.fixture.c" {
                let key = format!("{:x}", Sha256::digest(format!("app:{id}").as_bytes()));
                fs::copy(actions::native_bridge::runtime_host::root().join("assets/app-icon.png"), icons.join(format!("{key}.png"))).unwrap();
            }
        }
        let mut cfg = default_config();
        cfg["commands"].as_array_mut().unwrap().extend(commands.as_array().unwrap().clone());
        h.replace(&cfg, None);
        h.start();
        h.wait(|s| s["appDiscoveryPending"] == false);
        for theme in ["dark", "light", "graphite"] {
            cfg["theme"] = json!(theme);
            h.replace(&cfg, None);
            assert_eq!(h.rpc(&json!({"op":"reload"}))["ok"], true);
            h.settled(|s| s["theme"] == theme);
            let shot = |name: &str, shown: &[&str]| {
                h.settled(|_| true);
                h.capture(&format!("forms-{name}-{theme}-{width}"));
                println!("{name} in {theme} at {width}");
                let layout = h.probe("launcher-layout-read", json!({}));
                ruycast_native::layout_rules::check(&layout, shown);
                layout["height"].as_f64().unwrap()
            };
            let close = || {
                p(&h, "cancel-editor");
                saved(&h);
            };
            let bottom = || h.probe("command-scroll", json!({"y":2000}));
            show(&h, "formsnippet");
            edit(&h);
            shot("snippet", &["Back", "Name", "Text", "Insert Placeholder", "Link…", "Asks for Name.", "Cancel", "Save"]);
            bottom();
            shot("snippet-bottom", &["Output", "Keyword", "Aliases", "Hotkey", "Save"]);
            h.probe("command-scroll", json!({"y":0}));
            h.probe("snippet-type", json!({"text":" {clipbord}"}));
            shot("snippet-check", &["Did you mean {clipboard}?"]);
            h.probe("snippet-link", json!({"command":"open"}));
            h.probe("snippet-link", json!({"command":"fill","label":"Guide","url":"example"}));
            shot("snippet-link", &["Link text", "Link URL", "Enter an http", "Save Link"]);
            h.probe("snippet-link", json!({"command":"cancel"}));
            field(&h, "keyword", "with space");
            p(&h, "save-editor");
            view(&h, |v| text_contains(v, "Check the marked field"));
            shot("snippet-refused", &["Use 1 to 64 characters", "Not saved."]);
            close();
            show(&h, "formurl");
            edit(&h);
            shot("quicklink", &["Back", "Name", "Website", "Insert Placeholder", "Asks for Query.", "Open with", "Fixture Browser", "Aliases", "Hotkey"]);
            h.probe("app-picker", json!({"command":"open"}));
            shot("quicklink-apps", &["Default app", "Text Editor"]);
            key(&h, 53, 0, "", false);
            field(&h, "aliases", "finder, safari");
            p(&h, "save-editor");
            view(&h, |v| text_contains(v, "Check the marked field"));
            shot("quicklink-refused", &["Duplicate alias", "Not saved."]);
            close();
            show(&h, "formlong");
            edit(&h);
            shot("quicklink-long", &["Back", "Website", "Remove Hotkey", "Save"]);
            bottom();
            p(&h, "record");
            view(&h, |v| v["recording"] == true);
            shot("quicklink-recording", &["Press the keys, or tap a modifier twice. Esc cancels, Delete removes the hotkey."]);
            close();
            show(&h, "formscript");
            edit(&h);
            shot("script", &["Name", "Input prompt", "Advanced", "Save"]);
            h.probe("editor-layout", json!({"advanced":"toggle"}));
            bottom();
            shot("script-advanced", &["Arguments", "Add Argument", "Timeout in seconds"]);
            close();
            show(&h, "documents");
            alias(&h);
            shot("alias", &["Aliases for", "Aliases", "separated by commas", "Cancel", "Save"]);
            p(&h, "cancel-editor");
            saved(&h);
            show(&h, "documents");
            hotkey(&h);
            shot("hotkey", &["Hotkey for", "Press hotkey", "Esc cancels", "Cancel"]);
            key(&h, 46, CMD | OPT, "m", false);
            saved(&h);
            show(&h, "documents");
            hotkey(&h);
            shot("hotkey-set", &["Press hotkey", "Remove Hotkey", "Delete removes the hotkey"]);
            key(&h, 46, CTRL | OPT | SHIFT, "m", false);
            view(&h, |v| text_contains(v, "is used by “formlong"));
            shot("hotkey-taken", &["is used by “formlong", "Not saved.", "Cancel", "Use Here Instead"]);
            // The other hotkey, that this command keeps, is not on screen. A
            // message of two lines stands in the middle of its bar.
            let layout = h.probe("launcher-layout-read", json!({}));
            let parts = layout["parts"].as_array().unwrap();
            assert!(!parts.iter().any(|part| part["name"] == "Remove Hotkey"));
            let message = &parts.iter().find(|part| part["name"].as_str().is_some_and(|name| name.starts_with("Not saved."))).unwrap()["frame"];
            assert!(message[1].as_f64().unwrap() >= 10., "{message}");
            p(&h, "cancel-editor");
            saved(&h);
            show(&h, "formurl");
            edit(&h);
            p(&h, "record");
            view(&h, |v| v["recording"] == true);
            key(&h, 46, CTRL | OPT | SHIFT, "m", false);
            p(&h, "save-editor");
            view(&h, |v| text_contains(v, "is used by “formlong"));
            bottom();
            // Only the narrowest window has no room for the message beside three buttons.
            shot("quicklink-taken", &["is used by “formlong", "Remove Hotkey", "Cancel", "Use Here Instead", "Save"]);
            let layout = h.probe("launcher-layout-read", json!({}));
            let message = layout["parts"].as_array().unwrap().iter().any(|part| part["name"].as_str().is_some_and(|name| name.starts_with("Not saved.")));
            assert_eq!(message, width != "480", "{width}");
            p(&h, "cancel-editor");
            saved(&h);
            show(&h, "documents");
            hotkey(&h);
            h.probe("remove-hotkey", json!({}));
            saved(&h);
            show(&h, "documents");
            hotkey(&h);
            p(&h, "cancel-editor");
            saved(&h);
            show(&h, "formurl");
            action(&h, "Remove");
            let question = shot("remove", &["Remove this command?", "“formurl”", "Undo brings it back", "Cancel", "Remove"]);
            p(&h, "cancel-editor");
            show(&h, "formscript");
            key(&h, 36, 0, "\r", false);
            view(&h, |v| v["runInputInline"] == true);
            key(&h, 36, CMD, "\r", false);
            view(&h, |v| v["formVisible"] == true);
            shot("input", &["Text", "Cancel", "Run"]);
            p(&h, "cancel-editor");
            let mut heights = vec![question];
            for (query, last, name) in [("formone", 0, "Size"), ("formthree", 2, "Colour"), ("formnine", 0, "")] {
                show(&h, query);
                key(&h, 36, 0, "\r", false);
                if !name.is_empty() {
                    // A few values start in the search row.
                    view(&h, |v| v["arguments"]["visible"] == true && v["arguments"]["enabled"] == true);
                    key(&h, 36, CMD, "\r", false);
                }
                view(&h, |v| v["formVisible"] == true && text_contains(v, "Cancel"));
                heights.push(shot(query, &[if name.is_empty() { "Date of arrival" } else { name }, "Cancel", "Run"]));
                if !name.is_empty() {
                    h.probe("template-choice", json!({"command":"open","index":last}));
                    shot(&format!("{query}-choices"), &[if last == 0 { "Large" } else { "Choice 2" }]);
                    key(&h, 53, 0, "", false);
                }
                p(&h, "cancel-editor");
                h.settled(|_| true);
            }
            assert!(heights[0] < heights[2] && heights[1] < heights[2] && heights[2] < heights[3], "a small form gets a small window: {heights:?}");
        }
    }
}
