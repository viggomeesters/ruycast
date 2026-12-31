//! Grammar of the `{…}` placeholders shared by snippets, quicklinks and
//! script arguments. Pure text: no clipboard, clock or selection access.
use crate::Command;
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::Rc,
};

/// Applied from left to right: `{clipboard | trim | uppercase}`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Modifier {
    Uppercase,
    Lowercase,
    Trim,
    PercentEncode,
    /// A quoted JSON string.
    Json,
    /// Leaves the value as it is in a URL.
    Raw,
}
impl Modifier {
    fn parse(name: &str) -> Option<Self> {
        Some(match name {
            "uppercase" => Self::Uppercase,
            "lowercase" => Self::Lowercase,
            "trim" => Self::Trim,
            "percent-encode" => Self::PercentEncode,
            "json" | "json-stringify" => Self::Json,
            "raw" => Self::Raw,
            _ => return None,
        })
    }
}
/// Separates `body | modifier | modifier`. When any part is not a modifier the
/// whole text is the body, so an older field name with a `|` keeps its meaning.
pub fn modifiers(token: &str) -> (&str, Vec<Modifier>) {
    let mut quoted = false;
    let mut parts = token.split(|c| {
        quoted ^= c == '"';
        c == '|' && !quoted
    });
    let body = parts.next().unwrap_or(token);
    match parts.map(|part| Modifier::parse(part.trim())).collect::<Option<Vec<_>>>() {
        Some(modifiers) if !modifiers.is_empty() => (body.trim(), modifiers),
        _ => (token, vec![]),
    }
}
pub fn apply(mut text: String, modifiers: &[Modifier]) -> String {
    for modifier in modifiers {
        text = match modifier {
            Modifier::Uppercase => text.to_uppercase(),
            Modifier::Lowercase => text.to_lowercase(),
            Modifier::Trim => text.trim().to_owned(),
            Modifier::PercentEncode => percent_encode(&text, |_| false),
            Modifier::Json => serde_json::Value::from(text).to_string(),
            Modifier::Raw => text,
        };
    }
    text
}
fn percent_encode(text: &str, keep: impl Fn(u8) -> bool) -> String {
    let mut output = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || keep(byte) {
            output.push(byte.into());
        } else {
            output.push_str(&format!("%{byte:02X}"));
        }
    }
    output
}
/// Default encoding of clipboard and selected text in a URL. In the query part
/// it is one value, encoded like typed text. Before that, characters that are
/// valid in a URL stay, so `https://web.archive.org/web/{clipboard}` works with
/// a whole address and `https://github.com/{clipboard}` with `owner/name`.
/// `raw` and `percent-encode` replace this default.
pub fn encode_for_url(text: String, modifiers: &[Modifier], before: &str) -> String {
    if modifiers.iter().any(|m| matches!(m, Modifier::Raw | Modifier::PercentEncode)) {
        return text;
    }
    in_url(if before.contains(['?', '#']) { &text } else { text.trim() }, before)
}
/// A finished address with only its invalid characters encoded. macOS encodes
/// a whole address again, `%20` included, as soon as one character is invalid,
/// so `https://example.com/café?q=a%20b` would search for `a%20b`.
pub fn valid_url(url: &str) -> String {
    let start = url.find(':').map_or(0, |at| at + 1);
    // macOS translates a host name such as münchen.de itself.
    let start = match url[start..].strip_prefix("//") {
        Some(rest) => start + 2 + rest.find(['/', '?', '#']).unwrap_or(rest.len()),
        None => start,
    };
    let rest = &url[start..];
    let mut output = url[..start].to_owned();
    let mut fragment = false;
    for (at, byte) in rest.bytes().enumerate() {
        let valid = match byte {
            b'%' => rest.as_bytes().get(at + 1..at + 3).is_some_and(|hex| hex.iter().all(u8::is_ascii_hexdigit)),
            b'#' => !std::mem::replace(&mut fragment, true),
            _ => byte.is_ascii_alphanumeric() || b"-._~:/?@!$&'()*+,;=".contains(&byte),
        };
        if valid {
            output.push(byte.into());
        } else {
            output.push_str(&format!("%{byte:02X}"));
        }
    }
    output
}
fn in_url(text: &str, before: &str) -> String {
    let query = before.contains(['?', '#']);
    percent_encode(text, |byte| !query && b"-._~:/?#[]@!$&'()*+,;=%".contains(&byte))
}

