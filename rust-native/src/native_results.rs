//! The launcher around its list: rows, the name of the scope, the action bar
//! and what an empty list says.
use crate::native_model::RowRef;
use objc2::rc::Retained;
use objc2::{define_class, msg_send, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::*;
use objc2_foundation::{NSPoint, NSRect, NSString};
use ruycast_native::components::{self as ui, divider, rect, Accessory, ActionBar, Paint, PushButton, Role, Row, Shape, Tone};
use ruycast_native::launcher_layout::Parts;
use ruycast_native::presentation::{self, Icon};
use ruycast_native::theme::{radius, size, space, Type};
use std::cell::RefCell;

/// The kind of rows a list holds when it holds only one kind.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Scope {
    #[default]
    All,
    /// The name of the scope tells what the rows are.
    Named,
    Clipboard,
    /// Choices of a script: the text beside a title is their own.
    Choices,
}
#[derive(Debug, PartialEq)]
struct Line {
    subtitle: Option<String>,
    two_lines: bool,
    accessories: Vec<Part>,
    answer: bool,
}
#[derive(Debug, PartialEq)]
enum Part {
    Note(String),
    /// A keyword or alias, and which of the two it is.
    Tag(String, &'static str),
    Keys { keys: String, spoken: String, idle: bool },
}
/// What a system row is, by the prefix of its ID.
const SCRIPTS: &str = rustcast_core::script_folder::ID_PREFIX;
/// Rows with a short subtitle of their own next to the title.
fn one_line(id: &str) -> bool {
    id.starts_with("apple-shortcut.") || id.starts_with(SCRIPTS) || id.starts_with(ruycast_native::utilities::ROW)
}
fn system_kind(id: &str) -> &'static str {
    [("system.tab:", "Safari Tab"), ("system.window:", "Window"), ("system.menu:", "Menu Action"), ("system.kill:", "Process"), (SCRIPTS, "Script")]
        .iter()
        .find(|(prefix, _)| id.starts_with(prefix))
        .map_or("Shortcut", |(_, kind)| kind)
}
/// A file or folder that was found, not saved: its path is its only alias.
fn is_file(row: &RowRef<'_>) -> bool {
    row.id.starts_with("system.file.")
}
/// The folder that holds `path`, with the home folder as `~`.
fn folder(path: &str) -> String {
    let parent = path.rsplit_once('/').map_or("", |(parent, _)| parent);
    let home = std::env::var("HOME").unwrap_or_default();
    match parent.strip_prefix(home.as_str()).filter(|rest| !home.is_empty() && (rest.is_empty() || rest.starts_with('/'))) {
        Some(rest) => format!("~{rest}"),
        None if parent.is_empty() => "/".into(),
        None => parent.into(),
    }
}
fn line(row: &RowRef<'_>, scope: Scope, countdown: Option<String>) -> Line {
    let text = |value: &str| Some(value.to_owned()).filter(|value| !value.is_empty());
    let mut accessories = vec![];
    let answer = row.id == ruycast_native::answers::ID;
    let fallback = row.id.starts_with("system.fallback:");
    let file = is_file(row);
    let (subtitle, two_lines) = match scope {
        Scope::Clipboard => (row.detail.map(|date| crate::native_rows::time(date, false)), true),
        Scope::Choices => (row.subtitle.and_then(text), false),
        _ if answer => (row.detail.and_then(text), true),
        _ if fallback => (None, false),
        _ if file => (row.aliases.first().map(|path| folder(path)), true),
        _ if row.system => {
            let own = row.subtitle.and_then(text).filter(|value| scope == Scope::All || value != "Apple Shortcuts");
            // The subtitle of a shortcut starts with its kind.
            let kind = (scope == Scope::All && !row.id.starts_with("apple-shortcut.")).then(|| system_kind(row.id).to_owned());
            if own.is_some() {
                // A detail of its own takes the place of the kind.
                accessories.extend(kind.map(Part::Note));
                (own, !one_line(row.id))
            } else {
                (kind, false)
            }
        }
        _ if row.kind == "path" => {
            let known = if let Icon::Path(path) = &row.icon { crate::native_rows::path_kind(path) } else { None };
            (Some(known.unwrap_or_else(|| presentation::kind_label(row.kind).into())), false)
        }
        Scope::Named => (None, false),
        Scope::All => (text(presentation::row_kind_label(row.id, row.kind)), false),
    };
    if answer {
        accessories.push(Part::Note("Calculator".into()));
    }
    if let Some(countdown) = countdown {
        accessories.push(Part::Note(countdown));
    }
    if scope != Scope::Clipboard {
        if row.kind == "snippet" {
            accessories.extend(row.keyword.and_then(text).map(|keyword| Part::Tag(keyword, "keyword")));
        }
        accessories.extend(text(&row.aliases.join(", ")).filter(|_| scope != Scope::Choices && !file).map(|aliases| Part::Tag(aliases, "alias")));
        if !row.enabled && !row.system && scope != Scope::Choices {
            accessories.push(Part::Note("Disabled".into()));
        }
    }
    if let Some(shortcut) = row.app_shortcut {
        accessories.push(Part::Keys { keys: shortcut.keys.join(" "), spoken: format!("App shortcut: {}", shortcut.label), idle: false });
    } else if let Some(value) = row.hotkey.or(row.imported_hotkey) {
        let (keys, spoken) = presentation::shortcut(value);
        let idle = row.hotkey.is_none();
        let spoken = if idle { format!("{spoken} (from previous profile, inactive here)") } else { spoken };
        accessories.push(Part::Keys { keys, spoken, idle });
    }
    Line { subtitle, two_lines, accessories, answer }
}
pub fn height(row: &RowRef<'_>, scope: Scope) -> f64 {
    if row.is_group {
        return size::SECTION;
    }
    let two_lines = match scope {
        Scope::Clipboard => row.detail.is_some(),
        Scope::Choices => false,
        _ if row.id == ruycast_native::answers::ID => row.detail.is_some_and(|detail| !detail.is_empty()),
        _ if is_file(row) => !row.aliases.is_empty(),
        _ => row.system && !one_line(row.id) && row.subtitle.is_some_and(|subtitle| !subtitle.is_empty()),
    };
    if two_lines { size::ROW_TWO_LINES } else { size::ROW }
}

