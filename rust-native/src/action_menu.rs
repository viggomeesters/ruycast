//! The actions for what the launcher shows: the one list behind the actions
//! menu, its keyboard shortcuts and the check that an action is available.
use crate::presentation::Icon;
use rustcast_core::{
    builtins::{self, Run, Utility},
    Command,
};

/// The parts of the menu from top to bottom.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Group {
    /// What Return does without the menu.
    Primary,
    Open,
    Copy,
    Configure,
    Destructive,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Submenu {
    /// Opens the target once in the chosen app.
    OpenWith,
    /// Saves the chosen app on the quicklink.
    AlwaysOpenWith,
}
impl Submenu {
    pub fn title(self) -> &'static str {
        match self {
            Self::OpenWith => "Open With",
            Self::AlwaysOpenWith => "Always Open With",
        }
    }
    /// The action that opens this submenu.
    pub fn of(id: &str) -> Option<Self> {
        match id {
            "open-with" => Some(Self::OpenWith),
            "always-open-with" => Some(Self::AlwaysOpenWith),
            _ => None,
        }
    }
    fn choice(self) -> &'static str {
        match self {
            Self::OpenWith => "open-with-app",
            Self::AlwaysOpenWith => "always-open-with-app",
        }
    }
}
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub id: &'static str,
    pub title: String,
    pub shortcut: Option<&'static str>,
    pub group: Group,
    /// The app of a submenu row, by bundle identifier.
    pub value: Option<String>,
}
impl Item {
    fn new(id: &'static str, title: impl Into<String>, shortcut: Option<&'static str>, group: Group) -> Self {
        Self { id, title: title.into(), shortcut, group, value: None }
    }
    /// The name that runs this action, with its value.
    pub fn name(&self) -> String {
        self.value.as_ref().map_or_else(|| self.id.into(), |value| format!("{}:{value}", self.id))
    }
    pub fn submenu(&self) -> Option<Submenu> {
        Submenu::of(self.id)
    }
    pub fn icon(&self) -> Icon {
        if let Some(app) = self.value.as_ref().filter(|app| !app.is_empty()) {
            return Icon::Application(app.clone());
        }
        Icon::Symbol(match self.id {
            "open" | "input-run" | "result.choose" => "return",
            "open-with" => "arrow.up.forward.app",
            "always-open-with" => "pin",
            "favorite.add" => "star",
            "favorite.remove" => "star.slash",
            "favorite.up" => "arrow.up",
            "favorite.down" => "arrow.down",
            "copy-template" if self.title == "Copy Link" => "link",
            "copy-ruycast-link" => "link.circle",
            "clipboard.copy" | "copy-template" => "doc.on.doc",
            "clipboard.paste" => "doc.on.clipboard",
            "clipboard.delete" | "text.delete" | "remove" => "trash",
            "force-quit" => "xmark.octagon",
            "file.reveal" => "folder",
            "file.quick-look" => "eye",
            "file.copy" => "doc.on.doc",
            "file.trash" => "trash",
            "clipboard.choose" => "checkmark.circle",
            "clipboard.copy-text" => "text.viewfinder",
            "clipboard.edit" => "pencil",
            "clipboard.snippet" => "text.badge.plus",
            "clipboard.pin" => "pin",
            "clipboard.filter" => "line.3.horizontal.decrease",
            "clipboard.delete-hour" | "clipboard.delete-day" => "clock.arrow.circlepath",
            "clipboard.clear" => "trash.slash",
            "undo" => "arrow.uturn.backward",
            "clipboard.settings" | "settings" => "gearshape",
            "edit" | "rename" => "pencil",
            "auto-quit" => "timer",
            "set-alias" => "character.cursor.ibeam",
            "set-hotkey" => "keyboard",
            "set-text" => "square.and.pencil",
            "text-history" => "clock",
            "type-text" => "text.cursor",
            "text.name" => "tag",
            "text.mask" if self.title == "Unmask" => "eye",
            "text.mask" => "eye.slash",
            "disable" => "pause.circle",
            "clipboard.pause" => "record.circle",
            "enable" => "play.circle",
            "new-snippet" => "text.badge.plus",
            "new-quicklink" => "link.badge.plus",
            "new-script" => "terminal",
            "refresh-system" | "result.reload" => "arrow.clockwise",
            "safari-access" => "safari",
            "input-expand" => "arrow.up.left.and.arrow.down.right",
            "input-cancel" => "xmark",
            "result.details" => "doc.text",
            "result.close" | "result.choices" => "chevron.left",
            _ => "circle",
        })
    }
}
/// Actions that make a new command.
pub const CREATE: [&str; 3] = ["new-snippet", "new-quicklink", "new-script"];
/// Whether this action is about the app and not about the selected row.
pub fn global(id: &str) -> bool {
    CREATE.contains(&id) || ["settings", "clipboard.settings", "clipboard.pause", "clipboard.guide", "refresh-system", "safari-access", "undo"].contains(&id)
}
/// Splits what `Item::name` wrote.
pub fn split(name: &str) -> (&str, Option<&str>) {
    name.split_once(':').map_or((name, None), |(id, value)| (id, Some(value)))
}

