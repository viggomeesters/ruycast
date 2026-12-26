//! Rust-owned launcher state. No platform handles or persistent effects.
use crate::catalog::Catalog;
use rustcast_core::Command;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LauncherScope {
    Snippets,
    Quicklinks,
}
impl LauncherScope {
    pub fn title(self) -> &'static str {
        match self { Self::Snippets => "Snippets", Self::Quicklinks => "Quicklinks" }
    }
    pub fn placeholder(self) -> &'static str {
        match self { Self::Snippets => "Search snippets…", Self::Quicklinks => "Search quicklinks…" }
    }
    pub fn parse(mode: &str) -> Option<Self> {
        match mode {
            "snippets" => Some(Self::Snippets),
            "quicklinks" => Some(Self::Quicklinks),
            _ => None,
        }
    }
    pub(crate) fn matches(self, command: &Command) -> bool {
        match self {
            Self::Snippets => command.kind == "snippet",
            Self::Quicklinks => {
                matches!(command.kind.as_str(), "url" | "path")
                    && !crate::system_settings::is_pane(command)
            }
        }
    }
}

/// What the main search adds around the catalog's results.
#[derive(Default)]
pub struct Extras {
    pub calculator: bool,
    pub fallbacks: Vec<Command>,
    /// Names, as `command_key` writes them, behind which nothing is offered.
    pub passwords: std::collections::HashSet<String>,
    /// The favorites, when an empty search shows something at all.
    pub home: Option<Vec<String>>,
}
pub struct Session {
    pub extras: Extras,
    /// Extras belong to the main search only, not to files, windows or menus.
    pub extras_allowed: bool,
    /// Until when a change of the favorites is the one that was made here.
    pub home_edit: Option<std::time::Instant>,
    answer: Option<Command>,
    /// The typed text is also the exact name of the first result, which then
    /// stays above the answer.
    named: bool,
    offers: Vec<Command>,
    /// How many of the rows are favorites, while nothing is typed.
    pinned: Option<usize>,
    /// Every source has answered this query. Until then a fallback is shown
    /// but not selected, so an early Return sends nothing.
    sources_done: bool,
    pub navigation_revision: u64,
    pub clipboard_mode: bool,
    pub launcher_scope: Option<LauncherScope>,
    pub catalog: Catalog,
    pub library: Option<crate::library::Navigation>,
    results: Vec<usize>,
    library_groups: std::sync::OnceLock<std::collections::BTreeMap<&'static str, usize>>,
    external: Option<Vec<Command>>,
    results_revision: u64,
    local_rank_revision: u64,
    pub query: String,
    pub selection: Option<usize>,
    selection_explicit: bool,
    pub selection_scroll_serial: u64,
    pub visible: bool,
    pub actions_open: bool,
    pub activated_id: Option<String>,
    guest: Option<Guest>,
    /// The search field still holds text of a link.
    foreign_text: bool,
}
/// Shown until somebody takes part.
pub const LINK_NOTICE: &str = "Opened by a link or assistant. Type or choose a row to go on.";
/// What a window shows, as far as something can take its place: the serial of
/// its last opening, the open result and the open form.
pub type OnScreen = (u64, Option<u64>, Option<u64>);
/// One thing that came from outside and is on screen. Until the person at the
/// keyboard takes part nothing in it is chosen, because the next Return may be
/// meant for the app that had the keyboard a moment ago.
struct Guest {
    since: std::time::Instant,
    thing: OnScreen,
}
/// What a key does in a list, a form or a page that still waits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GuestKey {
    TakesPart,
    /// It works on the text and says nothing about the person.
    Works,
    Blocked,
}
/// Return and shortcuts never count, except Paste in a field. In a list ⌘C
/// belongs to the list, not to text; a page has its own shortcuts.
pub fn guest_key(returns: bool, command: bool, letter: &str, form: bool, page: bool) -> GuestKey {
    match letter {
        _ if returns => GuestKey::Blocked,
        _ if !command => GuestKey::TakesPart,
        "k" => GuestKey::Blocked,
        "v" => GuestKey::TakesPart,
        "a" | "c" | "x" | "z" if form => GuestKey::Works,
        _ if page => GuestKey::TakesPart,
        _ => GuestKey::Blocked,
    }
}
pub const GUEST_WAIT: std::time::Duration = std::time::Duration::from_secs(1);