/// `name="value"` or `name=value`, as a whole word.
pub(crate) fn attribute<'a>(name: &str, body: &'a str) -> Option<(&'a str, std::ops::Range<usize>)> {
    let mut quoted = false;
    let mut start = true;
    for (at, c) in body.char_indices() {
        if start && !quoted {
            if let Some(rest) = body[at..].strip_prefix(name).and_then(|rest| rest.strip_prefix('=')) {
                let value = body.len() - rest.len();
                let (text, end) = if let Some(rest) = rest.strip_prefix('"') {
                    let length = rest.find('"')?;
                    (&rest[..length], value + length + 2)
                } else {
                    let length = rest.find(char::is_whitespace).unwrap_or(rest.len());
                    (&rest[..length], value + length)
                };
                return Some((text, at..end));
            }
        }
        quoted ^= c == '"';
        start = c.is_whitespace();
    }
    None
}

/// How a value for `{argument name="…"}` is asked for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Traits {
    /// `type="password"`: never shown, remembered or logged. A type that is
    /// not known is hidden too: it can be a slip of the finger in that word.
    pub secret: bool,
    /// `optional`: may stay empty.
    pub optional: bool,
    /// `remember`: starts with the last value.
    pub remember: bool,
}
/// Nothing for a field with a plain name, such as `{optional extra}`.
pub fn traits(body: &str) -> Traits {
    if !body.starts_with("argument ") {
        return Traits::default();
    }
    let secret = attribute("type", body).is_some_and(|(kind, _)| kind != "text");
    let on = |name: &str| word(name, body) || attribute(name, body).is_some_and(|(value, _)| value == "true");
    Traits { secret, optional: on("optional"), remember: !secret && on("remember") }
}
/// Whether a password also asks for something that only fits text to read.
pub fn overloaded_password(body: &str) -> bool {
    let set = |name: &str| attribute(name, body).is_some();
    traits(body).secret && (word("remember", body) || ["remember", "default", "options"].into_iter().any(set))
}
/// Whether this argument of a script is text that Ruycast reads when it
/// starts. Only a whole argument counts; other braces belong to the script.
pub fn is_read(argument: &str) -> bool {
    let whole = spans(argument).next().filter(|span| *span == (0..argument.len()));
    whole.is_some_and(|span| {
        let (body, _) = modifiers(&argument[1..span.end - 1]);
        body == "selection" || clipboard(body).is_some() || snippet(body).is_some_and(|name| !name.trim().is_empty())
    })
}
/// `argument name="…"`: asks for a value with this name. In the arguments of a
/// script nothing else in braces does.
pub fn is_argument(body: &str) -> bool {
    body.starts_with("argument ") && attribute("name", body).is_some_and(|(name, _)| !name.trim().is_empty())
}
/// `name` as a word of its own, outside quotes.
fn word(name: &str, body: &str) -> bool {
    body.split('"').step_by(2).any(|part| part.split_whitespace().any(|found| found == name))
}