/// Where the menu is opened, as far as it changes the actions.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Place {
    Launcher { refresh: bool, safari: bool },
    /// The command list in Settings: Return edits, so Open has its own key.
    Library,
    /// A saved text or a generated name or password.
    Utility { text: Option<Text> },
    Clipboard(Clipboard),
    /// The search field asks for the input of a command. `file`: it is a script
    /// from the folder, changed and removed as a file.
    Input { enabled: bool, file: bool },
    /// Choices or text that a script returned.
    Result { choice: bool, details: bool, text: bool, choices: bool, busy: bool },
}
/// The selected entry of Text History.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Text {
    pub masked: bool,
}
/// The selected clipboard item, as far as it changes the actions.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Clip {
    /// It is one of the items chosen to paste together.
    pub chosen: bool,
    pub text: bool,
    /// An image with text that was read from it.
    pub recognized: bool,
    pub file: bool,
    /// Everything the actions act on is pinned.
    pub pinned: bool,
}
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Clipboard {
    pub item: Option<Clip>,
    pub chosen: usize,
    pub next_filter: &'static str,
    /// Whether recording is paused; none when the history is off.
    pub paused: Option<bool>,
    /// There is something that is not pinned.
    pub removable: bool,
}
#[derive(Clone, Copy, Debug)]
pub struct Context<'a> {
    pub place: Place,
    pub command: Option<&'a Command>,
    /// The command is in the configuration, not only found on this Mac.
    pub saved: bool,
    /// The command's place among the favorites, and how many there are.
    pub favorite: Option<(usize, usize)>,
    /// What the last removal took away, while it can be brought back.
    pub undo: Option<&'a str>,
}
impl<'a> Context<'a> {
    /// A row of the main search.
    pub fn launcher(command: Option<&'a Command>, saved: bool) -> Self {
        Self { place: Place::Launcher { refresh: false, safari: false }, command, saved, favorite: None, undo: None }
    }
}
/// Whether another app can open the command's link, file or folder.
pub fn openable(command: &Command) -> bool {
    matches!(command.kind.as_str(), "url" | "path")
        && command.enabled != Some(false)
        && crate::fallback::command_id(command).is_none()
        && !crate::system_settings::is_pane(command)
}

