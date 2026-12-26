//! What every form shares, without AppKit: its grid, where a choice list opens
//! and which field a refused save is about.
use crate::actions::{EditorView, Mode};
use crate::theme::{size, space, Type};

/// Labels on the left, fields beside them, in one column of the page.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Grid {
    pub width: f64,
    pub label: f64,
    /// From the edge of the column to the fields.
    pub field_x: f64,
    pub field: f64,
}
/// `longest` is the widest label, `inset` the room around it.
pub fn grid(width: f64, longest: f64, inset: f64) -> Grid {
    let width = width.clamp(1., size::PAGE_WIDTH);
    let room = (width - 2. * inset).max(1.);
    let label = longest.ceil().clamp(size::FORM_LABEL, (room * 0.36).max(size::FORM_LABEL)).min(room / 2.);
    let field_x = inset + label + space::M;
    Grid { width, label, field_x, field: (width - inset - field_x).max(1.) }
}
/// Text draws this much to the right of its frame; the frames of labels start
/// earlier by as much, so that letters and boxes share one edge.
pub const INK: f64 = 2.;
/// The distance from one line of a form to the next.
pub const LINE: f64 = size::CONTROL + space::S;

/// Where a list of `count` choices opens: below its button when it fits there,
/// else on the side with the most room. All frames count up from the bottom.
pub fn choice_frame(button: [f64; 4], region: [f64; 4], count: usize) -> [f64; 4] {
    let wanted = count.max(1) as f64 * size::MENU_ROW + 2. * space::XS;
    let gap = space::XS;
    let below = button[1] - gap - region[1];
    let above = region[1] + region[3] - (button[1] + button[3] + gap);
    let width = button[2].max(2. * size::FORM_LABEL).min(region[2]);
    let x = button[0].min(region[0] + region[2] - width).max(region[0]);
    // A list that scrolls ends below a whole choice.
    let fit = |room: f64| {
        if room >= wanted {
            return wanted;
        }
        ((room - 2. * space::XS) / size::MENU_ROW).floor().max(1.) * size::MENU_ROW + 2. * space::XS
    };
    // At least a few rows, also when the button stands in the middle.
    let least = wanted.min(4. * size::MENU_ROW + 2. * space::XS);
    if below >= wanted || below >= above.max(least) {
        let height = fit(below);
        [x, button[1] - gap - height, width, height]
    } else {
        let height = fit(above.max(least).min(region[3]));
        [x, (button[1] + button[3] + gap).min(region[1] + region[3] - height).max(region[1]), width, height]
    }
}

/// A name in a question or a title, with nothing in it that is not seen: no
/// marks that turn the text around, and on one line.
pub fn shown_name(title: &str) -> String {
    let hidden = |c: char| matches!(c, '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{115f}' | '\u{1160}' | '\u{180e}' | '\u{2061}'..='\u{2064}' | '\u{206a}'..='\u{206f}' | '\u{e0000}'..='\u{e007f}');
    let text: String = rustcast_core::clean_title(title)
        .chars()
        .filter(|c| !hidden(*c))
        .map(|c| if c.is_control() || matches!(c, '\u{2028}' | '\u{2029}') { ' ' } else { c })
        .collect();
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.is_empty() { "Unnamed".into() } else { text }
}
/// The question before something is lost: what it is about, and what happens.
pub fn question(editor: &EditorView) -> (String, &'static str) {
    let name = shown_name(&editor.title);
    if editor.mode == Mode::ForceQuit {
        let process = editor.command["pid"].as_i64().map(|pid| format!(" · process {pid}")).unwrap_or_default();
        (format!("“{name}”{process}"), "Unsaved changes in it are lost.")
    } else {
        (format!("“{name}”"), "It disappears from Ruycast, with its aliases and hotkey. Undo brings it back.")
    }
}
/// Extra lines for a text of which one line holds about this many letters.
fn more_lines(text: &str, letters: usize, free: usize) -> f64 {
    (text.chars().count().div_ceil(letters)).saturating_sub(free) as f64 * Type::Body.line()
}

