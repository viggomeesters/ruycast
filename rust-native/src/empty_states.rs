//! What a list says when it shows nothing, and the one thing to do about it.
//! Every state but a list that is still loading has an action that works.
use crate::file_index::State;
use crate::session::LauncherScope;
use crate::system_search::{Denied, Scope};
use rustcast_core::builtins::History;

/// What the button does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
    /// One of the actions that need no selected row.
    Named(&'static str),
    ClearSearch,
    /// Out of a scope, to everything.
    SearchAll,
    ClipboardFilter,
    ClipboardResume,
    /// Loads the results of a script again.
    Reload,
    /// The privacy pane of System Settings.
    Accessibility,
    /// The Spotlight page of System Settings.
    Spotlight,
    /// Every command in the list of Settings.
    AllCommands,
}
#[derive(Clone, Debug, PartialEq)]
pub struct Empty {
    pub symbol: &'static str,
    pub title: String,
    pub hint: String,
    pub action: Option<(&'static str, Act)>,
}
impl Empty {
    pub fn text(&self) -> Vec<String> {
        let action = self.action.map(|(label, _)| label.to_owned());
        [self.title.clone(), self.hint.clone()].into_iter().filter(|text| !text.is_empty()).chain(action).collect()
    }
}
fn say(symbol: &'static str, title: impl Into<String>, hint: impl Into<String>, label: &'static str, act: Act) -> Empty {
    Empty { symbol, title: title.into(), hint: hint.into(), action: Some((label, act)) }
}
/// Nothing yet, and nothing to do but wait.
pub fn loading() -> Empty {
    Empty { symbol: "hourglass", title: "Loading…".into(), hint: String::new(), action: None }
}
/// What the password history says while macOS may be asking for access.
pub const KEYCHAIN: &str = "Waiting for the Keychain";
pub fn keychain() -> Empty {
    Empty { symbol: "key", title: KEYCHAIN.into(), hint: "macOS may be asking for access.".into(), action: None }
}
const CLEAR: &str = "Clear Search";
const FEWER: &str = "Try fewer letters or another word.";

/// The clipboard history, as far as an empty list depends on it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Clipboard<'a> {
    pub enabled: bool,
    /// Waits for the welcome guide.
    pub held: bool,
    pub paused: bool,
    pub filtered: bool,
    /// Why it is empty, in the words of the list itself.
    pub why: &'a str,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum List<'a> {
    /// The answers of a script.
    Results,
    Clipboard(Clipboard<'a>),
    /// The history of a password, username or text command.
    Utility(History),
    Launcher(Option<LauncherScope>, Option<Scope>),
}
/// `problem` is why the list could not be read, `denied` the permission that
/// a search of this Mac went without, `index` what the search for files uses.
pub fn launcher(list: List<'_>, query: &str, problem: Option<&str>, denied: Option<Denied>, index: State) -> Empty {
    let searching = !query.trim().is_empty();
    let (symbol, things) = match list {
        List::Results => ("magnifyingglass", "results"),
        List::Clipboard(_) => ("doc.on.clipboard", "clipboard items"),
        List::Utility(History::Password) => ("key", "passwords"),
        List::Utility(History::Username) => ("person", "usernames"),
        List::Utility(History::Text) => ("clock", "texts"),
        List::Launcher(Some(LauncherScope::Snippets), _) => ("text.quote", "snippets"),
        List::Launcher(Some(LauncherScope::Quicklinks), _) => ("link", "quicklinks"),
        List::Launcher(_, Some(Scope::Tabs)) => ("safari", "Safari tabs"),
        List::Launcher(_, Some(Scope::Windows)) => ("macwindow", "windows"),
        List::Launcher(_, Some(Scope::Menus)) => ("menubar.rectangle", "menu actions"),
        List::Launcher(_, Some(Scope::Shortcuts)) => ("square.stack.3d.up", "shortcuts"),
        List::Launcher(_, Some(Scope::Files)) => ("doc.text.magnifyingglass", "files"),
        List::Launcher(_, Some(Scope::Processes)) => ("cpu", "processes"),
        List::Launcher(..) => ("magnifyingglass", "commands"),
    };
    if let Some(problem) = problem {
        let (label, act) = match (list, denied) {
            (List::Results, _) => ("Try Again", Act::Reload),
            (List::Clipboard(_), _) => ("Clipboard Settings", Act::Named("clipboard.settings")),
            (List::Launcher(None, Some(_)), Some(Denied::Accessibility)) => ("Open Accessibility Settings", Act::Accessibility),
            (List::Launcher(None, Some(_)), Some(Denied::Safari)) => ("Allow Safari Access…", Act::Named("safari-access")),
            (List::Launcher(None, Some(_)), None) => ("Try Again", Act::Named("refresh-system")),
            _ if searching => (CLEAR, Act::ClearSearch),
            _ => ("Search Everything", Act::SearchAll),
        };
        return say("exclamationmark.triangle", format!("Could not show {things}"), problem, label, act);
    }
    if let List::Clipboard(clipboard) = list {
        if !clipboard.enabled && !searching && !clipboard.filtered {
            return say(symbol, "Clipboard history is off", "Turn it on to find and paste what you copied before. It stays on this Mac.", "Clipboard Settings", Act::Named("clipboard.settings"));
        }
        if clipboard.held && !searching && !clipboard.filtered {
            return say(symbol, "Clipboard history has not started", "It starts when you pass its step in the welcome guide, or close the guide.", "Open the Guide", Act::Named("clipboard.guide"));
        }
        if clipboard.filtered && !searching {
            return say(symbol, clipboard.why, "Something else may be in your history.", "Show Everything", Act::ClipboardFilter);
        }
        if !searching {
            return if clipboard.paused {
                say(symbol, "Clipboard history is paused", "What you copy now is not kept.", "Resume", Act::ClipboardResume)
            } else {
                say(symbol, clipboard.why, "Copy something in any app and it appears here.", "Clipboard Settings", Act::Named("clipboard.settings"))
            };
        }
    }
    if searching && matches!(list, List::Launcher(None, Some(Scope::Files))) {
        let words = match index {
            State::Unknown | State::Working => None,
            State::Building => return say("hourglass", "Not in the index yet", "Spotlight is still building its index. More files appear here as it goes on.", CLEAR, Act::ClearSearch),
            State::Stalled => Some(("Spotlight finds no new files", "Restarting this Mac may help. If not, rebuild the index: add your disk to Search Privacy in Spotlight Settings and remove it again.")),
            State::Stuck => Some(("Spotlight finds no new files", "A restart did not help. Rebuild the index: add your disk to Search Privacy in Spotlight Settings and remove it again.")),
            State::Off => Some(("Spotlight is off for this disk", "Search Files needs its index. See whether your disk is under Search Privacy in Spotlight Settings.")),
        };
        if let Some((title, hint)) = words {
            return say("exclamationmark.triangle", title, hint, "Open Spotlight Settings", Act::Spotlight);
        }
    }
    if searching {
        let title = if list == List::Results { "No results".into() } else { format!("No {things} found") };
        return say(symbol, title, FEWER, CLEAR, Act::ClearSearch);
    }
    let refresh = ("Refresh", Act::Named("refresh-system"));
    let (title, hint, (label, act)) = match list {
        List::Results => ("No results".to_owned(), "The script gave nothing to choose from.", ("Try Again", Act::Reload)),
        List::Launcher(Some(LauncherScope::Snippets), _) => ("No snippets yet".into(), "Save a text once and insert it anywhere.", ("New Snippet", Act::Named("new-snippet"))),
        List::Launcher(Some(LauncherScope::Quicklinks), _) => ("No quicklinks yet".into(), "Save a link once and open it with a few letters.", ("New Quicklink", Act::Named("new-quicklink"))),
        List::Utility(kind) => (
            format!("No {things} yet"),
            match kind {
                History::Password => "Search for Generate Password. Passwords you make appear here.",
                History::Username => "Search for Generate Username. Usernames you make appear here.",
                History::Text => "Search for Set Text. Text you save with it appears here.",
            },
            ("Search Everything", Act::SearchAll),
        ),
        List::Launcher(_, Some(Scope::Files)) => ("Search files and folders".into(), "Type a part of the name.", ("Search Everything", Act::SearchAll)),
        List::Launcher(_, Some(scope)) => (
            format!("No {things} yet"),
            match scope {
                Scope::Tabs => "Open a page in Safari first.",
                Scope::Windows => "Open a window first.",
                Scope::Menus => "Go to an app with a menu first.",
                Scope::Shortcuts => "Make one in the Shortcuts app first.",
                _ => "",
            },
            refresh,
        ),
        _ => (format!("No {things} yet"), "Save a link once and open it with a few letters.", ("New Quicklink", Act::Named("new-quicklink"))),
    };
    say(symbol, title, hint, label, act)
}
/// A list in Settings: its page, its filter and whether something is typed.
pub fn library(tab: &str, filter: &str, searching: bool) -> Empty {
    match (searching, tab, filter) {
        (true, "snippets", _) => say("text.quote", "No snippets found", FEWER, CLEAR, Act::ClearSearch),
        (true, "quicklinks", _) => say("link", "No quicklinks found", FEWER, CLEAR, Act::ClearSearch),
        (true, ..) => say("magnifyingglass", "No commands found", FEWER, CLEAR, Act::ClearSearch),
        (_, "snippets", _) => say("text.quote", "No snippets yet", "Save a text once and insert it anywhere with a keyword.", "New Snippet", Act::Named("new-snippet")),
        (_, "quicklinks", _) => say("link", "No quicklinks yet", "Save a link once and open it with a few letters.", "New Quicklink", Act::Named("new-quicklink")),
        (_, _, "disabled") => say("checkmark.circle", "Every command is on", "Commands that you turn off appear here.", "Show All Commands", Act::AllCommands),
        (_, _, "unused") => say("checkmark.circle", "Nothing is unused", "Every enabled command was used, or the statistics are younger than a week.", "Show All Commands", Act::AllCommands),
        (_, _, "script") => say("terminal", "No scripts yet", "Run a program of your own from the launcher.", "New Script", Act::Named("new-script")),
        _ => say("magnifyingglass", "No commands of this kind", "Another filter shows more.", "Show All Commands", Act::AllCommands),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn every_empty_list_says_what_to_do_with_an_action_that_exists() {
        let off = Clipboard { enabled: false, held: false, paused: false, filtered: false, why: "Clipboard is empty" };
        let mut lists = vec![List::Results, List::Clipboard(off), List::Clipboard(Clipboard { enabled: true, ..off }), List::Clipboard(Clipboard { enabled: true, held: true, ..off }), List::Clipboard(Clipboard { enabled: true, paused: true, ..off }), List::Clipboard(Clipboard { enabled: true, filtered: true, ..off })];
        lists.extend([History::Password, History::Username, History::Text].map(List::Utility));
        lists.extend([LauncherScope::Snippets, LauncherScope::Quicklinks].map(|scope| List::Launcher(Some(scope), None)));
        lists.extend([Scope::MainTabs, Scope::Tabs, Scope::Windows, Scope::Menus, Scope::Shortcuts, Scope::Files, Scope::Processes].map(|scope| List::Launcher(None, Some(scope))));
        let mut all = vec![];
        for list in lists {
            for query in ["", "  ", "word"] {
                for problem in [None, Some("It did not answer."), Some(crate::system_search::ACCESSIBILITY_PERMISSION), Some(crate::system_search::SAFARI_PERMISSION)] {
                    all.push((format!("{list:?} {query:?} {problem:?}"), launcher(list, query, problem, problem.and_then(Denied::of), Default::default())));
                }
            }
        }
        for tab in ["commands", "snippets", "quicklinks"] {
            for filter in ["all", "disabled", "unused", "script", "app"] {
                all.extend([true, false].map(|searching| (format!("{tab} {filter} {searching}"), library(tab, filter, searching))));
            }
        }
        for (state, empty) in &all {
            let (label, act) = empty.action.unwrap_or_else(|| panic!("nothing to do: {state}"));
            assert!(!label.is_empty() && !empty.title.is_empty(), "{state}");
            if let Act::Named(name) = act {
                assert!(crate::action_menu::global(name), "{name} needs a selected row: {state}");
            }
        }
        assert!(loading().action.is_none() && keychain().action.is_none());
    }
    #[test]
    fn a_search_for_files_says_when_the_index_is_the_reason() {
        let files = List::Launcher(None, Some(Scope::Files));
        for (index, title) in [(State::Stalled, "finds no new files"), (State::Stuck, "finds no new files"), (State::Building, "yet"), (State::Off, "off")] {
            let empty = launcher(files, "report", None, None, index);
            // The button does what the text tells to do.
            let (label, act) = empty.action.unwrap();
            assert!(empty.title.contains(title) && (act == Act::Spotlight) == (index != State::Building), "{empty:?}");
            assert!(act != Act::Spotlight || empty.hint.contains("Spotlight Settings") && label.contains("Spotlight Settings"));
            // Nothing typed, another list and a failure have their own words.
            assert!(!launcher(files, "", None, None, index).title.contains(title));
            assert_eq!(launcher(List::Launcher(None, Some(Scope::Windows)), "x", None, None, index).action.unwrap().1, Act::ClearSearch);
            assert_eq!(launcher(files, "x", Some("Why."), None, index).hint, "Why.");
        }
        for index in [State::Unknown, State::Working] {
            assert_eq!(launcher(files, "report", None, None, index).title, "No files found");
        }
        // Nothing promises that a restart is enough.
        assert!(launcher(files, "x", None, None, State::Stalled).hint.contains("Restarting this Mac may help"));
        assert!(!launcher(files, "x", None, None, State::Stuck).hint.contains("may help"));
    }
    #[test]
    fn the_action_fits_the_reason() {
        let act = |empty: Empty| empty.action.unwrap().1;
        let windows = List::Launcher(None, Some(Scope::Windows));
        assert_eq!(act(launcher(windows, "", Some("Why."), Some(Denied::Accessibility), Default::default())), Act::Accessibility);
        assert_eq!(act(launcher(List::Launcher(None, Some(Scope::Tabs)), "", Some("Why."), Some(Denied::Safari), Default::default())), Act::Named("safari-access"));
        assert_eq!(act(launcher(windows, "x", None, None, Default::default())), Act::ClearSearch);
        assert_eq!(act(launcher(windows, "", None, None, Default::default())), Act::Named("refresh-system"));
        let clipboard = Clipboard { enabled: true, held: false, paused: true, filtered: false, why: "Clipboard is empty" };
        assert_eq!(act(launcher(List::Clipboard(clipboard), "", None, None, Default::default())), Act::ClipboardResume);
        assert!(launcher(List::Clipboard(Clipboard { enabled: false, ..clipboard }), "", None, None, Default::default()).title.contains("off"));
        // The words of a script say nothing about a permission of Ruycast.
        for words in ["Accessibility", "Automation", "Safari access"] {
            assert_eq!(act(launcher(List::Results, "x", Some(words), None, Default::default())), Act::Reload);
            assert_eq!(act(launcher(windows, "", Some(words), None, Default::default())), Act::Named("refresh-system"));
        }
        // Nothing is left to leave in the search of everything.
        assert_eq!(act(launcher(List::Launcher(None, None), "x", Some("Why."), None, Default::default())), Act::ClearSearch);
    }
}