impl Session {
    /// Shows what a link asked for; `None` when the user opens the launcher.
    pub fn receive(&mut self, query: Option<&str>, now: std::time::Instant, thing: OnScreen) {
        self.guest = query.map(|_| Guest { since: now, thing });
        self.foreign_text = query.is_some_and(|query| !query.is_empty());
        if let Some(query) = query {
            self.set_query(query);
        }
    }
    /// The same for what a run from outside shows, whatever is in the field.
    pub fn wait(&mut self, now: std::time::Instant, thing: OnScreen) {
        self.guest = Some(Guest { since: now, thing });
        self.selection = None;
    }
    /// The wait belongs to one thing. It is over when that was closed, hidden
    /// or replaced, whatever did so.
    pub fn settle(&mut self, thing: OnScreen) {
        if !self.visible || self.guest.as_ref().is_some_and(|guest| guest.thing != thing) {
            self.guest = None;
        }
    }
    /// The person starts something, so what is on screen is theirs now.
    pub fn go_on(&mut self) {
        self.guest = None;
    }
    /// A sign of the user. False while it may still belong to another app.
    pub fn join(&mut self, now: std::time::Instant) -> bool {
        let Some(guest) = &mut self.guest else { return true };
        if now.saturating_duration_since(guest.since) < GUEST_WAIT {
            // Whoever is still typing for another app starts the wait again.
            guest.since = now;
            return false;
        }
        self.guest = None;
        true
    }
    /// Any other key while the field waits. An early one starts it again.
    pub fn ignore(&mut self, now: std::time::Instant) {
        if let Some(guest) = self.guest.as_mut().filter(|guest| now.saturating_duration_since(guest.since) < GUEST_WAIT) {
            guest.since = now;
        }
    }
    /// The field still waits for the user; nothing may start from it.
    pub fn waits(&self) -> bool {
        self.guest.is_some()
    }
    /// Since when it waits.
    pub fn waits_since(&self) -> Option<std::time::Instant> {
        self.guest.as_ref().map(|guest| guest.since)
    }
    /// The query holds text of a link, so it is never handed to a command.
    pub fn foreign_text(&self) -> bool {
        self.foreign_text
    }
    /// A typed query. What stays of the old text at both ends is the link's;
    /// one or two letters are what a replacement has in common by chance.
    pub fn typed(&mut self, query: &str, now: std::time::Instant) {
        self.join(now);
        if self.foreign_text {
            let (old, new): (Vec<_>, Vec<_>) = (self.query.chars().collect(), query.chars().collect());
            let start = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
            let end = old[start..].iter().rev().zip(new[start..].iter().rev()).take_while(|(a, b)| a == b).count();
            self.foreign_text = start + end > 2;
        }
        self.set_query(query);
    }
    pub fn new(commands: Vec<Command>) -> Self {
        let mut session = Self {
            extras: Extras::default(),
            extras_allowed: false,
            home_edit: None,
            answer: None,
            named: false,
            offers: Vec::new(),
            pinned: None,
            sources_done: false,
            navigation_revision: 0,
            clipboard_mode: false,
            launcher_scope: None,
            catalog: Catalog::new(commands),
            library: None,
            results: Vec::new(),
            library_groups: Default::default(),
            external: None,
            results_revision: 0,
            local_rank_revision: 0,
            query: String::new(),
            selection: None,
            selection_explicit: false,
            selection_scroll_serial: 0,
            visible: false,
            actions_open: false,
            activated_id: None,
            guest: None,
            foreign_text: false,
        };
        session.set_query("");
        session
    }
    pub fn management(commands: Vec<Command>) -> Self {
        let mut session = Self::new(vec![]);
        session.catalog = Catalog::with_disabled(commands, true);
        session.library = Some(Default::default());
        session.set_query("");
        session
    }
    pub fn library_info(&self) -> Option<crate::library::Info> {
        let nav = self.library.as_ref()?;
        let groups = self.library_groups.get_or_init(|| {
            let mut groups = std::collections::BTreeMap::new();
            for index in self.catalog.search(&self.query, 0) {
                let command = self.catalog.command(index);
                if nav.matches(command) {
                    *groups.entry(crate::library::group(command)).or_default() += 1;
                }
            }
            groups
        });
        Some(crate::library::Info {
            tab: nav.tab.clone(),
            filter: nav.filter.clone(),
            groups: groups
                .iter()
                .map(|(&title, &count)| crate::library::Group {
                    collapsed: nav.collapsed.contains(title),
                    title: title.into(),
                    count,
                })
                .collect(),
        })
    }
    pub fn navigate(&mut self, kind: &str, value: &str) -> Result<(), String> {
        let known_group = kind == "group" && self.library_info()
            .is_some_and(|info| info.groups.iter().any(|g| g.title == value));
        let nav = self.library.as_mut().ok_or("Library is unavailable")?;
        match kind {
            "tab" => {
                if !["commands", "snippets", "quicklinks", "dashboard", "general", "advanced", "clipboard", "welcome"].contains(&value) {
                    return Err("Settings tab is not yet available.".into());
                }
                if nav.tab != value {
                    self.navigation_revision=self.navigation_revision.checked_add(1).ok_or("Settings navigation sequence exhausted.")?;
                }
                nav.tab = value.into();
                nav.filter = "all".into();
                self.query.clear();
                self.selection = None;
            }
            "filter" => {
                if !["all", "app", "window", "script", "builtin", "disabled", "unused"].contains(&value) {
                    return Err("Unknown command filter".into());
                }
                nav.filter = value.into();
            }
            "group" => {
                if !known_group {
                    return Err("Group changed. Try again.".into());
                }
                if !nav.collapsed.remove(value) {
                    nav.collapsed.insert(value.into());
                }
            }
            _ => return Err("Unknown library action".into()),
        }
        self.refresh_preserving_selection();
        Ok(())
    }
    /// The number of favorites on top, while the rows are not search results.
    pub fn home(&self) -> Option<usize> {
        self.pinned.filter(|_| self.external.is_none())
    }
    fn search(&mut self) -> Vec<usize> {
        self.library_groups.take();
        self.pinned = None;
        if self.clipboard_mode {
            let matcher = (!self.query.is_empty()).then(|| crate::clipboard_history::Matcher::new(&self.query));
            return (0..self.catalog.len()).filter(|&i|matcher.as_ref().is_none_or(|matcher| matcher.matches(&self.catalog.command(i).target))).collect();
        }
        if self.query.is_empty() && self.library.is_none() && self.launcher_scope.is_none() {
            let Some(favorites) = self.extras.home.as_ref().filter(|_| self.extras_allowed) else { return vec![] };
            let (rows, pinned) = crate::home::rows(&self.catalog, favorites);
            self.pinned = Some(pinned);
            return rows;
        }
        if self.library.as_ref().is_some_and(|n| ["dashboard","general","advanced","clipboard","welcome"].contains(&n.tab.as_str())) { return vec![]; }
        let mut rows = self
            .catalog
            .search(&self.query, if self.library.is_some() || self.launcher_scope.is_some() { 0 } else { 100 });
        if let Some(scope) = self.launcher_scope {
            rows.retain(|&i| scope.matches(self.catalog.command(i)));
            if scope == LauncherScope::Snippets && self.query.is_empty() {
                self.catalog.sort_recent_first(&mut rows);
            }
            rows.truncate(100);
        }
        if let Some(nav) = &self.library {
            let mut groups = std::collections::BTreeMap::new();
            rows.retain(|&i| {
                let command = self.catalog.command(i);
                if !nav.matches(command) {
                    return false;
                }
                *groups.entry(crate::library::group(command)).or_default() += 1;
                nav.visible(command, &self.query)
            });
            rows.sort_by_key(|&i| crate::library::group(self.catalog.command(i)));
            let _ = self.library_groups.set(groups);
        }
        rows
    }
    /// The answer to the query, and fallbacks when nothing matches it well.
    fn refresh_extras(&mut self) {
        self.answer = None;
        self.named = false;
        self.offers.clear();
        if !self.extras_allowed || self.query.trim().is_empty() || self.library.is_some()
            || self.clipboard_mode || self.launcher_scope.is_some()
        {
            return;
        }
        if self.extras.calculator {
            self.answer = crate::answers::row(&self.query);
            self.named = self.answer.is_some()
                && self.results.first().is_some_and(|&index| self.catalog.is_exact(&self.query, index));
        }
        let private = !self.extras.passwords.is_empty() && self.is_private();
        if self.answer.is_none() && !private && !self.foreign_text() && self.catalog.matches_poorly(&self.query, &self.results) {
            self.offers = self.extras.fallbacks.iter().map(|c| crate::fallback::row(c, &self.query)).collect();
        }
    }
    /// The text starts with the name of a command that asks for a password.
    /// Names can hold spaces, and what is typed any number of them.
    fn is_private(&self) -> bool {
        let words = |text: &str| crate::runtime::command_key(text).split_whitespace().map(str::to_owned).collect::<Vec<_>>();
        let typed = words(&self.query);
        self.extras.passwords.iter().any(|name| {
            let name = words(name);
            !name.is_empty() && typed.starts_with(&name)
        })
    }
    fn first_row(&self) -> Option<usize> {
        let waiting = !self.sources_done && self.answer.is_none() && self.found_count() == 0;
        (self.row_count() > 0 && !waiting && !self.waits()).then_some(0)
    }
    /// Call when no source can add results to this query any more. True when
    /// that selects the fallback.
    pub fn finish_sources(&mut self) -> bool {
        if std::mem::replace(&mut self.sources_done, true) || self.selection.is_some() {
            return false;
        }
        self.selection = self.first_row();
        self.selection.is_some()
    }
    /// Follows a change of what is searched, without a new query.
    pub fn allow_extras(&mut self, allowed: bool) {
        if self.extras_allowed != allowed {
            self.extras_allowed = allowed;
            self.refresh_with_selection(None);
            self.selection = self.first_row();
        }
    }
    pub fn set_query(&mut self, query: &str) {
        self.external = None;
        self.query.clear();
        self.query.push_str(query);
        self.results = self.search();
        self.refresh_extras();
        self.sources_done = false;
        self.local_rank_revision = self.local_rank_revision.wrapping_add(1);
        self.results_revision = self.results_revision.wrapping_add(1);
        self.selection = self.first_row();
        self.selection_explicit = false;
        self.actions_open = false;
        self.activated_id = None;
    }
    /// Revoke actionable rows immediately while the runtime scans clipboard
    /// entries cooperatively. Only the owning runtime may apply the result.
    pub(crate) fn begin_clipboard_query(&mut self, query: &str) {
        self.external = None;
        self.query.clear();
        self.query.push_str(query);
        self.results.clear();
        self.answer = None;
        self.offers.clear();
        self.results_revision = self.results_revision.wrapping_add(1);
        self.selection = None;
        self.selection_explicit = false;
        self.actions_open = false;
        self.activated_id = None;
    }
    pub(crate) fn finish_clipboard_query(&mut self, rows: Vec<usize>, preserve: Option<Option<String>>) {
        self.results = rows;
        self.results_revision = self.results_revision.wrapping_add(1);
        self.selection = match preserve {
            Some(id) => id.and_then(|id| self.results.iter().position(|&i| self.catalog.command(i).id == id)),
            None => (!self.results.is_empty()).then_some(0),
        };
        self.actions_open = false;
        self.activated_id = None;
    }
    /// Puts another prepared catalog in place and gives the old one back. No
    /// row of the old one stays; the caller refreshes or sets the query.
    pub(crate) fn change_catalog(&mut self, catalog: Catalog) -> Catalog {
        self.external = None;
        self.answer = None;
        self.offers.clear();
        self.results.clear();
        self.library_groups.take();
        self.pinned = None;
        self.selection = None;
        self.selection_explicit = false;
        self.results_revision = self.results_revision.wrapping_add(1);
        std::mem::replace(&mut self.catalog, catalog)
    }
    pub fn replace_commands(&mut self, commands: Vec<Command>) {
        let selected = self.selected().map(|c| c.id.clone());
        let was_local = self.external.is_some() && selected.as_ref().is_some_and(|id| {
            (0..self.catalog.len()).any(|index| self.catalog.command(index).id == *id)
        });
        if self.catalog.replace(commands) {
            self.refresh_with_selection(selected.clone());
            // An open Actions menu must not pin an obsolete provider projection.
            if (was_local || self.actions_open) && selected.is_some_and(|id| {
                self.results.iter().all(|&index| self.catalog.command(index).id != id)
            }) {
                self.selection = None;
                self.selection_explicit = false;
                self.actions_open = false;
            }
        }
    }
    /// Follows a change of the favorites. When the user removed the selected row
    /// here, the one that took its place is selected; after a change from
    /// elsewhere nothing is, so that Return does not run something else.
    pub fn refresh_home(&mut self) {
        let own = self.home_edit.take().is_some_and(|until| std::time::Instant::now() < until);
        if !self.query.is_empty() || self.external.is_some() {
            return;
        }
        let place = self.selection;
        self.refresh_preserving_selection();
        if own && self.selection.is_none() {
            self.selection = place.map(|at| at.min(self.row_count().saturating_sub(1))).filter(|_| self.row_count() > 0);
        }
    }
    pub fn refresh_preserving_selection(&mut self) {
        let selected = self.selected().map(|c| c.id.clone());
        self.refresh_with_selection(selected);
    }
    fn refresh_with_selection(&mut self, selected: Option<String>) {
        self.results = self.search();
        self.refresh_extras();
        self.local_rank_revision = self.local_rank_revision.wrapping_add(1);
        self.results_revision = self.results_revision.wrapping_add(1);
        self.selection = selected.and_then(|id| {
            self.rows().position(|command| command.id == id)
        });
        if self.selection.is_none() {
            self.selection_explicit = false;
            self.actions_open = false;
        }
        self.activated_id = None;
    }
    pub(crate) fn local_ranks(&self) -> &[usize] {
        &self.results
    }

