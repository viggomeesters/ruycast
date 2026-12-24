//! Help while a snippet or quicklink is typed: the placeholders to insert, and
//! what is wrong with one that will not work as it stands. Pure text.
use crate::placeholder::{self, spans};

/// The documented placeholders, as the editor offers them.
pub struct Sample {
    pub title: &'static str,
    pub text: &'static str,
    pub snippet_only: bool,
    /// Works as an argument of a script.
    pub script: bool,
}
impl Sample {
    pub fn suits(&self, kind: &str) -> bool {
        match kind {
            "script" => self.script,
            "snippet" => true,
            _ => !self.snippet_only,
        }
    }
}
const fn sample(title: &'static str, text: &'static str) -> Sample {
    Sample { title, text, snippet_only: false, script: true }
}
/// A bare word such as `{date}` is text for a script, as it always was.
const fn text_only(title: &'static str, text: &'static str) -> Sample {
    Sample { title, text, snippet_only: false, script: false }
}
pub const SAMPLES: [Sample; 16] = [
    sample("Ask for a Value", r#"{argument name="Name"}"#),
    sample("Ask with Choices", r#"{argument name="Name" options="One, Two"}"#),
    sample("Ask and Remember the Answer", r#"{argument name="Name" remember}"#),
    sample("Ask for a Password", r#"{argument name="Password" type="password"}"#),
    sample("Copied Text", "{clipboard}"),
    sample("Previously Copied Text", "{clipboard offset=1}"),
    sample("Selected Text", "{selection}"),
    text_only("Date", "{date}"),
    sample("Date in 3 Days", "{date +3d}"),
    text_only("Time", "{time}"),
    text_only("Date and Time", "{datetime}"),
    text_only("Weekday", "{day}"),
    sample("Another Snippet", r#"{snippet name="Title"}"#),
    sample("Random Identifier", "{uuid}"),
    Sample { title: "Cursor Position", text: "{cursor}", snippet_only: true, script: false },
    text_only("Opening Brace", "{literal-brace}"),
];
/// The part of a sample to type over: its first quoted value.
pub fn blank(text: &str) -> Option<std::ops::Range<usize>> {
    let start = text.find('"')? + 1;
    Some(start..start + text[start..].find('"')?)
}

#[derive(Debug, PartialEq, Eq)]
pub enum Check {
    /// Everything works; these values are asked for first.
    Asks(Vec<String>),
    /// What is wrong with the first placeholder that does not work, and how
    /// to repair it.
    Problem(String),
}
/// The first nine fill in something themselves; the others ask or are plain.
const NAMES: [&str; 13] = [
    "clipboard", "selection", "date", "time", "datetime", "day", "cursor", "uuid", "snippet", "argument", "query", "literal-brace", "field",
];
/// Checks the text of a command of this kind, as far as it can be read
/// without the other commands.
pub fn check(source: &str, kind: &str) -> Check {
    let mut asked: Vec<String> = vec![];
    let mut end = 0;
    for span in spans(source) {
        if let Some(problem) = unfinished(&source[end..span.start]) {
            return Check::Problem(problem);
        }
        end = span.end;
        match token(&source[span.start + 1..span.end - 1], kind) {
            Err(problem) => return Check::Problem(problem),
            Ok(Some(name)) if !asked.contains(&name) => asked.push(name),
            Ok(_) => {}
        }
    }
    match unfinished(&source[end..]) {
        Some(problem) => Check::Problem(problem),
        None => Check::Asks(asked),
    }
}
/// Checks the arguments of a script. Only what has a meaning there is looked
/// at; other braces belong to the script.
pub fn check_arguments<'a>(arguments: impl Iterator<Item = &'a str> + Clone) -> Check {
    let mut asked: Vec<String> = vec![];
    let hidden = |body: &str| placeholder::traits(body).secret;
    let named = |body: &str| body.split_once("name=\"").and_then(|(_, rest)| rest.split('"').next()).map(str::to_owned);
    let secret: Vec<_> = arguments.clone().flat_map(|text| spans(text).map(|span| &text[span.start + 1..span.end - 1])).filter(|body| hidden(body)).filter_map(named).collect();
    for argument in arguments {
        for span in spans(argument) {
            let text = &argument[span.start + 1..span.end - 1];
            let whole = span == (0..argument.len());
            let (body, _) = placeholder::modifiers(text);
            let word = body.split(' ').next().unwrap_or("");
            let known = word == "argument" && body != word || whole && ["clipboard", "selection", "snippet"].contains(&word);
            if !known {
                continue;
            }
            match token(text, "snippet") {
                Err(problem) => return Check::Problem(problem),
                Ok(Some(name)) => {
                    if !whole && named(body).is_some_and(|name| secret.contains(&name)) {
                        return Check::Problem(format!("{name} is a password. Give it an argument of its own; the script reads it from its standard input."));
                    }
                    if !asked.contains(&name) {
                        asked.push(name);
                    }
                }
                Ok(None) => {}
            }
        }
        if let Some(at) = argument.rfind("{argument name=").filter(|at| !argument[*at..].contains('}')) {
            return Check::Problem(format!("Close {} with a }}.", shown(&argument[at + 1..], false)));
        }
    }
    Check::Asks(asked)
}
/// `{date` without its closing brace. Any other single brace is plain text.
fn unfinished(text: &str) -> Option<String> {
    text.match_indices('{').find_map(|(at, _)| {
        let rest = text[at + 1..].lines().next().unwrap_or("");
        let word = rest.split(|c: char| !c.is_alphanumeric() && c != '-').next().unwrap_or("");
        NAMES.contains(&word).then(|| format!("Close {} with a }}.", shown(rest.trim_end(), false)))
    })
}
/// The value that this placeholder asks for, if it does.
fn token(token: &str, kind: &str) -> Result<Option<String>, String> {
    let (body, modifiers) = placeholder::modifiers(token);
    let whole = shown(token, true);
    if body.matches('"').count() % 2 == 1 {
        return Err(format!("Close the quote in {whole}."));
    }
    if modifiers.is_empty() {
        if let Some((_, rest)) = unquoted_bar(token) {
            return Err(format!(
                "Unknown modifier “{}” in {whole}. Use uppercase, lowercase, trim, percent-encode, json or raw.",
                short(rest.split('|').map(str::trim).find(|name| placeholder::modifiers(&format!("x|{name}")).1.is_empty()).unwrap_or(rest))
            ));
        }
    }
    let word = body.split([' ', ':']).next().unwrap_or("");
    match word {
        _ if ["selection", "uuid", "literal-brace"].contains(&body) => return Ok(None),
        "cursor" if body == word => {
            return if kind == "url" { Err("{cursor} works in snippets only.".into()) } else { Ok(None) };
        }
        "clipboard" => {
            return match placeholder::clipboard(body) {
                Some(_) => Ok(None),
                None => Err(format!("{whole} is not complete. Use {{clipboard}} or {{clipboard offset=1}}.")),
            };
        }
        "selection" | "cursor" | "uuid" => return Err(format!("{whole} has more than its name. Use {{{word}}}.")),
        "snippet" => {
            if modifiers.iter().any(|modifier| *modifier != placeholder::Modifier::Raw) {
                return Err(format!("{whole} takes the text as it is. Only raw can follow the |."));
            }
            return match placeholder::snippet(body).filter(|name| !name.trim().is_empty()) {
                Some(_) => Ok(None),
                None => Err(format!("{whole} needs a name. Use {{snippet name=\"Title\"}}.")),
            };
        }
        "date" | "time" | "datetime" | "day" => {
            return match placeholder::date(body) {
                Some(Ok(_)) => Ok(None),
                Some(Err(problem)) => Err(problem),
                None if body == word || body.starts_with("datetime:") => Ok(None),
                // Only `{date …}` is always a date; `{time zone}` asks for one.
                None if word != "date" => Ok(Some(short(body))),
                None => Err(format!("{whole} is not a date. Use for example {{{word} +3d}} or {{{word} format=\"HH:mm\"}}.")),
            };
        }
        _ => {}
    }
    if word == "argument" && body != word {
        let kind = body.split_once("type=").map(|(_, rest)| rest.trim_start_matches('"').split(['"', ' ']).next().unwrap_or(""));
        if let Some(kind) = kind.filter(|kind| !["text", "password"].contains(kind)) {
            return Err(format!("Unknown type “{}” in {whole}. Use text or password.", short(kind)));
        }
        if placeholder::overloaded_password(body) {
            return Err(format!("A password takes no default, options or remember in {whole}."));
        }
    }
    let named = ["name=\"", "default=\"", "options=\""].iter().any(|part| body.contains(part));
    if !named {
        if let Some(known) = NAMES[..9].iter().find(|known| close(body, known)) {
            return Err(format!("Unknown placeholder {whole}: it will be asked as a question. Did you mean {{{known}}}?"));
        }
        if body.trim() != body || body.contains(['\n', ':', ';', '=', '"', ',', '(', '<', '[']) {
            return Err(format!("{whole} is read as a question. For a plain brace use {{literal-brace}}."));
        }
    }
    let name = body.split_once("name=\"").and_then(|(_, rest)| rest.split('"').next());
    if name.is_some_and(|name| name.trim().is_empty()) {
        return Err(format!("{whole} has no name. Use {{argument name=\"Name\"}}."));
    }
    Ok(Some(name.map_or_else(|| if ["query", "argument"].contains(&body) { "Query".into() } else { short(body) }, short)))
}
fn unquoted_bar(token: &str) -> Option<(&str, &str)> {
    let mut quoted = false;
    let at = token.char_indices().find(|(_, c)| {
        quoted ^= *c == '"';
        *c == '|' && !quoted
    })?.0;
    Some((&token[..at], &token[at + 1..]))
}
/// The same word with another case or one or two slips of the finger.
fn close(word: &str, known: &str) -> bool {
    let word = word.to_lowercase();
    if word == known {
        return true;
    }
    if known.len() < 6 || word.chars().count().abs_diff(known.len()) > 2 {
        return false;
    }
    let mut row: Vec<usize> = (0..=known.len()).collect();
    for (i, a) in word.chars().enumerate() {
        let mut corner = std::mem::replace(&mut row[0], i + 1);
        for (j, b) in known.chars().enumerate() {
            let next = (corner + usize::from(a != b)).min(row[j] + 1).min(row[j + 1] + 1);
            corner = std::mem::replace(&mut row[j + 1], next);
        }
    }
    row[known.len()] <= if known.len() < 8 { 1 } else { 2 }
}
fn short(text: &str) -> String {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.chars().count() <= 32 { line } else { line.chars().take(31).chain(['…']).collect() }
}
fn shown(token: &str, closed: bool) -> String {
    format!("{{{}{}", short(token), if closed { "}" } else { "" })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn problem(source: &str, kind: &str) -> String {
        match check(source, kind) {
            Check::Problem(problem) => problem,
            Check::Asks(asked) => panic!("{source} passed, asks {asked:?}"),
        }
    }
    #[test]
    fn every_offered_placeholder_works_and_is_documented() {
        let guide = include_str!("../../docs/CONFIG.md");
        for sample in &SAMPLES {
            assert!(matches!(check(sample.text, "snippet"), Check::Asks(_)), "{}", sample.text);
            assert_eq!(matches!(check(sample.text, "url"), Check::Problem(_)), sample.snippet_only, "{}", sample.text);
            let name = sample.text[1..].split([' ', '}']).next().unwrap();
            assert!(guide.contains(&format!("{{{name}")), "{name} is not in the guide");
        }
        assert_eq!(blank(r#"{snippet name="Title"}"#).map(|range| &r#"{snippet name="Title"}"#[range]), Some("Title"));
        assert_eq!(blank("{date}"), None);
    }
    #[test]
    fn a_script_only_hears_about_what_works_in_its_arguments() {
        let check = |arguments: &[&str]| check_arguments(arguments.iter().copied());
        assert_eq!(check(&["{print $1}", "{date}", "{Name}", "x {clipboard}", "{\"a\": 1}", "{date", "{input}"]), Check::Asks(vec![]));
        assert_eq!(check(&["--to={argument name=\"Who\"}", "{argument name=\"Who\"}", "{clipboard | trim}", "{argument name=\"Key\" type=\"password\"}"]), Check::Asks(vec!["Who".into(), "Key".into()]));
        for (arguments, wrong) in [
            (&["--key={argument name=\"Key\" type=\"password\"}"][..], "of its own"),
            (&["{argument name=\"Key\" type=\"password\"}", "-k{argument name=\"Key\"}"], "of its own"),
            (&["{argument name=\"Who\" type=\"secret\"}"], "Unknown type"),
            (&["{argument name=\"Who"], "Close"),
            (&["{clipboard offset=x}"], "offset=1"),
        ] {
            assert!(matches!(check(arguments), Check::Problem(problem) if problem.contains(wrong)), "{arguments:?}");
        }
        for sample in SAMPLES.iter().filter(|sample| sample.suits("script")) {
            assert!(matches!(check(&[sample.text]), Check::Asks(_)), "{}", sample.text);
        }
    }
    #[test]
    fn working_text_says_what_it_asks_for() {
        for (source, asked) in [
            ("Plain text", vec![]),
            ("{snippet name=\"Sign\" | raw}", vec![]),
            ("if (x) { y", vec![]),
            ("{}", vec![]),
            ("{clipboard | trim | uppercase} {date format=\"yyyyMMdd-HHmm\"} {datetime:HH:mm} {time -30m}", vec![]),
            ("https://example.com/{query}/{argument}", vec!["Query"]),
            ("{Place} {argument name=\"Name\" options=\"One,Two\"} {Place}", vec!["Place", "Name"]),
            ("{argument name=\"What to remember, default=x\" type=\"password\"}", vec!["What to remember, default=x"]),
            ("{time zone} {data} {Name}", vec!["time zone", "data", "Name"]),
        ] {
            assert_eq!(check(source, "url"), Check::Asks(asked.into_iter().map(String::from).collect()), "{source}");
        }
    }
    #[test]
    fn a_problem_names_the_placeholder_and_the_repair() {
        for (source, kind, parts) in [
            ("{clipbord}", "snippet", ["{clipbord}", "{clipboard}"]),
            ("{Clipboard}", "url", ["{Clipboard}", "{clipboard}"]),
            ("{clipboard | upper}", "snippet", ["“upper”", "uppercase"]),
            ("{clipboard offset=x}", "snippet", ["{clipboard offset=x}", "offset=1"]),
            ("{date tomorrow}", "snippet", ["{date tomorrow}", "+3d"]),
            ("{date +3q}", "snippet", ["{date +3q}", "+3d"]),
            ("{snippet}", "snippet", ["{snippet}", "name="]),
            ("{snippet name=\"Sign\" | trim}", "snippet", ["{snippet name=\"Sign\" | trim}", "Only raw"]),
            ("{snippet name=\"Sign\" | raw | uppercase}", "url", ["{snippet", "Only raw"]),
            ("{argument name=\"\"}", "snippet", ["{argument name=\"\"}", "no name"]),
            ("{argument name=\" \" options=\"A, B\"}", "url", ["{argument", "no name"]),
            ("{argument name=\"Name}", "snippet", ["{argument name=\"Name}", "quote"]),
            ("Ends in {date", "snippet", ["{date", "Close"]),
            ("{clipboard and {uuid}", "snippet", ["{clipboard and", "Close"]),
            ("{argument name=\"Pin\" type=\"secret\"}", "snippet", ["“secret”", "password"]),
            ("{argument name=\"Pin\" type=\"password\" default=\"1\"}", "url", ["password", "no default"]),
            ("{argument remember name=\"Pin\" type=\"password\"}", "url", ["password", "remember"]),
            ("{\"a\": 1}", "snippet", ["{\"a\": 1}", "literal-brace"]),
            ("https://example.com/{cursor}", "url", ["{cursor}", "snippets only"]),
        ] {
            let problem = problem(source, kind);
            for part in parts {
                assert!(problem.contains(part), "{source}: {problem}");
            }
        }
        assert!(problem(&format!("{{date {}}}", "long ".repeat(40)), "snippet").chars().count() < 140);
    }
}