/// How far back in clipboard history: 0 for `{clipboard}`, 1 for
/// `{clipboard offset=1}`, the text copied before the current one.
pub fn clipboard(body: &str) -> Option<usize> {
    if body == "clipboard" {
        return Some(0);
    }
    let (value, range) = attribute("offset", body)?;
    let alone = body[..range.start].trim() == "clipboard" && body[range.end..].trim().is_empty();
    alone.then(|| value.parse().ok().filter(|n| *n < 1000)).flatten()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DateUnit {
    Minute,
    Hour,
    Day,
    Week,
    Month,
    Year,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Date<'a> {
    /// `date`, `time`, `datetime` or `day`.
    pub style: &'a str,
    pub format: Option<&'a str>,
    /// Applied in order. Months and years keep the day of the month and end
    /// on the last day of a shorter month.
    pub offset: Vec<(i32, DateUnit)>,
}
/// `{date +3d}`, `{time -30m}` or `{date offset="-1M" format="MMMM"}`. Nothing
/// for other text after the name, such as a field called `time zone`.
pub fn date(body: &str) -> Option<Result<Date<'_>, String>> {
    let (style, _) = body.split_once(' ')?;
    if !["date", "time", "datetime", "day"].contains(&style) {
        return None;
    }
    let format = attribute("format", body);
    let named = attribute("offset", body);
    let mut rest = body.to_owned();
    let mut ranges: Vec<_> = [&format, &named].into_iter().flatten().map(|(_, range)| range.clone()).collect();
    ranges.sort_by_key(|range| std::cmp::Reverse(range.start));
    for range in ranges {
        rest.replace_range(range, "");
    }
    let rest = rest[style.len()..].trim().to_owned();
    if !rest.is_empty() && !rest.starts_with(['+', '-']) {
        return None;
    }
    if rest.is_empty() && format.is_none() && named.is_none() {
        return None;
    }
    let text = format!("{rest} {}", named.map_or("", |(text, _)| text));
    Some(match offset(&text) {
        Some(offset) => Ok(Date { style, format: format.map(|(text, _)| text), offset }),
        None => Err(format!("Unknown offset in {{{body}}}. Use for example +3d, -1w, +1M or +1y.")),
    })
}
/// `+3d -1M`: minutes `m`, hours `h`, days `d`, weeks `w`, months `M`, years `y`.
fn offset(text: &str) -> Option<Vec<(i32, DateUnit)>> {
    let mut steps = vec![];
    let mut rest = text.trim();
    while !rest.is_empty() {
        let sign = match rest.as_bytes()[0] {
            b'+' => 1,
            b'-' => -1,
            _ => return None,
        };
        let digits = rest[1..].bytes().take_while(u8::is_ascii_digit).count();
        let count: i32 = rest[1..1 + digits].parse().ok().filter(|n| *n < 100_000)?;
        let mut tail = rest[1 + digits..].chars();
        let unit = match tail.next()? {
            'm' => DateUnit::Minute,
            'h' => DateUnit::Hour,
            'd' => DateUnit::Day,
            'w' => DateUnit::Week,
            'M' => DateUnit::Month,
            'y' => DateUnit::Year,
            _ => return None,
        };
        steps.push((sign * count, unit));
        rest = tail.as_str().trim_start();
    }
    Some(steps)
}

/// The `{…}` spans of a template: not empty and not nested.
pub fn spans(source: &str) -> impl Iterator<Item = std::ops::Range<usize>> + '_ {
    let mut open = None;
    source.bytes().enumerate().filter_map(move |(at, byte)| {
        match byte {
            b'{' => open = Some(at),
            b'}' => return open.take().filter(|start| at > start + 1).map(|start| start..at + 1),
            _ => {}
        }
        None
    })
}

/// Whether the text of a template takes in what was copied or selected.
pub fn reads_private(source: &str) -> bool {
    source.contains("{clipboard}") || spans(source).any(|span| {
        let (body, _) = modifiers(&source[span.start + 1..span.end - 1]);
        body == "selection" || clipboard(body).is_some()
    })
}
/// Whether it asks for a password that may not stay empty. One value can be
/// used in several places; what any of them says about it counts.
pub fn needs_password(source: &str) -> bool {
    let mut fields: HashMap<&str, Traits> = HashMap::new();
    for span in spans(source) {
        let (body, _) = modifiers(&source[span.start + 1..span.end - 1]);
        let traits = traits(body);
        let name = attribute("name", body).map_or(body, |(name, _)| name);
        let field = fields.entry(name).or_default();
        field.secret |= traits.secret;
        field.optional |= traits.optional;
    }
    fields.values().any(|field| field.secret && !field.optional)
}