/// Built rows, so that typing only builds the rows that were not there yet.
#[derive(Default)]
pub struct Cells(RefCell<std::collections::VecDeque<(String, Retained<Shape>)>>, #[cfg(feature = "test-tools")] pub std::cell::Cell<usize>);
impl Cells {
    const LIMIT: usize = 48;
    pub fn clear(&self) {
        let old = std::mem::take(&mut *self.0.borrow_mut());
        drop(old);
    }
    fn get(&self, key: &str) -> Option<Retained<Shape>> {
        self.0.borrow().iter().find(|(own, _)| own == key).map(|(_, view)| view.clone())
    }
    fn keep(&self, key: String, view: &Retained<Shape>) {
        #[cfg(feature = "test-tools")]
        self.1.set(self.1.get() + 1);
        let old = {
            let mut cells = self.0.borrow_mut();
            cells.push_front((key, view.clone()));
            if cells.len() > Self::LIMIT { cells.pop_back() } else { None }
        };
        // AppKit may call back while a view goes away.
        drop(old);
    }
    pub fn view(&self, main: MainThreadMarker, row: &RowRef<'_>, scope: Scope, width: f64, hidden: bool, countdown: Option<String>) -> Retained<NSView> {
        if row.is_group {
            return ui::section_header(main, row.title, width).into_super();
        }
        let line = line(row, scope, countdown);
        let icon = crate::native_rows::icon(&row.icon, hidden);
        let icon_id = icon.as_ref().map_or(0, |icon| Retained::as_ptr(icon) as usize);
        let key = format!("{}\u{1f}{}\u{1f}{width}\u{1f}{icon_id}\u{1f}{}\u{1f}{line:?}", row.id, row.title, row.enabled);
        if let Some(view) = self.get(&key) {
            return view.into_super();
        }
        let accessories = line
            .accessories
            .iter()
            .map(|part| match part {
                Part::Note(note) => Accessory::Note(note.clone()),
                Part::Tag(tag, _) => Accessory::Tag(tag.clone()),
                Part::Keys { keys, spoken, idle: false } => Accessory::Keys(keys.clone(), spoken.clone()),
                Part::Keys { keys, spoken, idle: true } => Accessory::IdleKeys(keys.clone(), spoken.clone()),
            })
            .collect();
        let content = Row {
            icon: icon.as_deref(),
            title: row.title,
            subtitle: line.subtitle.as_deref(),
            two_lines: line.two_lines,
            enabled: row.enabled,
            accessories,
        };
        let view = ui::list_row_titled(main, &content, width, if line.answer { Type::Heading } else { Type::BodyStrong });
        view.setAccessibilityElement(true);
        view.setAccessibilityRole(Some(unsafe { NSAccessibilityGroupRole }));
        view.setAccessibilityLabel(Some(&NSString::from_str(&spoken(row.title, &line))));
        self.keep(key, &view);
        view.into_super()
    }
}
/// One sentence for VoiceOver: the title first, as on screen.
fn spoken(title: &str, line: &Line) -> String {
    let parts = line.accessories.iter().map(|part| match part {
        Part::Note(text) => text.clone(),
        Part::Tag(text, kind) => format!("{kind} {text}"),
        Part::Keys { spoken, .. } => spoken.clone(),
    });
    std::iter::once(title.to_owned()).chain(line.subtitle.clone()).chain(parts).collect::<Vec<_>>().join(", ")
}
/// The shortcut shown in a row, for readback in tests.
#[cfg(feature = "test-tools")]
pub fn shortcut_text(row: &NSView) -> Option<Vec<String>> {
    row.subviews().iter().find(|view| view.identifier().is_some_and(|id| id.to_string() == ui::KEY_CAPS)).map(|caps| crate::native_rows::texts(&caps))
}

define_class!(
    // SAFETY: a button that only draws itself; no Drop implementation.
    #[unsafe(super = NSButton)]
    #[thread_kind = MainThreadOnly]
    #[ivars = ()]
    pub struct ScopeButton;
    impl ScopeButton {
        #[unsafe(method(acceptsFirstResponder))]
        fn accepts(&self) -> bool { false }
        #[unsafe(method(drawRect:))]
        fn draw(&self, _: NSRect) {
            let bounds = self.bounds();
            let fill = if self.isHighlighted() { Role::Selected } else { Role::Fill };
            ui::paint(bounds, Paint { fill: Some(fill), line: None, radius: radius::CONTROL });
            let arrow = ui::styled("‹", Type::Heading, Role::Muted);
            let own = arrow.size();
            arrow.drawAtPoint(NSPoint::new(space::S, ((bounds.size.height - own.height) / 2.).round() - 1.));
            let title = ui::styled(&self.title().to_string(), Type::Body, Role::Ink);
            let (x, line) = (space::S + own.width + space::XS + 2., title.size().height);
            title.drawWithRect_options(
                rect(x, ((bounds.size.height - line) / 2.).round(), (bounds.size.width - x - space::S).max(0.), line),
                NSStringDrawingOptions::UsesLineFragmentOrigin | NSStringDrawingOptions::TruncatesLastVisibleLine,
            );
        }
    }
);
impl ScopeButton {
    fn new(main: MainThreadMarker) -> Retained<Self> {
        let button = Self::alloc(main).set_ivars(());
        let button: Retained<Self> = unsafe { msg_send![super(button), initWithFrame: rect(0., 0., 80., size::CONTROL)] };
        button.setBordered(false);
        button.setHidden(true);
        button
    }
    fn name(&self, title: &str) {
        self.setTitle(&NSString::from_str(title));
        // The field after it says what is searched.
        self.setAccessibilityLabel(Some(&NSString::from_str(&format!("Back from {title}"))));
        NSView::setNeedsDisplay(self, true);
    }
    fn width(&self, window: f64) -> f64 {
        let title = ui::styled(&self.title().to_string(), Type::Body, Role::Ink).size().width;
        (title + space::S * 2. + space::L).ceil().min((window * 0.36).round())
    }
}

pub use ruycast_native::empty_states::Empty;
/// Everything the bar shows.
#[derive(Clone, Debug, PartialEq)]
pub struct Bar {
    pub feedback: String,
    pub tone: Tone,
    pub primary: Option<(String, &'static str)>,
    pub actions: bool,
}
pub struct Chrome {
    pub back: Retained<ScopeButton>,
    pub bar: ActionBar,
    line: Retained<Shape>,
    pub empty: RefCell<Option<crate::native::Shown>>,
    parent: Retained<NSView>,
    pub cells: Cells,
}
impl Chrome {
    #[cfg(feature = "test-tools")]
    pub fn press_primary(&self) -> bool {
        let shown = !self.bar.view.isHidden() && !self.bar.primary.isHidden();
        if shown {
            // SAFETY: the owned button targets this live controller.
            unsafe { self.bar.primary.performClick(None) };
        }
        shown
    }
    /// Adds the ground and the fixed parts below everything that comes later.
    pub fn new(main: MainThreadMarker, parent: &NSView, width: f64) -> Self {
        let bounds = parent.bounds();
        parent.addSubview(&ui::backdrop(main, rect(0., 0., bounds.size.width, bounds.size.height), Role::Window, radius::WINDOW));
        let line = divider(main, 0., 0., width);
        let back = ScopeButton::new(main);
        let bar = ActionBar::new(main, width);
        bar.view.setHidden(true);
        for view in [&*line as &NSView, &back, &bar.view] {
            parent.addSubview(view);
        }
        Self {
            back,
            bar,
            line,
            empty: RefCell::new(None),
            parent: objc2::Message::retain(parent),
            cells: Default::default(),
        }
    }
    /// Names the scope before the search field; gives the button's width.
    pub fn name_scope(&self, title: Option<&str>, window: f64) -> Option<f64> {
        self.back.setHidden(title.is_none());
        let title = title?;
        if self.back.title().to_string() != title {
            self.back.name(title);
        }
        Some(self.back.width(window))
    }
    pub fn place(&self, parts: &Parts, compact: bool) {
        let frame = |[x, y, w, h]: [f64; 4]| rect(x, y, w, h);
        self.back.setFrame(frame(parts.back));
        self.line.setFrame(frame(parts.line));
        self.line.setHidden(compact);
        self.bar.view.setFrame(frame(parts.bar));
        self.bar.layout(parts.bar[2]);
        if let Some(shown) = &*self.empty.borrow() {
            shown.view().setFrame(frame(parts.message));
        }
    }
    pub fn show_bar(&self, bar: Option<&Bar>) {
        self.bar.view.setHidden(bar.is_none());
        if let Some(bar) = bar {
            let primary = bar.primary.as_ref().map(|(title, keys)| (title.as_str(), *keys));
            self.bar.set(&bar.feedback, bar.tone, primary, bar.actions);
        }
    }
    pub fn show_empty(&self, owner: &crate::native::Controller, empty: Option<Empty>, [x, y, w, h]: [f64; 4]) {
        crate::native::show_empty(&self.empty, owner, empty.map(|empty| (empty, rect(x, y, w, h))), |view| {
            self.parent.addSubview_positioned_relativeTo(view, NSWindowOrderingMode::Above, Some(&*self.line as &NSView));
        });
    }
    /// The visible words, for readback in tests.
    pub fn empty_text(&self) -> Vec<String> {
        self.empty.borrow().as_ref().map(|shown| shown.text()).unwrap_or_default()
    }
    pub fn bar_text(&self) -> Vec<String> {
        if self.bar.view.isHidden() {
            return vec![];
        }
        let button = |button: &PushButton| (!button.isHidden()).then(|| format!("{} {}", button.title(), button.keys()).trim().to_owned());
        [Some(self.bar.feedback()).filter(|text| !text.is_empty()), button(&self.bar.primary), button(&self.bar.actions)].into_iter().flatten().collect()
    }
}
/// What the empty search field says; VoiceOver reads it as its name.
pub fn set_prompt(input: &NSTextField, prompt: &str) {
    if input.placeholderAttributedString().is_none_or(|old| old.string().to_string() != prompt) {
        input.setPlaceholderAttributedString(Some(&ui::styled(prompt, Type::Search, Role::Muted)));
        input.setAccessibilityLabel(Some(&NSString::from_str(prompt)));
    }
}
/// The caret is the one accent in the search row.
pub fn dress_search(input: &NSTextField, prompt: &str) {
    set_prompt(input, prompt);
    input.setFont(Some(&ui::font(Type::Search)));
    input.setTextColor(Some(&ui::color(Role::Ink)));
    input.setBezeled(false);
    input.setDrawsBackground(false);
    input.setFocusRingType(NSFocusRingType::None);
    if let Some(cell) = input.cell() {
        cell.setFocusRingType(NSFocusRingType::None);
    }
}

define_class!(
    // SAFETY: a drawing-only row view without a Drop implementation.
    #[unsafe(super = NSTableRowView)]
    #[thread_kind = MainThreadOnly]
    #[ivars = ()]
    pub struct ResultRow;
    impl ResultRow {
        #[unsafe(method(drawSelectionInRect:))]
        fn draw_selected(&self, _: NSRect) { ui::draw_selection(self.bounds()); }
        // The same colors whether or not the window is the key window.
        #[unsafe(method(isEmphasized))]
        fn emphasized(&self) -> bool { false }
    }
);
impl ResultRow {
    pub fn new(main: MainThreadMarker) -> Retained<Self> {
        let row = Self::alloc(main).set_ivars(());
        unsafe { msg_send![super(row), initWithFrame: rect(0., 0., 100., size::ROW)] }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn row<'a>(id: &'a str, kind: &'a str) -> RowRef<'a> {
        RowRef {
            id, kind, icon: Icon::Symbol("app"), detail: None, app: None, keyword: None, title: "Own", subtitle: None, system: false,
            app_shortcut: None, hotkey: None, imported_hotkey: None, action: "Open", is_group: false, aliases: &[], enabled: true,
        }
    }
    #[test]
    fn the_kind_is_said_once_and_not_inside_its_own_scope() {
        let snippet = RowRef { keyword: Some(";own"), ..row("own", "snippet") };
        let all = line(&snippet, Scope::All, None);
        assert_eq!((all.subtitle.as_deref(), all.accessories), (Some("Snippet"), vec![Part::Tag(";own".into(), "keyword")]));
        assert_eq!(line(&snippet, Scope::Named, None).subtitle, None);
        let window = RowRef { system: true, subtitle: Some("Editor"), ..row("system.window:1", "window") };
        assert_eq!(line(&window, Scope::All, None).accessories, [Part::Note("Window".into())]);
        assert!(line(&window, Scope::Named, None).accessories.is_empty());
        assert!(line(&window, Scope::Named, None).two_lines);
        // Without a detail of its own the kind takes that place again.
        let bare = RowRef { subtitle: None, ..window };
        let shown = line(&bare, Scope::All, None);
        assert_eq!((shown.subtitle.as_deref(), shown.two_lines, shown.accessories.is_empty()), (Some("Window"), false, true));
    }
    #[test]
    fn a_row_shows_alias_shortcut_and_state_after_its_title() {
        let aliases = ["one".to_owned(), "two".to_owned()];
        let app = RowRef { aliases: &aliases, hotkey: Some("cmd+alt+n"), enabled: false, ..row("own", "app") };
        let shown = line(&app, Scope::All, Some("Quits in 2 min".into()));
        assert_eq!(shown.accessories.len(), 4);
        assert_eq!(spoken("Own", &shown), "Own, Application, Quits in 2 min, alias one, two, Disabled, Option + Command + n");
        let imported = RowRef { imported_hotkey: Some("cmd+alt+n"), ..row("own", "app") };
        assert!(matches!(&line(&imported, Scope::All, None).accessories[..], [Part::Keys { idle: true, .. }]));
    }
    #[test]
    fn a_found_file_names_its_folder() {
        let path = ["/own/notes/plan.txt".to_owned()];
        let file = RowRef { aliases: &path, ..row("system.file.1", "path") };
        let shown = line(&file, Scope::Named, None);
        assert_eq!((shown.subtitle.as_deref(), shown.two_lines), (Some("/own/notes"), true));
        assert!(shown.accessories.is_empty());
        assert_eq!(height(&file, Scope::Named), size::ROW_TWO_LINES);
        assert_eq!(folder("/plan.txt"), "/");
        let home = std::env::var("HOME").unwrap();
        assert_eq!(folder(&format!("{home}/notes/plan.txt")), "~/notes");
    }
    #[test]
    fn a_row_is_as_tall_as_the_lines_it_shows() {
        for (kind, system, subtitle, detail) in [("url", false, None, None), ("window", true, Some("Editor"), None), ("snippet", false, None, Some("2 + 3"))] {
            for id in ["own", ruycast_native::answers::ID, "apple-shortcut.1"] {
                for scope in [Scope::All, Scope::Named, Scope::Choices] {
                    let row = RowRef { system, subtitle, detail, ..row(id, kind) };
                    let line = line(&row, scope, None);
                    let two = line.two_lines && line.subtitle.is_some();
                    assert_eq!(height(&row, scope) == size::ROW_TWO_LINES, two, "{kind} {id} {scope:?}");
                }
            }
        }
    }
}
