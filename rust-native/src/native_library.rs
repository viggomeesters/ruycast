//! Main-thread Settings navigation. All durable state and filtering live on the worker.
use crate::native::Controller;
use objc2::rc::{Retained, Weak};
use objc2::{define_class, sel, DefinedClass, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::*;
use objc2_foundation::{ns_string, NSPoint, NSRect, NSSize, NSString};
use ruycast_native::hotkey_conflict::{Conflict, TAKE, TAKE_KEYS};
use ruycast_native::theme::Type;
use std::cell::RefCell;
use ruycast_native::components::{self as ui, rect};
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
    /// Takes the hotkey over that the message is about.
    offer: Retained<ui::PushButton>,
    offered: RefCell<Option<Conflict>>,
    pub empty: RefCell<Option<crate::native::Shown>>,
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
pub fn list_frame(window: NSSize, message: &str, offer: bool) -> NSRect {
    let bar = crate::native_settings::bar_height(message, window.width - beside(offer));
    rect(LIST_X, bar, window.width - 2. * LIST_X, (window.height - LIST_TOP - bar).max(2. * size::ROW))
}
/// Room for the Actions button, right of a message.
const ACTIONS: f64 = 140.;
/// The room right of a message in a list. The offer takes the place of Actions.
fn beside(offer: bool) -> f64 {
    if offer { offer_room() } else { ACTIONS }
}
/// The button that takes a hotkey over, and the room before it.
pub fn offer_room() -> f64 {
    ui::button_width(TAKE, TAKE_KEYS) + space::S
}
pub fn search_frame(window: NSSize, has_filter: bool) -> NSRect {
    let controls = ADD + space::S + if has_filter { FILTER + space::S } else { 0. };
    rect(space::GUTTER, window.height - SEARCH_TOP - size::CONTROL, window.width - 2. * space::GUTTER - controls, size::CONTROL)
}
/// The text in the bar at the bottom, left of Actions.
pub fn status_frame(window: NSSize, message: &str, offer: bool) -> NSRect {
    let beside = beside(offer);
    let bar = crate::native_settings::bar_height(message, window.width - beside);
    let height = bar - 2. * space::M;
    rect(space::GUTTER, space::M, (window.width - 2. * space::GUTTER - beside).max(1.), height)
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
        // The guide has a main button of its own above this bar.
        let offer = ui::PushButton::new(main, TAKE, TAKE_KEYS, ui::Emphasis::Normal);
        offer.setHidden(true);
        status.addSubview(&offer);
        status.addSubview(&status_line);
        status.addSubview(&status_text);
        // Below the labels and the button that the list puts on it.
        parent.addSubview_positioned_relativeTo(&status, NSWindowOrderingMode::Below, None);
        let toolbar = Self { tabs: bar.tabs.clone(), bar, filter, add, names, status, status_line, status_text, message: RefCell::default(), offer, offered: RefCell::default(), empty: RefCell::default() };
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
    pub fn status(&self, message: &str, tone: Option<ui::Role>, width: f64, offer: Option<Conflict>) {
        let beside = match (&offer, tone) {
            (None, Some(_)) => 0.,
            (offer, _) => beside(offer.is_some()),
        };
        let height = crate::native_settings::bar_height(message, width - beside);
        self.show_offer(offer, width, height);
        self.status.setFrame(rect(0., 0., width, height));
        self.status_line.setFrame(rect(0., 0., width, size::HAIRLINE));
        let own = tone.map_or("", |_| message);
        self.status_text.setStringValue(&NSString::from_str(own));
        self.status_text.setAccessibilityLabel(Some(&NSString::from_str(own)));
        self.status_text.setTextColor(Some(&ui::color(tone.unwrap_or(ui::Role::Muted))));
        self.status_text.setFrame(rect(space::GUTTER, space::M, width - 2. * space::GUTTER - beside, height - 2. * space::M));
        self.status_text.setHidden(own.is_empty());
        *self.message.borrow_mut() = own.into();
        if !own.is_empty() {
            self.status.setHidden(false);
        }
    }
    fn show_offer(&self, offer: Option<Conflict>, width: f64, height: f64) {
        self.offer.setHidden(offer.is_none());
        if let Some(conflict) = &offer {
            let own = ui::button_width(TAKE, TAKE_KEYS);
            // On the line of a short message, in the middle beside a long one.
            let one = height - 2. * space::M < 1.5 * Type::Secondary.line();
            let line = ui::control_baseline(&self.offer).filter(|_| one).map(|line| (space::M + self.status_text.firstBaselineOffsetFromTop() - line).round());
            let y = line.unwrap_or(((height - size::CONTROL) / 2.).round());
            self.offer.setFrame(rect(width - space::GUTTER - own, y, own, size::CONTROL));
            self.offer.setAccessibilityHelp(conflict.offer.as_deref().map(NSString::from_str).as_deref());
            if self.offered.borrow().as_ref() != Some(conflict) {
                ruycast_native::form_parts::announce(&self.status, &conflict.text);
            }
        }
        *self.offered.borrow_mut() = offer;
    }
    /// The button of an offer, while it is there.
    pub fn offer_button(&self) -> Option<Retained<NSView>> {
        (!self.offer.isHidden()).then(|| self.offer.clone().into_super().into_super().into_super().into_super())
    }
    pub fn enable_offer(&self, enabled: bool) {
        self.offer.setEnabled(enabled);
    }
    /// The tabs, before the controls of the page itself.
    pub fn key_loop(&self, page: Vec<Retained<NSView>>) {
        let mut views: Vec<Retained<NSView>> = self.tabs.iter().map(|tab| tab.clone().into_super().into_super()).collect();
        views.extend(page);
        ruycast_native::form_parts::key_loop(&views);
    }
    /// Whether the keyboard is on a tab, where the arrow of attention stays.
    pub fn has_focus(&self, window: &NSWindow) -> bool {
        window.firstResponder().is_some_and(|first| self.tabs.iter().any(|tab| std::ptr::eq(Retained::as_ptr(tab).cast::<NSResponder>(), &*first)))
    }
    /// Why a list is empty and what to do, instead of an empty table.
    pub fn show_empty(&self, owner: &Controller, info: Option<&ruycast_native::library::Info>, searching: bool, window: NSSize) {
        let next = info.map(|info| (ruycast_native::empty_states::library(&info.tab, &info.filter, searching), list_frame(window, "", false)));
        crate::native::show_empty(&self.empty, owner, next, |view| {
            if let Some(parent) = unsafe { self.bar.view.superview() } {
                parent.addSubview_positioned_relativeTo(view, NSWindowOrderingMode::Above, Some(&self.status));
            }
        });
    }
    pub fn empty_button(&self) -> Option<Retained<NSView>> {
        self.empty.borrow().as_ref()?.button().map(|button| button.into_super().into_super().into_super().into_super())
    }
    pub fn bind(&self, owner: &Controller) {
        for button in &self.tabs {
            unsafe {
                button.setTarget(Some(owner));
                button.setAction(Some(sel!(selectLibraryTab:)));
            }
        }
        unsafe {
            self.offer.setTarget(Some(owner));
            self.offer.setAction(Some(sel!(takeHotkey:)));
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
            self.offer.setTarget(None);
            self.offer.setAction(None);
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
        let empty = self.empty.borrow().as_ref().map(|shown| shown.text()).unwrap_or_default();
        empty.into_iter().chain((!message.is_empty()).then_some(message)).chain((!self.offer.isHidden()).then(|| TAKE.to_owned())).collect()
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

/// A view of the list that scrolled away or was reloaded, to show another row.
pub fn reused<T: objc2::Message + objc2::DowncastTarget>(table: &NSTableView, kind: &NSString) -> Option<Retained<T>> {
    unsafe { table.makeViewWithIdentifier_owner(kind, None) }.and_then(|view| view.downcast::<T>().ok())
}
/// What a control of a row is about now. The control itself goes from row to
/// row, so a press keeps the row that it began on.
struct Lease<T> {
    now: RefCell<Option<T>>,
    pressed: RefCell<Option<T>>,
}
impl<T: Clone> Lease<T> {
    fn new() -> Self {
        Self { now: RefCell::new(None), pressed: RefCell::new(None) }
    }
    fn press(&self) {
        *self.pressed.borrow_mut() = self.now.borrow().clone();
    }
    fn release(&self) {
        self.pressed.borrow_mut().take();
    }
    fn get(&self) -> Option<T> {
        self.pressed.borrow().clone().or_else(|| self.now.borrow().clone())
    }
}
#[derive(Clone)]
struct EnabledRow {
    owner: Weak<Controller>,
    target: ruycast_native::actions::Target,
    dismissal: u64,
    enabled: bool,
}
pub struct EnabledState(Lease<EnabledRow>);
define_class!(
    #[unsafe(super=ui::FocusButton)]
    #[thread_kind=MainThreadOnly]
    #[ivars=EnabledState]
    pub(crate) struct EnabledButton;
    impl EnabledButton {
        #[unsafe(method(drawRect:))]
        fn draw(&self,_:NSRect){
            // Ends where the name of its column does.
            let mut bounds=self.bounds();bounds.size.width-=ruycast_native::theme::space::XS/2.;
            ui::draw_switch_in(self,bounds);
        }
        #[unsafe(method(changeEnabled:))]
        fn changed(&self, _: Option<&objc2_foundation::NSObject>) {
            let Some(state)=self.ivars().0.get() else {return;};
            // The click is about the row that was pressed; the switch shows the
            // row it has now, as published, until the owner accepts the write.
            if let Some(now)=self.ivars().0.now.borrow().as_ref() { self.setState(if now.enabled {NSControlStateValueOn}else{NSControlStateValueOff}); }
            if let Some(owner)=state.owner.load() { owner.library_enabled(state.target.clone(),state.dismissal,state.enabled,!state.enabled); }
        }
        #[unsafe(method(mouseDown:))]
        fn pressed(&self, event: &NSEvent) {
            self.press();
            unsafe { let _: () = objc2::msg_send![super(self), mouseDown: event]; }
            self.ivars().0.release();
        }
    }
);
impl EnabledButton {
    pub fn press(&self) {
        self.ivars().0.press();
    }
    pub fn cell(
        table: &NSTableView,
        owner: &Controller,
        target: ruycast_native::actions::Target,
        dismissal: u64,
        enabled: bool,
        title: &str,
        width: f64,
    ) -> Retained<Self> {
        let kind = ns_string!("enabledCell");
        let button = reused(table, kind).unwrap_or_else(|| {
            let button = Self::alloc(owner.mtm()).set_ivars(EnabledState(Lease::new()));
            let button: Retained<Self> =
                unsafe { objc2::msg_send![super(button),initWithFrame:rect(0.,0.,width,size::ROW)] };
            button.setIdentifier(Some(kind));
            button.setButtonType(NSButtonType::Switch);
            button.setFocusRingType(NSFocusRingType::None);
            button.setTitle(&NSString::from_str(""));
            unsafe {
                button.setTarget(Some(&*button));
                button.setAction(Some(sel!(changeEnabled:)));
            }
            button
        });
        *button.ivars().0.now.borrow_mut() = Some(EnabledRow { owner: Weak::new(owner), target, dismissal, enabled });
        button.setFrameSize(NSSize::new(width, size::ROW));
        button.setState(if enabled {
            NSControlStateValueOn
        } else {
            NSControlStateValueOff
        });
        button.setAccessibilityLabel(Some(&NSString::from_str(&format!("Enable {title}"))));
        button
    }
}

#[derive(Clone)]
struct BindingRow {
    owner: Weak<Controller>,
    target: ruycast_native::actions::Target,
    dismissal: u64,
    mode: ruycast_native::actions::Mode,
    set: bool,
}
pub struct BindingState(Lease<BindingRow>);
define_class!(
    #[unsafe(super=ui::FocusButton)]
    #[thread_kind=MainThreadOnly]
    #[ivars=BindingState]
    pub(crate) struct BindingButton;
    impl BindingButton {
        #[unsafe(method(drawRect:))]
        fn draw(&self,_:NSRect){ui::draw_cell_button(self,!self.ivars().0.now.borrow().as_ref().is_some_and(|row|row.set));}
        #[unsafe(method(editBinding:))]
        fn edit(&self,_:Option<&objc2_foundation::NSObject>){let Some(row)=self.ivars().0.get() else {return;};if let Some(owner)=row.owner.load(){owner.library_inline(row.target,row.dismissal,row.mode);}}
        #[unsafe(method(mouseDown:))]
        fn pressed(&self, event: &NSEvent) {
            self.ivars().0.press();
            unsafe { let _: () = objc2::msg_send![super(self), mouseDown: event]; }
            self.ivars().0.release();
        }
    }
);
impl BindingButton {
    #[allow(clippy::too_many_arguments)]
    pub fn cell(
        table: &NSTableView,
        owner: &Controller,
        target: ruycast_native::actions::Target,
        dismissal: u64,
        mode: ruycast_native::actions::Mode,
        value: Option<&str>,
        title: &str,
        width: f64,
    ) -> Retained<Self> {
        let kind = ns_string!("bindingCell");
        let button = reused(table, kind).unwrap_or_else(|| {
            let button = Self::alloc(owner.mtm()).set_ivars(BindingState(Lease::new()));
            let button: Retained<Self> =
                unsafe { objc2::msg_send![super(button),initWithFrame:rect(0.,0.,width,size::ROW)] };
            button.setIdentifier(Some(kind));
            button.setBordered(false);
            button.setFont(Some(&ui::font(Type::Secondary)));
            unsafe {
                button.setTarget(Some(&*button));
                button.setAction(Some(sel!(editBinding:)));
            }
            button
        });
        *button.ivars().0.now.borrow_mut() = Some(BindingRow { owner: Weak::new(owner), target, dismissal, mode, set: value.is_some() });
        button.setFrameSize(NSSize::new(width, size::ROW));
        NSView::setNeedsDisplay(&button, true);
        button.setTitle(&NSString::from_str(value.unwrap_or(if mode == ruycast_native::actions::Mode::Alias { "Add Alias" } else { "Record Hotkey" })));
        button.setAccessibilityLabel(Some(&NSString::from_str(&format!(
            "{} for {}",
            if mode == ruycast_native::actions::Mode::Alias {
                "Aliases"
            } else {
                "Hotkey"
            },
            title
        ))));
        button
    }
}