const MAX_DEPTH: usize = 8;
const MAX_NESTED_BYTES: usize = 1 << 20;
/// Text built for one configuration, over all snippets together.
const MAX_TOTAL_BYTES: usize = 32 << 20;
/// Name in `{snippet name="…"}`.
pub fn snippet(body: &str) -> Option<&str> {
    body.strip_prefix("snippet ")?;
    attribute("name", body).map(|(name, _)| name)
}
fn has_nested(command: &Command) -> bool {
    matches!(command.kind.as_str(), "snippet" | "url") && command.target.contains("{snippet ")
}
/// Puts the text of `{snippet name="…"}` in place, also inside other snippets.
/// A snippet is found by title, keyword, alias or ID. Its own placeholders
/// then work as if they were typed here. In a URL its other text is encoded
/// for its place, like copied text.
pub fn nested(command: &Command, commands: &[Command]) -> Result<Command, String> {
    if !has_nested(command) {
        return Ok(command.clone());
    }
    Nested::new(commands).expand(command)
}

/// One set of commands, in which every snippet is expanded at most once.
pub struct Nested<'a> {
    commands: &'a [Command],
    names: std::cell::OnceCell<HashMap<String, usize>>,
    done: RefCell<HashMap<usize, Option<Text>>>,
    total: Cell<usize>,
}
/// Expanded text and how many levels it holds, or why it cannot be expanded.
type Text = Result<(Rc<str>, usize), String>;

