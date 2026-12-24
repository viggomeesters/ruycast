//! What a clipboard item is, which items a view shows and in what order, and
//! how several of them become one paste. No storage and no windows here.
use crate::clipboard_history::Payload;
use rustcast_core::Clip;
use std::borrow::Cow;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Filter {
    #[default]
    All,
    Pinned,
    Text,
    Links,
    Images,
    Files,
    Colors,
}
impl Filter {
    pub const ALL: [Self; 7] = [Self::All, Self::Pinned, Self::Text, Self::Links, Self::Images, Self::Files, Self::Colors];
    pub fn title(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Pinned => "Pinned",
            Self::Text => "Text",
            Self::Links => "Links",
            Self::Images => "Images",
            Self::Files => "Files",
            Self::Colors => "Colors",
        }
    }
    pub fn next(self) -> Self {
        let at = Self::ALL.iter().position(|filter| *filter == self).unwrap_or(0);
        Self::ALL[(at + 1) % Self::ALL.len()]
    }
    /// Links and colors are text too, so they also show under Text.
    pub fn shows(self, clip: &Clip) -> bool {
        match self {
            Self::All => true,
            Self::Pinned => clip.pinned,
            Self::Text => is_text(clip),
            Self::Links => is_text(clip) && link(&clip.text).is_some(),
            Self::Images => clip.content_type.as_deref() == Some("image"),
            Self::Files => clip.content_type.as_deref() == Some("files"),
            Self::Colors => is_text(clip) && color(&clip.text).is_some(),
        }
    }
}
pub fn is_text(clip: &Clip) -> bool {
    clip.content_type.as_deref().unwrap_or("text") == "text"
}
/// The text that a search looks through.
pub fn searchable(clip: &Clip) -> Cow<'_, str> {
    match clip.recognized_text.as_deref().filter(|text| !text.is_empty()) {
        Some(text) => format!("{}\n{text}", clip.text).into(),
        None => clip.text.as_str().into(),
    }
}
/// Pinned items first, and otherwise the stored order.
pub fn visible(items: &[Clip], filter: Filter) -> impl Iterator<Item = &Clip> {
    let shown = move |pinned: bool| items.iter().filter(move |clip| clip.pinned == pinned && filter.shows(clip));
    shown(true).chain(shown(false))
}
/// One web or mail address and nothing else.
pub fn link(text: &str) -> Option<&str> {
    let text = text.trim();
    let (scheme, rest) = text.split_once(':')?;
    let scheme = scheme.to_ascii_lowercase();
    let named = match scheme.as_str() {
        "mailto" | "tel" => !rest.is_empty(),
        "javascript" | "data" | "file" | "about" | "blob" => false,
        _ => {
            scheme.starts_with(|c: char| c.is_ascii_alphabetic())
                && scheme.chars().all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c))
                && rest.strip_prefix("//").is_some_and(|host| host.starts_with(|c: char| c.is_alphanumeric() || c == '['))
        }
    };
    (named && text.len() <= 8192 && !text.chars().any(|c| c.is_whitespace() || c.is_control())).then_some(text)
}
/// A copied or opened address for a new quicklink: without a user name or
/// password, and with its braces encoded, as those would be placeholders.
pub fn link_template(text: &str) -> Option<String> {
    let link = link(text)?;
    let link = match link.split_once("//") {
        Some((scheme, rest)) => {
            let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
            let host = rest[..end].rfind('@').map_or(0, |at| at + 1);
            format!("{scheme}//{}", &rest[host..])
        }
        None => link.to_owned(),
    };
    Some(link.replace('{', "%7B").replace('}', "%7D"))
}
/// Whether a text reads better in a fixed-width font.
pub fn looks_like_code(text: &str) -> bool {
    let lines: Vec<_> = text.lines().filter(|line| !line.trim().is_empty()).take(200).collect();
    if lines.is_empty() {
        return false;
    }
    let code = lines.iter().filter(|line| {
        let trimmed = line.trim();
        trimmed.ends_with(['{', '}', ';']) || trimmed.starts_with(['{', '}', '<', '#', '$', '"'])
            || line.starts_with(['\t', '|']) || line.starts_with("  ")
            || ["=>", "->", "==", "&&", "::", "();", " = ", "</"].iter().any(|sign| trimmed.contains(sign))
    });
    // One such line can be ordinary text; most lines are not.
    code.count() * 2 > lines.len()
}
/// Red, green, blue and alpha of `#1a2b3c`, `#abc`, `#1a2b3cff` or `rgb(…)`.
pub fn color(text: &str) -> Option<[f64; 4]> {
    let text = text.trim();
    if text.len() > 40 {
        return None;
    }
    if let Some(digits) = text.strip_prefix('#') {
        if !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let wide = match digits.len() {
            3 | 4 => digits.chars().flat_map(|c| [c, c]).collect(),
            6 | 8 => digits.to_owned(),
            _ => return None,
        };
        let part = |at: usize| wide.get(at..at + 2).map_or(1., |pair| f64::from(u8::from_str_radix(pair, 16).unwrap_or(0)) / 255.);
        return Some([part(0), part(2), part(4), part(6)]);
    }
    let lower = text.to_ascii_lowercase();
    let inner = lower.strip_prefix("rgba(").or_else(|| lower.strip_prefix("rgb("))?.strip_suffix(')')?;
    let parts: Vec<f64> = inner.split([',', ' ', '/']).filter(|part| !part.is_empty()).map(|part| part.parse().ok()).collect::<Option<_>>()?;
    let channel = |value: f64| (0. ..=255.).contains(&value).then_some(value / 255.);
    match parts[..] {
        [r, g, b] => Some([channel(r)?, channel(g)?, channel(b)?, 1.]),
        [r, g, b, a] if (0. ..=1.).contains(&a) => Some([channel(r)?, channel(g)?, channel(b)?, a]),
        _ => None,
    }
}
/// One paste of several items, in the order given: texts become lines of one
/// text and files one list. Anything mixed stays separate clipboard items.
pub fn together(mut payloads: Vec<Payload>) -> Payload {
    if payloads.len() == 1 {
        return payloads.remove(0);
    }
    if payloads.iter().all(|payload| matches!(payload, Payload::Text(_))) {
        let lines: Vec<_> = payloads.iter().map(|payload| if let Payload::Text(text) = payload { text.as_str() } else { "" }).collect();
        return Payload::Text(lines.join("\n"));
    }
    if payloads.iter().all(|payload| matches!(payload, Payload::Files(_))) {
        return Payload::Files(payloads.into_iter().flat_map(|payload| if let Payload::Files(files) = payload { files } else { vec![] }).collect());
    }
    Payload::Several(payloads)
}
/// A name for a snippet made from this text: the start of its first line.
pub fn name(text: &str) -> String {
    let line = text.lines().map(str::trim).find(|line| !line.is_empty()).unwrap_or("");
    let short: String = line.chars().take(48).collect();
    if short.is_empty() { "New Snippet".into() } else { short.trim_end().into() }
}
/// "1 item" or "3 items".
pub fn count(number: usize) -> String {
    format!("{number} item{}", if number == 1 { "" } else { "s" })
}
/// The date of an item the way this Mac writes dates.
pub fn when(date: &str) -> String {
    use objc2_foundation::{NSDate, NSDateFormatter, NSDateFormatterStyle};
    let Ok(parsed) = chrono::DateTime::parse_from_rfc3339(date) else { return date.into() };
    objc2::rc::autoreleasepool(|_| {
        let formatter = NSDateFormatter::new();
        formatter.setDateStyle(NSDateFormatterStyle::MediumStyle);
        formatter.setTimeStyle(NSDateFormatterStyle::ShortStyle);
        formatter.setDoesRelativeDateFormatting(true);
        formatter.stringFromDate(&NSDate::dateWithTimeIntervalSince1970(parsed.timestamp() as f64)).to_string()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn clip(id: &str, text: &str, kind: Option<&str>) -> Clip {
        Clip { id: id.into(), text: text.into(), content_type: kind.map(str::to_owned), ..Clip::default() }
    }
    #[test]
    fn filters_show_one_kind_with_pins_first() {
        let mut items = [
            clip("a", "words", None),
            clip("b", "https://example.org/a?b=c", Some("text")),
            clip("c", "Image", Some("image")),
            clip("d", "Files: a", Some("files")),
            clip("e", "#1a2b3c", None),
        ];
        items[2].pinned = true;
        let ids = |filter| visible(&items, filter).map(|clip| clip.id.as_str()).collect::<String>();
        assert_eq!(ids(Filter::All), "cabde");
        assert_eq!(ids(Filter::Text), "abe");
        assert_eq!(ids(Filter::Links), "b");
        assert_eq!(ids(Filter::Images), "c");
        assert_eq!(ids(Filter::Files), "d");
        assert_eq!(ids(Filter::Colors), "e");
        assert_eq!(ids(Filter::Pinned), "c");
        let mut filter = Filter::All;
        for _ in Filter::ALL {
            filter = filter.next();
        }
        assert_eq!(filter, Filter::All);
    }
    #[test]
    fn only_a_whole_address_is_a_link() {
        for yes in ["https://example.org", " http://localhost:8080/x\n", "mailto:a@example.org", "obsidian://open?vault=x", "http://[::1]/"] {
            assert_eq!(link(yes), Some(yes.trim()), "{yes}");
        }
        for no in ["", "example.org", "see https://example.org", "https://", "https:// example.org", "javascript:alert(1)", "data:text/plain,x", "file:///etc/hosts", "note: this", "12:30", "https://a\nhttps://b"] {
            assert_eq!(link(no), None, "{no}");
        }
    }
    #[test]
    fn a_prefilled_link_holds_no_password_and_no_placeholder() {
        for (from, to) in [
            ("https://user:secret@example.org/a@b?c=d@e", "https://example.org/a@b?c=d@e"),
            ("https://a@b@example.org", "https://example.org"),
            ("https://example.org/{query}?x={clipboard}", "https://example.org/%7Bquery%7D?x=%7Bclipboard%7D"),
            ("mailto:a@example.org", "mailto:a@example.org"),
            ("https://example.org/a//b@c", "https://example.org/a//b@c"),
        ] {
            assert_eq!(link_template(from).as_deref(), Some(to));
        }
        assert_eq!(link_template("no link"), None);
    }
    #[test]
    fn code_is_told_from_ordinary_text() {
        for code in ["fn main() {\n    run();\n}", "{\"a\": 1}", "$ cargo test", "SELECT a\n  FROM b\n  WHERE c == 1;", "<p>\n<b>x</b>\n</p>"] {
            assert!(looks_like_code(code), "{code}");
        }
        for text in ["", "Kind regards,\nThe team", "https://example.org/a?b=c", "Call me (after 5); thanks", "Dear all,\n\n  See the list:\n- one\n- two\n- three"] {
            assert!(!looks_like_code(text), "{text}");
        }
    }
    #[test]
    fn colors_are_read_from_their_usual_forms() {
        assert_eq!(color("#fff"), Some([1.; 4]));
        assert_eq!(color(" #000000 "), Some([0., 0., 0., 1.]));
        assert_eq!(color("#00000000"), Some([0.; 4]));
        assert_eq!(color("rgb(255, 0, 0)"), Some([1., 0., 0., 1.]));
        assert_eq!(color("RGBA(0 255 0 / 0.5)"), Some([0., 1., 0., 0.5]));
        for no in ["#12", "#ggg", "fff", "rgb(1,2)", "rgb(300,0,0)", "#añb"] {
            assert_eq!(color(no), None, "{no}");
        }
    }
    #[test]
    fn several_items_paste_in_the_order_they_were_chosen() {
        let text = |text: &str| Payload::Text(text.into());
        assert_eq!(together(vec![text("b"), text("a")]), text("b\na"));
        assert_eq!(
            together(vec![Payload::Files(vec!["file:///b".into()]), Payload::Files(vec!["file:///a".into(), "file:///c".into()])]),
            Payload::Files(vec!["file:///b".into(), "file:///a".into(), "file:///c".into()])
        );
        let mixed = vec![Payload::Image(vec![1]), text("a")];
        assert_eq!(together(mixed.clone()), Payload::Several(mixed));
        assert_eq!(together(vec![Payload::Image(vec![1])]), Payload::Image(vec![1]));
    }
    #[test]
    fn text_in_an_image_is_searchable() {
        let mut image = clip("a", "Image", Some("image"));
        assert_eq!(searchable(&image), "Image");
        image.recognized_text = Some("Total 42".into());
        assert!(searchable(&image).contains("Total 42"));
        assert_eq!(name("\n  Dear all,\nmore"), "Dear all,");
        assert_eq!(name(" \n"), "New Snippet");
    }
}
