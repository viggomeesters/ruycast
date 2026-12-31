//! Turns a reply into readable text for a terminal. Scripts never see this.
use super::table::View;
use serde_json::{Map, Value};
use std::io::IsTerminal;

pub struct Style {
    pub width: usize,
    colour: bool,
}
impl Style {
    #[cfg(test)]
    pub fn plain(width: usize) -> Self {
        Self { width, colour: false }
    }
    pub fn terminal() -> Self {
        let mut size: libc::winsize = unsafe { std::mem::zeroed() };
        // SAFETY: TIOCGWINSZ fills the owned winsize or fails.
        let known = unsafe { libc::ioctl(1, libc::TIOCGWINSZ, &mut size) } == 0 && size.ws_col > 0;
        let set = |name: &str| std::env::var_os(name).filter(|value| !value.is_empty());
        Self {
            width: if known { usize::from(size.ws_col).max(40) } else { 100 },
            colour: set("NO_COLOR").is_none() && set("TERM").is_some_and(|term| term != "dumb") && std::io::stdout().is_terminal(),
        }
    }
    pub fn strong(&self, text: &str) -> String {
        if self.colour { format!("\x1b[1m{text}\x1b[0m") } else { text.to_owned() }
    }
}
/// Text for standard output and for standard error.
#[derive(Debug, Default, PartialEq)]
pub struct Text {
    pub out: String,
    pub err: String,
}