/// What the form of an open editor needs between its title and its bar.
/// Nothing for a full editor, which takes all the room there is.
pub fn body_height(editor: &EditorView) -> Option<f64> {
    // In the narrowest window the bar has room for so many letters.
    const BAR: usize = 38;
    let told = problem(&editor.error, "", |_| String::new()).filter(|_| matches!(editor.mode, Mode::Alias | Mode::Hotkey));
    let message = match &told {
        Some(problem) => more_lines(&problem.text, 44, 2),
        None => more_lines(&editor.error, BAR, 1),
    };
    form_height(editor).map(|height| height + message)
}
fn form_height(editor: &EditorView) -> Option<f64> {
    // Around the lines of one card.
    let around = 2. * space::M - space::S + space::XS + space::L;
    let note = Type::Secondary.line() + space::XS;
    match editor.mode {
        Mode::Input => match &editor.template_fields {
            // An open choice list has room for a few choices.
            Some(fields) => {
                let lists = fields.0.iter().enumerate().filter(|(_, field)| !field.options.is_empty()).map(|(index, field)| {
                    (index + 1) as f64 * LINE + field.options.len().min(4) as f64 * size::MENU_ROW + 2. * space::L
                });
                Some(lists.fold(fields.0.len() as f64 * LINE + around, f64::max))
            }
            None => Some(5. * LINE + 2. * note + around),
        },
        Mode::Alias | Mode::Hotkey => Some(LINE + 2. * note + around),
        Mode::Remove | Mode::ForceQuit => Some(LINE + 2. * note + around + more_lines(&question(editor).0, 52, 1)),
        Mode::Edit => match editor.command["_editScope"].as_str() {
            Some("name") => Some(LINE + around),
            Some("label") => Some(LINE + note + around),
            Some("autoQuit") => Some(2. * (LINE + note) + around),
            _ => None,
        },
    }
}