    pub(crate) fn local_rank_revision(&self) -> u64 {
        self.local_rank_revision
    }

    pub fn set_external_results(&mut self, mut rows: Vec<Command>, preserve: bool) {
        if let Some(name) = self.results.first().filter(|_| self.named).map(|&index| &self.catalog.command(index).id) {
            if let Some(at) = rows.iter().position(|row| row.id == *name) {
                rows[..=at].rotate_right(1);
            }
        }
        let selected = preserve.then(|| self.selected().map(|c|c.id.clone())).flatten();
        self.external = Some(rows);
        self.results_revision = self.results_revision.wrapping_add(1);
        self.selection = if preserve { selected.and_then(|id|self.rows().position(|c|c.id==id)) } else { self.first_row() };
        self.selection_explicit &= preserve && self.selection.is_some();
        self.activated_id=None;
    }
    pub fn rows(&self) -> impl Iterator<Item = &Command> {
        (0..self.row_count()).filter_map(|i|self.row(i))
    }
    pub fn results_revision(&self) -> u64 {
        self.results_revision
    }
    pub fn row_count(&self) -> usize {
        usize::from(self.answer.is_some()) + self.found_count() + self.offers.len()
    }
    fn found_count(&self) -> usize {
        self.external.as_ref().map_or(self.results.len(),Vec::len)
    }
    pub fn row(&self, index: usize) -> Option<&Command> {
        let place = usize::from(self.named && self.found_count() > 0);
        let index = match &self.answer {
            Some(answer) if index == place => return Some(answer),
            Some(_) if index > place => index - 1,
            _ => index,
        };
        if index >= self.found_count() { return self.offers.get(index - self.found_count()); }
        if let Some(rows)=&self.external {rows.get(index)} else {self.results.get(index).map(|&i| self.catalog.command(i))}
    }
    pub fn select_row(&mut self, index: Option<usize>) {
        self.selection = index.filter(|&i| i < self.row_count());
        self.selection_explicit = self.selection.is_some();
        self.activated_id = None;
        self.actions_open = false;
    }
    pub(crate) fn selection_is_explicit(&self) -> bool {
        self.selection_explicit
    }
    pub fn selected(&self) -> Option<&Command> {
        self.selection.and_then(|i|self.row(i))
    }
    pub fn move_selection(&mut self, delta: isize) {
        if self.row_count()==0 {
            self.selection = None;
            self.selection_explicit = false;
            return;
        }
        self.selection_scroll_serial = self.selection_scroll_serial.wrapping_add(1);
        let next = match self.selection {
            Some(index) => (index as isize + delta).clamp(0, self.row_count() as isize - 1),
            None if delta < 0 => self.row_count() as isize - 1,
            None => 0,
        };
        self.selection = Some(next as usize);
        self.selection_explicit = true;
    }
    /// Native input methods own Return/arrows/Escape while composing text.
    /// Prototype activation records intent only: never execute a user action.
    pub fn key(&mut self, selector: &str, marked_text: bool) -> bool {
        if marked_text {
            return false;
        }
        match selector {
            "moveDown:" => self.move_selection(1),
            "moveUp:" => self.move_selection(-1),
            "insertNewline:" => {
                self.activated_id = self.selected().map(|c| c.id.clone());
                if self.activated_id.is_some() {
                    self.visible = false;
                }
            }
            "cancelOperation:" => {
                if self.actions_open {
                    self.actions_open = false;
                } else {
                    self.visible = false;
                }
            }
            _ => return false,
        }
        true
    }
}