impl<'a> Nested<'a> {
    pub fn new(commands: &'a [Command]) -> Self {
        Self { commands, names: Default::default(), done: Default::default(), total: Cell::new(0) }
    }
    fn find(&self, name: &str) -> Option<usize> {
        let names = self.names.get_or_init(|| {
            let mut names = HashMap::new();
            for (index, c) in self.commands.iter().enumerate().filter(|(_, c)| c.kind == "snippet" && c.enabled != Some(false)) {
                for name in [&c.title, &c.id].into_iter().chain(&c.keyword).chain(&c.aliases) {
                    names.entry(name.to_lowercase()).or_insert(index);
                }
            }
            names
        });
        names.get(&name.trim().to_lowercase()).copied()
    }
    pub fn expand(&self, command: &Command) -> Result<Command, String> {
        let mut expanded = command.clone();
        if has_nested(command) {
            // The command itself counts as open: a snippet that leads back to it is a loop.
            let own = self.commands.iter().position(|c| c.id == command.id).filter(|_| command.kind == "snippet");
            if let Some(own) = own {
                self.done.borrow_mut().entry(own).or_insert(None);
            }
            let result = self.build(&command.target, command.kind == "url");
            if let Some(own) = own.filter(|own| self.done.borrow().get(own) == Some(&None)) {
                self.done.borrow_mut().insert(own, Some(result.clone().map(|(text, depth)| (text.into(), depth))));
            }
            expanded.target = result?.0;
        }
        Ok(expanded)
    }
    fn text(&self, index: usize, name: &str) -> Text {
        match self.done.borrow().get(&index) {
            Some(Some(done)) => return done.clone(),
            Some(None) => return Err(format!("Snippet “{name}” contains itself.")),
            None => {}
        }
        self.done.borrow_mut().insert(index, None);
        let done = self.build(&self.commands[index].target, false).map(|(text, depth)| (Rc::from(text), depth));
        self.done.borrow_mut().insert(index, Some(done.clone()));
        done
    }
    fn build(&self, source: &str, url: bool) -> Result<(String, usize), String> {
        // Each level in progress is an open entry. Stop a very long chain before
        // the stack ends; the real limit is counted on the way back.
        let open = self.done.borrow().values().filter(|done| done.is_none()).count();
        if open > 8 * MAX_DEPTH {
            return Err(TOO_DEEP.into());
        }
        let mut output = String::new();
        let (mut at, mut depth) = (0, 0);
        for span in spans(source) {
            let (body, modifiers) = modifiers(&source[span.start + 1..span.end - 1]);
            let Some(name) = snippet(body) else { continue };
            if modifiers.iter().any(|m| *m != Modifier::Raw) {
                return Err("Only raw can be used with a nested snippet.".into());
            }
            let index = self.find(name).ok_or_else(|| format!("Snippet “{name}” was not found."))?;
            let (text, levels) = self.text(index, name)?;
            depth = depth.max(levels + 1);
            if depth > MAX_DEPTH {
                return Err(TOO_DEEP.into());
            }
            output.push_str(&source[at..span.start]);
            if url && modifiers.is_empty() {
                push_encoded(&mut output, &text);
            } else {
                output.push_str(&text);
            }
            at = span.end;
            if output.len() > MAX_NESTED_BYTES {
                return Err("The nested snippets are too long together.".into());
            }
        }
        output.push_str(&source[at..]);
        if depth > 0 {
            self.total.set(self.total.get() + output.len());
            if self.total.get() > MAX_TOTAL_BYTES {
                return Err("All nested snippets together are too long.".into());
            }
        }
        Ok((output, depth))
    }
}
const TOO_DEEP: &str = "Snippets are nested more than 8 levels deep.";
/// Adds snippet text to a URL. Its placeholders stay; they encode their value.
fn push_encoded(output: &mut String, text: &str) {
    let mut at = 0;
    for span in spans(text).chain(std::iter::once(text.len()..text.len())) {
        let encoded = in_url(&text[at..span.start], output);
        output.push_str(&encoded);
        output.push_str(&text[span.clone()]);
        at = span.end;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_password_in_several_places_is_one_question() {
        for (source, asks) in [
            (r#"{argument name="K" type="password"}"#, true),
            (r#"{argument name="K" type="password" optional}"#, false),
            (r#"{argument name="K" type="password"}{argument name="K" optional}"#, false),
            (r#"{argument name="K"} {argument name="K" type="password"}"#, true),
            (r#"{argument name="K" type="password"}{argument name="L" optional}"#, true),
            (r#"{argument type="password"}{argument optional}"#, true),
            ("{query}{date}", false),
        ] {
            assert_eq!(needs_password(source), asks, "{source}");
        }
    }
    #[test]
    fn an_argument_says_how_it_is_asked_for() {
        let secret = Traits { secret: true, ..Default::default() };
        assert_eq!(traits(r#"argument name="Token" type="password""#), secret);
        assert_eq!(traits(r#"argument name="Token" type="password" remember"#), secret, "a password is never remembered");
        assert_eq!(traits(r#"argument name="Token" type="pasword""#), secret);
        assert_eq!(traits(r#"argument name="Name" type="text""#), Traits::default());
        assert_eq!(traits(r#"argument remember name="Project" optional=true"#), Traits { optional: true, remember: true, secret: false });
        assert_eq!(traits(r#"argument name="is optional" default="remember me""#), Traits::default());
        assert_eq!(traits("optional extra"), Traits::default());
    }
    #[test]
    fn modifiers_chain_and_leave_other_field_names_alone() {
        let run = |token: &str, value: &str| {
            let (body, modifiers) = modifiers(token);
            (body.to_owned(), apply(value.into(), &modifiers))
        };
        assert_eq!(run("clipboard | trim | uppercase", " straße "), ("clipboard".into(), "STRASSE".into()));
        assert_eq!(run("Name|lowercase", "ÀB"), ("Name".into(), "àb".into()));
        assert_eq!(run("query | percent-encode", "a b/é"), ("query".into(), "a%20b%2F%C3%A9".into()));
        assert_eq!(run("clipboard | json", "say \"hi\"\n"), ("clipboard".into(), "\"say \\\"hi\\\"\\n\"".into()));
        for legacy in ["Yes|No", "argument name=\"a|trim\" options=\"x|y\"", "clipboard | shout"] {
            assert_eq!(run(legacy, " A "), (legacy.into(), " A ".into()));
        }
    }
    #[test]
    fn an_address_is_completed_without_encoding_twice() {
        for (raw, expected) in [
            ("https://example.com/café?q=a%20b", "https://example.com/caf%C3%A9?q=a%20b"),
            ("https://example.com/?a[]=1&b=100%&c={x}#one#two", "https://example.com/?a%5B%5D=1&b=100%25&c=%7Bx%7D#one%23two"),
            ("http://[::1]:80/a b", "http://[::1]:80/a%20b"),
            ("https://münchen.de", "https://münchen.de"),
            ("mailto:a@example.com?subject=één", "mailto:a@example.com?subject=%C3%A9%C3%A9n"),
            ("obsidian://open?vault=a%2Fb&file=c d", "obsidian://open?vault=a%2Fb&file=c%20d"),
            ("https://example.com/a%", "https://example.com/a%25"),
        ] {
            assert_eq!(valid_url(raw), expected);
            assert_eq!(valid_url(expected), expected);
        }
    }
    #[test]
    fn clipboard_text_in_a_url_is_encoded_unless_an_address_stands_in_its_path() {
        let encode = |text: &str, modifiers: &[Modifier], before: &str| encode_for_url(text.into(), modifiers, before);
        let address = "https://example.com/a b?x=1&y=2";
        assert_eq!(encode(address, &[], "https://web.archive.org/web/"), "https://example.com/a%20b?x=1&y=2");
        assert_eq!(encode("owner/name\n", &[], "https://github.com/"), "owner/name");
        assert_eq!(encode("a&b #1", &[], "https://example.com/?q="), "a%26b%20%231");
        assert_eq!(encode("a&b", &[Modifier::Raw], "https://example.com/?"), "a&b");
        // Already encoded by the modifier: not a second time.
        assert_eq!(encode("a%20b", &[Modifier::PercentEncode], "https://example.com/?q="), "a%20b");
    }
    #[test]
    fn dates_take_short_and_named_offsets_but_not_field_names() {
        let parsed = |body| date(body).unwrap().unwrap();
        assert_eq!(parsed("date +3d"), Date { style: "date", format: None, offset: vec![(3, DateUnit::Day)] });
        assert_eq!(parsed("time -90m").offset, [(-90, DateUnit::Minute)]);
        assert_eq!(parsed("day +1M -2d").offset, [(1, DateUnit::Month), (-2, DateUnit::Day)]);
        let named = parsed("date format=\"MMMM yyyy\" offset=\"-1y\"");
        assert_eq!((named.format, named.offset), (Some("MMMM yyyy"), vec![(-1, DateUnit::Year)]));
        for field in ["time zone", "day of week", "date of birth", "date", "date ", "datetime:HH:mm", "dates +1d"] {
            assert!(date(field).is_none(), "{field}");
        }
        for wrong in ["date +3x", "date +d", "date offset=\"3d\"", "date +999999d"] {
            assert!(date(wrong).unwrap().is_err(), "{wrong}");
        }
    }
    #[test]
    fn older_clipboard_items_are_numbered_from_the_current_one() {
        assert_eq!(clipboard("clipboard"), Some(0));
        assert_eq!(clipboard("clipboard offset=2"), Some(2));
        assert_eq!(clipboard("clipboard offset=\"1\""), Some(1));
        for other in ["clipboard offset=x", "clipboards", "clipboard note", "my clipboard offset=1"] {
            assert_eq!(clipboard(other), None, "{other}");
        }
    }
    #[test]
    fn nested_snippets_expand_and_refuse_cycles_depth_and_unknown_names() {
        let command = |id: &str, target: &str| -> Command {
            serde_json::from_value(serde_json::json!({"id":id,"title":format!("Title {id}"),"kind":"snippet","target":target,"keyword":format!(";{id}")})).unwrap()
        };
        let mut commands = vec![
            command("sign", "Regards,\n{snippet name=;name}"),
            command("name", "Sam {date}"),
            command("loop", "{snippet name=\"loop2\"}"),
            command("loop2", "{snippet name=\"Title loop\"}"),
        ];
        let run = |target: &str, commands: &[Command]| nested(&command("outer", target), commands).map(|c| c.target);
        assert_eq!(run("Hi {x}\n{snippet name=\"title sign\"}!", &commands).unwrap(), "Hi {x}\nRegards,\nSam {date}!");
        assert_eq!(run("{snippet name=name}{snippet name=name}", &commands).unwrap(), "Sam {date}Sam {date}");
        assert!(run("{snippet name=\"loop\"}", &commands).unwrap_err().contains("contains itself"));
        assert!(run("{snippet name=\"other\"}", &commands).unwrap_err().contains("“other” was not found"));
        commands.push(command("words", "a&b c{date}é"));
        // In a link the text is encoded for its place; placeholders stay.
        let link = |target: &str| {
            let link = Command { kind: "url".into(), ..command("link", target) };
            nested(&link, &commands).unwrap().target
        };
        assert_eq!(link("https://example.com/?q={snippet name=words}"), "https://example.com/?q=a%26b%20c{date}%C3%A9");
        assert_eq!(link("https://example.com/{snippet name=words}/x"), "https://example.com/a&b%20c{date}%C3%A9/x");
        assert_eq!(link("https://example.com/?{snippet name=words | raw}"), "https://example.com/?a&b c{date}é");
        assert!(run("{snippet name=name | uppercase}", &commands).unwrap_err().contains("Only raw"));
        // A field that is called snippet stays a field.
        assert_eq!(run("{snippet}", &commands).unwrap(), "{snippet}");
        commands.extend((0..20).map(|i| command(&format!("d{i}"), &format!("{{snippet name=d{}}}", i + 1))));
        commands.push(command("d20", "end"));
        assert!(run("{snippet name=d0}", &commands).unwrap_err().contains("levels deep"));
        // The same chain is fine from further down, also after that failure.
        let library = Nested::new(&commands);
        assert!(library.expand(&command("outer", "{snippet name=d0}")).is_err());
        assert_eq!(library.expand(&command("outer", "{snippet name=d15}")).unwrap().target, "end");
    }
    #[test]
    fn hundreds_of_nested_snippets_expand_once_each_and_stay_bounded() {
        let snippet = |id: String, target: String| -> Command {
            serde_json::from_value(serde_json::json!({"id":id,"title":id,"kind":"snippet","target":target})).unwrap()
        };
        let mut commands: Vec<_> = (0..7)
            .map(|level| snippet(format!("l{level}"), format!("{{snippet name=l{}}}", level + 1).repeat(60)))
            .collect();
        commands.push(snippet("l7".into(), "x".repeat(200)));
        commands.extend((0..800).map(|i| snippet(format!("s{i}"), format!("{{snippet name=l{}}}", i % 8))));
        let start = std::time::Instant::now();
        let library = Nested::new(&commands);
        let results: Vec<_> = commands.iter().map(|c| library.expand(c)).collect();
        assert!(start.elapsed() < std::time::Duration::from_secs(2), "{:?}", start.elapsed());
        // l6 repeats l7 sixty times; l4 would be over a megabyte.
        assert_eq!(results[6].as_ref().unwrap().target.len(), 12_000);
        assert!(results[4].as_ref().unwrap_err().contains("too long"));
        let total: usize = results.iter().flatten().map(|c| c.target.len()).sum();
        assert!(total < 3 * MAX_TOTAL_BYTES);
    }
}