pub fn available_actions(context: &Context<'_>) -> Vec<Item> {
    use Group::*;
    let mut items = match context.place {
        Place::Input { enabled, file } => input(enabled, file),
        Place::Result { choice, details, text, choices, busy } => {
            let mut items = vec![];
            if choice {
                items.push(Item::new("result.choose", "Choose", Some("return"), Primary));
            }
            if details {
                items.push(Item::new("result.details", "Show Details", Some("cmd+d"), Open));
            }
            if !text && !busy {
                items.push(Item::new("result.reload", "Reload", Some("cmd+r"), Open));
            }
            items.push(if text && choices {
                Item::new("result.choices", "Back to Choices", Some("escape"), Configure)
            } else {
                Item::new("result.close", "Back to Search", Some("escape"), Configure)
            });
            items
        }
        Place::Clipboard(clipboard) => clipboard_items(clipboard),
        Place::Launcher { refresh, safari } => {
            let mut items = command_items(context);
            if refresh {
                items.push(Item::new("refresh-system", "Refresh", Some("cmd+r"), Configure));
            }
            if safari {
                items.push(Item::new("safari-access", "Allow Safari Access…", Some("cmd+shift+a"), Configure));
            }
            items
        }
        Place::Library | Place::Utility { .. } => command_items(context),
    };
    if let Some(label) = context.undo.filter(|_| !matches!(context.place, Place::Input { .. } | Place::Result { .. })) {
        items.push(Item::new("undo", format!("Undo {label}"), Some("cmd+z"), Configure));
    }
    items.sort_by_key(|item| item.group);
    items
}
fn clipboard_items(clipboard: Clipboard) -> Vec<Item> {
    use Group::*;
    // With chosen items these act on all of them, and say so.
    let several = |verb: &str| match clipboard.chosen {
        0 => verb.to_owned(),
        1 => format!("{verb} 1 Chosen Item"),
        count => format!("{verb} {count} Chosen Items"),
    };
    let mut items = vec![];
    if let Some(clip) = clipboard.item {
        items.push(Item::new("clipboard.paste", several("Paste"), Some("return"), Primary));
        items.push(Item::new("clipboard.choose", if clip.chosen { "Leave Out" } else { "Choose for Paste" }, Some("cmd+s"), Primary));
        if clip.file {
            items.push(Item::new("file.reveal", "Show in Finder", Some("cmd+shift+f"), Open));
            items.push(Item::new("file.quick-look", "Quick Look", Some("cmd+y"), Open));
        }
        items.push(Item::new("clipboard.copy", several("Copy"), Some("cmd+return"), Copy));
        if clip.recognized {
            items.push(Item::new("clipboard.copy-text", "Copy Text from Image", Some("cmd+shift+c"), Copy));
        }
        if clip.text {
            items.push(Item::new("clipboard.edit", "Edit…", Some("cmd+e"), Configure));
            items.push(Item::new("clipboard.snippet", "Save as Snippet…", Some("cmd+n"), Configure));
        }
        items.push(Item::new("clipboard.pin", several(if clip.pinned { "Unpin" } else { "Pin" }), Some("cmd+p"), Configure));
        items.push(Item::new("clipboard.delete", several("Delete"), Some("ctrl+x"), Destructive));
    }
    items.push(Item::new("clipboard.filter", format!("Show {}", clipboard.next_filter), Some("cmd+f"), Configure));
    if let Some(paused) = clipboard.paused {
        let title = if paused { "Resume Recording" } else { "Pause Recording" };
        items.push(Item::new("clipboard.pause", title, Some("cmd+shift+p"), Configure));
    }
    items.push(Item::new("clipboard.settings", "Settings", Some("cmd+,"), Configure));
    if clipboard.removable {
        items.push(Item::new("clipboard.delete-hour", "Delete Last Hour", None, Destructive));
        items.push(Item::new("clipboard.delete-day", "Delete Last 24 Hours", None, Destructive));
        items.push(Item::new("clipboard.clear", "Clear History, Keep Pinned", None, Destructive));
    }
    items
}
fn input(enabled: bool, file: bool) -> Vec<Item> {
    use Group::*;
    let mut items = vec![];
    if enabled {
        items.push(Item::new("input-run", "Run", Some("return"), Primary));
    }
    items.push(Item::new("input-expand", "Expand Input…", Some("cmd+return"), Primary));
    items.push(Item::new("input-cancel", "Cancel Input", Some("cmd+."), Primary));
    if !file {
        items.push(Item::new("edit", "Edit…", Some("cmd+e"), Configure));
    }
    items.extend(bindings(enabled));
    items.push(Item::new("settings", "Settings", Some("cmd+,"), Configure));
    if !file {
        items.push(Item::new("remove", "Remove…", Some("ctrl+x"), Destructive));
    }
    items
}
fn favorite_items(command: &Command, place: Option<(usize, usize)>) -> Vec<Item> {
    use Group::Configure;
    let Some((at, count)) = place else {
        let pin = Item::new("favorite.add", "Add to Favorites", Some("cmd+shift+f"), Configure);
        return rustcast_core::favorites::can_pin(command).then_some(pin).into_iter().collect();
    };
    let mut items = vec![Item::new("favorite.remove", "Remove from Favorites", Some("cmd+shift+f"), Configure)];
    if at > 0 {
        items.push(Item::new("favorite.up", "Move Up in Favorites", Some("cmd+alt+up"), Configure));
    }
    if at + 1 < count {
        items.push(Item::new("favorite.down", "Move Down in Favorites", Some("cmd+alt+down"), Configure));
    }
    items
}
fn bindings(enabled: bool) -> [Item; 3] {
    let (id, title) = if enabled { ("disable", "Disable") } else { ("enable", "Enable") };
    [
        Item::new("set-alias", "Set Alias…", Some("cmd+alt+,"), Group::Configure),
        Item::new("set-hotkey", "Set Hotkey…", Some("cmd+shift+,"), Group::Configure),
        Item::new(id, title, Some("cmd+shift+d"), Group::Configure),
    ]
}
/// What can be done with a file or folder besides opening it.
fn file_items(command: &Command) -> Vec<Item> {
    use Group::*;
    if command.kind != "path" || command.enabled == Some(false) {
        return vec![];
    }
    let mut items = vec![
        Item::new("file.reveal", "Show in Finder", Some("cmd+return"), Open),
        Item::new("file.quick-look", "Quick Look", Some("cmd+y"), Open),
        Item::new("file.copy", "Copy File", Some("cmd+alt+c"), Copy),
    ];
    if crate::file_actions::found(command) {
        items.push(Item::new("file.trash", "Move to Trash", Some("ctrl+x"), Destructive));
    }
    items
}
fn command_items(context: &Context<'_>) -> Vec<Item> {
    use Group::*;
    let library = context.place == Place::Library;
    let utility = matches!(context.place, Place::Utility { .. });
    let mut items = vec![];
    // App-wide actions appear only when nothing is selected; with a row they
    // stay reachable as launcher commands and from Settings. A fallback stands
    // in for a match, so creating a command stays on offer next to it.
    if context.command.is_none_or(|command| crate::fallback::command_id(command).is_some()) {
        items.push(Item::new("settings", "Settings", Some("cmd+,"), Open));
        items.push(Item::new("new-snippet", "New Snippet…", Some("cmd+n"), Configure));
        items.push(Item::new("new-quicklink", "New Quicklink…", Some("cmd+shift+n"), Configure));
        items.push(Item::new("new-script", "New Script…", Some("cmd+alt+n"), Configure));
    }
    let Some(command) = context.command else { return items };
    let enabled = command.enabled != Some(false);
    if enabled {
        let title = crate::presentation::action_title(command);
        items.push(Item::new("open", title, Some(if library { "cmd+o" } else { "return" }), Primary));
    }
    let text = if let Place::Utility { text } = context.place { text } else { None };
    if let Some(text) = text {
        items.push(Item::new("type-text", "Type Text", Some("cmd+return"), Primary));
        items.push(Item::new("text.name", "Name…", Some("cmd+e"), Configure));
        items.push(Item::new("text.mask", if text.masked { "Unmask" } else { "Mask" }, Some("cmd+shift+m"), Configure));
        items.push(Item::new("text.delete", "Delete", Some("ctrl+x"), Destructive));
    }
    if command.target.starts_with("system.kill:") {
        items.push(Item::new("force-quit", "Force Quit…", Some("ctrl+x"), Destructive));
    }
    let launcher = matches!(context.place, Place::Launcher { .. });
    let other_app = launcher && crate::open_with::target(command).is_some();
    if other_app {
        items.push(Item::new("open-with", "Open With…", Some("cmd+o"), Open));
    }
    if ["snippet", "url", "path"].contains(&command.kind.as_str()) && crate::fallback::command_id(command).is_none() {
        let title = match command.kind.as_str() {
            "snippet" => "Copy Template",
            "path" => "Copy Path",
            _ => "Copy Link",
        };
        items.push(Item::new("copy-template", title, Some("cmd+shift+c"), Copy));
    }
    if !utility {
        items.extend(file_items(command));
    }
    // Paste Text pastes what Set Text saved: offer that from its menu.
    if builtins::runs(command, Run::Utility(Utility::PasteText)) {
        items.push(Item::new("set-text", "Set Text…", Some("cmd+t"), Open));
        if !library {
            // Text History opens in the launcher, not in the Library.
            items.push(Item::new("text-history", "Type from History…", Some("cmd+y"), Open));
        }
    }
    // Panes of System Settings and rows found on this Mac are not configured,
    // and utility rows are transient: there is nothing saved to edit or bind.
    if command.id.starts_with("system.") || crate::system_settings::is_pane(command) || (utility && (text.is_some() || !context.saved)) {
        return items;
    }
    // Return keeps the text of a utility row, so ⌘E is not an edit there.
    let edit = (!utility).then_some("cmd+e");
    if command.kind == "app" {
        // An application's bundle is its identity: it gets small editors for
        // its name and Auto Quit. The Library also keeps the full form.
        if library {
            items.push(Item::new("edit", "Edit", edit, Configure));
        }
        items.push(Item::new("rename", "Rename…", edit.filter(|_| !library), Configure));
        items.push(Item::new("auto-quit", "Auto Quit…", Some("cmd+alt+q"), Configure));
    } else if command.folder_script.is_none() {
        // A script from the folder is edited and removed as a file.
        items.push(Item::new("edit", "Edit", edit, Configure));
    }
    items.extend(bindings(enabled));
    if launcher && enabled {
        items.extend(favorite_items(command, context.favorite));
    }
    if other_app && context.saved {
        items.push(Item::new("always-open-with", "Always Open With…", Some("cmd+shift+o"), Configure));
    }
    if !utility && crate::fallback::command_id(command).is_none() && crate::outside::refused(command, crate::outside::Caller::Link).is_none() {
        items.push(Item::new("copy-ruycast-link", "Copy Ruycast Link", Some("cmd+alt+l"), Copy));
    }
    if context.saved && command.folder_script.is_none() {
        items.push(Item::new("remove", "Remove", Some("ctrl+x"), Destructive));
    }
    items
}

