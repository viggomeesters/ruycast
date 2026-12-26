//! The actions menu: a search field, groups of actions and their submenus.
//! It only shows what the runtime publishes; the typed text goes back to it.
use crate::native::Controller;
use crate::native_surface::SurfaceData;
use objc2::rc::{Retained, Weak};
use objc2::runtime::{ProtocolObject, Sel};
use objc2::{define_class, msg_send, sel, DefinedClass, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::*;
use objc2_foundation::{ns_string, NSNotification, NSObject, NSObjectProtocol, NSPoint, NSRect, NSSize, NSString};
use ruycast_native::action_menu::{Group, Item, Submenu};
use ruycast_native::components::{self as ui, center, divider, rect, text, Paint, Role, Shape};
use ruycast_native::theme::{radius, size, space, Type};
use std::cell::{Cell, RefCell};

const SEARCH: f64 = size::MENU_ROW + space::S;
const GAP: f64 = space::S + size::HAIRLINE;
/// From the edge of the menu to its rows.
const INSET: f64 = space::XS;

/// The height that shows every item.
pub fn height(items: &[Item]) -> f64 {
    let groups = items.windows(2).filter(|pair| separated(&pair[0], &pair[1])).count();
    SEARCH + size::HAIRLINE + 2. * INSET + items.len().max(1) as f64 * size::MENU_ROW + groups as f64 * GAP
}
/// The height within `room`. A list that is cut off ends halfway a row, so
/// that it is clear that there is more.
fn fitting(items: &[Item], room: f64) -> f64 {
    let all = height(items);
    if all <= room {
        return all;
    }
    (2..=items.len()).rev().map(|count| height(&items[..count]) - size::MENU_ROW / 2.).find(|height| *height <= room).unwrap_or(room)
}
fn separated(above: &Item, below: &Item) -> bool {
    above.group != below.group
}

/// The action and its shortcut in words.
pub fn spoken(item: &Item) -> String {
    let keys = item.shortcut.map(|shortcut| ruycast_native::presentation::shortcut(shortcut).1);
    keys.map_or_else(|| item.title.clone(), |keys| format!("{}, {keys}", item.title))
}

struct RowState {
    title: String,
    keys: String,
    icon: Option<Retained<NSImage>>,
    danger: bool,
    submenu: bool,
    selected: Cell<bool>,
    under_pointer: Cell<bool>,
}
define_class!(
    // SAFETY: a button that only draws itself; no Drop implementation.
    #[unsafe(super = NSButton)]
    #[thread_kind = MainThreadOnly]
    #[ivars = RowState]
    struct MenuRow;
    impl MenuRow {
        #[unsafe(method(acceptsFirstResponder))]
        fn accepts(&self) -> bool { false }
        #[unsafe(method(mouseEntered:))]
        fn entered(&self, _: &NSEvent) { self.point(true); }
        #[unsafe(method(mouseExited:))]
        fn exited(&self, _: &NSEvent) { self.point(false); }
        #[unsafe(method(drawRect:))]
        fn draw(&self, _: NSRect) {
            let state = self.ivars();
            let bounds = self.bounds();
            let fill = if state.selected.get() { Some(Role::Selected) } else { state.under_pointer.get().then_some(Role::Fill) };
            if fill.is_some() {
                ui::paint(bounds, Paint { fill, line: None, radius: radius::CONTROL });
            }
            let tone = if state.danger { Role::Danger } else { Role::Ink };
            let height = bounds.size.height;
            if let Some(icon) = &state.icon {
                draw_icon(icon, space::S, height, if state.danger { Role::Danger } else { Role::Muted });
            }
            let mut right = bounds.size.width - space::S;
            if state.submenu {
                let arrow = ui::styled("›", Type::Heading, Role::Muted);
                let own = arrow.size();
                right -= own.width;
                arrow.drawAtPoint(NSPoint::new(right, ((height - own.height) / 2.).round() - 1.));
                right -= space::S;
            }
            if !state.keys.is_empty() {
                right = ui::draw_key_caps(&state.keys, right, height) - space::S;
            }
            let x = space::S + size::CAP + space::S;
            let title = ui::styled(&state.title, Type::Body, tone);
            let own = title.size().height;
            title.drawWithRect_options(
                rect(x, ((height - own) / 2.).round(), (right - x).max(0.), own),
                NSStringDrawingOptions::UsesLineFragmentOrigin | NSStringDrawingOptions::TruncatesLastVisibleLine,
            );
        }
    }
);
/// Draws an icon in the square that starts at `x`; symbols take the tone.
fn draw_icon(icon: &NSImage, x: f64, height: f64, tone: Role) {
    let own = icon.size();
    let side = if icon.isTemplate() { size::GLYPH } else { size::CAP };
    let scale = (side / own.width.max(1.)).min(side / own.height.max(1.));
    let (w, h) = (own.width * scale, own.height * scale);
    let frame = rect(x + ((size::CAP - w) / 2.).round(), ((height - h) / 2.).round(), w, h);
    let whole = rect(0., 0., 0., 0.);
    if !icon.isTemplate() {
        // SAFETY: no hints are passed.
        unsafe { icon.drawInRect_fromRect_operation_fraction_respectFlipped_hints(frame, whole, NSCompositingOperation::SourceOver, 1., true, None) };
        return;
    }
    let (icon, color) = (objc2::Message::retain(icon), ui::color(tone));
    let tinted = NSImage::imageWithSize_flipped_drawingHandler(
        NSSize::new(w, h),
        false,
        &block2::RcBlock::new(move |bounds: NSRect| -> objc2::runtime::Bool {
            icon.drawInRect(bounds);
            color.set();
            NSRectFillUsingOperation(bounds, NSCompositingOperation::SourceAtop);
            true.into()
        }),
    );
    // SAFETY: no hints are passed.
    unsafe { tinted.drawInRect_fromRect_operation_fraction_respectFlipped_hints(frame, whole, NSCompositingOperation::SourceOver, 1., true, None) };
}
impl MenuRow {
    fn new(main: MainThreadMarker, item: &Item, index: usize, frame: NSRect, hidden: bool) -> Retained<Self> {
        let keys = item.shortcut.map(ruycast_native::presentation::shortcut);
        let state = RowState {
            title: item.title.clone(),
            keys: keys.as_ref().map(|(keys, _)| keys.clone()).unwrap_or_default(),
            icon: crate::native_rows::icon(&item.icon(), hidden),
            danger: item.group == Group::Destructive,
            submenu: item.submenu().is_some(),
            selected: Cell::new(false),
            under_pointer: Cell::new(false),
        };
        let row = Self::alloc(main).set_ivars(state);
        let row: Retained<Self> = unsafe { msg_send![super(row), initWithFrame: frame] };
        row.setBordered(false);
        row.setTag(index as isize);
        row.setTitle(&NSString::from_str(&item.title));
        row.setAccessibilityLabel(Some(&NSString::from_str(&spoken(item))));
        row.setAccessibilityRole(Some(unsafe { NSAccessibilityMenuItemRole }));
        let tracking = unsafe {
            NSTrackingArea::initWithRect_options_owner_userInfo(
                <NSTrackingArea as objc2::AnyThread>::alloc(),
                rect(0., 0., 0., 0.),
                NSTrackingAreaOptions::MouseEnteredAndExited | NSTrackingAreaOptions::ActiveAlways | NSTrackingAreaOptions::InVisibleRect,
                Some(&row),
                None,
            )
        };
        row.addTrackingArea(&tracking);
        row
    }
    fn point(&self, inside: bool) {
        self.ivars().under_pointer.set(inside);
        NSView::setNeedsDisplay(self, true);
    }
    fn select(&self, selected: bool) {
        if self.ivars().selected.replace(selected) != selected {
            self.setAccessibilitySelected(selected);
            NSView::setNeedsDisplay(self, true);
        }
    }
}

define_class!(
    // SAFETY: a delegate without a Drop implementation; main thread only.
    #[unsafe(super = NSObject)]
    #[thread_kind = MainThreadOnly]
    #[ivars = RefCell<Option<Weak<Controller>>>]
    struct Typing;
    unsafe impl NSObjectProtocol for Typing {}
    unsafe impl NSControlTextEditingDelegate for Typing {
        #[unsafe(method(controlTextDidBeginEditing:))]
        fn began(&self, note: &NSNotification) {
            let field = note.object().and_then(|object| object.downcast::<NSTextField>().ok());
            if let Some(text) = field.and_then(|field| field.currentEditor()).and_then(|editor| editor.downcast::<NSTextView>().ok()) {
                text.setAllowsUndo(true);
            }
        }
        #[unsafe(method(controlTextDidChange:))]
        fn changed(&self, note: &NSNotification) {
            let Some(field) = note.object().and_then(|object| object.downcast::<NSTextField>().ok()) else { return };
            // Half-composed text is not a search yet.
            let editor = field.currentEditor().and_then(|editor| editor.downcast::<NSTextView>().ok());
            if editor.is_some_and(|text| unsafe { msg_send![&*text, hasMarkedText] }) { return; }
            if let Some(owner) = self.owner() { owner.menu_typed(&field.stringValue().to_string()); }
        }
        #[unsafe(method(control:textView:doCommandBySelector:))]
        fn command(&self, _: &NSControl, text: &NSTextView, selector: Sel) -> bool {
            self.handle(text, selector)
        }
    }
    unsafe impl NSTextFieldDelegate for Typing {}
);
/// Text keeps its own keys: only an empty field goes back, and only from the
/// end of the text does the cursor step into a submenu.
fn steps(text: &NSTextView, selector: Sel) -> bool {
    let (length, chosen) = (text.string().length(), text.selectedRange());
    if selector == sel!(deleteBackward:) || selector == sel!(moveLeft:) {
        length == 0
    } else {
        selector != sel!(moveRight:) || (chosen.length == 0 && chosen.location == length)
    }
}
impl Typing {
    fn handle(&self, text: &NSTextView, selector: Sel) -> bool {
        let marked: bool = unsafe { msg_send![text, hasMarkedText] };
        !marked && steps(text, selector) && self.owner().is_some_and(|owner| owner.menu_key(&selector.name().to_string_lossy()))
    }
    fn owner(&self) -> Option<Retained<Controller>> {
        self.ivars().borrow().as_ref().and_then(Weak::load)
    }
}

pub struct Menu {
    pub view: Retained<Shape>,
    pub search: Retained<NSTextField>,
    typing: Retained<Typing>,
    line: Retained<Shape>,
    scroll: Retained<NSScrollView>,
    list: Retained<Shape>,
    rows: RefCell<Vec<Retained<MenuRow>>>,
    note: Retained<NSTextField>,
    shown: RefCell<Option<(u64, Vec<Item>)>>,
    page: Cell<Option<(u64, Option<Submenu>)>>,
    /// How tall this page is without a search.
    tallest: Cell<f64>,
    /// Something was typed in this list; ⌘Z is about that text first.
    pub typed: Cell<bool>,
}
impl Menu {
    pub fn new(main: MainThreadMarker) -> Self {
        let view = Shape::new(
            main,
            rect(0., 0., size::MENU_WIDTH, SEARCH),
            Paint { fill: Some(Role::Raised), line: Some(Role::Line), radius: radius::MENU },
        );
        view.setHidden(true);
        view.setIdentifier(Some(ns_string!("actions-menu")));
        view.setAccessibilityElement(true);
        view.setAccessibilityRole(Some(unsafe { NSAccessibilityMenuRole }));
        view.setWantsLayer(true);
        let shadow = NSShadow::new();
        shadow.setShadowBlurRadius(space::XL);
        shadow.setShadowOffset(NSSize::new(0., -space::S));
        shadow.setShadowColor(Some(&NSColor::blackColor().colorWithAlphaComponent(0.35)));
        view.setShadow(Some(&shadow));
        let search = NSTextField::textFieldWithString(ns_string!(""), main);
        search.setBezeled(false);
        search.setBordered(false);
        search.setDrawsBackground(false);
        search.setFocusRingType(NSFocusRingType::None);
        search.setFont(Some(&ui::font(Type::Body)));
        search.setTextColor(Some(&ui::color(Role::Ink)));
        search.setUsesSingleLineMode(true);
        if let Some(cell) = search.cell() {
            cell.setScrollable(true);
        }
        search.setFrame(rect(space::M - 2., 0., size::MENU_WIDTH - 2. * space::M + 4., Type::Body.line()));
        center(&search, space::M - 2., SEARCH);
        // The text stays centered; the space below it is easier to click.
        search.setFrameSize(NSSize::new(size::MENU_WIDTH - 2. * space::M + 4., Type::Body.line() + space::S));
        let typing = Typing::alloc(main).set_ivars(RefCell::new(None));
        let typing: Retained<Typing> = unsafe { msg_send![super(typing), init] };
        unsafe { search.setDelegate(Some(ProtocolObject::from_ref(&*typing))) };
        view.addSubview(&search);
        let line = divider(main, 0., SEARCH, size::MENU_WIDTH);
        view.addSubview(&line);
        let list = Shape::group(main, rect(0., 0., size::MENU_WIDTH - 2. * INSET, 0.));
        let scroll = NSScrollView::new(main);
        scroll.setDrawsBackground(false);
        scroll.setHasVerticalScroller(true);
        scroll.setAutohidesScrollers(true);
        scroll.setScrollerStyle(NSScrollerStyle::Overlay);
        scroll.setBorderType(NSBorderType::NoBorder);
        scroll.setDocumentView(Some(&list));
        view.addSubview(&scroll);
        let note = text(main, "", Type::Body, Role::Muted);
        view.addSubview(&note);
        Self { view, search, typing, line, scroll, list, rows: RefCell::new(vec![]), note, shown: RefCell::new(None), page: Cell::new(None), tallest: Cell::new(0.), typed: Cell::new(false) }
    }
    pub fn bind(&self, owner: &Controller) {
        *self.typing.ivars().borrow_mut() = Some(Weak::new(owner));
    }
    pub fn cleanup(&self) {
        self.typing.ivars().borrow_mut().take();
        unsafe { self.search.setDelegate(None) };
        self.clear();
    }
    fn clear(&self) {
        self.shown.borrow_mut().take();
        for row in self.rows.borrow_mut().drain(..) {
            unsafe {
                row.setTarget(None);
                row.setAction(None);
            }
        }
        // The lines between the groups go with the rows.
        for child in self.list.subviews().iter() {
            child.removeFromSuperview();
        }
    }
    pub fn close(&self) {
        self.view.setHidden(true);
        self.page.set(None);
        self.search.setStringValue(ns_string!(""));
        self.clear();
    }
    pub fn buttons(&self) -> Vec<Retained<NSButton>> {
        self.rows.borrow().iter().map(|row| row.clone().into_super()).collect()
    }
    #[cfg(feature = "test-tools")]
    pub fn keys(&self) -> Vec<String> {
        self.rows.borrow().iter().map(|row| row.ivars().keys.clone()).collect()
    }
    /// Whether this row belongs to the open menu, not to an earlier one.
    pub fn current(&self, sender: &NSButton) -> bool {
        !self.view.isHidden() && self.rows.borrow().iter().any(|row| std::ptr::eq::<NSButton>(&***row, sender))
    }
    /// Whether ⌘Z belongs to the text in the search field.
    pub fn undoes_typing(&self) -> bool {
        let text = self.search.currentEditor().and_then(|editor| editor.downcast::<NSTextView>().ok());
        self.typed.get() && text.and_then(|text| text.undoManager()).is_some_and(|manager| manager.canUndo())
    }
    /// Whether this key is for the menu, not for the typed text.
    pub fn steps(&self, selector: Sel) -> bool {
        self.search.currentEditor().and_then(|editor| editor.downcast::<NSTextView>().ok()).is_some_and(|text| steps(&text, selector))
    }
    pub fn focused(&self) -> bool {
        self.search.currentEditor().is_some()
    }
    /// The title above the rows, and the reason why there are none.
    pub fn labels(&self) -> Vec<String> {
        let hint = self.search.placeholderString().map(|hint| hint.to_string()).unwrap_or_default();
        [hint, self.note.stringValue().to_string()].into_iter().filter(|text| !text.is_empty()).collect()
    }
    /// `bottom` is where the menu starts; `room` is how tall it may be.
    pub fn apply(&self, owner: &Controller, data: &SurfaceData, bottom: f64, room: f64) {
        self.view.setHidden(false);
        let page = Some((data.menu_token, data.menu.submenu));
        if self.page.replace(page) != page {
            self.tallest.set(0.);
            self.typed.set(false);
            self.search.setStringValue(ns_string!(""));
            let hint = data.menu.submenu.map_or("Search actions…".into(), |menu| format!("{}…", menu.title()));
            self.search.setPlaceholderString(Some(&NSString::from_str(&hint)));
            self.search.setAccessibilityLabel(Some(&NSString::from_str(&hint)));
        }
        // The title can change while the menu is open, when its text is masked.
        let name = if data.title.is_empty() { "Actions".into() } else { format!("Actions for {}", data.title) };
        self.view.setAccessibilityLabel(Some(&NSString::from_str(&name)));
        let same = self.shown.borrow().as_ref().is_some_and(|(token, items)| *token == data.menu_token && *items == data.menu.items);
        if !same {
            self.fill(owner, data);
        }
        self.place(data, bottom, room);
        self.note.setStringValue(&NSString::from_str(data.menu.note));
        self.scroll.setHidden(data.menu.items.is_empty());
        self.note.sizeToFit();
        self.note.setFrameOrigin(NSPoint::new(space::M, SEARCH + size::HAIRLINE + INSET + ((size::MENU_ROW - self.note.frame().size.height) / 2.).round()));
        for (index, row) in self.rows.borrow().iter().enumerate() {
            let selected = Some(index) == data.menu.selected;
            row.select(selected);
            if selected {
                // The line above a group stays in view with its first row.
                let mut frame = row.frame();
                frame.origin.y -= INSET;
                frame.size.height += 2. * INSET;
                self.list.scrollRectToVisible(frame);
            }
        }
    }
    fn fill(&self, owner: &Controller, data: &SurfaceData) {
        self.clear();
        let main = self.view.mtm();
        let width = size::MENU_WIDTH - 2. * INSET;
        let mut y = 0.;
        let mut above: Option<&Item> = None;
        for (index, item) in data.menu.items.iter().enumerate() {
            if above.is_some_and(|above| separated(above, item)) {
                self.list.addSubview(&divider(main, space::S, y + space::XS, width - 2. * space::S));
                y += GAP;
            }
            let row = MenuRow::new(main, item, index, rect(0., y, width, size::MENU_ROW), data.allow_hidden);
            unsafe {
                row.setTarget(Some(owner));
                row.setAction(Some(sel!(chooseAction:)));
            }
            self.list.addSubview(&row);
            self.rows.borrow_mut().push(row);
            y += size::MENU_ROW;
            above = Some(item);
        }
        self.list.setFrameSize(NSSize::new(width, y));
        *self.shown.borrow_mut() = Some((data.menu_token, data.menu.items.clone()));
    }
    fn place(&self, data: &SurfaceData, bottom: f64, room: f64) {
        let Some(parent) = (unsafe { self.view.superview() }) else { return };
        let window = parent.bounds().size;
        let height = fitting(&data.menu.items, room);
        // The search field stays where it is while the list below it shrinks.
        self.tallest.set(self.tallest.get().max(height).min(room));
        let bottom = bottom + self.tallest.get() - height;
        self.view.setFrame(rect(window.width - size::MENU_WIDTH - space::S, bottom, size::MENU_WIDTH, height));
        self.line.setFrame(rect(0., SEARCH, size::MENU_WIDTH, size::HAIRLINE));
        let top = SEARCH + size::HAIRLINE + INSET;
        self.scroll.setFrame(rect(INSET, top, size::MENU_WIDTH - 2. * INSET, (height - top - INSET).max(0.)));
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use ruycast_native::action_menu::{available_actions, Context};
    #[test]
    fn the_menu_is_as_tall_as_its_rows_and_groups() {
        let command = serde_json::from_value(serde_json::json!({"id":"own","title":"Own","kind":"url","target":"https://example.test/","aliases":[]})).unwrap();
        let items = available_actions(&Context::launcher(Some(&command), true));
        let one = height(&items[..1]);
        assert_eq!(height(&[]), one, "an empty menu keeps room for its message");
        assert_eq!(height(&items[..2]) - one, size::MENU_ROW + GAP, "a new group has a line above it");
        assert!(height(&items) > one + (items.len() - 1) as f64 * size::MENU_ROW);
        let all = height(&items);
        assert_eq!(fitting(&items, all), all);
        for room in [all - 1., all - size::MENU_ROW - GAP, all / 2.] {
            let cut = fitting(&items, room);
            assert!(cut <= room && (1..=items.len()).any(|count| height(&items[..count]) - size::MENU_ROW / 2. == cut), "{room}: {cut}");
        }
    }
}
