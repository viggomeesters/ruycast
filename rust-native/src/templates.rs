//! Shared URL/snippet template semantics. No pasteboard access or execution.
//! Callers own interaction/origin and supply their clipboard/date context.
use objc2::{
    rc::{autoreleasepool, Retained},
    AnyThread, Message,
};
use objc2_foundation::{
    NSCalendar, NSCalendarIdentifierGregorian, NSCalendarOptions, NSCalendarUnit, NSCharacterSet, NSDate,
    NSDateFormatter, NSLocale, NSString, NSTimeZone, NSUUID,
};
use rustcast_core::{
    placeholder::{self, DateUnit, Modifier},
    Command,
};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Field {
    pub id: String,
    pub label: String,
    pub default_value: String,
    pub options: Vec<String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub secret: bool,
    /// May stay empty.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub optional: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub remember: bool,
}
impl Field {
    /// The name as it is shown.
    pub fn title(&self) -> String {
        if self.optional { format!("{} (optional)", self.label) } else { self.label.clone() }
    }
    /// An optional choice can also be left out, in every form that shows it.
    pub fn with_none(mut self) -> Self {
        if self.optional && !self.options.is_empty() && !self.options.iter().any(String::is_empty) {
            self.options.insert(0, String::new());
        }
        self
    }
    /// Another definition for which a value that was typed still fits.
    pub fn same_question(&self, other: &Self) -> bool {
        self.id == other.id && self.options == other.options && self.secret == other.secret
    }
    pub fn given(&self, value: &str) -> bool {
        !blank(value)
    }
    pub fn fits(&self, value: &str) -> bool {
        self.optional || self.given(value)
    }
}
pub use rustcast_core::script_folder::blank;
/// Callers distinguish transport/fixture admission from application data.
#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Limits {
    pub source_bytes: usize,
    pub tokens: usize,
    pub output_bytes: usize,
}
impl Default for Limits {
    fn default() -> Self {
        Self {
            source_bytes: 1_048_576,
            tokens: 16_384,
            output_bytes: 1_048_576,
        }
    }
}
impl Limits {
    /// The existing application imposes no template data/token quota. A socket
    /// packet limit does not bound saved configuration or expanded output.
    /// Retain checked arithmetic and Rust's addressable allocation boundary.
    pub fn application() -> Self {
        Self {
            source_bytes: isize::MAX as usize,
            tokens: isize::MAX as usize,
            output_bytes: isize::MAX as usize,
        }
    }
}
#[derive(Default)]
pub struct Context<'a> {
    pub clipboard: Option<&'a str>,
    /// Text of clipboard history, newest first.
    pub history: &'a [String],
    pub selection: Option<&'a str>,
    pub now: f64,
    pub locale: Option<&'a str>,
    pub time_zone: Option<&'a str>,
}
impl<'a> Context<'a> {
    pub fn current(clipboard: Option<&'a str>) -> Self {
        Self {
            clipboard,
            now: NSDate::date().timeIntervalSince1970(),
            ..Default::default()
        }
    }
    pub fn with(sources: &'a Sources) -> Self {
        Self {
            history: &sources.history,
            selection: sources.selection.as_deref(),
            ..Self::current(sources.clipboard.as_deref())
        }
    }
}
/// Values read for one run of a template. Never logged or kept.
#[derive(Default)]
pub struct Sources {
    pub clipboard: Option<String>,
    pub history: Vec<String>,
    pub selection: Option<String>,
}
/// What a template must read before it can render.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Needs {
    pub clipboard: bool,
    pub history: bool,
    pub selection: bool,
}
pub fn needs(source: &str) -> Needs {
    let mut needs = Needs { clipboard: plain_clipboard(source), ..Default::default() };
    for span in placeholder::spans(source) {
        let (body, modifiers) = placeholder::modifiers(&source[span.start + 1..span.end - 1]);
        match Kind::parse(body) {
            // The plain form is `plain_clipboard`'s, with its older rules.
            Kind::Clipboard(0) => needs.clipboard |= !modifiers.is_empty(),
            Kind::Clipboard(_) => (needs.clipboard, needs.history) = (true, true),
            Kind::Selection => needs.selection = true,
            _ => {}
        }
    }
    needs
}
/// The text copied `back` items before the current one. The current text may
/// be missing from history, for example when it was copied while paused.
fn older<'a>(history: &'a [String], current: Option<&str>, back: usize) -> Option<&'a str> {
    let known = history.first().map(String::as_str) == current;
    history.get(back - usize::from(!known)).map(String::as_str)
}
enum Kind {
    Cursor,
    Clipboard(usize),
    Selection,
    Uuid,
    /// An opening brace that starts no placeholder.
    Brace,
    Date { style: String, format: Option<String>, offset: Vec<(i32, DateUnit)> },
    /// The older date forms, `{date}` to `{datetime:HH:mm}`.
    PlainDate,
    Invalid(String),
    Field,
}
impl Kind {
    fn parse(body: &str) -> Self {
        match body {
            "cursor" => return Self::Cursor,
            "selection" => return Self::Selection,
            "uuid" => return Self::Uuid,
            BRACE => return Self::Brace,
            _ => {}
        }
        if let Some(back) = placeholder::clipboard(body) {
            return Self::Clipboard(back);
        }
        if let Some(name) = placeholder::snippet(body) {
            return Self::Invalid(format!("Snippet “{name}” could not be inserted here."));
        }
        match placeholder::date(body) {
            Some(Ok(date)) => Self::Date {
                style: date.style.into(),
                format: date.format.map(Into::into),
                offset: date.offset,
            },
            Some(Err(error)) => Self::Invalid(error),
            None if automatic(body) => Self::PlainDate,
            None => Self::Field,
        }
    }
}
struct Token {
    start: usize,
    end: usize,
    value: String,
    kind: Kind,
    modifiers: Vec<Modifier>,
}
fn default_format(style: &str) -> Option<&'static str> {
    Some(match style {
        "date" => "yyyy-MM-dd",
        "time" => "HH:mm",
        "datetime" => "d MMMM yyyy HH:mm",
        "day" => "EEEE",
        _ => return None,
    })
}
/// Calendar steps in the template's time zone, so a day stays a day when the
/// clocks change and a month ends on the last day of a shorter one.
fn shifted(now: &NSDate, zone: &NSTimeZone, offset: &[(i32, DateUnit)]) -> Option<Retained<NSDate>> {
    let calendar = NSCalendar::calendarWithIdentifier(unsafe { NSCalendarIdentifierGregorian })?;
    calendar.setTimeZone(zone);
    let mut date = now.retain();
    for &(count, unit) in offset {
        let unit = match unit {
            DateUnit::Minute => NSCalendarUnit::Minute,
            DateUnit::Hour => NSCalendarUnit::Hour,
            DateUnit::Day => NSCalendarUnit::Day,
            DateUnit::Week => NSCalendarUnit::WeekOfYear,
            DateUnit::Month => NSCalendarUnit::Month,
            DateUnit::Year => NSCalendarUnit::Year,
        };
        date = calendar.dateByAddingUnit_value_toDate_options(
            unit,
            count as isize,
            &date,
            NSCalendarOptions::empty(),
        )?;
    }
    Some(date)
}
pub struct Plan {
    source: String,
    url: bool,
    tokens: Vec<Token>,
    fields: Vec<Field>,
    limits: Limits,
}
pub fn needs_clipboard(source: &str) -> bool {
    needs(source).clipboard
}
/// AppState's Swift String.contains literal demand check, including Character
/// boundaries. Rendering itself intentionally uses the existing regex language.
fn plain_clipboard(source: &str) -> bool {
    autoreleasepool(|_| {
        let native = NSString::from_str(source);
        let mut scanned = 0;
        let mut utf16 = 0;
        source.match_indices("{clipboard}").any(|(byte, token)| {
            utf16 += source[scanned..byte].encode_utf16().count();
            let start = utf16;
            let end = start + token.len();
            scanned = byte + token.len();
            utf16 = end;
            let first = native.rangeOfComposedCharacterSequenceAtIndex(start);
            let last = native.rangeOfComposedCharacterSequenceAtIndex(end - 1);
            first.location == start && last.location + last.length == end
        })
    })
}
pub(crate) fn canonical(s: &str) -> String {
    NSString::from_str(s)
        .precomposedStringWithCanonicalMapping()
        .to_string()
}
fn trim(s: &str) -> String {
    NSString::from_str(s)
        .stringByTrimmingCharactersInSet(&NSCharacterSet::whitespaceAndNewlineCharacterSet())
        .to_string()
}
// Exact equivalent of the existing unanchored name="([^"]*)" regex.
// Deliberately retain substring matches such as xname= and empty attributes.
fn attribute<'a>(name: &str, token: &'a str) -> Option<&'a str> {
    let needle = format!("{name}=\"");
    let start = token.find(&needle)? + needle.len();
    let end = token[start..].find('"')? + start;
    Some(&token[start..end])
}
pub(crate) fn field_name(token: &str) -> &str {
    name(token)
}
fn name(token: &str) -> &str {
    attribute("name", token).unwrap_or(if token == "query" || token == "argument" {
        "Query"
    } else {
        token
    })
}
fn automatic(token: &str) -> bool {
    ["clipboard", "cursor", "date", "time", "datetime", "day"].contains(&token)
        || has_prefix(token, "date ")
        || has_prefix(token, "datetime:")
}
fn has_prefix(value: &str, prefix: &str) -> bool {
    if !value.starts_with(prefix) {
        return false;
    }
    // Swift hasPrefix compares Characters: a combining mark after the final
    // space/colon can extend that Character and invalidate the ASCII prefix.
    // Both call-site prefixes are nonempty ASCII.
    let end = prefix.len();
    let native = NSString::from_str(value);
    let boundary = native.rangeOfComposedCharacterSequenceAtIndex(end - 1);
    boundary.location + boundary.length == end
}
fn append_option(
    piece: &str,
    output: &mut Vec<String>,
    seen: &mut std::collections::HashSet<String>,
) {
    let item = autoreleasepool(|_| {
        let item = trim(piece);
        (!item.is_empty()).then(|| {
            let key = canonical(&item);
            (item, key)
        })
    });
    if let Some((item, key)) = item {
        if seen.insert(key) {
            output.push(item);
        }
    }
}
// Swift split(separator: Character) does not split a comma carrying a
// combining mark. Use Foundation composed boundaries, not scalar splitting.
fn options(value: &str) -> Vec<String> {
    let native = NSString::from_str(value);
    let mut offset = 0;
    let mut start = 0;
    let mut output = vec![];
    let mut seen = std::collections::HashSet::new();
    for (byte, c) in value.char_indices() {
        if c == ',' {
            let range = native.rangeOfComposedCharacterSequenceAtIndex(offset);
            if range.location == offset && range.length == 1 {
                append_option(&value[start..byte], &mut output, &mut seen);
                start = byte + 1;
            }
        }
        offset += c.len_utf16();
    }
    append_option(&value[start..], &mut output, &mut seen);
    output
}
fn drop_characters(value: &str, count: usize) -> String {
    let value = NSString::from_str(value);
    let mut at = 0;
    for _ in 0..count {
        if at == value.length() {
            break;
        }
        let range = value.rangeOfComposedCharacterSequenceAtIndex(at);
        at = range.location + range.length;
    }
    value.substringFromIndex(at).to_string()
}
const BRACE: &str = "literal-brace";
/// A template that gives back exactly this text, placeholders included.
pub fn literal(text: &str) -> String {
    let mut output = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(open) = rest.find('{') {
        output.push_str(&rest[..open]);
        rest = &rest[open + 1..];
        // Only `{…}` with something other than a brace inside is a token.
        let token = rest.find(['{', '}']).is_some_and(|end| end > 0 && rest.as_bytes()[end] == b'}');
        output.push_str(if token { "{literal-brace}" } else { "{" });
    }
    output + rest
}
/// The typed input, when a script argument is exactly that placeholder.
pub fn typed_input(argument: &str, input: &str) -> Option<String> {
    let body = argument.strip_prefix('{')?.strip_suffix('}')?;
    let (body, modifiers) = placeholder::modifiers(body);
    (body == "input").then(|| placeholder::apply(input.into(), &modifiers))
}
/// The value of a script argument that is exactly one placeholder: the typed
/// input with modifiers, or a date with a step, format or modifier. Nothing for any other text, which a script
/// receives as it is.
pub fn script_argument(argument: &str, input: &str) -> Option<Result<String, String>> {
    if let Some(text) = typed_input(argument, input) {
        return Some(Ok(text));
    }
    let body = argument.strip_prefix('{')?.strip_suffix('}')?;
    if body.contains(['{', '}']) {
        return None;
    }
    let (body, modifiers) = placeholder::modifiers(body);
    let date = match Kind::parse(body) {
        Kind::Date { .. } => true,
        // The bare words were ordinary argument text before; they stay that.
        Kind::PlainDate => default_format(body).is_some() && !modifiers.is_empty(),
        Kind::Invalid(_) => placeholder::date(body).is_some(),
        _ => false,
    };
    date.then(|| {
        let command: Command = serde_json::from_value(serde_json::json!({
            "id": "argument", "title": "argument", "kind": "snippet", "target": argument
        }))
        .map_err(|e| e.to_string())?;
        Plan::parse(&command, Limits::application())?.render(&[], &Context::current(None)).map(|r| r.0)
    })
}
impl Plan {
    pub fn parse(command: &Command, limits: Limits) -> Result<Self, String> {
        if command
            .target
            .len()
            .checked_add(command.input_prompt.as_ref().map_or(0, String::len))
            .is_none_or(|n| n > limits.source_bytes)
        {
            return Err("Template source exceeds the supported size.".into());
        }
        autoreleasepool(|_| {
            // ASCII brace scanning is the same nonempty, nonnested language as
            // \{([^{}]+)\}; UTF-8 byte boundaries remain valid by construction.
            let mut tokens = vec![];
            let mut start = None;
            for (at, byte) in command.target.bytes().enumerate() {
                if byte == b'{' {
                    start = Some(at);
                } else if byte == b'}' {
                    if let Some(first) = start.take().filter(|s| at > s + 1) {
                        if tokens.len() >= limits.tokens {
                            return Err("Template has too many fields.".into());
                        }
                        let (body, modifiers) =
                            placeholder::modifiers(&command.target[first + 1..at]);
                        tokens.push(Token {
                            start: first,
                            end: at + 1,
                            value: body.to_string(),
                            kind: Kind::parse(body),
                            modifiers,
                        });
                    }
                }
            }
            let mut fields = vec![];
            let mut seen = std::collections::HashSet::new();
            if let Some(prompt) = &command.input_prompt {
                fields.push(Field {
                    id: "input".into(),
                    label: prompt.clone(),
                    ..Default::default()
                });
                seen.insert("input".into());
            }
            if command.kind == "url" || command.kind == "snippet" {
                for token in &tokens {
                    if !matches!(token.kind, Kind::Field) {
                        continue;
                    }
                    let id = name(&token.value);
                    let traits = placeholder::traits(&token.value);
                    if seen.insert(canonical(id)) {
                        fields.push(Field {
                            id: id.into(),
                            label: id.into(),
                            // Text for everyone to read is no password.
                            default_value: attribute("default", &token.value).filter(|_| !traits.secret).unwrap_or("").into(),
                            options: if traits.secret { vec![] } else { options(attribute("options", &token.value).unwrap_or("")) },
                            secret: traits.secret,
                            optional: traits.optional,
                            remember: traits.remember,
                        });
                    } else if traits != Default::default() {
                        // One value can be used in several places; what any of them says counts.
                        let key = canonical(id);
                        if let Some(field) = fields.iter_mut().find(|field| canonical(&field.id) == key) {
                            field.secret |= traits.secret;
                            field.optional |= traits.optional;
                            field.remember = (field.remember || traits.remember) && !field.secret;
                            if field.secret {
                                field.options.clear();
                                field.default_value.clear();
                            }
                        }
                    }
                }
            }
            let fields = fields.into_iter().map(Field::with_none).collect();
            Ok(Self {
                source: command.target.clone(),
                url: command.kind == "url",
                tokens,
                fields,
                limits,
            })
        })
    }
    pub fn has_secret(&self) -> bool {
        self.fields.iter().any(|field| field.secret)
    }
    fn is_secret(&self, id: &str) -> bool {
        let key = canonical(id);
        self.fields.iter().any(|field| field.secret && canonical(&field.id) == key)
    }
    fn may_be_empty(&self, id: &str) -> bool {
        let key = canonical(id);
        self.fields.iter().any(|field| field.optional && canonical(&field.id) == key)
    }
    pub fn fields(&self) -> &[Field] {
        &self.fields
    }
    pub fn needs_interaction(&self) -> bool {
        self.fields
            .iter()
            .any(|f| !f.options.is_empty() || f.default_value.is_empty())
    }
    /// Values use canonical Swift String equality. Later canonical duplicates
    /// replace earlier ones, like insertion into a Swift Dictionary. Callers
    /// must preserve their actual decoded dictionary ownership/order.
    pub fn render(
        &self,
        values: &[(String, String)],
        context: &Context<'_>,
    ) -> Result<(String, Option<usize>), String> {
        if !context.now.is_finite() {
            return Err("Invalid template date.".into());
        }
        let mut input_size = context.clipboard.map_or(0, str::len)
            + context.selection.map_or(0, str::len);
        for (key, value) in values {
            input_size = input_size
                .checked_add(key.len())
                .and_then(|n| n.checked_add(value.len()))
                .ok_or("Template values exceed the supported size.")?;
        }
        for value in [context.locale, context.time_zone].into_iter().flatten() {
            input_size = input_size
                .checked_add(value.len())
                .ok_or("Template values exceed the supported size.")?;
        }
        if input_size > self.limits.source_bytes {
            return Err("Template values exceed the supported size.".into());
        }
        autoreleasepool(|_| {
            let locale = context
                .locale
                .map(|s| {
                    NSLocale::initWithLocaleIdentifier(NSLocale::alloc(), &NSString::from_str(s))
                })
                .unwrap_or_else(NSLocale::currentLocale);
            let zone = match context.time_zone {
                Some(name) => NSTimeZone::timeZoneWithName(&NSString::from_str(name))
                    .ok_or("Invalid template time zone.")?,
                None => NSTimeZone::defaultTimeZone(),
            };
            let now = NSDate::dateWithTimeIntervalSince1970(context.now);
            let mut data = std::collections::HashMap::new();
            for (key, value) in values {
                data.insert(canonical(key), value.as_str());
            }
            let mut replacements = Vec::with_capacity(self.tokens.len());
            let mut size =
                self.source.len() - self.tokens.iter().map(|t| t.end - t.start).sum::<usize>();
            // Resolve right-to-left to preserve which existing validation error
            // wins. Build the final string only once, avoiding repeated suffix
            // shifts/allocation in the old right-to-left replacement loop.
            for token in self.tokens.iter().rev() {
                let t = token.value.as_str();
                let format_date = |format: &str, date: &NSDate| {
                    let formatter = NSDateFormatter::new();
                    formatter.setLocale(Some(&locale));
                    formatter.setTimeZone(Some(&zone));
                    formatter.setDateFormat(Some(&NSString::from_str(format)));
                    formatter.stringFromDate(date).to_string()
                };
                let mut in_url = false;
                let value = match &token.kind {
                    Kind::Cursor => String::new(),
                    Kind::Clipboard(back) => {
                        in_url = self.url;
                        match back {
                            0 => context.clipboard.ok_or("Clipboard text is unavailable.")?,
                            back => older(context.history, context.clipboard, *back)
                                .ok_or("Clipboard history has no text that far back.")?,
                        }
                        .to_string()
                    }
                    Kind::Selection => {
                        in_url = self.url;
                        context.selection.ok_or("Selected text is unavailable here.")?.to_string()
                    }
                    Kind::Brace => "{".into(),
                    Kind::Uuid => NSUUID::new().UUIDString().to_string(),
                    Kind::Invalid(error) => return Err(error.clone()),
                    Kind::Date { style, format, offset } => format_date(
                        format.as_deref().or_else(|| default_format(style)).unwrap_or_default(),
                        &*shifted(&now, &zone, offset).ok_or("This date offset is out of range.")?,
                    ),
                    Kind::PlainDate => {
                        let format = default_format(t).map(String::from).unwrap_or_else(|| {
                            attribute("format", t)
                                .map(String::from)
                                .unwrap_or_else(|| drop_characters(t, "datetime:".len()))
                        });
                        format_date(&format, &now)
                    }
                    Kind::Field => {
                        let field = name(t);
                        let value = data
                            .get(&canonical(field))
                            .copied()
                            .or_else(|| attribute("default", t).filter(|_| !self.is_secret(field)))
                            .unwrap_or("");
                        let value = if blank(value) { "" } else { value };
                        if value.is_empty() && !self.may_be_empty(field) {
                            return Err(format!("Enter {field}."));
                        }
                        value.to_string()
                    }
                };
                let value = placeholder::apply(value, &token.modifiers);
                let encoded = token
                    .modifiers
                    .iter()
                    .any(|m| matches!(m, Modifier::Raw | Modifier::PercentEncode));
                let replacement = if in_url {
                    placeholder::encode_for_url(value, &token.modifiers, &self.source[..token.start])
                } else if self.url && !encoded && matches!(token.kind, Kind::Field) {
                    NSString::from_str(&value)
                        .stringByAddingPercentEncodingWithAllowedCharacters(
                            &NSCharacterSet::alphanumericCharacterSet(),
                        )
                        .map(|s| s.to_string())
                        .unwrap_or_default()
                } else {
                    value
                };
                size = size
                    .checked_add(replacement.len())
                    .filter(|n| *n <= self.limits.output_bytes)
                    .ok_or("Rendered template exceeds the supported size.")?;
                replacements.push(replacement);
            }
            if size > self.limits.output_bytes {
                return Err("Rendered template exceeds the supported size.".into());
            }
            let mut text = String::with_capacity(size);
            let mut cursor = None;
            let mut at = 0;
            let mut utf16 = 0;
            for (token, replacement) in self.tokens.iter().zip(replacements.into_iter().rev()) {
                let prefix = &self.source[at..token.start];
                text.push_str(prefix);
                utf16 += prefix.encode_utf16().count();
                if matches!(token.kind, Kind::Cursor) && cursor.is_none() {
                    cursor = Some(utf16);
                }
                text.push_str(&replacement);
                utf16 += replacement.encode_utf16().count();
                at = token.end;
            }
            text.push_str(&self.source[at..]);
            Ok((text, cursor))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn command(text: &str) -> Command {
        serde_json::from_value(
            serde_json::json!({"id":"fixture","title":"Fixture","kind":"snippet","target":text}),
        )
        .unwrap()
    }
    fn context() -> Context<'static> {
        Context {
            now: 0.,
            locale: Some("en_GB"),
            time_zone: Some("UTC"),
            ..Default::default()
        }
    }
    fn link(target: &str) -> Command {
        Command { kind: "url".into(), target: target.into(), ..command("x") }
    }
    fn rendered(command: &Command, context: &Context<'_>) -> Result<String, String> {
        Plan::parse(command, Limits::application())?.render(&[], context).map(|r| r.0)
    }
    #[test]
    fn only_an_optional_field_may_stay_empty() {
        let plan = Plan::parse(&command(r#"{argument name="a" optional}-{argument name="b" type="password"}-{b}"#), Limits::application()).unwrap();
        let [a, b] = plan.fields() else { panic!() };
        assert_eq!((a.title().as_str(), a.optional, b.secret), ("a (optional)", true, true));
        let given = |values: &[(&str, &str)]| plan.render(&values.iter().map(|(name, value)| ((*name).into(), (*value).into())).collect::<Vec<_>>(), &context()).map(|text| text.0);
        assert_eq!(given(&[("a", ""), ("b", "x")]).unwrap(), "-x-x");
        assert_eq!(given(&[("a", " \n"), ("b", "x")]).unwrap(), "-x-x", "only spaces are nothing");
        assert_eq!(given(&[("a", "1"), ("b", " ")]).unwrap_err(), "Enter b.");
    }
    #[test]
    fn a_literal_template_gives_back_its_text() {
        for text in ["plain", "{clipboard}", "a {date +1d} b {name} {", "{{x}} {} }{ {\n\"a\": {\"b\": 1}\n}", "{snippet name=\"x\"}", "{literal-brace}", "é{ü}"] {
            assert_eq!(rendered(&command(&literal(text)), &context()).unwrap(), text, "{}", literal(text));
        }
        assert_eq!(literal("fn a() {}"), "fn a() {}", "ordinary text is not changed");
    }
    #[test]
    fn date_offsets_follow_the_calendar_through_month_ends_and_summer_time() {
        let mut context = context();
        // 31 January 2027, 12:30 UTC.
        context.now = 1_801_398_600.;
        for (template, expected) in [
            ("{date +1M}", "2027-02-28"),
            ("{date offset=\"+1M +1d\"}", "2027-03-01"),
            ("{date -2w}", "2027-01-17"),
            ("{date +1y format=\"d MMM yyyy\"}", "31 Jan 2028"),
            ("{day +1d}", "Monday"),
            ("{time -45m}", "11:45"),
            ("{date}", "2027-01-31"),
        ] {
            assert_eq!(rendered(&command(template), &context).unwrap(), expected, "{template}");
        }
        // The clocks go forward on 28 March 2027; the wall time stays.
        context.time_zone = Some("Europe/Amsterdam");
        assert_eq!(rendered(&command("{time +2M}"), &context).unwrap(), "13:30");
        assert!(rendered(&command("{date +3x}"), &context).unwrap_err().contains("Unknown offset"));
    }
    #[test]
    fn selection_history_uuid_and_modifiers_work_in_snippets_and_links() {
        let history = ["second".to_owned(), "first".to_owned()];
        let mut context = context();
        context.clipboard = Some("second");
        context.selection = Some(" a&b ");
        context.history = &history;
        let snippet = |target: &str| rendered(&command(target), &context);
        assert_eq!(snippet("{clipboard offset=1 | uppercase}").unwrap(), "FIRST");
        assert_eq!(snippet("[{selection | trim}]").unwrap(), "[a&b]");
        assert_eq!(snippet("{uuid}").unwrap().len(), 36);
        assert!(snippet("{clipboard offset=2}").unwrap_err().contains("that far back"));
        let url = |target: &str| rendered(&link(target), &context).unwrap();
        assert_eq!(url("https://example.com/?q={selection}"), "https://example.com/?q=%20a%26b%20");
        assert_eq!(url("https://example.com/?{selection | trim | raw}"), "https://example.com/?a&b");
        context.selection = None;
        assert!(rendered(&command("{selection}"), &context).is_err());
        // The current text is not in history: one back is the newest item.
        context.clipboard = Some("not recorded");
        assert_eq!(rendered(&command("{clipboard offset=1}"), &context).unwrap(), "second");

        assert_eq!(needs("{clipboard | trim}"), Needs { clipboard: true, ..Default::default() });
        assert_eq!(needs("{clipboard offset=1}"), Needs { clipboard: true, history: true, selection: false });
        assert_eq!(needs("{selection}{x}"), Needs { selection: true, ..Default::default() });
    }
    #[test]
    fn script_arguments_take_dates_and_changed_input_and_keep_other_braces() {
        let value = |argument: &str| script_argument(argument, " Buy Milk ").map(|r| r.unwrap());
        assert_eq!(value("{input}").unwrap(), " Buy Milk ");
        assert_eq!(value("{input | trim | lowercase}").unwrap(), "buy milk");
        assert_eq!(value("{date +1w}").unwrap().len(), 10);
        assert_eq!(value("{date format=\"yyyy\"}").unwrap().len(), 4);
        assert_eq!(value("{day | uppercase}").unwrap(), value("{day | uppercase}").unwrap().to_uppercase());
        assert!(script_argument("{date +1x}", "").unwrap().is_err());
        for literal in ["{print $1}", "{}", "x{date}", "{\"date\":1}", "{clipboard}", "{name}", "{date}{date}", "{date}", "{time}", "{day}", "{datetime}", "{datetime:HH:mm}"] {
            assert!(value(literal).is_none(), "{literal}");
        }
    }
    #[test]
    fn a_link_that_opens_a_copied_address_keeps_working() {
        let mut context = context();
        context.clipboard = Some("https://example.com/a?x=1&y=2");
        assert_eq!(
            rendered(&link("https://web.archive.org/web/{clipboard}"), &context).unwrap(),
            "https://web.archive.org/web/https://example.com/a?x=1&y=2"
        );
        assert_eq!(
            rendered(&link("https://example.net/?u={clipboard}"), &context).unwrap(),
            "https://example.net/?u=https%3A%2F%2Fexample%2Ecom%2Fa%3Fx%3D1%26y%3D2"
        );
    }
    #[test]
    fn nonfinite_date_and_oversized_values_fail_before_native_formatting() {
        let plan = Plan::parse(&command("{date}{x}"), Limits::default()).unwrap();
        let mut ctx = context();
        ctx.now = f64::NAN;
        assert_eq!(
            plan.render(&[], &ctx).unwrap_err(),
            "Invalid template date."
        );
        ctx.now = f64::INFINITY;
        assert_eq!(
            plan.render(&[], &ctx).unwrap_err(),
            "Invalid template date."
        );
        ctx.now = 0.;
        let values = vec![("x".into(), "a".repeat(1_048_577))];
        assert_eq!(
            plan.render(&values, &ctx).unwrap_err(),
            "Template values exceed the supported size."
        );
    }
    #[test]
    fn configurable_render_budget_and_leftmost_utf16_cursor_survive_expansion() {
        let plan = Plan::parse(
            &command("{x}{cursor}{x}{cursor}"),
            Limits {
                source_bytes: 100,
                tokens: 10,
                output_bytes: 12,
            },
        )
        .unwrap();
        assert_eq!(
            plan.render(&[("x".into(), "Ω😀".into())], &context())
                .unwrap(),
            ("Ω😀Ω😀".into(), Some(3))
        );
        assert!(plan
            .render(&[("x".into(), "long value".into())], &context())
            .is_err());
    }
    #[test]
    fn missing_input_uses_original_rightmost_error_priority() {
        let plan = Plan::parse(&command("{x}{clipboard}{y}"), Limits::default()).unwrap();
        assert_eq!(plan.render(&[], &context()).unwrap_err(), "Enter y.");
        assert_eq!(
            plan.render(&[("y".into(), "Y".into())], &context())
                .unwrap_err(),
            "Clipboard text is unavailable."
        );
    }
    #[test]
    fn original_snippet_clipboard_default_cursor_and_missing_clipboard() {
        let snippet: Command = serde_json::from_value(serde_json::json!({
            "id": "s",
            "title": "Greeting",
            "kind": "snippet",
            "target": r#"Hi {clipboard}, {cursor}{argument name="Tone" options="Hello,Hi" default="Hello"}"#,
            "keyword": ";hi"
        }))
        .unwrap();
        let plan = Plan::parse(&snippet, Limits::application()).unwrap();
        let mut context = context();
        context.clipboard = Some("Ω");
        let (rendered, cursor) = plan.render(&[], &context).unwrap();
        assert_eq!(rendered, "Hi Ω, Hello");
        assert_eq!(cursor, Some(6));
        assert_eq!(
            rendered.encode_utf16().take(cursor.unwrap()).collect::<Vec<_>>(),
            "Hi Ω, ".encode_utf16().collect::<Vec<_>>()
        );

        context.clipboard = None;
        assert_eq!(plan.render(&[], &context).unwrap_err(), "Clipboard text is unavailable.");
    }
    #[test]
    fn original_url_template_fields_encoding_and_missing_input() {
        let link: Command = serde_json::from_value(serde_json::json!({
            "id": "link",
            "title": "Maps",
            "kind": "url",
            "target": "https://example.com/search?q={query}&place={Place}"
        }))
        .unwrap();
        let plan = Plan::parse(&link, Limits::application()).unwrap();
        assert_eq!(
            plan.fields().iter().map(|field| field.id.as_str()).collect::<Vec<_>>(),
            ["Query", "Place"]
        );
        let values = [
            ("Query".to_owned(), "a&b #/Ω".to_owned()),
            ("Place".to_owned(), "New York".to_owned()),
        ];
        let rendered = plan.render(&values, &context()).unwrap().0;
        objc2::rc::autoreleasepool(|_| {
            use objc2_foundation::{NSString, NSURLComponents};
            let parts = NSURLComponents::componentsWithString(&NSString::from_str(&rendered))
                .unwrap();
            let items = parts.queryItems().unwrap();
            assert_eq!(items.len(), 2);
            assert_eq!(items.objectAtIndex(0).value().unwrap().to_string(), "a&b #/Ω");
            assert_eq!(items.objectAtIndex(1).value().unwrap().to_string(), "New York");
        });
        assert!(plan.render(&[], &context()).is_err());
    }
    #[test]
    fn prompt_bytes_are_part_of_the_explicit_parse_policy() {
        let mut source = command("plain");
        source.input_prompt = Some("x".repeat(20));
        assert!(Plan::parse(
            &source,
            Limits {
                source_bytes: 24,
                ..Limits::default()
            }
        )
        .is_err());
        assert!(Plan::parse(
            &source,
            Limits {
                source_bytes: 25,
                ..Limits::default()
            }
        )
        .is_ok());
    }
}