pub fn fixture(size: usize) -> Vec<Command> {
    (0..size)
        .map(|i| Command {
            id: format!("fixture.{i}"),
            title: format!(
                "{} {i}",
                [
                    "Microsoft Teams",
                    "Open Notes",
                    "Left Half",
                    "Project Dashboard"
                ][i % 4]
            ),
            kind: "url".into(),
            target: format!("https://example.com/{i}"),
            aliases: vec![format!("alias{i}")],
            arguments: vec![],
            hotkey: None,
            imported_hotkey: None,
            timeout: None,
            input_prompt: None,
            keyword: None,
            application_id: None,
            enabled: None,
            snippet_output: None,
            windows: vec![],
            ..Default::default()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustcast_core::SearchIndex;
    #[test]
    fn text_from_a_link_waits_for_the_user_and_is_never_handed_on() {
        let (mut session, start) = (Session::new(fixture(8)), std::time::Instant::now());
        let at = |ms| start + std::time::Duration::from_millis(ms);
        session.extras = Extras { calculator: false, fallbacks: vec![crate::fallback::web_search()], ..Default::default() };
        session.extras_allowed = true;
        session.receive(Some("notes"), start, Default::default());
        assert!(session.row_count() > 0 && session.selection.is_none() && session.waits());
        session.finish_sources();
        session.set_external_results(fixture(2), false);
        session.refresh_preserving_selection();
        assert_eq!(session.selection, None, "no late result chooses a row");
        // Typing that was on its way to the other app does not count.
        session.typed("notesx", at(300));
        assert!(session.waits() && session.selection.is_none());
        // Each early key starts the second again.
        session.ignore(at(1200));
        session.typed("notes", at(2100));
        assert!(session.waits());
        session.ignore(at(3200));
        session.typed("notes 1", at(3300));
        assert!(!session.waits() && session.selection == Some(0) && session.foreign_text());
        session.typed("notes unknown words", at(3400));
        assert_eq!(session.row_count(), 0, "no fallback gets the link's text");
        session.typed("n", at(3500));
        assert!(!session.foreign_text(), "all replaced, though the first letter is the same");
        session.typed("nothing I know", at(3600));
        assert!(!session.foreign_text() && session.row_count() == 1);
        session.receive(None, at(3700), Default::default());
        session.set_query("notes");
        assert_eq!(session.selection, Some(0));
    }
    #[test]
    fn only_shortcuts_for_text_work_while_something_waits() {
        use GuestKey::*;
        for (letter, form, list, page) in [("v", TakesPart, TakesPart, TakesPart), ("a", Works, Blocked, TakesPart), ("c", Works, Blocked, TakesPart), ("x", Works, Blocked, TakesPart),
            ("z", Works, Blocked, TakesPart), ("k", Blocked, Blocked, Blocked), ("r", Blocked, Blocked, TakesPart), ("d", Blocked, Blocked, TakesPart)] {
            assert_eq!((guest_key(false, true, letter, true, false), guest_key(false, true, letter, false, false), guest_key(false, true, letter, false, true)), (form, list, page), "{letter}");
            assert_eq!(guest_key(false, false, letter, true, false), TakesPart, "typed {letter}");
        }
        for command in [false, true] {
            assert_eq!(guest_key(true, command, "\r", true, true), Blocked);
        }
    }
    #[test]
    fn the_wait_ends_with_the_one_thing_that_came_from_outside() {
        let now = std::time::Instant::now();
        let list = (1, Some(7), None);
        for (visible, next, waits) in [(true, list, true), (false, list, false), (true, (1, None, None), false), (true, (1, Some(8), None), false), (true, (2, Some(7), None), false), (true, (1, Some(7), Some(1)), false)] {
            let mut session = Session::new(fixture(2));
            session.visible = visible;
            session.wait(now, list);
            session.settle(next);
            assert_eq!(session.waits(), waits, "{visible} {next:?}");
        }
        // The text of a link stays its text, also when the wait is over.
        let mut session = Session::new(fixture(2));
        session.receive(Some("notes"), now, list);
        session.go_on();
        assert!(!session.waits() && session.foreign_text());
    }
    #[test]
    fn text_behind_a_command_that_asks_for_a_password_is_offered_to_nobody() {
        let mut session = Session::new(fixture(2));
        session.extras_allowed = true;
        session.extras = Extras { fallbacks: vec![crate::fallback::web_search()], passwords: ["own".into()].into(), ..Default::default() };
        session.set_query("own s3cret");
        assert_eq!(session.row_count(), 0);
        session.set_query("Own s3cret");
        assert_eq!(session.row_count(), 0);
        session.set_query("other text");
        assert_eq!(session.row_count(), 1);
    }
    #[test]
    fn an_empty_search_shows_favorites_and_suggestions_in_the_main_search_only() {
        let mut session = Session::new(fixture(8));
        session.extras = Extras { home: Some(vec!["fixture.3".into()]), ..Default::default() };
        session.set_query("");
        assert_eq!((session.row_count(), session.home()), (0, None), "not in a scope");
        session.extras_allowed = true;
        session.set_query("");
        assert_eq!((session.home(), session.selected().map(|c| c.id.as_str())), (Some(1), Some("fixture.3")));
        session.extras.home = Some(vec!["fixture.5".into(), "fixture.3".into()]);
        session.refresh_home();
        assert_eq!((session.home(), session.selection), (Some(2), Some(1)), "the selection follows its row");
        let before = session.extras.home.clone();
        session.extras.home = Some(vec!["fixture.5".into()]);
        session.refresh_home();
        assert_eq!(session.selection, None, "removed elsewhere");
        session.extras.home = before;
        session.refresh_home();
        session.selection = Some(1);
        session.extras.home = Some(vec!["fixture.5".into()]);
        session.home_edit = Some(std::time::Instant::now() + std::time::Duration::from_secs(5));
        session.refresh_home();
        assert_eq!(session.selected().map(|c| c.id.as_str()), Some("fixture.5"));
        session.set_query("fixture");
        assert_eq!(session.home(), None);
        // A link opened it: shown, but nothing is chosen.
        session.receive(Some(""), std::time::Instant::now(), Default::default());
        assert!(session.row_count() > 0 && session.selection.is_none());
        session.extras.home = None;
        session.set_query("");
        assert_eq!(session.row_count(), 0);
    }
    #[test]
    fn main_search_puts_the_answer_first_and_fallbacks_below_weak_matches() {
        let mut session = Session::new(fixture(8));
        session.extras = Extras { calculator: true, fallbacks: vec![crate::fallback::web_search()], ..Default::default() };
        let ids = |session: &Session| session.rows().map(|c| c.id.clone()).collect::<Vec<_>>();
        session.set_query("2 + 2");
        assert_eq!(session.row_count(), 0, "only the main search has extras");
        session.extras_allowed = true;
        session.set_query("2 + 2");
        assert_eq!(ids(&session), [crate::answers::ID]);
        assert_eq!(session.selected().unwrap().title, "4");
        // Late results of a provider keep both in place.
        session.set_external_results(vec![fixture(1).remove(0)], false);
        assert_eq!(ids(&session), [crate::answers::ID, "fixture.0"]);

        session.set_query("nothing like this");
        assert_eq!(ids(&session), ["system.fallback:quicklink.web-search"]);
        assert_eq!(session.selection, None, "a tab may still turn up");
        assert!(session.finish_sources() && !session.finish_sources());
        assert_eq!(session.selection, Some(0));
        session.set_query("nothing like that");
        session.move_selection(1);
        assert_eq!(session.selection, Some(0), "an arrow key chooses it at once");
        // Letters in order are a weak match: it stays first.
        session.set_query("mcrsft");
        let rows = ids(&session);
        assert!(rows.len() > 1 && rows[0].starts_with("fixture."), "{rows:?}");
        assert_eq!(rows.last().unwrap(), "system.fallback:quicklink.web-search");
        session.set_query("microsoft");
        assert!(ids(&session).iter().all(|id| id.starts_with("fixture.")));
        session.set_query("");
        assert_eq!(session.row_count(), 0);
        session.launcher_scope = Some(LauncherScope::Quicklinks);
        session.set_query("nothing like this");
        assert_eq!(session.row_count(), 0);
    }
    #[test]
    fn an_item_with_the_typed_name_stays_above_the_answer() {
        let mut commands = fixture(3);
        commands[1].title = "2 * 4".into();
        commands[2].aliases = vec!["3 * 3".into()];
        let mut session = Session::new(commands);
        session.extras.calculator = true;
        session.extras_allowed = true;
        let ids = |session: &Session| session.rows().map(|c| c.id.clone()).collect::<Vec<_>>();
        for (query, id) in [("2 * 4", "fixture.1"), ("3 * 3", "fixture.2")] {
            session.set_query(query);
            assert_eq!(ids(&session), [id, crate::answers::ID]);
            let tab = Command { id: "tab".into(), ..fixture(1).remove(0) };
            let row = session.rows().next().unwrap().clone();
            session.set_external_results(vec![tab, row], false);
            assert_eq!(ids(&session), [id, crate::answers::ID, "tab"]);
        }
    }
    #[test]
    #[ignore = "manual benchmark for Settings and scoped empty ranks"]
    fn settings_and_scoped_rank_timing() {
        use std::collections::HashMap;
        use std::time::Instant;

        let mut settings_commands = fixture(362);
        for (index, command) in settings_commands.iter_mut().enumerate() {
            command.kind = ["app", "snippet", "url", "window"][index % 4].into();
        }
        settings_commands[40].title = "Microsoft Outlook".into();
        settings_commands[361].enabled = Some(false);
        let mut settings = Session::management(settings_commands.clone());
        let view = |session: &Session| crate::connected::View::from_session(session, 1, 1, None, String::new());

        let mut snippet_commands = fixture(362);
        for command in &mut snippet_commands {
            command.kind = "snippet".into();
        }
        let mut scoped = Session::new(snippet_commands.clone());
        scoped.launcher_scope = Some(LauncherScope::Snippets);
        let usage = |first: usize| {
            let mut counts: HashMap<_, _> = (0..362)
                .map(|index| (format!("fixture.{index}"), (index % 11) as i64))
                .collect();
            counts.insert(format!("fixture.{first}"), 100);
            counts
        };
        scoped.catalog.set_usage(usage(0));
        scoped.set_query("");

        let mut samples = Vec::new();
        for sample in 0..88 {
            let start = Instant::now();
            settings.set_query("Outlook");
            let outlook = view(&settings);
            let outlook_elapsed = start.elapsed();
            assert_eq!(outlook.rows.len(), 2);
            assert!(outlook.rows[0].is_group);
            assert_eq!(outlook.rows[1].id, "fixture.40");
            assert_eq!(outlook.library.unwrap().groups[0].count, 1);

            let start = Instant::now();
            settings.set_query("");
            let empty = view(&settings);
            let settings_empty_elapsed = start.elapsed();
            assert_eq!(empty.rows.iter().filter(|row| !row.is_group).count(), 362);
            assert_eq!(empty.library.unwrap().groups.iter().map(|group| group.count).sum::<usize>(), 362);
            assert!(empty.rows.iter().any(|row| row.id == "fixture.361" && !row.enabled));

            settings_commands[40].title = format!("Microsoft Outlook {sample}");
            let replacement = settings_commands.clone();
            let start = Instant::now();
            settings.replace_commands(replacement);
            let rebuilt = view(&settings);
            let settings_rebuild_elapsed = start.elapsed();
            assert!(rebuilt.rows.iter().any(|row| row.id == "fixture.40" && row.title == settings_commands[40].title));

            let start = Instant::now();
            scoped.set_query("");
            let scoped_warm_elapsed = start.elapsed();
            assert_eq!(scoped.row_count(), 100);
            assert_eq!(scoped.rows().next().unwrap().id, format!("fixture.{}", sample % 2));

            let next = (sample + 1) % 2;
            let counts = usage(next);
            let start = Instant::now();
            scoped.catalog.set_usage(counts);
            scoped.refresh_preserving_selection();
            let scoped_usage_elapsed = start.elapsed();
            assert_eq!(scoped.rows().next().unwrap().id, format!("fixture.{next}"));

            snippet_commands[next].title = format!("Updated Snippet {sample}");
            let replacement = snippet_commands.clone();
            let start = Instant::now();
            scoped.replace_commands(replacement);
            let scoped_rebuild_elapsed = start.elapsed();
            assert_eq!(scoped.row_count(), 100);
            assert_eq!(scoped.rows().next().unwrap().title, snippet_commands[next].title);

            if sample >= 8 {
                samples.push([
                    outlook_elapsed.as_nanos(), settings_empty_elapsed.as_nanos(),
                    settings_rebuild_elapsed.as_nanos(), scoped_warm_elapsed.as_nanos(),
                    scoped_usage_elapsed.as_nanos(), scoped_rebuild_elapsed.as_nanos(),
                ]);
            }
        }
        for (column, stage) in [
            "settingsOutlook", "settingsEmpty", "settingsCatalogRebuild",
            "scopedWarm", "scopedUsageRebuild", "scopedCatalogRebuild",
        ].into_iter().enumerate() {
            let mut values: Vec<_> = samples.iter().map(|sample| sample[column]).collect();
            values.sort_unstable();
            println!("{stage} n={} p50_ns={} p95_ns={}", values.len(), values[39], values[75]);
        }
    }

    #[test]
    fn snippets_scope_lists_recent_use_or_change_first_then_titles() {
        use std::collections::HashMap;
        let mut commands = fixture(6);
        for (command, title) in commands.iter_mut().zip(["delta", "Bravo", "alpha", "Echo", "charlie", "Foxtrot"]) {
            command.kind = "snippet".into();
            command.title = title.into();
        }
        commands[5].kind = "url".into();
        let mut session = Session::new(commands);
        session.launcher_scope = Some(LauncherScope::Snippets);
        let ids = |session: &Session| session.rows().map(|row| row.title.clone()).collect::<Vec<_>>();

        // Without use or change data the order is alphabetical, case-insensitive.
        session.set_query("");
        assert_eq!(ids(&session), ["alpha", "Bravo", "charlie", "delta", "Echo"]);

        // Most recent first; usage counts break ties before titles.
        session.catalog.prepare_recency(&HashMap::from([
            ("fixture.3".into(), 200.),
            ("fixture.0".into(), 300.),
            ("fixture.5".into(), 900.),
        ]));
        session.catalog.set_usage(HashMap::from([("fixture.4".into(), 7)]));
        session.set_query("");
        assert_eq!(ids(&session), ["delta", "Echo", "charlie", "alpha", "Bravo"]);

        // A query keeps match order with recency as tie-break.
        session.set_query("alpha");
        assert_eq!(ids(&session), ["alpha"]);
    }

    #[test]
    fn scoped_launcher_filters_before_limit_preserves_ranking_and_excludes_disabled() {
        let mut commands = fixture(240);
        for (i, command) in commands.iter_mut().enumerate() {
            command.kind = if i < 120 { "app" } else if i % 3 == 0 { "snippet" } else if i % 3 == 1 { "url" } else { "path" }.into();
            command.aliases = vec!["résumé".into()];
        }
        commands[120].enabled = Some(false);
        let mut session = Session::new(commands);
        session.catalog.set_usage(std::collections::HashMap::from([("fixture.126".into(), 50)]));
        for scope in [LauncherScope::Snippets, LauncherScope::Quicklinks] {
            session.launcher_scope = Some(scope);
            for query in ["", "résumé", "re\u{301}sume\u{301}"] {
                let mut expected: Vec<_> = session.catalog.search(query, 0).into_iter()
                    .filter(|&i| scope.matches(session.catalog.command(i))).collect();
                if scope == LauncherScope::Snippets && query.is_empty() {
                    session.catalog.sort_recent_first(&mut expected);
                    assert_eq!(session.catalog.command(expected[0]).id, "fixture.126");
                }
                expected.truncate(100);
                session.set_query(query);
                assert_eq!(session.results, expected);
                if query.is_empty() { assert!(!session.results.is_empty()); }
                assert!(session.library.is_none());
                assert!(!session.results.iter().any(|&i| session.catalog.command(i).id == "fixture.120"));
            }
        }
        session.launcher_scope = None;
        session.set_query("");
        assert!(session.results.is_empty());
    }
    #[test]
    fn uses_exact_existing_kernel_order_including_unicode_and_empty() {
        let commands = fixture(500);
        let index = SearchIndex::new(&commands);
        let mut session = Session::new(commands);
        assert_eq!(session.catalog.search("", 0), index.search(""));
        assert!(session.results.is_empty());
        for query in ["m", "alias42", "notes", "missing Ω", "fnider", "a\0b"] {
            session.set_query(query);
            assert_eq!(
                session.results,
                index
                    .search(query)
                    .into_iter()
                    .take(100)
                    .collect::<Vec<_>>()
            );
        }
        session.set_query("alias42");
        assert_eq!(session.selected().unwrap().id, "fixture.42");
    }
    #[test]
    fn main_launcher_waits_for_query_and_clearing_restores_empty_state() {
        let mut session = Session::new(fixture(20));
        assert_eq!(session.row_count(), 0);
        assert!(session.selection.is_none());
        session.set_query("alias7");
        assert_eq!(session.selected().unwrap().id, "fixture.7");
        session.set_query("");
        assert_eq!(session.row_count(), 0);
        assert!(session.selection.is_none());
        session.key("insertNewline:", false);
        assert!(session.activated_id.is_none());
    }
    #[test]
    fn ime_must_not_navigate_activate_or_close() {
        let mut session = Session::new(fixture(8));
        assert!(session.rows().next().is_none());
        session.set_query(" ");
        session.visible = true;
        for key in ["insertNewline:", "cancelOperation:", "moveDown:"] {
            assert!(!session.key(key, true));
            assert!(session.visible);
            assert!(session.activated_id.is_none());
            assert_eq!(session.selection, Some(0));
        }
        assert!(session.key("moveDown:", false));
        assert_eq!(session.selection, Some(1));
        assert!(session.key("insertNewline:", false));
        assert!(!session.visible);
        assert!(session.activated_id.is_some());
    }
    #[test]
    fn empty_results_have_no_accidental_execution_and_navigation_is_bounded() {
        let mut session = Session::new(fixture(3));
        assert!(session.selection.is_none());
        session.set_query(" ");
        for _ in 0..20 {
            session.move_selection(1);
        }
        assert_eq!(session.selection, Some(2));
        session.set_query("not-existing-Ω");
        session.key("insertNewline:", false);
        assert!(session.selection.is_none());
        assert!(session.activated_id.is_none());
    }
    #[test]
    fn fresh_query_and_explicit_selection_clear_stale_activation() {
        let mut session = Session::new(fixture(120));
        assert!(session.key("insertNewline:", false));
        assert!(session.activated_id.is_none());
        session.set_query(" ");
        session.key("insertNewline:", false);
        assert_eq!(session.activated_id.as_deref(), Some("fixture.0"));
        session.set_query("alias42");
        assert!(session.activated_id.is_none());
        let revision = session.results_revision();
        session.move_selection(1);
        assert_eq!(session.results_revision(), revision);
        session.select_row(Some(usize::MAX));
        assert!(session.selected().is_none());
        session.key("insertNewline:", false);
        assert!(session.activated_id.is_none());
        session.move_selection(1);
        assert_eq!(session.selection, Some(0));
    }
    #[test]
    fn settings_reuses_rank_for_rows_and_group_counts() {
        let mut commands = fixture(30);
        commands[0].enabled = Some(false);
        let mut session = Session::management(commands);
        let before = crate::catalog::preparation_work().2;
        session.set_query("notes");
        let info = session.library_info().unwrap();
        assert_eq!(crate::catalog::preparation_work().2 - before, 1);
        assert_eq!(info.groups.iter().map(|group|group.count).sum::<usize>(), session.row_count());

        session.set_query("");
        let initial = session.library_info().unwrap();
        let title = initial.groups[0].title.clone();
        let count = initial.groups[0].count;
        let rows = session.row_count();
        session.navigate("group", &title).unwrap();
        assert_eq!(session.row_count(), rows - count);
        let collapsed = session.library_info().unwrap();
        assert_eq!(collapsed.groups[0].count, count);
        assert!(collapsed.groups[0].collapsed);
        session.navigate("filter", "disabled").unwrap();
        assert_eq!(session.library_info().unwrap().groups.iter().map(|group|group.count).sum::<usize>(), 1);
    }

    #[test]
    fn repeated_result_reads_preserve_prepared_rows_and_session_state() {
        let mut session = Session::new(fixture(256));
        session.set_query("notes");
        session.select_row(Some(0));
        let rows: Vec<String> = session.rows().map(|command| command.id.clone()).collect();
        assert!(!rows.is_empty());
        let query = session.query.clone();
        let selection = session.selection;
        let revision = session.results_revision();
        let search_work = crate::catalog::preparation_work();

        for _ in 0..1_000 {
            let current: Vec<String> = session.rows().map(|command| command.id.clone()).collect();
            assert_eq!(current, rows);
        }

        assert_eq!(crate::catalog::preparation_work(), search_work);
        assert_eq!(session.query, query);
        assert_eq!(session.selection, selection);
        assert_eq!(session.results_revision(), revision);
    }
    #[test]
    fn disabled_commands_never_resolve_or_activate() {
        let mut commands = fixture(8);
        commands[2].enabled = Some(false);
        let mut session = Session::new(commands);
        session.set_query("alias2");
        assert!(!session.rows().any(|c| c.id == "fixture.2"));
    }
    #[test]
    fn catalog_reload_preserves_selected_identity_and_does_not_choose_replacement() {
        let mut session = Session::new(fixture(12));
        session.set_query("microsoft");
        session.move_selection(1);
        let selected = session.selected().unwrap().id.clone();
        session.actions_open = true;
        let mut commands = fixture(12);
        commands.reverse();
        session.replace_commands(commands.clone());
        assert_eq!(session.selected().unwrap().id, selected);
        assert!(session.actions_open);
        commands.retain(|c| c.id != selected);
        session.replace_commands(commands);
        assert!(session.selected().is_none());
        assert!(!session.actions_open);
        session.key("insertNewline:", false);
        assert!(session.activated_id.is_none());
    }
}
