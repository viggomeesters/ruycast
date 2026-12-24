//! Main-thread Settings navigation. All durable state and filtering live on the worker.
use crate::native::Controller;
use objc2::rc::{Retained, Weak};
use objc2::{define_class, sel, DefinedClass, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::*;
use objc2_foundation::{NSPoint, NSRect, NSSize, NSString};
use ruycast_native::theme::Type;
use std::cell::RefCell;
use ruycast_native::components as ui;
use ruycast_native::theme::{size, space};
/// The parts of the settings window that every page shares: the tabs on top,
/// the filter and Add of the lists, and the bar at the bottom.
pub struct Toolbar {
    bar: ui::TabBar,
    pub tabs: Vec<Retained<NSButton>>,
    pub filter: Retained<ui::Popup>,
    pub add: Retained<ui::Popup>,
    names: ui::ColumnNames,
    status: Retained<ui::Shape>,
    status_line: Retained<ui::Shape>,
    status_text: Retained<NSTextField>,
    message: RefCell<String>,
    empty: RefCell<Option<(Empty, Retained<ui::Shape>)>>,
}
#[derive(Clone, PartialEq)]
struct Empty {
    title: String,
    hint: &'static str,
    frame: [f64; 4],
}
fn rect(x: f64, y: f64, w: f64, h: f64) -> NSRect {
    NSRect::new(NSPoint::new(x, y), NSSize::new(w, h))
}
pub const TABS: [&str; 7] = ["dashboard", "general", "commands", "snippets", "quicklinks", "clipboard", "advanced"];
const TITLES: [&str; 7] = ["Dashboard", "General", "Commands", "Snippets", "Quicklinks", "Clipboard", "Advanced"];
pub const FILTERS: [&str; 7] = ["all", "app", "window", "script", "builtin", "disabled", "unused"];
const FILTER: f64 = 180.;
const ADD: f64 = 82.;
/// From the top of the window to the search field, and to the list.
const SEARCH_TOP: f64 = size::TAB_BAR + space::M;
const NAMES_TOP: f64 = SEARCH_TOP + size::CONTROL + space::S;
const LIST_TOP: f64 = NAMES_TOP + ui::ColumnNames::HEIGHT;
/// The list reaches past the gutter by the inset of its text.
const LIST_X: f64 = space::GUTTER - ui::TABLE_INSET;
pub fn list_frame(window: NSSize, message: &str) -> NSRect {
    let bar = crate::native_settings::bar_height(message, window.width - ACTIONS);
    rect(LIST_X, bar, window.width - 2. * LIST_X, (window.height - LIST_TOP - bar).max(80.))
}
/// Room for the Actions button, right of a message.
const ACTIONS: f64 = 140.;
pub fn search_frame(window: NSSize, has_filter: bool) -> NSRect {
    let controls = ADD + space::S + if has_filter { FILTER + space::S } else { 0. };
    rect(space::GUTTER, window.height - SEARCH_TOP - size::CONTROL, window.width - 2. * space::GUTTER - controls, size::CONTROL)
}
/// The text in the bar at the bottom, left of Actions.
pub fn status_frame(window: NSSize, message: &str) -> NSRect {
    let bar = crate::native_settings::bar_height(message, window.width - ACTIONS);
    let height = bar - 2. * space::M;
    rect(space::GUTTER, space::M, (window.width - 2. * space::GUTTER - ACTIONS).max(1.), height)
}
impl Toolbar {
    pub fn new(main: MainThreadMarker, parent: &NSView, width: f64, height: f64) -> Self {
        let bar = ui::TabBar::new(main, &TITLES, width);
        parent.addSubview(&bar.view);
        let filter = ui::Popup::new(
            main,
            "Filter commands",
            &["All Commands", "Applications", "Window Management", "Scripts", "Ruycast", "Disabled", "Never Used"],
            false,
        );
        let add = ui::Popup::new(main, "Add", &["Add", "Snippet", "Quicklink", "Script"], true);
        parent.addSubview(&filter);
        parent.addSubview(&add);
        let names = ui::ColumnNames::new(main, &["Name", "Aliases", "Hotkey", "Type", "Enabled"]);
        parent.addSubview(&names.view);
        let status = ui::Shape::group(main, rect(0., 0., width, size::ACTION_BAR));
        let status_line = ui::divider(main, 0., 0., width);
        let status_text = ui::paragraph(main, "", Type::Secondary, ui::Role::Muted, width);
        status.addSubview(&status_line);
        status.addSubview(&status_text);
        // Below the labels and the button that the list puts on it.
        parent.addSubview_positioned_relativeTo(&status, NSWindowOrderingMode::Below, None);
        let toolbar = Self { tabs: bar.tabs.clone(), bar, filter, add, names, status, status_line, status_text, message: RefCell::default(), empty: RefCell::default() };
        toolbar.layout(width, height);
        toolbar
    }
    pub fn layout(&self, width: f64, height: f64) {
        self.bar.view.setFrameOrigin(NSPoint::new(0., height - size::TAB_BAR));
        self.bar.layout(width);
        let y = height - SEARCH_TOP - size::CONTROL;
        let right = width - space::GUTTER;
        self.add.setFrame(rect(right - ADD, y, ADD, size::CONTROL));
        self.filter.setFrame(rect(right - ADD - space::S - FILTER, y, FILTER, size::CONTROL));
    }
    /// The names above a list, or none on the other pages.
    pub fn columns(&self, table: Option<&NSTableView>, window: NSSize) {
        self.names.view.setHidden(table.is_none());
        if let Some(table) = table {
            self.names.describe(table);
            self.names.view.setFrameOrigin(NSPoint::new(LIST_X, window.height - LIST_TOP));
            self.names.layout(table, window.width - 2. * LIST_X);
        }
    }
    /// What happened. The bar shows all of it, on as many lines as it takes.
    /// A list has a label of its own there, and gives no tone.
    pub fn status(&self, message: &str, tone: Option<ui::Role>, width: f64) {
        let height = crate::native_settings::bar_height(message, width);
        self.status.setFrame(rect(0., 0., width, height));
        self.status_line.setFrame(rect(0., 0., width, size::HAIRLINE));
        let own = tone.map_or("", |_| message);
        self.status_text.setStringValue(&NSString::from_str(own));
        self.status_text.setAccessibilityLabel(Some(&NSString::from_str(own)));
        self.status_text.setTextColor(Some(&ui::color(tone.unwrap_or(ui::Role::Muted))));
        self.status_text.setFrame(rect(space::GUTTER, space::M, width - 2. * space::GUTTER, height - 2. * space::M));
        self.status_text.setHidden(own.is_empty());
        *self.message.borrow_mut() = own.into();
        if !own.is_empty() {
            self.status.setHidden(false);
        }
    }
    /// The tabs, before the controls of the page itself.
    pub fn key_loop(&self, page: Vec<Retained<NSView>>) {
        let mut views: Vec<Retained<NSView>> = self.tabs.iter().map(|tab| tab.clone().into_super().into_super()).collect();
        views.extend(page);
        crate::native_settings::key_loop(&views);
    }
    /// Whether the keyboard is on a tab, where the arrow of attention stays.
    pub fn has_focus(&self, window: &NSWindow) -> bool {
        window.firstResponder().is_some_and(|first| self.tabs.iter().any(|tab| std::ptr::eq(Retained::as_ptr(tab).cast::<NSResponder>(), &*first)))
    }
    /// Why a list is empty and what to do, instead of an empty table.
    pub fn empty(&self, info: Option<&ruycast_native::library::Info>, title: &str, searching: bool, window: NSSize) {
        let next = info.map(|info| {
            let (own, hint) = match (searching, info.tab.as_str(), info.filter.as_str()) {
                (true, ..) => (None, "Check the spelling, or search in all commands."),
                (_, "snippets", _) => (Some("No snippets yet"), "Save a text once and insert it anywhere with a keyword. Choose Add to make one."),
                (_, "quicklinks", _) => (Some("No quicklinks yet"), "Save a link once and open it with a few letters. Choose Add to make one."),
                (_, _, "disabled") => (None, "Every command is enabled."),
                (_, _, "unused") => (None, "Every enabled command was used, or the statistics are younger than a week."),
                _ => (None, "Choose another filter to see more."),
            };
            let frame = list_frame(window, "");
            Empty { title: own.unwrap_or(title).into(), hint, frame: [frame.origin.x, frame.origin.y, frame.size.width, frame.size.height] }
        });
        if self.empty.borrow().as_ref().map(|(shown, _)| shown) == next.as_ref() {
            return;
        }
        if let Some((_, view)) = self.empty.take() {
            view.removeFromSuperview();
        }
        let Some(parent) = (unsafe { self.bar.view.superview() }) else { return };
        if let Some(next) = next {
            let [x, y, w, h] = next.frame;
            let view = ui::empty_state(self.bar.view.mtm(), "magnifyingglass", &next.title, next.hint, None, rect(x, y, w, h));
            parent.addSubview_positioned_relativeTo(&view, NSWindowOrderingMode::Above, Some(&self.status));
            *self.empty.borrow_mut() = Some((next, view));
        }
    }
    pub fn bind(&self, owner: &Controller) {
        for button in &self.tabs {
            unsafe {
                button.setTarget(Some(owner));
                button.setAction(Some(sel!(selectLibraryTab:)));
            }
        }
        unsafe {
            self.filter.setTarget(Some(owner));
            self.filter.setAction(Some(sel!(filterLibrary:)));
            self.add.setTarget(Some(owner));
            self.add.setAction(Some(sel!(addLibraryCommand:)));
        }
    }
    pub fn cleanup(&self) {
        for b in &self.tabs {
            unsafe {
                b.setTarget(None);
                b.setAction(None);
            }
        }
        unsafe {
            self.filter.setTarget(None);
            self.filter.setAction(None);
            self.add.setTarget(None);
            self.add.setAction(None);
        }
    }
    pub fn apply(&self, info: Option<&ruycast_native::library::Info>, editing: bool) {
        self.bar.select(info.and_then(|n| TABS.iter().position(|tab| n.tab == *tab)));
        if let Some(info) = info {
            self.filter.selectItemAtIndex(
                FILTERS.iter().position(|f| *f == info.filter).unwrap_or(0) as isize,
            );
            NSView::setNeedsDisplay(&self.filter, true);
            self.filter.setHidden(info.tab != "commands" || editing);
        }
        self.add.setHidden(editing||info.is_some_and(|n|!["commands","snippets","quicklinks"].contains(&n.tab.as_str())));
        self.add.setEnabled(!editing);
        let list = info.is_some_and(|n| ["commands", "snippets", "quicklinks"].contains(&n.tab.as_str()));
        self.status.setHidden(editing || !list);
    }
    fn shown_text(&self) -> Vec<String> {
        let message = self.message.borrow().clone();
        let empty = self.empty.borrow().as_ref().map(|(shown, _)| vec![shown.title.clone(), shown.hint.into()]).unwrap_or_default();
        empty.into_iter().chain((!message.is_empty()).then_some(message)).collect()
    }
    pub fn accessibility_text(&self) -> Vec<String> {
        let mut labels = self
            .tabs
            .iter()
            .filter_map(|b| NSAccessibility::accessibilityLabel(&**b))
            .map(|s| s.to_string())
            .collect::<Vec<_>>();
        if !self.filter.isHidden() {
            if let Some(label) = NSAccessibility::accessibilityLabel(&**self.filter) {
                labels.push(label.to_string());
            }
        }
        if let Some(label) = NSAccessibility::accessibilityLabel(&**self.add) {
            labels.push(label.to_string());
        }
        labels.extend(self.shown_text());
        labels
    }
    pub fn text(&self) -> Vec<String> {
        let mut text = self
            .tabs
            .iter()
            .map(|b| b.title().to_string())
            .collect::<Vec<_>>();
        if !self.filter.isHidden() {
            if let Some(title) = self.filter.titleOfSelectedItem() {
                text.push(title.to_string());
            }
        }
        text.push("Add".into());
        text.extend(self.shown_text());
        text
    }
}

pub struct EnabledState {
    owner: Weak<Controller>,
    target: ruycast_native::actions::Target,
    dismissal: u64,
    enabled: bool,
}
define_class!(
    #[unsafe(super=ui::FocusButton)]
    #[thread_kind=MainThreadOnly]
    #[ivars=EnabledState]
    pub(crate) struct EnabledButton;
    impl EnabledButton {
        #[unsafe(method(drawRect:))]
        fn draw(&self,_:NSRect){ui::draw_switch(self);}
        #[unsafe(method(changeEnabled:))]
        fn changed(&self, _: Option<&objc2_foundation::NSObject>) {
            let state=self.ivars();
            let enabled=self.state()==NSControlStateValueOn;
            // Keep the published state until the owner accepts the private write.
            self.setState(if state.enabled {NSControlStateValueOn}else{NSControlStateValueOff});
            if let Some(owner)=state.owner.load() { owner.library_enabled(state.target.clone(),state.dismissal,state.enabled,enabled); }
        }
    }
);
impl EnabledButton {
    pub fn new(
        owner: &Controller,
        target: ruycast_native::actions::Target,
        dismissal: u64,
        enabled: bool,
        title: &str,
        width: f64,
    ) -> Retained<Self> {
        let button = Self::alloc(owner.mtm()).set_ivars(EnabledState {
            owner: Weak::new(owner),
            target,
            dismissal,
            enabled,
        });
        let button: Retained<Self> =
            unsafe { objc2::msg_send![super(button),initWithFrame:rect(0.,0.,width,size::ROW)] };
        button.setButtonType(NSButtonType::Switch);
        button.setFocusRingType(NSFocusRingType::None);
        button.setTitle(&NSString::from_str(""));
        button.setState(if enabled {
            NSControlStateValueOn
        } else {
            NSControlStateValueOff
        });
        button.setAccessibilityLabel(Some(&NSString::from_str(&format!("Enable {title}"))));
        unsafe {
            button.setTarget(Some(&*button));
            button.setAction(Some(sel!(changeEnabled:)));
        }
        button
    }
}

pub struct BindingState {
    owner: Weak<Controller>,
    target: ruycast_native::actions::Target,
    dismissal: u64,
    mode: ruycast_native::actions::Mode,
    set: bool,
}
define_class!(
    #[unsafe(super=ui::FocusButton)]
    #[thread_kind=MainThreadOnly]
    #[ivars=BindingState]
    pub(crate) struct BindingButton;
    impl BindingButton {
        #[unsafe(method(drawRect:))]
        fn draw(&self,_:NSRect){ui::draw_cell_button(self,!self.ivars().set);}
        #[unsafe(method(editBinding:))]
        fn edit(&self,_:Option<&objc2_foundation::NSObject>){if let Some(owner)=self.ivars().owner.load(){owner.library_inline(self.ivars().target.clone(),self.ivars().dismissal,self.ivars().mode);}}
    }
);
impl BindingButton {
    pub fn new(
        owner: &Controller,
        target: ruycast_native::actions::Target,
        dismissal: u64,
        mode: ruycast_native::actions::Mode,
        value: Option<&str>,
        title: &str,
        width: f64,
    ) -> Retained<Self> {
        let button = Self::alloc(owner.mtm()).set_ivars(BindingState {
            owner: Weak::new(owner),
            target,
            dismissal,
            mode,
            set: value.is_some(),
        });
        let button: Retained<Self> =
            unsafe { objc2::msg_send![super(button),initWithFrame:rect(0.,0.,width,size::ROW)] };
        button.setBordered(false);
        button.setTitle(&NSString::from_str(value.unwrap_or(if mode == ruycast_native::actions::Mode::Alias { "Add alias" } else { "Record Shortcut" })));
        button.setAccessibilityLabel(Some(&NSString::from_str(&format!(
            "{} for {}",
            if mode == ruycast_native::actions::Mode::Alias {
                "Aliases"
            } else {
                "Shortcut"
            },
            title
        ))));
        unsafe {
            button.setTarget(Some(&*button));
            button.setAction(Some(sel!(editBinding:)));
        }
        button
    }
}
