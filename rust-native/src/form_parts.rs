//! The parts of a form: fields and text boxes that come into view with the
//! keyboard focus, choices, notes, rows of a choice list and the bar at the
//! bottom. `form_rules` holds the distances, `components` the drawing.
use crate::components::{
    center, color, divider, draw_image, draw_selection, draw_switch, dress_field, focus_ring, focused, font, paint, redraw, styled, symbol, text, Emphasis,
    FocusButton, Paint, PushButton, Role, Shape,
};
pub use crate::components::rect;
use crate::form_rules::INK;
use crate::theme::{radius, size, space, Type};
use objc2::rc::Retained;
use objc2::{define_class, msg_send, DefinedClass, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::*;
use objc2_foundation::{NSPoint, NSRect, NSSize, NSString};
use std::cell::Cell;
#[cfg(feature = "test-tools")]
thread_local! {
    /// What VoiceOver was asked to say last.
    pub static ANNOUNCED: std::cell::RefCell<String> = const { std::cell::RefCell::new(String::new()) };
}
/// Lets VoiceOver say at once what changed on the screen of `view`.
pub fn announce(view: &NSView, message: &str) {
    #[cfg(feature = "test-tools")]
    ANNOUNCED.with(|last| *last.borrow_mut() = message.to_owned());
    let Some(window) = view.window() else { return };
    let (text, urgent) = (NSString::from_str(message), objc2_foundation::NSNumber::new_isize(NSAccessibilityPriorityLevel::High.0));
    // SAFETY: AppKit's constant names, with values of the types they ask for.
    unsafe {
        let details = objc2_foundation::NSDictionary::from_slices(
            &[NSAccessibilityAnnouncementKey, NSAccessibilityPriorityKey],
            &[&*text as &objc2::runtime::AnyObject, &*urgent as &objc2::runtime::AnyObject],
        );
        NSAccessibilityPostNotificationWithUserInfo(&window, NSAccessibilityAnnouncementRequestedNotification, Some(&details));
    }
}
/// What stands in a field that has to get a value first.
pub const MISSING: &str = "Enter a value";
/// Marks an empty field in words and color, for the eye and for VoiceOver.
pub fn mark_missing(field: &NSTextField, missing: bool) {
    let hint = if missing { styled(MISSING, Type::Body, Role::Danger) } else { styled("", Type::Body, Role::Muted) };
    field.setPlaceholderAttributedString(Some(&hint));
    field.setAccessibilityHelp(missing.then(|| NSString::from_str(&format!("{MISSING}."))).as_deref());
}

/// Shows a control with some air around it, wherever its page is scrolled.
pub fn bring_into_view(view: &NSView) {
    let bounds = view.bounds();
    view.scrollRectToVisible(rect(bounds.origin.x, bounds.origin.y - space::L, bounds.size.width, bounds.size.height + 2. * space::L));
}

// Fields ---------------------------------------------------------------------

define_class!(
    // SAFETY: only follows the focus; no Drop implementation.
    #[unsafe(super = NSTextField)]
    #[thread_kind = MainThreadOnly]
    #[ivars = Cell<Option<objc2_foundation::NSRange>>]
    pub struct FormField;
    impl FormField {
        // The shared editor forgets the cursor of the field that it leaves.
        #[unsafe(method(textDidEndEditing:))]
        fn ended(&self, note: &objc2_foundation::NSNotification) {
            self.ivars().set(self.currentEditor().map(|editor| editor.selectedRange()));
            unsafe { let _: () = msg_send![super(self), textDidEndEditing: note]; }
        }
        #[unsafe(method(becomeFirstResponder))]
        fn become_first(&self) -> bool { bring_into_view(self); unsafe { msg_send![super(self), becomeFirstResponder] } }
    }
);
/// A one-line field in the shared look. `example` shows while it is empty.
pub fn field(main: MainThreadMarker, title: &str, value: &str, example: Option<&str>) -> Retained<NSTextField> {
    let field = FormField::alloc(main).set_ivars(Cell::new(None));
    let field: Retained<FormField> = unsafe { msg_send![super(field), initWithFrame: rect(0., 0., size::FORM_WIDTH, size::CONTROL)] };
    field.setStringValue(&NSString::from_str(value));
    field.setPlaceholderString(example.map(NSString::from_str).as_deref());
    dress_field(main, &field);
    field.setAccessibilityLabel(Some(&NSString::from_str(title)));
    field.into_super()
}
impl FormField {
    /// Where the cursor was, or what was selected, when the field was left.
    pub fn last_selection(&self) -> Option<objc2_foundation::NSRange> {
        self.ivars().get()
    }
}
/// Puts the name of a field at `left`, on the line that starts at `y`.
pub fn place_label(label: &NSTextField, left: f64, y: f64, room: f64) {
    let own = label.sizeThatFits(NSSize::new(10_000., 100.));
    label.setFrame(rect(left - INK, y + ((size::CONTROL - own.height) / 2.).floor(), own.width.ceil().min(room), own.height));
}
/// A scroll view for a page that runs to the edges of its window.
pub fn dress_scroll(scroll: &NSScrollView) {
    scroll.setHasVerticalScroller(true);
    scroll.setAutohidesScrollers(true);
    // Over the page: a bar beside it would move everything.
    scroll.setScrollerStyle(NSScrollerStyle::Overlay);
    scroll.setDrawsBackground(false);
    scroll.setBorderType(NSBorderType::NoBorder);
}
/// The name beside or above a field.
pub fn label(main: MainThreadMarker, title: &str) -> Retained<NSTextField> {
    let label = text(main, title, Type::Body, Role::Muted);
    // Its text says it; the field itself carries the name.
    label.setAccessibilityLabel(None);
    label
}
/// A line below a field: a hint, or in red what is wrong and how to repair it.
/// It takes as many lines as it needs.
pub fn note(main: MainThreadMarker) -> Retained<NSTextField> {
    let note = NSTextField::wrappingLabelWithString(&NSString::from_str(""), main);
    note.setFont(Some(&font(Type::Secondary)));
    note.setSelectable(false);
    note
}
pub fn write_note(note: &NSTextField, value: &str, role: Role) {
    if note.stringValue().to_string() != value {
        note.setStringValue(&NSString::from_str(value));
        note.setAccessibilityLabel(Some(&NSString::from_str(value)));
    }
    note.setTextColor(Some(&color(role)));
}
/// The height of a wrapping label at this width.
pub fn note_height(note: &NSTextField, width: f64) -> f64 {
    note.setPreferredMaxLayoutWidth(width);
    // The cell insets its text by two points on each side when it draws.
    note.sizeThatFits(NSSize::new((width - 4.).max(1.), 10_000.)).height.ceil()
}

define_class!(
    // SAFETY: a scroll view that draws its own ground; no Drop implementation.
    #[unsafe(super = NSScrollView)]
    #[thread_kind = MainThreadOnly]
    #[ivars = ()]
    pub struct Area;
    impl Area {
        #[unsafe(method(drawRect:))]
        fn draw(&self, _: NSRect) {
            paint(self.bounds(), Paint { fill: Some(Role::Fill), line: Some(Role::Line), radius: radius::CONTROL });
            if self.documentView().is_some_and(|view| focused(&view)) {
                focus_ring(self.bounds(), radius::CONTROL);
            }
        }
    }
);
/// The ground of a box for text over several lines.
pub fn area(main: MainThreadMarker, frame: NSRect) -> Retained<NSScrollView> {
    let area = Area::alloc(main).set_ivars(());
    let area: Retained<Area> = unsafe { msg_send![super(area), initWithFrame: frame] };
    dress_scroll(&area);
    area.setFocusRingType(NSFocusRingType::None);
    area.into_super()
}
pub fn dress_text(text: &NSTextView, role: Type) {
    text.setFont(Some(&font(role)));
    text.setTextColor(Some(&color(Role::Ink)));
    text.setInsertionPointColor(Some(&color(Role::Accent)));
    text.setDrawsBackground(false);
    // The text container already keeps five points on each side.
    text.setTextContainerInset(NSSize::new(space::XS, space::S - 1.));
}
/// Call when a text view gets or loses the keyboard.
pub fn text_focus_changed(text: &NSTextView, gained: bool) {
    if let Some(area) = text.enclosingScrollView() {
        redraw(&area);
        if gained {
            bring_into_view(&area);
        }
    }
}

// Controls -------------------------------------------------------------------

define_class!(
    // SAFETY: a button that only draws itself; no Drop implementation.
    /// On or off, as wide as its switch. Its title is for VoiceOver.
    #[unsafe(super = FocusButton)]
    #[thread_kind = MainThreadOnly]
    #[ivars = ()]
    pub struct Toggle;
    impl Toggle {
        #[unsafe(method(drawRect:))]
        fn draw(&self, _: NSRect) { draw_switch(self); }
    }
);
pub fn toggle(main: MainThreadMarker, title: &str) -> Retained<NSButton> {
    let button = Toggle::alloc(main).set_ivars(());
    let button: Retained<Toggle> = unsafe { msg_send![super(button), initWithFrame: rect(0., 0., size::SWITCH, size::CONTROL)] };
    button.setButtonType(NSButtonType::Switch);
    button.setFocusRingType(NSFocusRingType::None);
    button.setTitle(&NSString::from_str(title));
    button.setAccessibilityLabel(Some(&NSString::from_str(title)));
    button.into_super().into_super()
}
define_class!(
    // SAFETY: a button that only draws itself; no Drop implementation.
    /// A symbol that acts, without a shape until it is pressed or focused.
    #[unsafe(super = FocusButton)]
    #[thread_kind = MainThreadOnly]
    #[ivars = Cell<&'static str>]
    pub struct SymbolButton;
    impl SymbolButton {
        #[unsafe(method(drawRect:))]
        fn draw(&self, _: NSRect) {
            let bounds = self.bounds();
            if self.isHighlighted() {
                paint(bounds, Paint { fill: Some(Role::Fill), line: None, radius: radius::CONTROL });
            }
            let tone = if self.isEnabled() { Role::Ink } else { Role::Muted };
            if let Some(image) = symbol(self.ivars().get(), Type::Heading.size(), tone) {
                let own = image.size();
                draw_image(&image, rect(((bounds.size.width - own.width) / 2.).round(), ((bounds.size.height - own.height) / 2.).round(), own.width, own.height));
            }
            if focused(self) {
                focus_ring(bounds, radius::CONTROL);
            }
        }
    }
);
pub fn symbol_button(main: MainThreadMarker, symbol: &'static str, title: &str) -> Retained<NSButton> {
    let button = SymbolButton::alloc(main).set_ivars(Cell::new(symbol));
    let button: Retained<SymbolButton> = unsafe { msg_send![super(button), initWithFrame: rect(0., 0., size::CONTROL, size::CONTROL)] };
    button.setBordered(false);
    button.setFocusRingType(NSFocusRingType::None);
    button.setTitle(&NSString::from_str(""));
    button.setAccessibilityLabel(Some(&NSString::from_str(title)));
    button.setToolTip(Some(&NSString::from_str(title)));
    button.into_super().into_super()
}
/// Draws a button that opens a choice list: the chosen value, with its icon.
pub fn draw_choice(button: &NSButton, icon: Option<&NSImage>) {
    let bounds = button.bounds();
    let tone = if button.isEnabled() { Role::Ink } else { Role::Muted };
    let pressed = button.isHighlighted() || button.isAccessibilityExpanded();
    paint(bounds, Paint { fill: Some(if pressed { Role::Selected } else { Role::Fill }), line: None, radius: radius::CONTROL });
    let middle = |height: f64| ((bounds.size.height - height) / 2.).round();
    let mut right = bounds.size.width - space::S;
    if let Some(arrow) = symbol("chevron.up.chevron.down", Type::Caption.size(), Role::Muted) {
        let own = arrow.size();
        right -= own.width;
        draw_image(&arrow, rect(right, middle(own.height), own.width, own.height));
    }
    let mut x = space::S;
    if let Some(icon) = icon {
        // A symbol takes the tone of the text; an app icon has its own colors.
        let tinted = icon.isTemplate().then(|| icon.imageWithSymbolConfiguration(&NSImageSymbolConfiguration::configurationWithHierarchicalColor(&color(Role::Muted)))).flatten();
        draw_image(tinted.as_deref().unwrap_or(icon), rect(x, middle(size::CAP), size::CAP, size::CAP));
        x += size::CAP + space::S;
    }
    let title = button.title().to_string();
    // A tint asks for a choice that is missing.
    let missing = button.contentTintColor().is_some();
    let title = match (title.is_empty(), missing) {
        (true, false) => styled("Choose…", Type::Body, Role::Muted),
        (true, true) => styled("Choose a value", Type::Body, Role::Danger),
        _ => styled(&title, Type::Body, tone),
    };
    let height = title.size().height;
    title.drawWithRect_options(
        rect(x, middle(height), (right - x - space::XS).max(0.), height),
        NSStringDrawingOptions::UsesLineFragmentOrigin | NSStringDrawingOptions::TruncatesLastVisibleLine,
    );
    if focused(button) {
        focus_ring(bounds, radius::CONTROL);
    }
}
/// Draws the line that folds a part of a form open and shut.
pub fn draw_fold(button: &NSButton) {
    let bounds = button.bounds();
    let open = button.state() == NSControlStateValueOn;
    if button.isHighlighted() {
        paint(bounds, Paint { fill: Some(Role::Fill), line: None, radius: radius::CONTROL });
    }
    let middle = |height: f64| ((bounds.size.height - height) / 2.).round();
    if let Some(arrow) = symbol(if open { "chevron.down" } else { "chevron.right" }, Type::Caption.size(), Role::Muted) {
        let own = arrow.size();
        draw_image(&arrow, rect(space::S + ((size::GLYPH - own.width) / 2.).round(), middle(own.height), own.width, own.height));
    }
    let title = styled(&button.title().to_string(), Type::Heading, Role::Ink);
    title.drawAtPoint(NSPoint::new(2. * space::S + size::GLYPH, middle(title.size().height)));
    if focused(button) {
        focus_ring(bounds, radius::CONTROL);
    }
}
/// The width at which `draw_fold` shows its whole title.
pub fn fold_width(title: &str) -> f64 {
    (3. * space::S + size::GLYPH + styled(title, Type::Heading, Role::Ink).size().width).ceil()
}

// Choice lists ---------------------------------------------------------------

define_class!(
    // SAFETY: a row that only draws its selection; no Drop implementation.
    /// The ground of one choice, for any table in a menu.
    #[unsafe(super = NSTableRowView)]
    #[thread_kind = MainThreadOnly]
    #[ivars = ()]
    pub struct OptionRow;
    impl OptionRow {
        #[unsafe(method(drawSelectionInRect:))]
        fn draw_selection(&self, _: NSRect) { draw_selection(self.bounds()); }
        #[unsafe(method(interiorBackgroundStyle))]
        fn background_style(&self) -> NSBackgroundStyle { NSBackgroundStyle::Normal }
    }
);
pub fn option_row(main: MainThreadMarker) -> Retained<OptionRow> {
    let row = OptionRow::alloc(main).set_ivars(());
    unsafe { msg_send![super(row), initWithFrame: rect(0., 0., size::MENU_WIDTH, size::MENU_ROW)] }
}
/// One choice: its icon when choices have icons, and its name.
pub fn option_cell(main: MainThreadMarker, title: &str, icon: Option<&NSImage>, icons: bool, width: f64) -> Retained<Shape> {
    let cell = Shape::group(main, rect(0., 0., width, size::MENU_ROW));
    let mut x = space::S;
    if icons {
        if let Some(icon) = icon {
            let view = NSImageView::imageViewWithImage(icon, main);
            view.setImageScaling(NSImageScaling::ScaleProportionallyUpOrDown);
            view.setContentTintColor(Some(&color(Role::Muted)));
            view.setAccessibilityElement(false);
            let side = if icon.isTemplate() { size::GLYPH } else { size::CAP };
            view.setFrameSize(NSSize::new(side, side));
            center(&view, x + (size::CAP - side) / 2., size::MENU_ROW);
            cell.addSubview(&view);
        }
        x += size::CAP + space::S;
    }
    let name = text(main, title, Type::Body, Role::Ink);
    let own = name.frame().size;
    let room = (width - x - space::S).max(1.);
    name.setFrameSize(NSSize::new(own.width.ceil().min(room), own.height));
    if own.width > room {
        name.setToolTip(Some(&NSString::from_str(title)));
    }
    center(&name, x, size::MENU_ROW);
    cell.addSubview(&name);
    cell.setAccessibilityLabel(Some(&NSString::from_str(title)));
    cell
}

// The bar --------------------------------------------------------------------

/// The one bar at the bottom of a form: what happened on the left, Cancel and
/// the primary button on the right.
pub struct FormBar {
    pub view: Retained<Shape>,
    pub cancel: Retained<PushButton>,
    pub primary: Retained<PushButton>,
    line: Retained<Shape>,
}
impl FormBar {
    pub fn new(main: MainThreadMarker, width: f64) -> Self {
        let view = Shape::group(main, rect(0., 0., width, size::ACTION_BAR));
        let line = divider(main, 0., 0., width);
        let cancel = PushButton::new(main, "Cancel", "esc", Emphasis::Quiet);
        let primary = PushButton::new(main, "Save", "⌘↵", Emphasis::Primary);
        for child in [&*line as &NSView, &cancel, &primary] {
            view.addSubview(child);
        }
        let bar = Self { view, cancel, primary, line };
        bar.layout(width, size::ACTION_BAR);
        bar
    }
    fn buttons(&self, width: f64) -> [Option<(f64, f64)>; 2] {
        let mut right = width - space::GUTTER;
        [&self.primary, &self.cancel].map(|button| {
            (!button.isHidden()).then(|| {
                let own = button.fitting_width();
                right -= own;
                let x = right;
                right -= space::S;
                (x, own)
            })
        })
    }
    /// How wide a message can be beside the buttons.
    pub fn room(&self, width: f64) -> f64 {
        let first = self.buttons(width).into_iter().flatten().map(|(x, _)| x).fold(width - space::GUTTER, f64::min);
        (first - space::GUTTER - space::M).max(1.)
    }
    /// Tall enough for all of a message.
    pub fn height(&self, message: &str, width: f64) -> f64 {
        if message.is_empty() { size::ACTION_BAR } else { crate::components::message_height(message, self.room(width)) }
    }
    pub fn layout(&self, width: f64, height: f64) {
        self.view.setFrameSize(NSSize::new(width, height));
        self.line.setFrame(rect(0., 0., width, size::HAIRLINE));
        for (button, place) in [&self.primary, &self.cancel].into_iter().zip(self.buttons(width)) {
            if let Some((x, own)) = place {
                button.setFrameSize(NSSize::new(own, size::CONTROL));
                center(button, x, height);
            }
        }
    }
    /// Where a message belongs in a bar at the bottom left of its window; the
    /// same in a flipped view.
    pub fn message_frame(&self, message: &NSTextField, width: f64) -> NSRect {
        let bar = self.view.frame().size.height;
        let room = self.room(width);
        let own = note_height(message, room).min(bar);
        rect(space::GUTTER, ((bar - own) / 2.).round(), room, own)
    }
}
/// Every control in turn, and from the last one to the first.
pub fn key_loop(views: &[Retained<NSView>]) {
    for (index, view) in views.iter().enumerate() {
        // SAFETY: a view keeps no strong reference to the next one, and AppKit
        // clears the link when that view goes away.
        unsafe { view.setNextKeyView(Some(&views[(index + 1) % views.len()])) };
    }
}