/// The apps in a submenu. `current` opens the target now and comes first;
/// `chosen` was saved on the command, and stays on top when it is gone.
pub fn app_items(menu: Submenu, apps: &[crate::open_with::App], current: Option<&str>, chosen: Option<&str>) -> Vec<Item> {
    let mut items: Vec<_> = apps.iter().map(|app| {
        let now = current.is_some_and(|id| id.eq_ignore_ascii_case(&app.id));
        let title = if now { format!("{} (Default)", app.name) } else { app.name.clone() };
        Item { value: Some(app.id.clone()), ..Item::new(menu.choice(), title, None, if now { Group::Primary } else { Group::Open }) }
    }).collect();
    let Some(chosen) = chosen.filter(|_| menu == Submenu::AlwaysOpenWith) else { return items };
    if !apps.iter().any(|app| app.id.eq_ignore_ascii_case(chosen)) {
        // Still what is saved, though macOS does not offer it for this.
        items.insert(0, Item { value: Some(chosen.into()), ..Item::new(menu.choice(), format!("{chosen} (Not Installed)"), None, Group::Primary) });
    }
    {
        items.push(Item { value: Some(String::new()), ..Item::new(menu.choice(), "macOS Default", None, Group::Configure) });
    }
    items
}

/// The menu as the user left it: typed text, open submenu and selected row.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    pub query: String,
    pub submenu: Option<Submenu>,
    /// The name of the highlighted item; without one the first is meant. An
    /// item may leave while the menu is open, so a place in the list is not
    /// enough to know what Return runs.
    pub selected: Option<String>,
    /// Another number for each list: the menu itself, a submenu, and the menu
    /// again after it.
    pub page: u64,
}
impl State {
    /// The highlighted row; none when its item is gone.
    pub fn position(&self, items: &[Item]) -> Option<usize> {
        match &self.selected {
            None => (!items.is_empty()).then_some(0),
            Some(name) => items.iter().position(|item| item.name() == *name),
        }
    }
}
/// The items whose title contains every typed word, in their own order.
pub fn matching(items: Vec<Item>, query: &str) -> Vec<Item> {
    let words: Vec<_> = query.split_whitespace().map(fold).collect();
    items.into_iter().filter(|item| {
        let title = fold(&item.title);
        words.iter().all(|word| title.contains(word.as_str()))
    }).collect()
}
fn fold(text: &str) -> String {
    rustcast_core::normalized(text)
}
/// What a key does in the open menu. Typed text goes to its search field.
#[derive(Clone, Debug, PartialEq)]
pub enum Step {
    Stay,
    Select(String),
    Enter(Submenu),
    /// Back from the submenu to all actions.
    Leave,
    Run(Item),
}
pub fn step(items: &[Item], state: &State, key: &str) -> Step {
    let at = state.position(items);
    let chosen = at.and_then(|index| items.get(index));
    let select = |index: usize| items.get(index.min(items.len().saturating_sub(1))).map_or(Step::Stay, |item| Step::Select(item.name()));
    match key {
        "moveDown:" | "insertTab:" => select(at.map_or(0, |index| index + 1)),
        "moveUp:" | "insertBacktab:" => select(at.map_or(0, |index| index.saturating_sub(1))),
        "moveRight:" => chosen.and_then(Item::submenu).map_or(Step::Stay, Step::Enter),
        "moveLeft:" | "deleteBackward:" | "cancelOperation:" if state.submenu.is_some() => Step::Leave,
        "insertNewline:" => chosen.map_or(Step::Stay, |item| {
            item.submenu().map_or_else(|| Step::Run(item.clone()), Step::Enter)
        }),
        _ => Step::Stay,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::open_with::App;
    fn command(id: &str, kind: &str, target: &str) -> Command {
        serde_json::from_value(serde_json::json!({"id":id,"title":id,"kind":kind,"target":target,"aliases":[]})).unwrap()
    }
    const CLIPBOARD: Clipboard = Clipboard { item: Some(Clip { chosen: false, text: true, recognized: false, file: false, pinned: false }), chosen: 0, next_filter: "Pinned", paused: Some(false), removable: true };
    const LAUNCHER: Place = Place::Launcher { refresh: false, safari: false };
    fn ids(place: Place, command: Option<&Command>, saved: bool) -> Vec<&'static str> {
        available_actions(&Context { place, command, saved, favorite: Some((1, 3)), undo: None }).iter().map(|item| item.id).collect()
    }
    fn places() -> Vec<Place> {
        vec![
            LAUNCHER,
            Place::Launcher { refresh: true, safari: true },
            Place::Library,
            Place::Utility { text: Some(Text { masked: false }) },
            Place::Utility { text: Some(Text { masked: true }) },
            Place::Utility { text: None },
            Place::Clipboard(CLIPBOARD),
            Place::Clipboard(Clipboard { item: Some(Clip { chosen: true, text: false, recognized: true, file: true, pinned: true }), chosen: 2, ..CLIPBOARD }),
            Place::Input { enabled: true, file: false },
            Place::Input { enabled: false, file: false },
            Place::Result { choice: true, details: true, text: false, choices: true, busy: false },
            Place::Result { choice: false, details: false, text: true, choices: true, busy: false },
        ]
    }
    #[test]
    fn groups_are_in_order_and_every_shortcut_and_icon_is_its_own() {
        let commands = ["snippet", "url", "path", "script", "app", "window", "builtin"].map(|kind| command("own", kind, "https://example.test/"));
        for place in places() {
            for command in commands.iter().map(Some).chain([None]) {
                for saved in [false, true] {
                    let items = available_actions(&Context { place, command, saved, favorite: Some((1, 3)), undo: None });
                    assert!(items.windows(2).all(|pair| pair[0].group <= pair[1].group), "{items:?}");
                    let mut keys: Vec<_> = items.iter().filter_map(|item| item.shortcut).collect();
                    let count = keys.len();
                    keys.sort_unstable();
                    keys.dedup();
                    assert_eq!(keys.len(), count, "two actions share a shortcut: {items:?}");
                    for item in &items {
                        assert_ne!(item.icon(), Icon::Symbol("circle"), "{} has no icon", item.id);
                        assert_eq!(item.group == Group::Destructive, ["remove", "force-quit", "file.trash", "clipboard.delete", "clipboard.delete-hour", "clipboard.delete-day", "clipboard.clear", "text.delete"].contains(&item.id));
                    }
                }
            }
        }
    }
    #[test]
    fn an_action_stands_in_the_same_group_everywhere() {
        use std::collections::HashMap;
        let commands = ["snippet", "url", "path", "script", "app", "window", "builtin"].map(|kind| command("system.file.own", kind, "/own"));
        let mut groups = HashMap::new();
        for place in places() {
            for command in commands.iter().map(Some).chain([None]) {
                for item in available_actions(&Context { place, command, saved: true, favorite: Some((1, 3)), undo: Some("Remove") }) {
                    // Without a selected row Settings is what is left to open.
                    if item.id != "settings" {
                        assert_eq!(*groups.entry(item.id).or_insert(item.group), item.group, "{}", item.id);
                    }
                }
            }
        }
        assert!(CREATE.iter().all(|id| groups.contains_key(id) && global(id)));
    }
    #[test]
    fn only_found_files_can_go_to_the_trash() {
        let ids = |command: &Command| file_items(command).iter().map(|item| item.id).collect::<Vec<_>>();
        assert_eq!(ids(&command("system.file.1", "path", "/own/a")), ["file.reveal", "file.quick-look", "file.copy", "file.trash"]);
        assert_eq!(ids(&command("path.documents", "path", "~/Documents")), ["file.reveal", "file.quick-look", "file.copy"]);
        assert!(ids(&command("a", "url", "https://example.org")).is_empty());
    }
    #[test]
    fn open_with_is_for_links_files_and_folders_in_the_launcher() {
        for kind in ["url", "path"] {
            let saved = command("own", kind, "https://example.test/");
            let actions = ids(LAUNCHER, Some(&saved), true);
            assert!(actions.contains(&"open-with") && actions.contains(&"always-open-with"));
            let found = ids(LAUNCHER, Some(&command("system.file.1", kind, "https://example.test/")), false);
            assert!(found.contains(&"open-with") && !found.contains(&"always-open-with"));
            assert!(!ids(Place::Library, Some(&saved), true).contains(&"open-with"));
            let disabled = Command { enabled: Some(false), ..saved };
            assert!(!ids(LAUNCHER, Some(&disabled), true).contains(&"open-with"));
        }
        for kind in ["snippet", "script", "app", "window", "builtin"] {
            assert!(!ids(LAUNCHER, Some(&command("own", kind, "left-half")), true).contains(&"open-with"), "{kind}");
        }
        let row = crate::fallback::row(&crate::fallback::web_search(), "own");
        assert!(!ids(LAUNCHER, Some(&row), false).contains(&"open-with"));
    }
    #[test]
    fn a_library_keeps_the_full_form_of_an_app_and_a_key_for_open() {
        let app = command("own", "app", "dev.fixture.app");
        let items = available_actions(&Context { place: Place::Library, ..Context::launcher(Some(&app), true) });
        let key = |id: &str| items.iter().find(|item| item.id == id).map(|item| item.shortcut);
        assert_eq!((key("open"), key("edit"), key("rename")), (Some(Some("cmd+o")), Some(Some("cmd+e")), Some(None)));
        assert!(!ids(LAUNCHER, Some(&app), true).contains(&"edit"));
    }
    #[test]
    fn passing_rows_have_nothing_to_edit() {
        let text = command("utility.history:1", "snippet", "own text");
        assert_eq!(ids(Place::Utility { text: Some(Text { masked: false }) }, Some(&text), false), ["open", "type-text", "copy-template", "text.name", "text.mask", "text.delete"]);
        assert_eq!(ids(Place::Utility { text: None }, Some(&text), false), ["open", "copy-template"]);
        assert_eq!(ids(LAUNCHER, Some(&command("system.window:1", "window", "system.window:1")), false), ["open"]);
        assert_eq!(ids(Place::Clipboard(Clipboard { next_filter: "Pinned", ..Default::default() }), None, false), ["clipboard.filter", "clipboard.settings"]);
        assert!(ids(Place::Clipboard(CLIPBOARD), None, false).contains(&"clipboard.pause"));
    }
    #[test]
    fn a_found_file_can_go_to_the_trash_and_come_back() {
        let file = command("system.file.1", "path", "/own/plan.txt");
        let items = available_actions(&Context { undo: Some("Move to Trash"), ..Context::launcher(Some(&file), false) });
        let ids: Vec<_> = items.iter().map(|item| item.id).collect();
        assert_eq!(ids, ["open", "open-with", "file.reveal", "file.quick-look", "copy-template", "file.copy", "undo", "file.trash"]);
        assert_eq!(items[6].title, "Undo Move to Trash");
        // Saved folders keep their own files.
        let saved = ids_of(&command("own", "path", "/own"));
        assert!(saved.contains(&"remove") && !saved.contains(&"file.trash"));
    }
    #[test]
    fn a_script_of_the_folder_is_changed_as_a_file_and_can_be_linked_to() {
        let mut script = command("scripts/hello.sh", "script", "hello.sh");
        assert!(ids_of(&script).contains(&"edit"));
        script.folder_script = Some(serde_json::from_value(serde_json::json!({})).unwrap());
        let found = ids_of(&script);
        assert!(!found.contains(&"edit") && !found.contains(&"remove"));
        assert!(found.contains(&"set-hotkey") && found.contains(&"copy-ruycast-link"));
        assert!(!ids(LAUNCHER, Some(&crate::fallback::row(&crate::fallback::web_search(), "own")), false).contains(&"copy-ruycast-link"));
    }
    fn ids_of(command: &Command) -> Vec<&'static str> {
        available_actions(&Context::launcher(Some(command), true)).iter().map(|item| item.id).collect()
    }
    #[test]
    fn chosen_clipboard_items_are_counted_in_the_titles() {
        let titles = |chosen| available_actions(&Context { place: Place::Clipboard(Clipboard { chosen, ..CLIPBOARD }), ..Context::launcher(None, false) }).into_iter().map(|item| item.title).collect::<Vec<_>>();
        assert_eq!(titles(0)[0], "Paste");
        assert_eq!(titles(1)[0], "Paste 1 Chosen Item");
        assert!(titles(3).contains(&"Delete 3 Chosen Items".to_owned()));
    }
    #[test]
    fn typing_keeps_items_that_hold_every_word() {
        let url = command("own", "url", "https://example.test/");
        let items = available_actions(&Context::launcher(Some(&url), true));
        let found = |query: &str| matching(items.clone(), query).iter().map(|item| item.id).collect::<Vec<_>>();
        assert_eq!(found("OPEN w"), ["open-with", "always-open-with"]);
        assert_eq!(found("set hot"), ["set-hotkey"]);
        assert_eq!(found(" ").len(), items.len());
        assert!(found("nothing like it").is_empty());
    }
    #[test]
    fn keys_walk_the_menu_and_its_submenus() {
        let url = command("own", "url", "https://example.test/");
        let items = available_actions(&Context::launcher(Some(&url), true));
        let open = State::default();
        let on = |index: usize| State { selected: Some(items[index].name()), ..State::default() };
        assert_eq!(step(&items, &open, "moveUp:"), Step::Select("open".into()));
        assert_eq!(step(&items, &open, "moveDown:"), Step::Select("open-with".into()));
        assert_eq!(step(&items, &on(items.len() - 1), "moveDown:"), Step::Select("remove".into()));
        assert_eq!(items[1].id, "open-with");
        for key in ["moveRight:", "insertNewline:"] {
            assert_eq!(step(&items, &on(1), key), Step::Enter(Submenu::OpenWith));
        }
        assert_eq!(step(&items, &open, "moveRight:"), Step::Stay);
        assert_eq!(step(&items, &open, "insertNewline:"), Step::Run(items[0].clone()));
        assert_eq!(step(&items, &open, "deleteBackward:"), Step::Stay);
        let inside = State { submenu: Some(Submenu::OpenWith), ..open };
        for key in ["moveLeft:", "deleteBackward:", "cancelOperation:"] {
            assert_eq!(step(&items, &inside, key), Step::Leave);
        }
        assert_eq!(step(&[], &inside, "insertNewline:"), Step::Stay);
    }
    #[test]
    fn a_submenu_starts_with_the_current_app_and_names_its_choice() {
        let apps = [App { id: "dev.one".into(), name: "One".into() }, App { id: "dev.two".into(), name: "Two".into() }];
        let once = app_items(Submenu::OpenWith, &apps, Some("dev.one"), None);
        assert_eq!(once.iter().map(Item::name).collect::<Vec<_>>(), ["open-with-app:dev.one", "open-with-app:dev.two"]);
        assert_eq!(split(&once[1].name()), ("open-with-app", Some("dev.two")));
        assert_eq!(split("edit"), ("edit", None));
        // Only a quicklink with an app of its own can go back to the default.
        assert_eq!(app_items(Submenu::AlwaysOpenWith, &apps, None, None).len(), 2);
        assert!(app_items(Submenu::OpenWith, &apps, None, None).iter().all(|item| !item.title.contains("Default")), "no app is called the default when none is known");
        assert_eq!(app_items(Submenu::AlwaysOpenWith, &apps, Some("dev.one"), Some("dev.one")).last().unwrap().name(), "always-open-with-app:");
        // One that macOS does not list stays on top, so it is what Return finds.
        let gone = app_items(Submenu::AlwaysOpenWith, &apps, Some("dev.gone"), Some("dev.gone"));
        assert_eq!((gone.len(), gone[0].name().as_str(), gone[0].title.as_str()), (4, "always-open-with-app:dev.gone", "dev.gone (Not Installed)"));
        assert_eq!(app_items(Submenu::OpenWith, &apps, Some("dev.gone"), Some("dev.gone")).len(), 2);
    }
    #[test]
    fn return_never_runs_another_item_when_the_highlighted_one_is_gone() {
        let url = command("own", "url", "https://example.test/");
        let context = |undo| Context { undo, ..Context::launcher(Some(&url), true) };
        let items = available_actions(&context(Some("Remove")));
        let undo = State { selected: Some("undo".into()), ..Default::default() };
        assert!(matches!(step(&items, &undo, "insertNewline:"), Step::Run(item) if item.id == "undo"));
        // Undo expired: Remove has taken its place in the list.
        let later = available_actions(&context(None));
        assert_eq!(later[items.iter().position(|item| item.id == "undo").unwrap()].id, "remove");
        assert_eq!(undo.position(&later), None);
        assert_eq!(step(&later, &undo, "insertNewline:"), Step::Stay);
        assert_eq!(step(&later, &undo, "moveDown:"), Step::Select("open".into()));
    }
    #[test]
    fn a_favorite_moves_only_where_there_is_room() {
        let own = command("own", "url", "https://example.test/");
        let offered = |favorite| {
            let context = Context { favorite, ..Context::launcher(Some(&own), true) };
            available_actions(&context).iter().map(|item| item.id).filter(|id| id.starts_with("favorite.")).collect::<Vec<_>>()
        };
        assert_eq!(offered(None), ["favorite.add"]);
        assert_eq!(offered(Some((0, 1))), ["favorite.remove"]);
        assert_eq!(offered(Some((0, 2))), ["favorite.remove", "favorite.down"]);
        assert_eq!(offered(Some((1, 2))), ["favorite.remove", "favorite.up"]);
        // Rows that are gone after this search cannot be pinned.
        for id in ["system.window:1", "system.file.1", "apple-shortcut.1"] {
            assert!(!ids(LAUNCHER, Some(&command(id, "path", "/tmp")), false).contains(&"favorite.add"), "{id}");
        }
    }
    #[test]
    fn nothing_is_offered_that_would_be_refused() {
        // The scheme is a placeholder: no app can be known for it.
        let open = command("own", "url", "{address}");
        assert!(!ids(LAUNCHER, Some(&open), true).iter().any(|id| id.contains("open-with")));
        let typed = ids(Place::Input { enabled: true, file: true }, None, false);
        assert!(!typed.contains(&"edit") && !typed.contains(&"remove") && typed.contains(&"set-hotkey"));
        let busy = Place::Result { choice: false, details: false, text: false, choices: true, busy: true };
        assert!(!ids(busy, None, false).contains(&"result.reload"));
    }
}
