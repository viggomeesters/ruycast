//! Reads the command line against the command table.
use super::{
    table::{self, Argument, Spec, Values, COMMANDS},
    Failure,
};

type Result<T> = std::result::Result<T, Failure>;

#[derive(Debug)]
pub struct Parsed {
    pub spec: &'static Spec,
    values: Vec<String>,
    options: Vec<(&'static str, Option<String>)>,
}
impl Parsed {
    /// A required argument; parsing guarantees that it is present.
    pub fn argument(&self, index: usize) -> &str {
        self.optional(index).unwrap_or_default()
    }
    pub fn optional(&self, index: usize) -> Option<&str> {
        self.values.get(index).map(String::as_str)
    }
    pub fn has(&self, option: &str) -> bool {
        self.options.iter().any(|(name, _)| *name == option)
    }
    pub fn option(&self, option: &str) -> Option<&str> {
        self.options.iter().find(|(name, _)| *name == option)?.1.as_deref()
    }
    pub fn all<'a>(&'a self, option: &'a str) -> impl Iterator<Item = &'a str> {
        self.options.iter().filter(move |(name, _)| *name == option).filter_map(|(_, value)| value.as_deref())
    }
}
#[derive(Debug)]
pub enum Request {
    /// Explain a command, a group of commands, or everything.
    Help(Option<&'static str>),
    Run(Parsed),
}

pub fn parse(args: &[String]) -> Result<Request> {
    // `--json` chooses the output format and may stand anywhere.
    let mut words = args.iter().enumerate().filter(|(_, word)| *word != "--json");
    let Some((at, first)) = words.next() else {
        return Ok(Request::Help(None));
    };
    let first = match first.as_str() {
        "--help" | "-h" => "help",
        "--version" => "version",
        name => name,
    };
    let Some((group, _)) = table::top_level().into_iter().find(|(name, _)| *name == first) else {
        let names = table::top_level().into_iter().map(|(name, _)| name);
        return Err(Failure::usage(format!("Unknown command: {first}.{} Run ruycast --help.", hint(first, names))));
    };
    let next = words.next();
    let action = next.and_then(|(at, word)| table::find(&format!("{group} {word}")).map(|spec| (spec, at)));
    let Some((spec, at)) = action.or_else(|| table::find(group).map(|spec| (spec, at))) else {
        let names = table::actions(group).filter_map(Spec::action).collect::<Vec<_>>();
        return match next.map(|(_, word)| word.as_str()) {
            Some("--help" | "-h") => Ok(Request::Help(Some(group))),
            Some(word) => Err(Failure::usage(format!(
                "Unknown {group} action: {word}.{} Use {}.",
                hint(word, names.iter().copied()),
                names.join(", ")
            ))),
            None => Err(Failure::usage(format!("Choose an action for {group}: {}.", names.join(", ")))),
        };
    };
    let parsed = match read(spec, &args[at + 1..])? {
        // Help for a command that also has actions lists those as well.
        None => return Ok(Request::Help(Some(spec.path))),
        Some(parsed) => parsed,
    };
    if spec.path == "help" {
        return topic(&parsed).map(Request::Help);
    }
    check(&parsed)?;
    Ok(Request::Run(parsed))
}
/// `None` when the words ask for help.
fn read(spec: &'static Spec, args: &[String]) -> Result<Option<Parsed>> {
    let mut parsed = Parsed { spec, values: vec![], options: vec![] };
    let mut words = args.iter();
    let mut literal = false;
    // Where words are searched for, a short -h is one of them; --help still helps.
    let free = spec.arguments.last().is_some_and(|argument| argument.words);
    while let Some(word) = words.next() {
        if literal || !(word.starts_with("--") || word == "-h" && !free) {
            parsed.values.push(word.clone());
            continue;
        }
        let (name, attached) = match word.split_once('=') {
            Some((name, value)) => (name, Some(value.to_owned())),
            None => (word.as_str(), None),
        };
        match (name, spec.option(name)) {
            ("--", _) if attached.is_none() => literal = true,
            ("--json", _) => (),
            ("--help" | "-h", _) => return Ok(None),
            (_, Some(option)) => {
                let value = match (option.value, attached) {
                    (None, Some(_)) => return Err(wrong(spec, &format!("{name} takes no value."))),
                    (None, None) => None,
                    (Some(_), Some(value)) => Some(value),
                    (Some(value), None) => Some(
                        words.next().cloned().ok_or_else(|| wrong(spec, &format!("{name} needs {value}.")))?,
                    ),
                };
                if parsed.has(option.name) && !option.repeat {
                    return Err(wrong(spec, &format!("{name} is given twice.")));
                }
                if let Some(value) = &value {
                    one_of(spec, name, option.values, value)?;
                }
                parsed.options.push((option.name, value));
            }
            // `show --clipboard` predates `show clipboard`.
            (name, None) if spec.path == "show" => parsed.values.push(name.trim_start_matches('-').to_owned()),
            (name, None) => {
                let names = spec.options.iter().map(|option| option.name).chain(["--json", "--help"]);
                let literal = if free { " Write -- before text that starts with --." } else { "" };
                return Err(wrong(spec, &format!("Unknown option: {name}.{}{literal}", hint(name, names))));
            }
        }
    }
    Ok(Some(parsed))
}
fn check(parsed: &Parsed) -> Result<()> {
    let spec = parsed.spec;
    let mut values = parsed.values.iter();
    for argument in spec.arguments {
        match values.next() {
            Some(value) => one_of(spec, argument.name, argument.values, value)?,
            None if argument.required => {
                return Err(wrong(spec, &format!("Missing {}: {}.", argument.name, lower(argument.help))))
            }
            None => break,
        }
    }
    let words = spec.arguments.last().is_some_and(|argument: &Argument| argument.words);
    if let Some(extra) = values.next().filter(|_| !words) {
        let names = table::actions(spec.group()).filter_map(Spec::action);
        return Err(wrong(spec, &format!("Unexpected argument: {extra}.{}", hint(extra, names))));
    }
    match spec.options.iter().find(|option| option.required && !parsed.has(option.name)) {
        Some(option) => Err(wrong(spec, &format!("{} is required.", signature(option.name, option.value)))),
        None => Ok(()),
    }
}
impl Parsed {
    /// The words of a search, joined; quoting them stays possible.
    pub fn query(&self) -> String {
        self.values.join(" ")
    }
}
fn topic(parsed: &Parsed) -> Result<Option<&'static str>> {
    let path = parsed.query();
    if path.is_empty() {
        return Ok(None);
    }
    let known = COMMANDS.iter().map(|spec| spec.path).chain(table::GROUPS.iter().map(|(name, _)| *name));
    match known.clone().find(|name| *name == path) {
        Some(name) => Ok(Some(name)),
        None => Err(Failure::usage(format!("Unknown command: {path}.{} Run ruycast --help.", hint(&path, known)))),
    }
}
fn one_of(spec: &Spec, name: &str, values: Values, value: &str) -> Result<()> {
    match values {
        Values::OneOf(allowed) if !allowed.contains(&value) => Err(wrong(
            spec,
            &format!("Unknown {}: {value}.{} Use {}.", name.to_lowercase(), hint(value, allowed.iter().copied()), allowed.join(", ")),
        )),
        _ => Ok(()),
    }
}
pub fn wrong(spec: &Spec, message: &str) -> Failure {
    Failure::usage(format!("{message} Run ruycast help {}.", spec.path))
}
pub fn signature(name: &str, value: Option<&str>) -> String {
    value.map_or_else(|| name.to_owned(), |value| format!("{name} {value}"))
}
fn lower(text: &str) -> String {
    let mut letters = text.chars();
    letters.next().map_or_else(String::new, |first| first.to_lowercase().chain(letters).collect())
}
fn hint(word: &str, names: impl Iterator<Item = &'static str>) -> String {
    closest(word, names).map_or_else(String::new, |name| format!(" Did you mean {name}?"))
}
/// The nearest name, when it is near enough to be a typing mistake.
fn closest(word: &str, names: impl Iterator<Item = &'static str>) -> Option<&'static str> {
    let word = word.to_lowercase();
    let letters = word.chars().count();
    names
        .filter_map(|name| {
            let distance = distance(&word, name);
            let near = distance <= (letters / 3).max(1) && distance < letters;
            let start = letters >= 2 && name.trim_start_matches('-').starts_with(word.trim_start_matches('-'));
            (near || start).then_some((distance, name))
        })
        .min_by_key(|(distance, _)| *distance)
        .map(|(_, name)| name)
}
/// Edits between two words, counting two swapped neighbours as one.
fn distance(a: &str, b: &str) -> usize {
    let (a, b) = (a.chars().collect::<Vec<_>>(), b.chars().collect::<Vec<_>>());
    let mut rows = vec![(0..=b.len()).collect::<Vec<_>>()];
    for i in 1..=a.len() {
        let mut row = vec![i];
        for j in 1..=b.len() {
            let change = rows[i - 1][j - 1] + usize::from(a[i - 1] != b[j - 1]);
            let mut best = change.min(rows[i - 1][j] + 1).min(row[j - 1] + 1);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                best = best.min(rows[i - 2][j - 2] + 1);
            }
            row.push(best);
        }
        rows.push(row);
    }
    rows[a.len()][b.len()]
}

#[cfg(test)]
mod tests {
    use super::*;
    fn request(line: &[&str]) -> Result<Request> {
        parse(&line.iter().map(|word| (*word).to_owned()).collect::<Vec<_>>())
    }
    fn run(line: &[&str]) -> Parsed {
        match request(line).unwrap() {
            Request::Run(parsed) => parsed,
            other => panic!("{line:?}: {other:?}"),
        }
    }
    fn refused(line: &[&str]) -> String {
        let failure = request(line).unwrap_err();
        assert_eq!(failure.code, super::super::EXIT_USAGE);
        failure.message
    }
    #[test]
    fn options_may_stand_anywhere_and_keep_their_values_literal() {
        let search = run(&["--json", "search", "visual", "--mode", "windows", "studio", "--limit=5"]);
        assert_eq!(search.query(), "visual studio");
        assert_eq!((search.option("--mode"), search.option("--limit")), (Some("windows"), Some("5")));
        let input = run(&["run", "my.script", "--input", "--dry-run"]);
        assert_eq!(input.option("--input"), Some("--dry-run"));
        assert!(!input.has("--dry-run"), "a value is never read as an option");
        assert_eq!(run(&["search", "--", "--limit"]).query(), "--limit");
        assert_eq!(run(&["search", "-h"]).query(), "-h");
        assert_eq!(run(&["search", "grep", "-h"]).query(), "grep -h");
        assert_eq!(run(&["search", "--", "--json"]).query(), "--json");
        assert_eq!(run(&["clipboard", "list", "--", "--foo"]).query(), "--foo");
        assert!(refused(&["clipboard", "list", "--foo"]).contains("Write -- before"));
        assert_eq!(run(&["config", "set", "clipboard.limit", "-5"]).argument(1), "-5");
        let add = run(&["snippets", "add", "--alias", "a", "--alias", "b"]);
        assert_eq!(add.all("--alias").collect::<Vec<_>>(), ["a", "b"]);
        assert_eq!(run(&["show", "--clipboard"]).argument(0), "clipboard");
        assert_eq!(run(&["search", "", "--mode", "menus"]).query(), "");
    }
    #[test]
    fn mistakes_name_the_closest_command_action_option_and_value() {
        assert!(refused(&["serach"]).contains("Did you mean search?"));
        assert!(refused(&["snippets", "lsit"]).contains("Did you mean list?"));
        assert!(refused(&["logs", "sumary"]).contains("Did you mean summary?"));
        assert!(refused(&["search", "--limt", "3"]).contains("Did you mean --limit?"));
        assert!(refused(&["window", "left-hlaf"]).contains("Did you mean left-half?"));
        assert!(!refused(&["zzzzzz"]).contains("Did you mean"));
    }
    #[test]
    fn missing_and_superfluous_words_are_wrong_usage() {
        for line in [
            &["run"][..], &["snippets"], &["snippets", "remove"], &["config", "replace", "@f"], &["logs", "clear"],
            &["performance", "summary", "more"], &["status", "more"], &["logs", "--limit"], &["start", "--headless", "--headless"],
        ] {
            refused(line);
        }
    }
    #[test]
    fn help_is_reachable_from_every_form() {
        for (line, topic) in [
            (&[][..], None), (&["--json"], None), (&["--help"], None), (&["help"], None),
            (&["help", "snippets"], Some("snippets")), (&["snippets", "--help"], Some("snippets")),
            (&["help", "snippets", "add"], Some("snippets add")), (&["snippets", "add", "-h"], Some("snippets add")),
            (&["logs", "--help"], Some("logs")), (&["window", "--help"], Some("window")),
        ] {
            assert!(matches!(request(line), Ok(Request::Help(found)) if found == topic), "{line:?}");
        }
        assert!(refused(&["help", "snipets"]).contains("Did you mean snippets?"));
    }
}