pub fn reply(view: View, envelope: &Value, style: &Style) -> Text {
    let mut text = Text::default();
    if envelope["ok"] != true {
        // Some refusals carry their only reason in a warning field.
        let mut reasons = envelope["error"].as_str().into_iter().chain(warnings(envelope));
        text.err = format!("ruycast: {}\n", block(reasons.next().unwrap_or("The command failed.")));
        reasons.for_each(|reason| text.err += &format!("Warning: {}\n", block(reason)));
        streams(envelope, &mut text);
        return text;
    }
    let result = &envelope["result"];
    text.out = match view {
        View::Done(sentence) => {
            let id = result["id"].as_str().or(envelope["id"].as_str());
            id.map_or_else(|| format!("{sentence}\n"), |id| format!("{sentence} ID: {}\n", inline(id)))
        }
        View::Document => {
            // Standard output stays one JSON document that can be saved.
            if let Some(hash) = envelope["sha256"].as_str() {
                text.err = format!("sha256: {}\n", inline(hash));
            }
            format!("{}\n", escaped(&serde_json::to_string_pretty(result).unwrap_or_default()))
        }
        View::Table(wanted) => match result.as_array() {
            Some(rows) => table(wanted, rows, style),
            None => fields(result, 0, style),
        },
        View::Run if envelope["dryRun"] == true => format!("Would run:\n{}", fields(result, 1, style)),
        View::Run => {
            streams(result, &mut text);
            streams(envelope, &mut text);
            if let Some(items) = envelope["choices"]["items"].as_array() {
                text.out += &table(&[("CHOICE", "title"), ("ABOUT", "subtitle"), ("VALUE", "value")], items, style);
            }
            if text.out.is_empty() { "Done.\n".into() } else { std::mem::take(&mut text.out) }
        }
        View::Fields if envelope.get("result").is_none() => {
            let mut rest = envelope.as_object().cloned().unwrap_or_default();
            rest.remove("ok");
            fields(&Value::Object(rest), 0, style)
        }
        View::Status => status(result, style),
        View::Fields => fields(result, 0, style),
    };
    for warning in warnings(envelope) {
        text.err += &format!("Warning: {}\n", block(warning));
    }
    if matches!(view, View::Done(_)) {
        for warning in hotkeys(result) {
            text.err += &format!("Warning: {}\n", block(warning));
        }
    }
    text
}
/// The hotkeys that are off because macOS or another app has them.
fn hotkeys(result: &Value) -> impl Iterator<Item = &str> {
    result["hotkeyWarnings"].as_array().into_iter().flatten().filter_map(Value::as_str)
}
/// Trouble first, as sentences; the plain fields follow without repeating it.
fn status(result: &Value, style: &Style) -> String {
    let text = |value: &Value| value.as_str().map(block).unwrap_or_default();
    let mut lines = vec![];
    for key in ["configError", "clipboardRecovery", "clipboardCleanupError", "fileIndexWarning"] {
        lines.extend(result[key].as_str().map(block));
    }
    for warning in hotkeys(result).map(block) {
        if !lines.contains(&warning) {
            lines.push(warning);
        }
    }
    for name in result["recoveredFiles"].as_array().into_iter().flatten() {
        // A set-aside history is already named by its own sentence.
        if !text(name).is_empty() && !result["clipboardRecovery"].as_str().is_some_and(|said| said.contains(&text(name))) {
            lines.push(format!("Set aside because it was damaged: {}", text(name)));
        }
    }
    for service in result["stoppedServices"].as_array().into_iter().flatten() {
        let name = match service["service"].as_str() {
            Some("autoQuit") => "Auto Quit".into(),
            Some("clipboardCapture") => "Clipboard Capture".into(),
            _ => text(&service["service"]),
        };
        lines.push(format!("{name} stopped at {}: {} Run ruycast services restart.", text(&service["at"]), text(&service["error"])));
    }
    let stability = &result["stability"];
    let restart = &stability["lastUnexpectedRestart"];
    if restart.is_object() {
        lines.push(format!("Last unexpected restart: {} (version {}). {}", text(&restart["at"]), text(&restart["build"]), text(&restart["reason"])));
    }
    let error = &stability["lastInternalError"];
    if error.is_object() {
        lines.push(format!("Last internal error: {} at {}", text(&error["at"]), text(&error["location"])));
    }
    let mut rest = result.clone();
    if let Some(map) = rest.as_object_mut() {
        for key in ["configError", "clipboardRecovery", "clipboardCleanupError", "fileIndexWarning", "hotkeyWarnings", "recoveredFiles", "stoppedServices", "stability"] {
            map.remove(key);
        }
    }
    let mut out: String = lines.iter().map(|line| format!("{line}\n")).collect();
    if !out.is_empty() {
        out.push('\n');
    }
    out + &fields(&rest, 0, style)
}
/// Problems beside the result, such as `storageError` or `usageWarning`.
fn warnings(envelope: &Value) -> impl Iterator<Item = &str> {
    envelope.as_object().into_iter().flatten()
        .filter(|(key, _)| key.ends_with("Error") || key.ends_with("Warning"))
        .filter_map(|(_, value)| value.as_str().filter(|text| !text.is_empty()))
}
fn streams(value: &Value, text: &mut Text) {
    for key in ["stdout", "detail", "stderr"] {
        let stream = if key == "stderr" { &mut text.err } else { &mut text.out };
        if let Some(content) = value[key].as_str().filter(|content| !content.is_empty()) {
            *stream += &block(content);
            if !stream.ends_with('\n') {
                stream.push('\n');
            }
        }
    }
}
fn table(wanted: &[(&str, &str)], items: &[Value], style: &Style) -> String {
    if items.is_empty() {
        return "Nothing found.\n".into();
    }
    let cell = |item: &Value, path: &str| {
        let value = path.split('.').fold(item, |value, key| &value[key]);
        match value.as_f64().filter(|_| path.ends_with("Bytes")) {
            Some(bytes) => format!("{:.0} MB", bytes / 1e6),
            None => scalar(value),
        }
    };
    let mut rows = vec![wanted.iter().map(|(heading, _)| (*heading).to_owned()).collect::<Vec<_>>()];
    rows.extend(items.iter().map(|item| wanted.iter().map(|(_, path)| cell(item, path)).collect()));
    // An ID is only useful whole: other commands take it as an argument.
    let whole = |path: &str| ["id", "value"].contains(&path.rsplit('.').next().unwrap_or(path)) || path.ends_with("ID");
    let whole = wanted.iter().map(|(_, path)| whole(path)).collect::<Vec<_>>();
    let mut lines = columns(&rows, style.width, &whole).into_iter();
    let heading = lines.next().map(|line| style.strong(&line)).unwrap_or_default();
    std::iter::once(heading).chain(lines).map(|line| line + "\n").collect()
}
fn fields(value: &Value, depth: usize, style: &Style) -> String {
    let margin = "  ".repeat(depth);
    let Value::Object(map) = value else {
        return match value {
            Value::Array(items) if items.is_empty() => format!("{margin}Nothing found.\n"),
            Value::Array(items) => items.iter().map(|item| match item {
                Value::Object(_) => format!("{}\n", fields(item, depth, style)),
                _ => format!("{margin}{}\n", scalar(item)),
            }).collect(),
            _ => format!("{margin}{}\n", block(&plain(value))),
        };
    };
    if map.is_empty() {
        return format!("{margin}Nothing yet.\n");
    }
    // Simple values first, so the groups below them stay together.
    let simple = |value: &Value| match value {
        Value::Object(map) => map.is_empty(),
        Value::Array(items) => !items.iter().any(|item| item.is_object() || item.is_array()),
        Value::String(text) => !text.trim_end().contains('\n'),
        _ => true,
    };
    let width = map.iter().filter(|(_, value)| simple(value)).map(|(key, _)| cells(key)).max().unwrap_or(0);
    let mut out = String::new();
    for (key, value) in map.iter().filter(|(_, value)| simple(value)) {
        let key = inline(key);
        out += &format!("{margin}{key}{}  {}\n", " ".repeat(width.saturating_sub(cells(&key))), scalar(value));
    }
    for (key, value) in map.iter().filter(|(_, value)| !simple(value)) {
        out += &format!("{margin}{}\n", style.strong(&inline(key)));
        out += &match value {
            Value::String(text) => block(text).lines().map(|line| format!("{margin}  {line}\n")).collect(),
            _ => list(value, depth + 1, style),
        };
    }
    out
}
fn list(value: &Value, depth: usize, style: &Style) -> String {
    let flat = |item: &Value| item.as_object().is_some_and(|map: &Map<String, Value>| map.values().all(|value| !value.is_object() && !value.is_array()));
    match value.as_array() {
        Some(items) if items.iter().all(flat) => {
            let mut keys: Vec<&str> = vec![];
            for key in items.iter().filter_map(Value::as_object).flat_map(Map::keys) {
                if !keys.contains(&key.as_str()) {
                    keys.push(key);
                }
            }
            let wanted = keys.iter().map(|key| (*key, *key)).collect::<Vec<_>>();
            let narrow = Style { width: style.width.saturating_sub(2 * depth), colour: style.colour };
            table(&wanted, items, &narrow).lines().map(|line| format!("{}{line}\n", "  ".repeat(depth))).collect()
        }
        _ => fields(value, depth, style),
    }
}
/// Aligns columns. When a row is wider than `width`, the longest columns are
/// cut first; columns marked `whole` never are, even if the row then wraps.
pub fn columns(rows: &[Vec<String>], width: usize, whole: &[bool]) -> Vec<String> {
    const GAP: usize = 2;
    const LEAST: usize = 5;
    let count = rows.iter().map(Vec::len).max().unwrap_or(0);
    let mut widths = (0..count)
        .map(|column| rows.iter().filter_map(|row| row.get(column)).map(|cell| cells(cell)).max().unwrap_or(0))
        .collect::<Vec<_>>();
    let available = width.saturating_sub(GAP * count.saturating_sub(1));
    if widths.iter().sum::<usize>() > available {
        let (kept, mut open): (Vec<_>, Vec<_>) = (0..count).partition(|column| whole.get(*column) == Some(&true));
        let mut left = available.saturating_sub(kept.iter().map(|column| widths[*column]).sum());
        while !open.is_empty() {
            let share = left / open.len();
            let (short, long): (Vec<_>, Vec<_>) = open.iter().partition(|column| widths[**column] <= share);
            if short.is_empty() {
                long.iter().for_each(|column| widths[*column] = share.max(LEAST).min(widths[*column]));
                break;
            }
            left -= short.iter().map(|column| widths[*column]).sum::<usize>();
            open = long;
        }
    }
    rows.iter().map(|row| {
        let mut line = String::new();
        for (column, cell) in row.iter().enumerate() {
            let cell = cut(cell, widths[column]);
            line += &cell;
            if column + 1 < row.len() {
                line += &" ".repeat(widths[column].saturating_sub(cells(&cell)) + GAP);
            }
        }
        line.trim_end().to_owned()
    }).collect()
}
fn cut(text: &str, width: usize) -> String {
    if cells(text) <= width {
        return text.to_owned();
    }
    let (mut out, mut used) = (String::new(), 0);
    for letter in text.chars() {
        used += cell(letter);
        if used >= width {
            break;
        }
        out.push(letter);
    }
    out + "…"
}
fn cells(text: &str) -> usize {
    text.chars().map(cell).sum()
}
/// Terminal cells of a character: none for combining marks, two for wide ones.
fn cell(letter: char) -> usize {
    match letter as u32 {
        0x300..=0x36f | 0x200b..=0x200f | 0xfe00..=0xfe0f => 0,
        0x1100..=0x115f | 0x2e80..=0xa4cf | 0xac00..=0xd7a3 | 0xf900..=0xfaff | 0xfe30..=0xfe6f
        | 0xff00..=0xff60 | 0x1f300..=0x1f64f | 0x1f680..=0x1f6ff | 0x1f900..=0x1faff | 0x20000..=0x3fffd => 2,
        _ => 1,
    }
}
fn plain(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}
fn scalar(value: &Value) -> String {
    match value {
        Value::Null => "-".into(),
        Value::Bool(yes) => if *yes { "yes" } else { "no" }.into(),
        Value::Number(number) if number.is_f64() => {
            let rounded = format!("{:.2}", number.as_f64().unwrap_or_default());
            rounded.trim_end_matches('0').trim_end_matches('.').to_owned()
        }
        Value::Array(items) if items.is_empty() => "-".into(),
        Value::Object(map) if map.is_empty() => "-".into(),
        Value::Array(items) => items.iter().map(scalar).collect::<Vec<_>>().join(", "),
        other => inline(&plain(other)),
    }
}
/// Titles, clips and script output come from elsewhere: they must not be able
/// to send the terminal control codes or hide text with direction marks.
fn harmless(letter: &char) -> bool {
    !letter.is_control() && !matches!(letter, '\u{61c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}
/// The same guard for a JSON document, without losing a character: outside its
/// strings JSON holds no such character, so each becomes a string escape.
fn escaped(document: &str) -> String {
    document.chars().fold(String::with_capacity(document.len()), |mut out, letter| {
        if letter == '\n' || harmless(&letter) { out.push(letter) } else { out += &format!("\\u{:04x}", letter as u32) }
        out
    })
}
fn inline(text: &str) -> String {
    text.chars().map(|letter| if letter.is_whitespace() { ' ' } else { letter }).filter(harmless).collect()
}
fn block(text: &str) -> String {
    text.chars().filter(|letter| matches!(letter, '\n' | '\t') || harmless(letter)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    const ROWS: View = View::Table(&[("ID", "id"), ("TITLE", "title")]);
    fn out(view: View, value: Value) -> String {
        reply(view, &value, &Style::plain(40)).out
    }
    #[test]
    fn tables_align_and_stay_within_the_terminal() {
        let text = out(ROWS, json!({"ok":true,"result":[{"id":"a","title":"日本"},{"id":"longer","title":"x".repeat(200)},{"id":"b"}]}));
        let lines = text.lines().collect::<Vec<_>>();
        assert_eq!(lines[0], "ID      TITLE");
        assert_eq!(lines[1], "a       日本");
        assert!(lines[2].ends_with('…') && lines.iter().all(|line| cells(line) <= 40), "{text}");
        assert_eq!(lines[3], "b       -");
        assert_eq!(out(ROWS, json!({"ok":true,"result":[]})), "Nothing found.\n");
    }
    #[test]
    fn untrusted_text_cannot_control_the_terminal() {
        let evil = "a\u{1b}]0;x\u{7}\u{202e}b\nc";
        assert_eq!(out(ROWS, json!({"ok":true,"result":[{"id":evil,"title":"t"}]})).lines().nth(1), Some("a]0;xb c  t"));
        assert_eq!(out(View::Run, json!({"ok":true,"result":{"stdout":evil}})), "a]0;xb\nc\n");
    }
    #[test]
    fn documents_escape_control_and_direction_characters_and_keep_the_hash_apart() {
        let value = json!({"text":"a\u{9b}31m\u{7f}\u{202e}\u{200f}b\u{1b}\nc","é":1});
        let text = reply(View::Document, &json!({"ok":true,"result":value,"sha256":"abc"}), &Style::plain(40));
        assert!(text.out.contains(r"a\u009b31m\u007f\u202e\u200fb\u001b\nc"), "{}", text.out);
        assert_eq!(serde_json::from_str::<Value>(&text.out).unwrap(), value);
        assert_eq!(text.err, "sha256: abc\n");
    }
    #[test]
    fn ids_stay_whole_when_a_table_is_too_wide() {
        let id = "12345678-1234-1234-1234-123456789abc";
        let long = "word ".repeat(60);
        let rows = json!({"ok":true,"result":[{"id":id,"date":"2026-12-23T10:00:00.123Z","text":long,"command":{"id":id}}]});
        let view = View::Table(&[("TEXT", "text"), ("DATE", "date"), ("ID", "id")]);
        for (width, fits) in [(80, true), (40, false)] {
            let out = reply(view, &rows, &Style::plain(width)).out;
            let row = out.lines().nth(1).unwrap();
            assert!(row.contains(id) && row.contains('…'), "{out}");
            assert_eq!(cells(row) <= width, fits, "{out}");
        }
    }
    #[test]
    fn fields_show_nested_groups_lists_and_long_text() {
        let text = out(View::Fields, json!({"ok":true,"result":{
            "group":{"count":2},"list":["a","b"],"none":null,"on":true,"text":"one\ntwo","rows":[{"id":"x","n":1.5}]}}));
        assert_eq!(text, "list  a, b\nnone  -\non    yes\ngroup\n  count  2\nrows\n  id  n\n  x   1.5\ntext\n  one\n  two\n");
        assert_eq!(out(View::Fields, json!({"ok":true,"result":"/a path"})), "/a path\n");
        assert_eq!(out(View::Fields, json!({"ok":true,"bindings":1})), "bindings  1\n");
    }
    #[test]
    fn status_says_what_needs_attention_before_the_fields() {
        let value = json!({"ok":true,"result":{"version":"1.0.0","configError":null,"clipboardRecovery":"Kept as clipboard.damaged-1.json.","fileIndexWarning":"Spotlight stands still.",
            "recoveredFiles":["clipboard.damaged-1.json","usage.damaged-1.json"],
            "stoppedServices":[{"service":"autoQuit","error":"Internal error.","at":"T1"}],
            "stability":{"lastUnexpectedRestart":{"at":"T2","build":"0.9.0","reason":"Internal error at a.rs:7"},"lastInternalError":null}}});
        assert_eq!(out(View::Status, value), "Kept as clipboard.damaged-1.json.\nSpotlight stands still.\nSet aside because it was damaged: usage.damaged-1.json\nAuto Quit stopped at T1: Internal error. Run ruycast services restart.\nLast unexpected restart: T2 (version 0.9.0). Internal error at a.rs:7\n\nversion  1.0.0\n");
        assert_eq!(out(View::Status, json!({"ok":true,"result":{"version":"1.0.0","configError":"⌘ J is off.","hotkeyWarnings":["⌘ J is off.","⌘ K is off."]}})), "⌘ J is off.\n⌘ K is off.\n\nversion  1.0.0\n");
        assert_eq!(out(View::Status, json!({"ok":true,"result":{"version":"1.0.0","stability":{"lastUnexpectedRestart":null}}})), "version  1.0.0\n");
    }
    #[test]
    fn errors_and_warnings_go_to_standard_error() {
        let failed = reply(View::Run, &json!({"ok":false,"error":"No.","stdout":"partial"}), &Style::plain(40));
        assert_eq!((failed.out.as_str(), failed.err.as_str()), ("partial\n", "ruycast: No.\n"));
        let unsaved = reply(View::Done("Cleared."), &json!({"ok":false,"storageError":"Disk is full.","usageWarning":"Not counted."}), &Style::plain(40));
        assert_eq!((unsaved.out.as_str(), unsaved.err.as_str()), ("", "ruycast: Disk is full.\nWarning: Not counted.\n"));
        let warned = reply(View::Done("Saved."), &json!({"ok":true,"storageError":"Disk is full."}), &Style::plain(40));
        assert_eq!((warned.out.as_str(), warned.err.as_str()), ("Saved.\n", "Warning: Disk is full.\n"));
        let off = reply(View::Done("Configuration reloaded."), &json!({"ok":true,"result":{"commands":3,"hotkeyWarnings":["⌘ J is off."]}}), &Style::plain(40));
        assert_eq!((off.out.as_str(), off.err.as_str()), ("Configuration reloaded.\n", "Warning: ⌘ J is off.\n"));
    }
}