/// A refused save, said at the field it is about.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Problem {
    pub field: &'static str,
    pub text: String,
}
/// Shown at the bottom while the field itself says what is wrong.
pub const MARKED: &str = "Not saved. Check the marked field.";
/// The same for a form that asks for values, which all have to be there.
pub const EMPTY: &str = "Fill in the marked fields.";
/// What saving the open form said about one of its fields. An answer counts
/// once: after the field is repaired it stays silent until saving is refused
/// again, however often the window is drawn or its page is built again.
#[derive(Default)]
pub struct Refusals {
    /// The last answer that was looked at: form, attempt and message.
    handled: Option<(u64, u64, String)>,
    /// Whether that message is told at a field, or was replaced by one that is.
    told: bool,
    marked: Option<Marked>,
}
struct Marked {
    problem: Problem,
    /// What was refused; another value is a repair.
    value: String,
    /// Refused by the window itself, so the next answer without a message
    /// does not take it back.
    own: bool,
}
impl Refusals {
    /// An answer about this attempt to save the form `token`. Only for one
    /// that is finished. True when it is a new refusal of one field.
    pub fn answer(&mut self, token: u64, attempt: u64, error: &str, kind: &str, value: impl Fn(&str) -> String) -> bool {
        let same = self.handled.as_ref().is_some_and(|(form, tried, said)| (*form, *tried, said.as_str()) == (token, attempt, error));
        if same {
            self.edited(value);
            return false;
        }
        let other = self.handled.as_ref().is_none_or(|(form, ..)| *form != token);
        self.handled = Some((token, attempt, error.to_owned()));
        if error.is_empty() {
            if other || self.marked.as_ref().is_some_and(|marked| !marked.own) {
                self.marked = None;
            }
            self.told = false;
            return false;
        }
        self.mark(problem(error, kind, &value), value, false)
    }
    /// The same for a check that the window did by itself.
    pub fn own(&mut self, error: &str, kind: &str, value: impl Fn(&str) -> String) -> bool {
        self.mark(problem(error, kind, &value), value, true)
    }
    fn mark(&mut self, problem: Option<Problem>, value: impl Fn(&str) -> String, own: bool) -> bool {
        self.told = problem.is_some();
        self.marked = problem.map(|problem| Marked { value: value(problem.field), problem, own });
        self.told
    }
    /// True when the marked field has another value now, and is not marked
    /// any more.
    pub fn edited(&mut self, value: impl Fn(&str) -> String) -> bool {
        let repaired = self.marked.as_ref().is_some_and(|marked| value(marked.problem.field) != marked.value);
        if repaired {
            self.marked = None;
        }
        repaired
    }
    pub fn marked(&self) -> Option<&Problem> {
        self.marked.as_ref().map(|marked| &marked.problem)
    }
    /// What the bar says for this message.
    pub fn summary(&self, error: &str) -> String {
        if self.marked.is_some() {
            MARKED.into()
        } else if self.told {
            String::new()
        } else {
            error.into()
        }
    }
}
/// Nothing when the message is not about one field of this kind of form.
pub fn problem(error: &str, kind: &str, value: impl Fn(&str) -> String) -> Option<Problem> {
    let after = |prefix: &str| error.strip_prefix(prefix).map(str::trim);
    let at = |field: &'static str, text: String| Some(Problem { field, text });
    let place = match kind {
        "url" => "an address, such as https://example.com",
        "path" => "a folder or file, such as ~/Documents",
        "snippet" => "the text to paste",
        _ => "the file to run, such as ~/bin/script",
    };
    if let Some(name) = after("Empty or duplicate command id/alias:") {
        let own = value("aliases").split(',').filter(|alias| alias.trim().to_lowercase() == name.to_lowercase()).count();
        return at("aliases", if own > 1 {
            format!("Duplicate alias “{name}”: it is in this list twice. Remove one.")
        } else {
            format!("Duplicate alias “{name}”: another command has it. Choose another one.")
        });
    }
    if let Some(keys) = after("Duplicate hotkey:") {
        return at("hotkey", format!("Duplicate hotkey {}: it is already used. Record another one.", crate::presentation::shortcut(keys).0));
    }
    if error.starts_with("Commands need id, title and target") {
        return if value("title").trim().is_empty() { at("title", "Enter a name.".into()) } else { at("target", format!("Enter {place}.")) };
    }
    if error.starts_with("Duplicate or non-snippet keyword") {
        return at("keyword", "Duplicate keyword: another snippet has it. Choose another one.".into());
    }
    if error.starts_with("Snippet keywords must be") {
        return at("keyword", "Use 1 to 64 characters without spaces.".into());
    }
    if error.starts_with(crate::utilities::NAME_TOO_LONG) {
        return at("label", error.into());
    }
    if error.starts_with("Unsupported URL") || error.starts_with("Invalid file URL") || error.starts_with("Paths must be absolute") {
        return at("target", format!("This cannot be opened. Enter {place}."));
    }
    if error.starts_with("Script needs an absolute") {
        let file = value("target");
        return if file.starts_with('/') || file.starts_with("~/") {
            at("timeout", "Use 0.1 to 300 seconds.".into())
        } else {
            at("target", format!("Enter {place}."))
        };
    }
    if error.starts_with("Timeout must") {
        return at("timeout", format!("{error} Use 0.1 to 300."));
    }
    if error.starts_with("Auto Quit minutes") {
        return at("autoQuitMinutes", error.into());
    }
    let shortcut = ["Invalid hotkey", "Unsupported hotkey", "Choose cmd", "Choose alt", "Choose a single", "Use Fn", "Use Ctrl+", "Hotkey changed"];
    if shortcut.iter().any(|start| error.starts_with(start)) {
        return at("hotkey", error.into());
    }
    if error.starts_with("Aliases changed") {
        return at("aliases", error.into());
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn every_width_leaves_room_for_the_label_and_the_field() {
        for width in [440., 560., 720., 1160.] {
            for longest in [20., 130., 900.] {
                let grid = grid(width, longest, space::L);
                assert!(grid.width <= width && grid.width <= size::PAGE_WIDTH);
                assert!(grid.field > grid.label, "{width} {longest} {grid:?}");
                assert!(grid.field_x + grid.field + space::L <= grid.width + 0.5, "{grid:?}");
            }
        }
        assert_eq!(grid(720., 20., 16.).field_x, grid(720., 60., 16.).field_x, "short labels share one edge");
    }
    #[test]
    fn a_choice_list_stays_in_its_window_and_off_its_button() {
        let region = [0., 42., 480., 392.];
        for bottom in [60., 150., 240., 390.] {
            let button = [150., bottom, 300., size::CONTROL];
            for count in [1, 2, 9, 50] {
                let [x, y, width, height] = choice_frame(button, region, count);
                assert!(x >= 0. && x + width <= 480. && y >= 42. && y + height <= 434., "{bottom} {count}: {y} {height}");
                assert!(y + height <= bottom || y >= bottom + size::CONTROL, "{bottom} {count} covers its button");
                assert!(height >= (count.min(3) as f64) * size::MENU_ROW, "{bottom} {count}: {height}");
            }
        }
        let [_, y, _, height] = choice_frame([150., 300., 300., 30.], region, 2);
        assert!(height < 3. * size::MENU_ROW && y + height < 300., "two choices make a short list below the button");
    }
    #[test]
    fn a_refusal_is_told_once_and_again_after_the_next_attempt() {
        const TAKEN: &str = "Empty or duplicate command id/alias: safari";
        let is = |value: &'static str| move |_: &str| value.to_owned();
        let mut refusals = Refusals::default();
        assert!(refusals.answer(1, 1, TAKEN, "url", is("safari")));
        assert_eq!(refusals.summary(TAKEN), MARKED);
        // Repaired, drawn again, and even with the old value back: silent.
        assert!(refusals.edited(is("safaris")));
        for value in ["safaris", "safari"] {
            assert!(!refusals.answer(1, 1, TAKEN, "url", is(value)));
            assert!(refusals.marked().is_none() && refusals.summary(TAKEN).is_empty());
        }
        // The same words after another attempt are another refusal.
        assert!(refusals.answer(1, 2, TAKEN, "url", is("safari")));
        assert_eq!(refusals.summary(TAKEN), MARKED);
        // The window refuses the next one itself; the old answer stays away.
        assert!(refusals.own("Timeout must be a number of seconds.", "script", is("soon")));
        assert!(!refusals.answer(1, 2, TAKEN, "url", is("soon")));
        assert_eq!(refusals.marked().unwrap().field, "timeout");
        assert!(refusals.edited(is("12")));
        assert!(!refusals.answer(1, 2, TAKEN, "url", is("12")));
        assert!(refusals.marked().is_none() && refusals.summary(TAKEN).is_empty());
        // A message about no field stays in the bar; another form starts anew.
        const ELSEWHERE: &str = "Command was removed. Reopen it before editing.";
        assert!(!refusals.answer(1, 3, ELSEWHERE, "url", is("")));
        assert_eq!(refusals.summary(ELSEWHERE), ELSEWHERE);
        assert!(refusals.answer(1, 4, TAKEN, "url", is("safari")));
        assert!(!refusals.answer(2, 0, "", "url", is("safari")));
        assert!(refusals.marked().is_none());
    }
    #[test]
    fn an_alias_that_is_twice_in_the_list_does_not_blame_another_command() {
        let say = |aliases: &'static str| problem("Empty or duplicate command id/alias: a", "url", move |_| aliases.into()).unwrap().text;
        assert!(say("a, a").contains("twice") && say("A,b , a").contains("twice"));
        assert!(say("a, b").contains("another command"));
    }
    #[test]
    fn a_refused_save_is_said_at_its_field_with_a_repair() {
        let filled = |key: &str| if key == "target" { "~/bin/own".to_owned() } else { "Own".into() };
        for (error, kind, field) in [
            ("Empty or duplicate command id/alias: safari", "url", "aliases"),
            ("Duplicate hotkey: cmd+a", "url", "hotkey"),
            ("Commands need id, title and target.", "url", "target"),
            ("Duplicate or non-snippet keyword.", "snippet", "keyword"),
            ("Snippet keywords must be 1–64 characters without spaces.", "snippet", "keyword"),
            ("Unsupported URL in link.one", "url", "target"),
            ("Paths must be absolute or start with ~/", "path", "target"),
            ("Timeout must be a number of seconds.", "script", "timeout"),
            ("Script needs an absolute executable path and timeout 0.1–300 seconds.", "script", "timeout"),
        ] {
            let found = problem(error, kind, filled).unwrap_or_else(|| panic!("{error}"));
            assert_eq!(found.field, field, "{error}");
            assert!(found.text.ends_with('.') && !found.text.contains("link.one"), "{}", found.text);
        }
        assert_eq!(problem("Commands need id, title and target.", "url", |_| String::new()).unwrap().field, "title");
        assert!(problem("title changed elsewhere. Reopen the item before editing.", "url", filled).is_none());
    }
}
