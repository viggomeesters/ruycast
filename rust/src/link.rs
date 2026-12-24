//! `ruycast://` links. Anyone can write one, so everything unusual is refused:
//! a link is a request, never an instruction.
//!
//! `ruycast://open?scope=snippets&query=text`, `ruycast://search?query=text`
//! and `ruycast://run/COMMAND-ID?argument=value`.
use crate::script_folder::plain;
use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

const BYTES: usize = 2048;
const VALUE: usize = 1000;
const VALUES: usize = 10;
/// Views a link may open. Clipboard history, running processes and Settings,
/// which would take the keyboard without waiting for the user, are not.
pub const SCOPES: &[&str] = &["commands", "snippets", "quicklinks", "files", "windows", "menus"];

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Link {
    Open { scope: String, query: Option<String> },
    Run { id: String, values: Vec<(String, String)> },
}
fn unescape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('%') {
        out.push_str(&rest[..at]);
        let code = rest.get(at + 1..at + 3).and_then(|hex| u8::from_str_radix(hex, 16).ok()).filter(u8::is_ascii);
        out.push(code.map_or('%', char::from));
        rest = &rest[at + if code.is_some() { 3 } else { 1 }..];
    }
    out + rest
}
fn decode(text: &str) -> Result<String, String> {
    let mut bytes = Vec::with_capacity(text.len());
    let mut rest = text.as_bytes();
    while let [first, tail @ ..] = rest {
        rest = tail;
        if *first != b'%' {
            bytes.push(*first);
            continue;
        }
        let hex = tail.get(..2).filter(|hex| hex.iter().all(u8::is_ascii_hexdigit)).ok_or("The link has a broken % code.")?;
        bytes.push(u8::from_str_radix(std::str::from_utf8(hex).unwrap_or_default(), 16).map_err(|e| e.to_string())?);
        rest = &tail[2..];
    }
    let text = String::from_utf8(bytes).map_err(|_| "The link is not UTF-8.")?;
    if !plain(&text, VALUE) {
        return Err("The link has text that is too long or holds invisible characters.".into());
    }
    // Decode on: a link must not carry another one for a later reader.
    let mut nested = text.clone();
    for _ in 0..4 {
        if nested.to_lowercase().replace(char::is_whitespace, "").contains("ruycast:") {
            return Err("A link cannot hold another Ruycast link.".into());
        }
        nested = unescape(&nested);
    }
    Ok(text)
}
pub fn parse(text: &str) -> Result<Link, String> {
    if text.len() > BYTES || !text.bytes().all(|b| b.is_ascii_graphic()) {
        return Err("The link is too long or not a valid address.".into());
    }
    let rest = match text.get(..10) {
        Some(scheme) if scheme.eq_ignore_ascii_case("ruycast://") => &text[10..],
        _ => return Err("This is not a ruycast:// link.".into()),
    };
    if rest.contains('#') {
        return Err("The link has parts that are not used.".into());
    }
    let (place, query) = rest.split_once('?').map_or((rest, ""), |(place, query)| (place, query));
    let (action, path) = place.split_once('/').unwrap_or((place, ""));
    let mut values: Vec<(String, String)> = Vec::new();
    for pair in query.split('&').filter(|_| !query.is_empty()) {
        let (name, value) = pair.split_once('=').ok_or("Write each value in the link as name=value.")?;
        let (name, value) = (decode(name)?, decode(value)?);
        if name.is_empty() || values.len() == VALUES || values.iter().any(|(known, _)| *known == name) {
            return Err("The link has an empty, double or too many values.".into());
        }
        values.push((name, value));
    }
    match action.to_ascii_lowercase().as_str() {
        "run" => {
            let id = decode(path)?;
            if id.is_empty() {
                return Err("The link names no command.".into());
            }
            Ok(Link::Run { id, values })
        }
        action @ ("open" | "search") => {
            let mut link = (None, None);
            for (name, value) in values {
                match name.as_str() {
                    "scope" if action == "open" => link.0 = Some(value),
                    "query" => link.1 = Some(value),
                    _ => return Err(format!("The link has an unknown value: {name}.")),
                }
            }
            let scope = link.0.unwrap_or_else(|| "commands".into());
            if !path.is_empty() || !SCOPES.contains(&scope.as_str()) {
                return Err("Links cannot open this view.".into());
            }
            if action == "search" && link.1.is_none() {
                return Err("The link has no query.".into());
            }
            Ok(Link::Open { scope, query: link.1 })
        }
        _ => Err("The link asks for something Ruycast does not know.".into()),
    }
}
/// The link that runs a command, for people to copy.
pub fn run(id: &str) -> String {
    let mut link = String::from("ruycast://run/");
    for byte in id.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~/".contains(&byte) {
            link.push(byte.into());
        } else {
            link += &format!("%{byte:02X}");
        }
    }
    link
}
/// At most five links in ten seconds; a page cannot flood the screen.
#[derive(Default)]
pub struct Rate(VecDeque<Instant>);
impl Rate {
    pub fn allow(&mut self, now: Instant) -> bool {
        self.0.retain(|at| now.saturating_duration_since(*at) < Duration::from_secs(10));
        let free = self.0.len() < 5;
        if free {
            self.0.push_back(now);
        }
        free
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn open(scope: &str, query: Option<&str>) -> Link {
        Link::Open { scope: scope.into(), query: query.map(Into::into) }
    }
    #[test]
    fn the_three_forms_are_read_and_copied_links_read_back() {
        assert_eq!(parse("ruycast://open").unwrap(), open("commands", None));
        assert_eq!(parse("RUYCAST://open?scope=snippets&query=caf%C3%A9%20%26").unwrap(), open("snippets", Some("café &")));
        assert_eq!(parse("ruycast://search?query=a+b").unwrap(), open("commands", Some("a+b")));
        let run_it = parse("ruycast://run/scripts/hi.sh?Who=You").unwrap();
        assert_eq!(run_it, Link::Run { id: "scripts/hi.sh".into(), values: vec![("Who".into(), "You".into())] });
        for id in ["window.left-half", "scripts/a b.sh", "é?&=#%"] {
            assert_eq!(parse(&run(id)).unwrap(), Link::Run { id: id.into(), values: vec![] });
        }
    }
    #[test]
    fn everything_unusual_is_refused() {
        for link in [
            "", "ruycast:", "ruycast:open", "https://open", "ruycast://", "ruycast://quit", "ruycast://config/set?theme=dark",
            "ruycast://open?scope=clipboard", "ruycast://open?scope=processes", "ruycast://open?scope=settings", "ruycast://open/extra", "ruycast://open?limit=1",
            "ruycast://search", "ruycast://search?scope=files&query=a", "ruycast://run", "ruycast://run/", "ruycast://run/a#b",
            "ruycast://user@run/a", "ruycast://run:80/a", "ruycast://run/a?b", "ruycast://run/a?=b", "ruycast://run/a?b=1&b=2",
            "ruycast://run/a?b=%zz", "ruycast://run/a?b=%2", "ruycast://run/a?b=%ff", "ruycast://run/a?b=%00", "ruycast://run/a?b=%0A",
            "ruycast://run/a?b=%E2%80%AE", "ruycast://run/a b", "ruycast://run/é",
            "ruycast://run/a?b=ruycast://run/c", "ruycast://run/a?b=RUYCAST%3Arun", "ruycast://run/a?b=ruycast%253A//run", "ruycast://run/a?b=ruycast%25253Arun", "ruycast://run/a?b=%2572uycast%253Arun",
        ] {
            assert!(parse(link).is_err(), "{link}");
        }
        assert!(parse(&format!("ruycast://run/a?b={}", "x".repeat(1001))).is_err());
        assert!(parse(&format!("ruycast://run/a?b={}", "x".repeat(3000))).is_err());
        let many: Vec<_> = (0..11).map(|n| format!("v{n}=1")).collect();
        assert!(parse(&format!("ruycast://run/a?{}", many.join("&"))).is_err());
    }
    #[test]
    fn a_flood_of_links_is_cut_off_and_recovers() {
        let (mut rate, start) = (Rate::default(), Instant::now());
        assert_eq!((0..20).filter(|_| rate.allow(start)).count(), 5);
        assert!(!rate.allow(start + Duration::from_secs(9)));
        assert!(rate.allow(start + Duration::from_secs(10)));
    }
}
