//! The one description of every command that Ruycast brings itself: its names,
//! its symbol, where it is offered and what may start it. The catalogue, the
//! switches in Settings, the check of a configuration, the icons and the rules
//! for links all read it here. The host matches on [`Run`], so the compiler
//! asks for the handler of a new one. See docs/ARCHITECTURE.md.
use crate::Command;
use serde_json::{json, Value};

/// What a command does. The host has the code for it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Run {
    /// Opens a list or an empty editor in the launcher.
    Open(View),
    /// Opens a search of this Mac in the launcher.
    Search(Search),
    Settings,
    Dashboard,
    /// Opens the guide with the first steps.
    Welcome,
    Monitor,
    /// Does one thing in the background and opens nothing in Ruycast.
    Effect(Effect),
    SaveArrangement,
    Utility(Utility),
    /// Moves the front window; [`crate::layout`] knows where to.
    Layout,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum View {
    Clipboard,
    Snippets,
    Quicklinks,
    CreateSnippet,
    CreateQuicklink,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Search {
    Windows,
    Menus,
    Tabs,
    Files,
    Shortcuts,
    Processes,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effect {
    OpenConfiguration,
    ReloadConfiguration,
    Restart,
    LockScreen,
    Webcam,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Utility {
    SetText,
    PasteText,
    GenerateUsername,
    GeneratePassword,
    GenerateCredentials,
    GenerateCharacters,
    /// The first generators, with their own formats.
    Password,
    Username,
    History(History),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum History {
    Text,
    Password,
    Username,
}
/// How a command reaches the user.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Offer {
    /// Always in the catalogue. A saved command with its ID or target replaces it.
    Standard,
    /// Written into a new configuration, by `config/default.json`. The user can
    /// remove it for good.
    Configuration,
    /// Only after the user adds it, with the switch in Settings.
    Optional,
    /// No longer offered. Commands that use it keep working.
    Retired,
}
/// What must be there before it can run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Need {
    /// The app interface, for an effect. Everything that opens a view needs it anyway.
    Interface,
    /// Permission to control Safari; the user is asked when it opens.
    Safari,
}

#[derive(Debug)]
pub struct Builtin {
    /// `builtin`, or `window` for a layout.
    pub kind: &'static str,
    pub target: &'static str,
    pub id: &'static str,
    pub title: &'static str,
    pub aliases: &'static [&'static str],
    /// An SF Symbol. A layout has none: its window is drawn.
    pub symbol: &'static str,
    pub offer: Offer,
    /// What the switch in Settings says about it. Without this there is no switch.
    pub help: Option<&'static str>,
    /// The text it asks for before it runs.
    pub prompt: Option<&'static str>,
    /// The key in the configuration that holds a shortcut of its own.
    pub hotkey: Option<&'static str>,
    pub needs: &'static [Need],
    /// Can be offered with the typed text when nothing matches.
    pub fallback: bool,
    /// A link or an assistant may start it, if the user allows that. Ruycast
    /// always asks before an assistant does. Leave this off for anything that
    /// changes the configuration, reads private data or can quit an app.
    pub outside: bool,
    pub run: Run,
}

const BASE: Builtin = Builtin {
    kind: "builtin",
    target: "",
    id: "",
    title: "",
    aliases: &[],
    symbol: "",
    offer: Offer::Standard,
    help: None,
    prompt: None,
    hotkey: None,
    needs: &[],
    fallback: false,
    outside: false,
    run: Run::Settings,
};
/// A command that the user switches on in Settings.
const fn optional(target: &'static str, id: &'static str, title: &'static str, help: &'static str, aliases: &'static [&'static str], symbol: &'static str, run: Run) -> Builtin {
    Builtin { target, id, title, help: Some(help), aliases, symbol, run, offer: Offer::Optional, ..BASE }
}
/// The aliases are names that saved configurations have; layouts since then have none.
const fn layout(offer: Offer, id: &'static str, title: &'static str, target: &'static str, aliases: &'static [&'static str]) -> Builtin {
    Builtin { kind: "window", target, id, title, aliases, offer, outside: true, run: Run::Layout, ..BASE }
}

/// In the order in which each list shows them.
pub static ALL: [Builtin; COUNT] = ROWS;
const COUNT: usize = 51;
const ROWS: [Builtin; COUNT] = [
    Builtin { target: "clipboard", id: "clipboard", title: "Clipboard History", aliases: &["clip"], symbol: "doc.on.clipboard", offer: Offer::Configuration, hotkey: Some("clipboardHotkey"), run: Run::Open(View::Clipboard), ..BASE },
    layout(Offer::Configuration, "window.left-half", "Left Half", "left-half", &["left-half"]),
    layout(Offer::Configuration, "window.right-half", "Right Half", "right-half", &["right-half"]),
    layout(Offer::Configuration, "window.first-third", "First Third", "first-third", &["first-third"]),
    layout(Offer::Configuration, "window.center-third", "Center Third", "center-third", &["center-third"]),
    layout(Offer::Configuration, "window.last-third", "Last Third", "last-third", &["last-third"]),
    layout(Offer::Configuration, "window.first-two-thirds", "First Two Thirds", "first-two-thirds", &["first-two-thirds"]),
    layout(Offer::Configuration, "window.last-two-thirds", "Last Two Thirds", "last-two-thirds", &["last-two-thirds"]),
    layout(Offer::Configuration, "window.maximize", "Maximize", "maximize", &["maximize"]),
    layout(Offer::Configuration, "window.restore", "Restore", "restore", &["restore"]),
    layout(Offer::Configuration, "window.next-screen", "Next Screen", "next-screen", &["next-screen"]),
    layout(Offer::Configuration, "window.previous-screen", "Previous Screen", "previous-screen", &["previous-screen"]),
    Builtin { target: "snippets", id: "builtin.snippets", title: "Search Snippets", symbol: "text.quote", offer: Offer::Configuration, outside: true, run: Run::Open(View::Snippets), ..BASE },
    Builtin { target: "quicklinks", id: "builtin.quicklinks", title: "Search Quicklinks", symbol: "link", offer: Offer::Configuration, outside: true, run: Run::Open(View::Quicklinks), ..BASE },
    Builtin { target: "create-snippet", id: "builtin.create-snippet", title: "Create Snippet", symbol: "text.badge.plus", offer: Offer::Configuration, run: Run::Open(View::CreateSnippet), ..BASE },
    Builtin { target: "create-quicklink", id: "builtin.create-quicklink", title: "Create Quicklink", symbol: "link.badge.plus", offer: Offer::Configuration, run: Run::Open(View::CreateQuicklink), ..BASE },

    Builtin { target: "settings", id: "builtin.settings", title: "Ruycast Settings", aliases: &["settings", "preferences", "manage", "beheer", "instellingen"], symbol: "gearshape", outside: true, run: Run::Settings, ..BASE },
    Builtin { target: "analytics", id: "builtin.dashboard", title: "Ruycast Dashboard", aliases: &["analytics", "dashboard", "activity"], symbol: "chart.bar", outside: true, run: Run::Dashboard, ..BASE },
    Builtin { target: "welcome", id: "builtin.welcome", title: "Welcome Guide", aliases: &["welcome", "guide"], symbol: "hand.wave", run: Run::Welcome, ..BASE },
    Builtin { target: "open-config", id: "builtin.open-config", title: "Open Configuration", aliases: &["open-config"], symbol: "doc.text", needs: &[Need::Interface], run: Run::Effect(Effect::OpenConfiguration), ..BASE },
    Builtin { target: "reload-config", id: "builtin.reload-config", title: "Reload Configuration", aliases: &["reload-config"], symbol: "arrow.clockwise", run: Run::Effect(Effect::ReloadConfiguration), ..BASE },
    Builtin { target: "restart", id: "builtin.restart", title: "Restart Ruycast", aliases: &["restart", "reload-ruycast", "herstart"], symbol: "power", run: Run::Effect(Effect::Restart), ..BASE },
    Builtin { target: "system-monitor", id: "builtin.system-monitor", title: "System Monitor", aliases: &["system-monitor"], symbol: "gauge", outside: true, run: Run::Monitor, ..BASE },
    Builtin { target: "open-webcam", id: "builtin.open-webcam", title: "Open Webcam", aliases: &["webcam", "camera", "open-webcam"], symbol: "video", needs: &[Need::Interface], run: Run::Effect(Effect::Webcam), ..BASE },
    Builtin { target: "switch-windows", id: "builtin.window-search", title: "Search Windows", aliases: &["windows", "switch-windows"], symbol: "macwindow.on.rectangle", outside: true, run: Run::Search(Search::Windows), ..BASE },
    Builtin { target: "search-menu-items", id: "builtin.menu-actions", title: "Search Menu Actions", aliases: &["menu-actions", "menu-items"], symbol: "menubar.rectangle", outside: true, run: Run::Search(Search::Menus), ..BASE },
    Builtin { target: "search-safari-tabs", id: "builtin.safari-tabs", title: "Search Safari Tabs", aliases: &["tabs", "safari-tabs", "tabbladen"], symbol: "safari", needs: &[Need::Safari], run: Run::Search(Search::Tabs), ..BASE },
    Builtin { target: "search-files", id: "builtin.search-files", title: "Search Files", aliases: &["files", "search-files"], symbol: "doc.text.magnifyingglass", fallback: true, outside: true, run: Run::Search(Search::Files), ..BASE },
    Builtin { target: "apple-shortcuts", id: "builtin.apple-shortcuts", title: "Search Apple Shortcuts", aliases: &["apple-shortcuts", "opdrachten"], symbol: "square.stack.3d.up", run: Run::Search(Search::Shortcuts), ..BASE },
    layout(Offer::Standard, "window.top-half", "Top Half", "top-half", &[]),
    layout(Offer::Standard, "window.bottom-half", "Bottom Half", "bottom-half", &[]),
    layout(Offer::Standard, "window.top-left-quarter", "Top Left Quarter", "top-left-quarter", &[]),
    layout(Offer::Standard, "window.top-right-quarter", "Top Right Quarter", "top-right-quarter", &[]),
    layout(Offer::Standard, "window.bottom-left-quarter", "Bottom Left Quarter", "bottom-left-quarter", &[]),
    layout(Offer::Standard, "window.bottom-right-quarter", "Bottom Right Quarter", "bottom-right-quarter", &[]),
    layout(Offer::Standard, "window.center", "Center", "center", &[]),
    layout(Offer::Standard, "window.almost-maximize", "Almost Maximize", "almost-maximize", &[]),
    Builtin { target: "save-window-arrangement", id: "builtin.save-window-arrangement", title: "Save Window Arrangement", symbol: "rectangle.3.group", prompt: Some("Name"), run: Run::SaveArrangement, ..BASE },

    optional("kill-process", "builtin.kill-process", "Quit Process", "See what is running, and quit or force quit it.", &["kill", "processes"], "xmark.octagon", Run::Search(Search::Processes)),
    Builtin { outside: true, ..optional("lock-screen", "builtin.lock-screen", "Lock Screen", "Lock this Mac.", &["lock"], "lock", Run::Effect(Effect::LockScreen)) },
    Builtin { prompt: Some("Text"), ..optional("utility-set-text", "builtin.utility-set-text", "Set Text", "Keep a text to insert with Paste Text.", &["set-text"], "square.and.pencil", Run::Utility(Utility::SetText)) },
    optional("utility-paste-text", "builtin.utility-paste-text", "Paste Text", "Insert the text you kept with Set Text.", &["paste-text"], "text.insert", Run::Utility(Utility::PasteText)),
    optional("utility-text-history", "builtin.utility-text-history", "Text History", "Go back to a text you kept earlier.", &["text-history"], "clock.arrow.circlepath", Run::Utility(Utility::History(History::Text))),
    optional("utility-generate-password", "builtin.utility-generate-password", "Generate Password", "Four words and two digits, easy to read and type.", &["password"], "key", Run::Utility(Utility::GeneratePassword)),
    optional("utility-generate-username", "builtin.utility-generate-username", "Generate Username", "Letters and digits only.", &["username"], "person", Run::Utility(Utility::GenerateUsername)),
    optional("utility-generate-credentials", "builtin.utility-generate-credentials", "Generate Username and Password", "Both at once, on two lines.", &["credentials"], "person.badge.key", Run::Utility(Utility::GenerateCredentials)),
    optional("utility-password-history", "builtin.utility-password-history", "Password History", "Passwords you generated, from your Keychain.", &["password-history"], "lock.rectangle.stack", Run::Utility(Utility::History(History::Password))),
    optional("utility-username-history", "builtin.utility-username-history", "Username History", "Usernames you generated.", &["username-history"], "person.2", Run::Utility(Utility::History(History::Username))),

    Builtin { target: "utility-password", id: "builtin.utility-password", title: "Generate Password", symbol: "key", offer: Offer::Retired, run: Run::Utility(Utility::Password), ..BASE },
    Builtin { target: "utility-username", id: "builtin.utility-username", title: "Generate Username", symbol: "person", offer: Offer::Retired, run: Run::Utility(Utility::Username), ..BASE },
    Builtin { target: "utility-generate-password-characters", id: "builtin.utility-generate-password-characters", title: "Generate Password Without Words", symbol: "key", offer: Offer::Retired, run: Run::Utility(Utility::GenerateCharacters), ..BASE },
];

/// The targets of the window layouts, in order.
pub(crate) const LAYOUTS: [&str; layout_count()] = {
    let mut targets = [""; layout_count()];
    let (mut row, mut next) = (0, 0);
    while row < COUNT {
        if matches!(ROWS[row].run, Run::Layout) {
            targets[next] = ROWS[row].target;
            next += 1;
        }
        row += 1;
    }
    targets
};
const fn layout_count() -> usize {
    let (mut row, mut count) = (0, 0);
    while row < COUNT {
        if matches!(ROWS[row].run, Run::Layout) {
            count += 1;
        }
        row += 1;
    }
    count
}

impl Builtin {
    /// As the catalogue has it.
    pub fn command(&self) -> Command {
        Command {
            id: self.id.into(),
            title: self.title.into(),
            kind: self.kind.into(),
            target: self.target.into(),
            aliases: self.aliases.iter().map(|alias| alias.to_string()).collect(),
            input_prompt: self.prompt.map(str::to_owned),
            ..Command::default()
        }
    }
    /// As a switch in Settings writes it. Its target is no alias there.
    pub fn saved(&self) -> Value {
        let aliases: Vec<_> = self.aliases.iter().filter(|alias| **alias != self.target).collect();
        let mut command = json!({"id":self.id,"title":self.title,"kind":self.kind,"target":self.target,"aliases":aliases});
        if let Some(prompt) = self.prompt {
            command["inputPrompt"] = json!(prompt);
        }
        command
    }
    pub fn needs(&self, need: Need) -> bool {
        self.needs.contains(&need)
    }
}
/// What someone new is shown first, in this order. A command that is not in
/// the catalogue is left out.
pub const START: [Run; 5] = [
    Run::Open(View::Clipboard),
    Run::Search(Search::Files),
    Run::Open(View::CreateQuicklink),
    Run::Open(View::CreateSnippet),
    Run::Settings,
];
/// The built-in behind a target of the kind `builtin`.
pub fn get(target: &str) -> Option<&'static Builtin> {
    ALL.iter().find(|builtin| builtin.kind == "builtin" && builtin.target == target)
}
/// What this command runs, under whatever name the user saved it.
pub fn of(command: &Command) -> Option<&'static Builtin> {
    ALL.iter().find(|builtin| builtin.kind == command.kind && builtin.target == command.target)
}
pub fn runs(command: &Command, run: Run) -> bool {
    of(command).is_some_and(|builtin| builtin.run == run)
}
/// The description of what the host needs by itself, such as Set Text.
pub fn find(run: Run) -> &'static Builtin {
    ALL.iter().find(|builtin| builtin.run == run).expect("every run has a description")
}
/// The commands that are there without any configuration, in order.
pub fn standard() -> impl Iterator<Item = &'static Builtin> {
    ALL.iter().filter(|builtin| builtin.offer == Offer::Standard)
}
/// The commands with a switch in Settings.
pub fn switches() -> impl Iterator<Item = &'static Builtin> {
    ALL.iter().filter(|builtin| builtin.help.is_some())
}
/// A history by its target or by the short name that `show --mode` takes.
pub fn history(mode: &str) -> Option<History> {
    ALL.iter().find_map(|builtin| match builtin.run {
        Run::Utility(Utility::History(history)) if builtin.target.strip_prefix("utility-") == Some(mode.strip_prefix("utility-").unwrap_or(mode)) => Some(history),
        _ => None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{collections::HashSet, fs, path::Path};
    fn root() -> std::path::PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("..")
    }
    /// Both are promises to the user, so a change here must be on purpose.
    #[test]
    fn what_a_link_may_start_and_what_needs_permission_is_fixed() {
        let named = |rule: &dyn Fn(&Builtin) -> bool| ALL.iter().filter(|b| b.kind == "builtin" && rule(b)).map(|b| b.target).collect::<HashSet<_>>();
        assert_eq!(
            named(&|b| b.outside),
            HashSet::from(["settings", "analytics", "snippets", "quicklinks", "system-monitor", "switch-windows", "search-menu-items", "search-files", "lock-screen"])
        );
        assert_eq!(named(&|b| b.needs.contains(&Need::Safari)), HashSet::from(["search-safari-tabs"]));
        assert_eq!(named(&|b| b.needs.contains(&Need::Interface)), HashSet::from(["open-config", "open-webcam"]));
    }
    #[test]
    fn every_name_belongs_to_one_command() {
        let (mut names, mut targets) = (HashSet::new(), HashSet::new());
        for builtin in &ALL {
            assert!(targets.insert((builtin.kind, builtin.target)), "{} is described twice", builtin.target);
            for name in std::iter::once(&builtin.id).chain(builtin.aliases) {
                assert_eq!(name.trim().to_lowercase(), **name);
                assert!(!name.is_empty() && names.insert(*name), "{name} is used twice");
            }
            assert!(!builtin.title.is_empty() && builtin.symbol.is_empty() == (builtin.run == Run::Layout), "{}", builtin.target);
            // Settings has the switch, and there is no other way to get these.
            // What is there by itself cannot be added or taken away.
            assert_eq!(builtin.offer == Offer::Optional, builtin.help.is_some(), "{}", builtin.target);
            assert!(builtin.offer != Offer::Retired || builtin.help.is_none() && builtin.aliases.is_empty(), "{}", builtin.target);
            assert_eq!(builtin.kind == "window", builtin.run == Run::Layout);
            if builtin.run != Run::Layout {
                assert_eq!(find(builtin.run).target, builtin.target, "two commands do the same");
            }
        }
    }
    #[test]
    fn a_configuration_may_hold_every_command() {
        let mut document = crate::default_config();
        document["commands"] = ALL.iter().map(Builtin::saved).collect();
        crate::validate(&document).unwrap();
        document["commands"] = json!(ALL.iter().map(Builtin::command).collect::<Vec<_>>());
        crate::validate(&document).unwrap();
        document["commands"] = json!([{"id":"own","title":"Own","kind":"builtin","target":"left-half"}]);
        assert!(crate::validate(&document).is_err(), "a layout is no built-in");
        assert_eq!(ALL.iter().filter_map(|builtin| builtin.hotkey).collect::<Vec<_>>(), ["clipboardHotkey"]);
        assert!(crate::default_config()["clipboardHotkey"].is_string());
    }
    #[test]
    fn the_first_configuration_has_the_commands_described_for_it() {
        let shipped: Vec<_> = crate::validate(&crate::default_config()).unwrap().commands.into_iter().filter(|c| ["builtin", "window"].contains(&c.kind.as_str())).collect();
        let described: Vec<_> = ALL.iter().filter(|b| b.offer == Offer::Configuration).map(Builtin::command).collect();
        assert_eq!(json!(shipped), json!(described));
    }
    #[test]
    fn a_layout_has_a_place_or_is_handled_by_the_host() {
        let screen = crate::Frame { x: 0., y: 0., width: 1000., height: 800. };
        let host: Vec<_> = crate::LAYOUTS.iter().filter(|name| crate::layout(screen, name).is_err()).collect();
        assert_eq!(host, [&"restore", &"next-screen", &"previous-screen", &"center"]);
    }
    #[test]
    fn the_guide_names_every_target() {
        let guide = fs::read_to_string(root().join("docs/CONFIG.md")).unwrap();
        // The names in the first column of a table, and those in a paragraph.
        let names = |text: &str| -> Vec<String> { text.split('`').skip(1).step_by(2).map(str::to_owned).collect() };
        let actions: Vec<_> = guide.split_once("| Target | Action |").unwrap().1.lines().skip(2).take_while(|line| line.starts_with('|'))
            .flat_map(|line| names(line.split('|').nth(1).unwrap())).collect();
        let layouts = names(guide.lines().find(|line| line.starts_with("| `window` |")).unwrap());
        let retired = names(guide.split_once("The earlier targets").unwrap().1.split_once("\n\n").unwrap().0);
        for builtin in &ALL {
            let place = match (builtin.kind, builtin.offer) {
                ("window", _) => &layouts,
                (_, Offer::Retired) => &retired,
                _ => &actions,
            };
            assert!(place.iter().any(|name| name == builtin.target), "docs/CONFIG.md does not explain {}", builtin.target);
        }
        for name in actions {
            assert!(get(&name).is_some(), "docs/CONFIG.md explains {name}, which does not exist");
        }
    }
    /// Files that may name a target, and why.
    const EXCEPTIONS: [(&str, &str); 2] = [
        // The button in Settings that opens the file, not the command.
        ("native_pages.rs", "open-config"),
        ("native_settings.rs", "open-config"),
    ];
    /// The source without its test modules.
    fn product(text: &str) -> String {
        let mut parts = text.split("#[cfg(test)]\nmod ");
        let mut code = parts.next().unwrap_or_default().to_owned();
        for part in parts {
            // `mod name;` ends at once, `mod name { … }` at its own brace.
            let end = if part.lines().next().is_some_and(|line| line.ends_with(';')) { "\n" } else { "\n}\n" };
            code.extend(part.split_once(end).map(|(_, rest)| rest));
        }
        code
    }
    #[test]
    fn no_other_file_names_a_target() {
        assert_eq!(product("a\n#[cfg(test)]\nmod t {\n    b\n}\nc\n#[cfg(test)]\nmod u;\nd"), "a\nc\nd");
        let mut found = vec![];
        let mut folders = vec![root().join("rust/src"), root().join("rust-native/src")];
        while let Some(folder) = folders.pop() {
            for entry in fs::read_dir(folder).unwrap() {
                let path = entry.unwrap().path();
                let name = path.file_name().unwrap().to_string_lossy().into_owned();
                if path.is_dir() {
                    // The tools in `bin` build and check; they run no command.
                    if name != "bin" { folders.push(path); }
                    continue;
                }
                if name == "builtins.rs" || !name.ends_with(".rs") || name.ends_with("tests.rs") {
                    continue;
                }
                let code = product(&fs::read_to_string(&path).unwrap());
                let compact: String = code.chars().filter(|c| !c.is_whitespace()).collect();
                for builtin in ALL.iter().filter(|builtin| builtin.kind == "builtin") {
                    let quoted = format!("\"{}\"", builtin.target);
                    let by_id = builtin.id != builtin.target && code.contains(&format!("\"{}\"", builtin.id));
                    // Words such as "settings" also name tabs, modes and files.
                    let named = if builtin.target.contains('-') {
                        code.contains(&quoted)
                    } else {
                        compact.contains(&format!("target=={quoted}"))
                    };
                    if (named || by_id) && !EXCEPTIONS.contains(&(name.as_str(), builtin.target)) {
                        found.push(format!("{name}: {}", builtin.target));
                    }
                }
            }
        }
        assert!(found.is_empty(), "describe a command in builtins.rs only, and match on what it runs: {found:?}");
    }
}
