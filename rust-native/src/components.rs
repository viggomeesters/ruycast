//! The building blocks of every screen, drawn only from `theme`. Colors follow
//! the appearance by themselves: light, dark, graphite and Increase Contrast.
//! Main thread only, as all of AppKit.
use crate::theme::{radius, size, space, Colors, Look, Rgba, Type, GLASS};
use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{define_class, msg_send, sel, AnyThread, DefinedClass, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::*;
use objc2_foundation::{
    NSAttributedString, NSDictionary, NSObjectProtocol, NSPoint, NSRect, NSSize, NSString,
};
use std::cell::{Cell, RefCell};
use std::ptr::NonNull;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};

pub fn rect(x: f64, y: f64, w: f64, h: f64) -> NSRect {
    NSRect::new(NSPoint::new(x, y), NSSize::new(w, h))
}

// Color ----------------------------------------------------------------------

static GRAPHITE: AtomicBool = AtomicBool::new(false);
/// Draws evidence as with Increase Contrast; the setting itself is the
/// user's.
#[cfg(any(test, feature = "test-tools"))]
pub static MORE_CONTRAST: AtomicBool = AtomicBool::new(false);
/// Graphite is a Ruycast theme on top of the dark appearance. The caller
/// redraws its windows afterwards.
pub fn set_graphite(on: bool) {
    GRAPHITE.store(on, Ordering::Relaxed);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Window,
    Raised,
    Ink,
    Muted,
    Cap,
    Fill,
    Selected,
    Line,
    Quiet,
    Accent,
    OnAccent,
    Success,
    Danger,
}
impl Role {
    fn of(self, c: &Colors) -> Rgba {
        match self {
            Self::Window => c.window,
            Self::Raised => c.raised,
            Self::Ink => c.ink,
            Self::Muted => c.muted,
            Self::Cap => c.cap,
            Self::Fill => c.fill,
            Self::Selected => c.selected,
            Self::Line => c.line,
            Self::Quiet => c.quiet,
            Self::Accent => c.accent,
            Self::OnAccent => c.on_accent,
            Self::Success => c.success,
            Self::Danger => c.danger,
        }
    }
}
/// Whether the viewer asked macOS to increase contrast.
pub fn more_contrast() -> bool {
    #[cfg(any(test, feature = "test-tools"))]
    let asked = MORE_CONTRAST.load(Ordering::Relaxed);
    #[cfg(not(any(test, feature = "test-tools")))]
    let asked = false;
    asked || NSWorkspace::sharedWorkspace().accessibilityDisplayShouldIncreaseContrast()
}
fn look(appearance: &NSAppearance) -> Look {
    let name = appearance.name().to_string().to_lowercase();
    let workspace = NSWorkspace::sharedWorkspace();
    Look {
        dark: name.contains("dark"),
        graphite: GRAPHITE.load(Ordering::Relaxed),
        more_contrast: more_contrast(),
        less_transparency: workspace.accessibilityDisplayShouldReduceTransparency(),
    }
}
fn solid(c: Rgba) -> Retained<NSColor> {
    NSColor::colorWithSRGBRed_green_blue_alpha(c.0, c.1, c.2, c.3)
}
/// A color that AppKit resolves again whenever the appearance changes.
pub fn color(role: Role) -> Retained<NSColor> {
    let provider = RcBlock::new(move |appearance: NonNull<NSAppearance>| -> NonNull<NSColor> {
        // SAFETY: AppKit passes a live appearance for the duration of the call.
        let colors = Colors::new(look(unsafe { appearance.as_ref() }));
        let color = solid(role.of(&colors));
        // SAFETY: the block returns an autoreleased object, as its caller expects.
        unsafe { NonNull::new_unchecked(Retained::autorelease_ptr(color)) }
    });
    // SAFETY: the provider always returns a valid color.
    unsafe { NSColor::colorWithName_dynamicProvider(None, &provider) }
}
pub fn font(role: Type) -> Retained<NSFont> {
    // SAFETY: AppKit's constant font weights.
    let weight = unsafe { if role.strong() { NSFontWeightSemibold } else { NSFontWeightRegular } };
    match role {
        Type::Mono => NSFont::monospacedSystemFontOfSize_weight(role.size(), weight),
        Type::Figure => NSFont::monospacedDigitSystemFontOfSize_weight(role.size(), weight),
        _ => NSFont::systemFontOfSize_weight(role.size(), weight),
    }
}

/// `NSControl` hides the settable property of `NSView` behind an old method.
pub fn redraw(view: &NSView) {
    view.setNeedsDisplay(true);
}

// Shapes and text ------------------------------------------------------------

#[derive(Clone, Copy)]
pub struct Paint {
    pub fill: Option<Role>,
    pub line: Option<Role>,
    pub radius: f64,
}
define_class!(
    // SAFETY: a drawing-only view without a Drop implementation.
    #[unsafe(super = NSView)]
    #[thread_kind = MainThreadOnly]
    #[ivars = Cell<Paint>]
    pub struct Shape;
    impl Shape {
        #[unsafe(method(isFlipped))]
        fn flipped(&self) -> bool { true }
        #[unsafe(method(drawRect:))]
        fn draw(&self, _: NSRect) { paint(self.bounds(), self.ivars().get()); }
    }
);
/// Draws a rounded shape in the current view.
pub fn paint(bounds: NSRect, paint: Paint) {
    let inset = if paint.line.is_some() { size::HAIRLINE / 2. } else { 0. };
    let path = NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(
        rect(
            bounds.origin.x + inset,
            bounds.origin.y + inset,
            (bounds.size.width - 2. * inset).max(0.),
            (bounds.size.height - 2. * inset).max(0.),
        ),
        paint.radius,
        paint.radius,
    );
    if let Some(fill) = paint.fill {
        color(fill).setFill();
        path.fill();
    }
    if let Some(line) = paint.line {
        color(line).setStroke();
        path.setLineWidth(size::HAIRLINE);
        path.stroke();
    }
}
impl Shape {
    pub fn new(main: MainThreadMarker, frame: NSRect, paint: Paint) -> Retained<Self> {
        let view = Self::alloc(main).set_ivars(Cell::new(paint));
        unsafe { msg_send![super(view), initWithFrame: frame] }
    }
    /// A transparent, flipped container.
    pub fn group(main: MainThreadMarker, frame: NSRect) -> Retained<Self> {
        Self::new(main, frame, Paint { fill: None, line: None, radius: 0. })
    }
    pub fn set(&self, paint: Paint) {
        self.ivars().set(paint);
        self.setNeedsDisplay(true);
    }
}
pub fn divider(main: MainThreadMarker, x: f64, y: f64, width: f64) -> Retained<Shape> {
    let line = Shape::new(
        main,
        rect(x, y, width, size::HAIRLINE),
        Paint { fill: Some(Role::Line), line: None, radius: 0. },
    );
    line.setAccessibilityElement(false);
    line
}
/// One line of text that ends in an ellipsis when it does not fit.
pub fn text(main: MainThreadMarker, value: &str, role: Type, tone: Role) -> Retained<NSTextField> {
    let label = NSTextField::labelWithString(&NSString::from_str(value), main);
    label.setFont(Some(&font(role)));
    label.setTextColor(Some(&color(tone)));
    label.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
    label.setAccessibilityLabel(Some(&NSString::from_str(value)));
    label.sizeToFit();
    label
}
/// Text over several lines at a fixed width; its frame gets the height.
pub fn paragraph(main: MainThreadMarker, value: &str, role: Type, tone: Role, width: f64) -> Retained<NSTextField> {
    let label = NSTextField::wrappingLabelWithString(&NSString::from_str(value), main);
    label.setFont(Some(&font(role)));
    label.setTextColor(Some(&color(tone)));
    label.setSelectable(false);
    label.setPreferredMaxLayoutWidth(width);
    // The cell insets its text by two points on each side when it draws.
    let fit = label.sizeThatFits(NSSize::new(width - 4., 10_000.));
    label.setFrameSize(NSSize::new(width, fit.height.ceil()));
    label
}
/// Puts `view` at `x`, centered on the height of its flipped parent.
pub fn center(view: &NSView, x: f64, height: f64) {
    let own = view.frame().size;
    view.setFrameOrigin(NSPoint::new(x, ((height - own.height) / 2.).round()));
}

/// Puts one line of text on the baseline of another in the same flipped view.
pub fn share_baseline(label: &NSTextField, with: &NSTextField) {
    let origin = label.frame().origin;
    let baseline = with.frame().origin.y + with.firstBaselineOffsetFromTop();
    label.setFrameOrigin(NSPoint::new(origin.x, baseline - label.firstBaselineOffsetFromTop()));
}

// Windows --------------------------------------------------------------------

define_class!(
    // SAFETY: a drawing-only view without a Drop implementation.
    #[unsafe(super = NSView)]
    #[thread_kind = MainThreadOnly]
    #[ivars = Paint]
    struct Tint;
    impl Tint {
        #[unsafe(method(drawRect:))]
        fn draw(&self, _: NSRect) {
            let look = look(&self.effectiveAppearance());
            let paint = *self.ivars();
            let ground = paint.fill.unwrap_or(Role::Window).of(&Colors::new(look));
            let bounds = self.bounds();
            let path = NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(
                rect(0.5, 0.5, (bounds.size.width - 1.).max(0.), (bounds.size.height - 1.).max(0.)),
                paint.radius,
                paint.radius,
            );
            let alpha = if look.less_transparency || look.more_contrast { 1. } else { GLASS };
            solid(Rgba(ground.0, ground.1, ground.2, alpha)).setFill();
            path.fill();
            color(Role::Line).setStroke();
            path.setLineWidth(size::HAIRLINE);
            path.stroke();
        }
    }
);
/// The rounded, slightly translucent ground of a floating window or menu. It
/// resizes with its superview.
pub fn backdrop(main: MainThreadMarker, frame: NSRect, ground: Role, corner: f64) -> Retained<NSView> {
    let sizing = NSAutoresizingMaskOptions::ViewWidthSizable | NSAutoresizingMaskOptions::ViewHeightSizable;
    let blur = NSVisualEffectView::initWithFrame(NSVisualEffectView::alloc(main), frame);
    blur.setMaterial(NSVisualEffectMaterial::HUDWindow);
    blur.setBlendingMode(NSVisualEffectBlendingMode::BehindWindow);
    blur.setState(NSVisualEffectState::Active);
    blur.setAutoresizingMask(sizing);
    // A stretchable mask: only its corners have a fixed size.
    let side = 2. * corner + 1.;
    let draw = RcBlock::new(move |bounds: NSRect| -> objc2::runtime::Bool {
        NSColor::blackColor().setFill();
        NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(bounds, corner, corner).fill();
        true.into()
    });
    let mask = NSImage::imageWithSize_flipped_drawingHandler(NSSize::new(side, side), false, &draw);
    mask.setCapInsets(objc2_foundation::NSEdgeInsets { top: corner, left: corner, bottom: corner, right: corner });
    mask.setResizingMode(NSImageResizingMode::Stretch);
    blur.setMaskImage(Some(&mask));
    let tint = Tint::alloc(main).set_ivars(Paint { fill: Some(ground), line: None, radius: corner });
    let tint: Retained<Tint> = unsafe { msg_send![super(tint), initWithFrame: rect(0., 0., frame.size.width, frame.size.height)] };
    tint.setAutoresizingMask(sizing);
    blur.addSubview(&tint);
    blur.setAccessibilityElement(false);
    blur.into_super()
}

// Keys and buttons -----------------------------------------------------------

/// Identifies the view that holds the caps of one shortcut.
pub const KEY_CAPS: &str = "shortcut-keycaps";
/// Draws key caps in the current view, up to `right`; returns where they start.
pub fn draw_key_caps(keys: &str, right: f64, height: f64) -> f64 {
    let mut x = right;
    for key in keys.split_whitespace().rev() {
        let label = styled(key, Type::Caption, Role::Cap);
        let own = label.size();
        let width = (own.width + 2. * space::XS).max(size::CAP).ceil();
        x -= width;
        let cap = rect(x, ((height - size::CAP) / 2.).round(), width, size::CAP);
        paint(cap, Paint { fill: Some(Role::Fill), line: None, radius: radius::CAP });
        label.drawAtPoint(NSPoint::new((x + (width - own.width) / 2.).round(), ((height - own.height) / 2.).round()));
        x -= space::XS / 2.;
    }
    x + space::XS / 2.
}
/// Key caps for a shortcut as `presentation::shortcut` writes it, with spaces
/// between the keys. VoiceOver reads `spoken` once.
pub fn key_caps(main: MainThreadMarker, keys: &str, spoken: &str) -> Retained<Shape> {
    caps(main, keys, spoken, Paint { fill: Some(Role::Fill), line: None, radius: radius::CAP })
}
fn caps(main: MainThreadMarker, keys: &str, spoken: &str, look: Paint) -> Retained<Shape> {
    let group = Shape::group(main, rect(0., 0., 0., size::CAP));
    let mut x = 0.;
    for key in keys.split_whitespace() {
        let label = text(main, key, Type::Caption, Role::Cap);
        label.setAccessibilityElement(false);
        let own = label.frame().size;
        let width = (own.width + 2. * space::XS).max(size::CAP).ceil();
        let cap = Shape::new(main, rect(x, 0., width, size::CAP), look);
        cap.setAccessibilityElement(false);
        center(&label, ((width - own.width) / 2.).round(), size::CAP);
        cap.addSubview(&label);
        group.addSubview(&cap);
        x += width + space::XS / 2.;
    }
    group.setFrameSize(NSSize::new((x - space::XS / 2.).max(0.), size::CAP));
    group.setIdentifier(Some(&NSString::from_str(KEY_CAPS)));
    group.setAccessibilityElement(true);
    // SAFETY: AppKit's constant role.
    group.setAccessibilityRole(Some(unsafe { NSAccessibilityStaticTextRole }));
    group.setAccessibilityLabel(Some(&NSString::from_str(spoken)));
    group
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Emphasis {
    /// The one action a screen is for.
    Primary,
    Normal,
    /// Text that acts, without a shape until it is pressed or focused.
    Quiet,
    Destructive,
}
pub struct ButtonState {
    emphasis: Cell<Emphasis>,
    keys: RefCell<String>,
}
/// Draws any `NSButton` subclass in the shared style from its `drawRect:`.
pub fn draw_button(button: &NSButton, emphasis: Emphasis, keys: &str) {
    let bounds = button.bounds();
    let pressed = button.isHighlighted();
    let (fill, tone) = match emphasis {
        Emphasis::Primary if button.isEnabled() => (Some(Role::Accent), Role::OnAccent),
        Emphasis::Quiet => (pressed.then_some(Role::Fill), Role::Ink),
        Emphasis::Destructive => (Some(if pressed { Role::Selected } else { Role::Fill }), Role::Danger),
        _ => (Some(if pressed { Role::Selected } else { Role::Fill }), Role::Ink),
    };
    let tone = if button.isEnabled() { tone } else { Role::Muted };
    paint(bounds, Paint { fill, line: None, radius: radius::CONTROL });
    if pressed && emphasis == Emphasis::Primary {
        paint(bounds, Paint { fill: Some(Role::Selected), line: None, radius: radius::CONTROL });
    }
    let title = styled(&button.title().to_string(), Type::Body, tone);
    let hint = (!keys.is_empty()).then(|| styled(keys, Type::Secondary, if tone == Role::OnAccent { tone } else { Role::Muted }));
    let (own, extra) = (title.size(), hint.as_ref().map_or(0., |hint| hint.size().width + space::S));
    let room = (bounds.size.width - 2. * space::S).max(0.);
    let width = own.width.ceil().min((room - extra).max(0.));
    let x = ((bounds.size.width - width - extra) / 2.).max(space::S).round();
    let y = |height: f64| ((bounds.size.height - height) / 2.).round();
    title.drawWithRect_options(rect(x, y(own.height), width, own.height), NSStringDrawingOptions::UsesLineFragmentOrigin | NSStringDrawingOptions::TruncatesLastVisibleLine);
    if let Some(hint) = hint {
        hint.drawAtPoint(NSPoint::new(x + width + space::S, y(hint.size().height)));
    }
    if focused(button) {
        focus_ring(bounds, radius::CONTROL);
    }
}
pub fn styled(value: &str, role: Type, tone: Role) -> Retained<NSAttributedString> {
    let style = NSMutableParagraphStyle::new();
    style.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
    let (font, color) = (font(role), color(tone));
    // SAFETY: AppKit's constant attribute names with values of their types.
    let attributes = unsafe {
        NSDictionary::from_slices(
            &[NSFontAttributeName, NSForegroundColorAttributeName, NSParagraphStyleAttributeName],
            &[&*font as &AnyObject, &*color as &AnyObject, &*style as &AnyObject],
        )
    };
    unsafe { NSAttributedString::initWithString_attributes(NSAttributedString::alloc(), &NSString::from_str(value), Some(&attributes)) }
}
pub fn focused(view: &NSView) -> bool {
    view.window().is_some_and(|window| {
        window.isKeyWindow() && window.firstResponder().is_some_and(|first| std::ptr::eq(Retained::as_ptr(&first).cast::<NSView>(), view))
    })
}
/// A click acts without taking the keyboard, so that typing goes on where it
/// was; Tab and code still give a control the focus.
fn takes_focus() -> bool {
    let clicked = NSApplication::sharedApplication(MainThreadMarker::new().expect("AppKit runs on the main thread")).currentEvent();
    clicked.is_none_or(|event| event.r#type() != NSEventType::LeftMouseDown)
}
define_class!(
    // SAFETY: only answers focus questions; no Drop implementation.
    /// The base of every button that draws itself: its focus ring appears and
    /// goes with the keyboard focus.
    #[unsafe(super = NSButton)]
    #[thread_kind = MainThreadOnly]
    #[ivars = ()]
    pub struct FocusButton;
    unsafe impl NSObjectProtocol for FocusButton {}
    unsafe impl NSAccessibility for FocusButton {}
    unsafe impl NSAccessibilityElementProtocol for FocusButton {}
    unsafe impl NSAccessibilityButton for FocusButton {}
    impl FocusButton {
        #[unsafe(method(acceptsFirstResponder))]
        fn accepts(&self) -> bool { self.isEnabled() && !self.refusesFirstResponder() && takes_focus() }
        #[unsafe(method(becomeFirstResponder))]
        fn become_first(&self) -> bool { redraw(self); self.scrollRectToVisible(self.bounds()); unsafe { msg_send![super(self), becomeFirstResponder] } }
        #[unsafe(method(resignFirstResponder))]
        fn resign_first(&self) -> bool { redraw(self); unsafe { msg_send![super(self), resignFirstResponder] } }
    }
);
define_class!(
    // SAFETY: only answers focus questions; no Drop implementation.
    /// The same for popups.
    #[unsafe(super = NSPopUpButton)]
    #[thread_kind = MainThreadOnly]
    #[ivars = ()]
    pub struct FocusPopup;
    unsafe impl NSObjectProtocol for FocusPopup {}
    unsafe impl NSAccessibility for FocusPopup {}
    impl FocusPopup {
        #[unsafe(method(acceptsFirstResponder))]
        fn accepts(&self) -> bool { self.isEnabled() && takes_focus() }
        #[unsafe(method(becomeFirstResponder))]
        fn become_first(&self) -> bool { redraw(self); self.scrollRectToVisible(self.bounds()); unsafe { msg_send![super(self), becomeFirstResponder] } }
        #[unsafe(method(resignFirstResponder))]
        fn resign_first(&self) -> bool { redraw(self); unsafe { msg_send![super(self), resignFirstResponder] } }
    }
);
pub fn focus_ring(bounds: NSRect, corner: f64) {
    let path = NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(
        rect(bounds.origin.x + 1., bounds.origin.y + 1., (bounds.size.width - 2.).max(0.), (bounds.size.height - 2.).max(0.)),
        corner,
        corner,
    );
    color(Role::Accent).setStroke();
    path.setLineWidth(size::FOCUS);
    path.stroke();
}
define_class!(
    // SAFETY: a button that only draws itself; no Drop implementation.
    #[unsafe(super = FocusButton)]
    #[thread_kind = MainThreadOnly]
    #[ivars = ButtonState]
    pub struct PushButton;
    impl PushButton {
        #[unsafe(method(drawRect:))]
        fn draw(&self, _: NSRect) { draw_button(self, self.ivars().emphasis.get(), &self.ivars().keys.borrow()); }
    }
);
impl PushButton {
    /// `keys` is the shortcut that does the same, shown after the title.
    pub fn new(main: MainThreadMarker, title: &str, keys: &str, emphasis: Emphasis) -> Retained<Self> {
        let button = Self::alloc(main).set_ivars(ButtonState { emphasis: Cell::new(emphasis), keys: RefCell::new(keys.into()) });
        let button: Retained<Self> = unsafe { msg_send![super(button), initWithFrame: rect(0., 0., 80., size::CONTROL)] };
        button.setBordered(false);
        button.setFocusRingType(NSFocusRingType::None);
        button.label(title, keys);
        button
    }
    pub fn label(&self, title: &str, keys: &str) {
        self.setTitle(&NSString::from_str(title));
        self.setAccessibilityLabel(Some(&NSString::from_str(title)));
        *self.ivars().keys.borrow_mut() = keys.into();
        redraw(self);
    }
    pub fn keys(&self) -> String {
        self.ivars().keys.borrow().clone()
    }
    pub fn emphasize(&self, emphasis: Emphasis) {
        self.ivars().emphasis.set(emphasis);
        redraw(self);
    }
    /// The width that shows the whole title and shortcut.
    pub fn fitting_width(&self) -> f64 {
        button_width(&self.title().to_string(), &self.ivars().keys.borrow())
    }
}
/// The width at which `draw_button` shows the whole title and shortcut.
pub fn button_width(title: &str, keys: &str) -> f64 {
    // The same few buttons are placed over and over while a window opens, and
    // measuring text costs more than placing it. The type sizes are fixed.
    const LIMIT: usize = 64;
    type Widths = std::collections::VecDeque<(String, String, f64)>;
    thread_local! {static WIDTHS: std::cell::RefCell<Widths> = const {std::cell::RefCell::new(Widths::new())};}
    let known = WIDTHS.with(|widths| widths.borrow().iter().find(|(own, hint, _)| own == title && hint == keys).map(|known| known.2));
    if let Some(width) = known {
        return width;
    }
    let width = measured_width(title, keys);
    WIDTHS.with(|widths| {
        let mut widths = widths.borrow_mut();
        if widths.len() == LIMIT {
            widths.pop_back();
        }
        widths.push_front((title.into(), keys.into(), width));
    });
    width
}
fn measured_width(title: &str, keys: &str) -> f64 {
    let hint = if keys.is_empty() { 0. } else { styled(keys, Type::Secondary, Role::Ink).size().width + space::S };
    (styled(title, Type::Body, Role::Ink).size().width + hint + 2. * space::M).ceil()
}

// Choices --------------------------------------------------------------------

/// Draws any checkbox-type `NSButton` as a switch at its right edge. On is a
/// full track: the accent stays with focus and the primary button.
pub fn draw_switch(button: &NSButton) {
    draw_switch_in(button, button.bounds());
}
pub fn draw_switch_in(button: &NSButton, bounds: NSRect) {
    let on = button.state() == NSControlStateValueOn;
    let (width, height) = (size::SWITCH.min(bounds.size.width), size::CAP.min(bounds.size.height));
    let track = rect(
        bounds.origin.x + bounds.size.width - width,
        bounds.origin.y + ((bounds.size.height - height) / 2.).round(),
        width,
        height,
    );
    let dim = !button.isEnabled();
    let fill = match (on, dim) {
        (true, false) => Role::Ink,
        (true, true) => Role::Muted,
        _ => Role::Fill,
    };
    let half = height / 2.;
    paint(track, Paint { fill: Some(fill), line: (!on).then_some(Role::Line), radius: half });
    let gap = space::XS / 2.;
    let side = height - 2. * gap;
    let x = if on { track.origin.x + width - side - gap } else { track.origin.x + gap };
    let knob = rect(x, track.origin.y + gap, side, side);
    paint(knob, Paint { fill: Some(if on { Role::Window } else { Role::Muted }), line: None, radius: side / 2. });
    if focused(button) {
        focus_ring(rect(track.origin.x - 2., track.origin.y - 2., width + 4., height + 4.), half + 2.);
    }
}
/// Draws a button inside a table cell: only its text, from the left edge.
/// `hint` is for a value that is not set yet.
pub fn draw_cell_button(button: &NSButton, hint: bool) {
    let bounds = button.bounds();
    if button.isHighlighted() {
        paint(bounds, Paint { fill: Some(Role::Fill), line: None, radius: radius::CONTROL });
    }
    let title = styled(&button.title().to_string(), Type::Secondary, if hint || !button.isEnabled() { Role::Muted } else { Role::Ink });
    let height = title.size().height;
    title.drawWithRect_options(
        rect(0., ((bounds.size.height - height) / 2.).round(), bounds.size.width, height),
        NSStringDrawingOptions::UsesLineFragmentOrigin | NSStringDrawingOptions::TruncatesLastVisibleLine,
    );
    if focused(button) {
        focus_ring(bounds, radius::CONTROL);
    }
}
/// Draws a button in the list at the side of a window: its icon in a square of
/// fixed size, so that all titles start at the same place, and its value on
/// the right.
pub fn draw_side_button(button: &NSButton, icon: &str, value: &str, on: bool) {
    let bounds = button.bounds();
    if on {
        draw_selection(bounds);
    }
    let middle = |height: f64| ((bounds.size.height - height) / 2.).round();
    if let Some(icon) = symbol(icon, Type::Body.size(), Role::Muted) {
        let own = icon.size();
        draw_image(&icon, rect(space::S + ((size::ICON - own.width) / 2.).round(), middle(own.height), own.width, own.height));
    }
    let title = styled(&button.title().to_string(), Type::Body, Role::Ink);
    title.drawAtPoint(NSPoint::new(space::S + size::ICON + space::S, middle(title.size().height)));
    let value = styled(value, Type::Secondary, Role::Muted);
    value.drawAtPoint(NSPoint::new(bounds.size.width - space::M - value.size().width, middle(value.size().height)));
    if focused(button) {
        focus_ring(bounds, radius::ROW);
    }
}
/// Draws any `NSPopUpButton` in the shared style from its `drawRect:`.
pub fn draw_popup(popup: &NSPopUpButton) {
    let bounds = popup.bounds();
    let tone = if popup.isEnabled() { Role::Ink } else { Role::Muted };
    let fill = if popup.isHighlighted() { Role::Selected } else { Role::Fill };
    paint(bounds, Paint { fill: Some(fill), line: None, radius: radius::CONTROL });
    let name = if popup.pullsDown() { "chevron.down" } else { "chevron.up.chevron.down" };
    let arrow = symbol(name, Type::Caption.size(), Role::Muted);
    let own = arrow.as_ref().map_or(NSSize::new(0., 0.), |image| image.size());
    let middle = |height: f64| ((bounds.size.height - height) / 2.).round();
    let right = bounds.size.width - space::S - own.width;
    if let Some(arrow) = arrow {
        draw_image(&arrow, rect(right, middle(own.height), own.width, own.height));
    }
    let title = popup.titleOfSelectedItem().filter(|_| !popup.pullsDown()).unwrap_or_else(|| popup.itemTitleAtIndex(0));
    let title = styled(&title.to_string(), Type::Body, tone);
    let height = title.size().height;
    title.drawWithRect_options(
        rect(space::M, middle(height), (right - space::M - space::XS).max(0.), height),
        NSStringDrawingOptions::UsesLineFragmentOrigin | NSStringDrawingOptions::TruncatesLastVisibleLine,
    );
    if focused(popup) {
        focus_ring(bounds, radius::CONTROL);
    }
}
pub fn draw_image(image: &NSImage, frame: NSRect) {
    // SAFETY: a nil hint dictionary and an empty source rectangle are allowed.
    unsafe {
        image.drawInRect_fromRect_operation_fraction_respectFlipped_hints(frame, rect(0., 0., 0., 0.), NSCompositingOperation::SourceOver, 1., true, None);
    }
}
/// A system symbol in one of the text sizes and colors.
pub fn symbol(name: &str, points: f64, tone: Role) -> Option<Retained<NSImage>> {
    let image = NSImage::imageWithSystemSymbolName_accessibilityDescription(&NSString::from_str(name), None)?;
    let size = NSImageSymbolConfiguration::configurationWithPointSize_weight(points, unsafe { NSFontWeightMedium });
    let color = NSImageSymbolConfiguration::configurationWithHierarchicalColor(&color(tone));
    image.imageWithSymbolConfiguration(&size.configurationByApplyingConfiguration(&color))
}
define_class!(
    // SAFETY: a popup that only draws itself; no Drop implementation.
    #[unsafe(super = FocusPopup)]
    #[thread_kind = MainThreadOnly]
    #[ivars = ()]
    pub struct Popup;
    impl Popup {
        #[unsafe(method(drawRect:))]
        fn draw(&self, _: NSRect) { draw_popup(self); }
    }
);
impl Popup {
    /// `menu` shows its first title and the rest as actions; otherwise the
    /// popup shows the chosen title.
    pub fn new(main: MainThreadMarker, label: &str, titles: &[&str], menu: bool) -> Retained<Self> {
        let popup = Self::alloc(main).set_ivars(());
        let popup: Retained<Self> = unsafe { msg_send![super(popup), initWithFrame: rect(0., 0., 120., size::CONTROL), pullsDown: menu] };
        popup.setBordered(false);
        popup.setFocusRingType(NSFocusRingType::None);
        for title in titles {
            popup.addItemWithTitle(&NSString::from_str(title));
        }
        popup.setAccessibilityLabel(Some(&NSString::from_str(label)));
        popup
    }
}
define_class!(
    // SAFETY: a button that only draws itself; no Drop implementation.
    #[unsafe(super = FocusButton)]
    #[thread_kind = MainThreadOnly]
    #[ivars = ()]
    struct Tab;
    impl Tab {
        #[unsafe(method(drawRect:))]
        fn draw(&self, _: NSRect) {
            let bounds = self.bounds();
            let on = self.state() == NSControlStateValueOn;
            if on || self.isHighlighted() {
                paint(bounds, Paint { fill: Some(if on { Role::Selected } else { Role::Fill }), line: None, radius: radius::CONTROL });
            }
            let title = styled(&self.title().to_string(), if on { Type::BodyStrong } else { Type::Body }, if on { Role::Ink } else { Role::Muted });
            let own = title.size();
            title.drawAtPoint(NSPoint::new(((bounds.size.width - own.width) / 2.).round(), ((bounds.size.height - own.height) / 2.).round()));
            if focused(self) {
                focus_ring(bounds, radius::CONTROL);
            }
        }
    }
);
/// The pages of a window, on one line from the left gutter.
pub struct TabBar {
    pub view: Retained<Shape>,
    pub tabs: Vec<Retained<NSButton>>,
    line: Retained<Shape>,
}
impl TabBar {
    pub fn new(main: MainThreadMarker, titles: &[&str], width: f64) -> Self {
        let view = Shape::group(main, rect(0., 0., width, size::TAB_BAR));
        view.setAccessibilityElement(true);
        // SAFETY: AppKit's constant roles.
        view.setAccessibilityRole(Some(unsafe { NSAccessibilityTabGroupRole }));
        view.setAccessibilityLabel(Some(&NSString::from_str("Settings pages")));
        // The text of the first tab, not its shape, is on the left edge.
        let mut x = space::GUTTER - space::M;
        let tabs = titles
            .iter()
            .enumerate()
            .map(|(index, title)| {
                let tab = Tab::alloc(main).set_ivars(());
                let own = (styled(title, Type::BodyStrong, Role::Ink).size().width + 2. * space::M).ceil();
                let tab: Retained<Tab> = unsafe { msg_send![super(tab), initWithFrame: rect(x, ((size::TAB_BAR - size::CONTROL) / 2.).round(), own, size::CONTROL)] };
                x += own + space::XS;
                tab.setButtonType(NSButtonType::PushOnPushOff);
                tab.setBordered(false);
                tab.setFocusRingType(NSFocusRingType::None);
                tab.setTitle(&NSString::from_str(title));
                tab.setAccessibilityLabel(Some(&NSString::from_str(title)));
                tab.setToolTip(Some(&NSString::from_str(&format!("{title}  ⌘{}", index + 1))));
                tab.setAccessibilityRole(Some(unsafe { NSAccessibilityRadioButtonRole }));
                tab.setTag(index as isize);
                view.addSubview(&tab);
                tab.into_super().into_super()
            })
            .collect();
        let line = divider(main, 0., size::TAB_BAR - size::HAIRLINE, width);
        view.addSubview(&line);
        Self { view, tabs, line }
    }
    pub fn select(&self, index: Option<usize>) {
        for (i, tab) in self.tabs.iter().enumerate() {
            let on = index == Some(i);
            tab.setState(if on { NSControlStateValueOn } else { NSControlStateValueOff });
            // SAFETY: a radio button's value is a number.
            unsafe { tab.setAccessibilityValue(Some(&objc2_foundation::NSNumber::numberWithBool(on))) };
            redraw(tab);
        }
    }
    pub fn layout(&self, width: f64) {
        self.view.setFrameSize(NSSize::new(width, size::TAB_BAR));
        self.line.setFrame(rect(0., size::TAB_BAR - size::HAIRLINE, width, size::HAIRLINE));
    }
}

// Grouped settings -----------------------------------------------------------

/// The name of a group on a page, above its card.
pub fn group_heading(main: MainThreadMarker, title: &str) -> Retained<NSTextField> {
    text(main, title, Type::Heading, Role::Ink)
}
/// A name with an optional explanation below it, and its control on the
/// right. The control keeps its own size.
pub fn form_row(main: MainThreadMarker, title: &str, help: &str, control: Option<&NSView>, width: f64) -> Retained<Shape> {
    let taken = control.map_or(0., |view| view.frame().size.width + space::L);
    let room = (width - 2. * space::L - taken).max(0.);
    let name = text(main, title, Type::Body, Role::Ink);
    let line = name.frame().size;
    name.setFrameSize(NSSize::new(line.width.ceil().min(room), line.height));
    let more = (!help.is_empty()).then(|| paragraph(main, help, Type::Secondary, Role::Muted, room + 4.));
    let extra = more.as_ref().map_or(0., |more| more.frame().size.height + space::XS / 2.);
    let height = (line.height + extra + 2. * space::M).max(size::CONTROL + 2. * space::S).max(size::ROW).ceil();
    let row = Shape::group(main, rect(0., 0., width, height));
    let top = ((height - line.height - extra) / 2.).round();
    name.setFrameOrigin(NSPoint::new(space::L, top));
    row.addSubview(&name);
    if let Some(more) = more {
        more.setFrameOrigin(NSPoint::new(space::L, top + line.height + space::XS / 2.));
        more.setFrameSize(NSSize::new(room, more.frame().size.height));
        row.addSubview(&more);
    }
    if let Some(control) = control {
        center(control, width - space::L - control.frame().size.width, height);
        row.addSubview(control);
    }
    row
}
/// Rows that belong together, in one shape with a line between them.
pub fn card(main: MainThreadMarker, rows: &[Retained<Shape>], x: f64, y: f64, width: f64) -> Retained<Shape> {
    let height = rows.iter().map(|row| row.frame().size.height).sum();
    let card = Shape::new(main, rect(x, y, width, height), Paint { fill: Some(Role::Raised), line: Some(Role::Line), radius: radius::MENU });
    let mut y = 0.;
    for (index, row) in rows.iter().enumerate() {
        row.setFrameOrigin(NSPoint::new(0., y));
        card.addSubview(row);
        if index > 0 {
            card.addSubview(&divider(main, space::L, y, width - 2. * space::L));
        }
        y += row.frame().size.height;
    }
    card
}
/// Between the columns of a table, and from its edge to the text.
pub const TABLE_GAP: f64 = space::M;
pub const TABLE_INSET: f64 = space::S;
/// The names above the columns of a table, with a line below them. A view of
/// its own: AppKit draws a changed table header differently, which cannot be
/// checked without showing a window.
pub struct ColumnNames {
    pub view: Retained<Shape>,
    labels: Vec<Retained<NSTextField>>,
    line: Retained<Shape>,
}
impl ColumnNames {
    pub const HEIGHT: f64 = Type::Caption.line() + space::S + space::XS / 2.;
    /// The labels, for a table that has no header of its own to announce.
    pub fn describe(&self, table: &NSTableView) {
        let labels: Vec<&AnyObject> = self.labels.iter().map(|label| &***label as &AnyObject).collect();
        self.view.setAccessibilityLabel(Some(&NSString::from_str("Columns")));
        // SAFETY: both take accessible elements, which views are.
        unsafe {
            let _: () = msg_send![table, setAccessibilityHeader: &*self.view];
            let _: () = msg_send![table, setAccessibilityColumnHeaderUIElements: &*objc2_foundation::NSArray::from_slice(&labels)];
        }
    }
    pub fn new(main: MainThreadMarker, names: &[&str]) -> Self {
        let view = Shape::group(main, rect(0., 0., 0., Self::HEIGHT));
        let labels: Vec<_> = names.iter().map(|name| text(main, name, Type::Caption, Role::Muted)).collect();
        for label in &labels {
            view.addSubview(label);
        }
        let line = divider(main, 0., Self::HEIGHT - size::HAIRLINE, 0.);
        view.addSubview(&line);
        Self { view, labels, line }
    }
    /// Puts every name above its column; the last one ends with its column.
    pub fn layout(&self, table: &NSTableView, width: f64) {
        self.view.setFrameSize(NSSize::new(width, Self::HEIGHT));
        self.line.setFrame(rect(0., Self::HEIGHT - size::HAIRLINE, width, size::HAIRLINE));
        for (index, label) in self.labels.iter().enumerate() {
            let column = table.rectOfColumn(index as isize);
            let own = label.frame().size;
            // A label draws its text two points in. The first column has the
            // inset of its selection, the others half a gap.
            let x = match index {
                0 => TABLE_INSET - 2.,
                _ if index + 1 == self.labels.len() => column.size.width - own.width - TABLE_GAP / 2. + 2.,
                _ => TABLE_GAP / 2. - 2.,
            };
            center(label, column.origin.x + x, Self::HEIGHT);
        }
    }
}
/// Gives a table the shared look, without a header, bezel or grid.
pub fn dress_table(table: &NSTableView) {
    table.setHeaderView(None);
    table.setCornerView(None);
    table.setStyle(NSTableViewStyle::Plain);
    table.setIntercellSpacing(NSSize::new(TABLE_GAP, 0.));
    table.setGridStyleMask(NSTableViewGridLineStyle::GridNone);
}
/// Changes the hint of a field that `dress_field` gave its look.
pub fn set_hint(field: &NSTextField, hint: &str) {
    if field.placeholderAttributedString().is_none_or(|old| old.string().to_string() != hint) {
        field.setPlaceholderAttributedString(Some(&styled(hint, Type::Body, Role::Muted)));
    }
    field.setAccessibilityLabel(Some(&NSString::from_str(hint)));
}

// Fields ---------------------------------------------------------------------

/// Where a one-line field draws its text, on the baseline of a label and a
/// button beside it; the same for a rectangle that already is that line.
fn line_rect(bounds: NSRect) -> NSRect {
    let height = Type::Body.line() + 1.;
    if bounds.size.height <= height {
        return bounds;
    }
    rect(
        bounds.origin.x + space::S - 2.,
        bounds.origin.y + ((bounds.size.height - height) / 2.).round() + 1.,
        (bounds.size.width - 2. * space::S + 4.).max(0.),
        height,
    )
}
/// The same look for plain and for secret text.
macro_rules! field_cell {
    ($name:ident, $parent:ty) => {
        define_class!(
            // SAFETY: a cell that only changes where and on what its text is drawn.
            #[unsafe(super = $parent)]
            #[thread_kind = MainThreadOnly]
            #[ivars = ()]
            struct $name;
            impl $name {
                #[unsafe(method(drawingRectForBounds:))]
                fn drawing(&self, bounds: NSRect) -> NSRect { line_rect(bounds) }
                // AppKit asks for this one when a field changes while it is edited.
                #[unsafe(method(titleRectForBounds:))]
                fn title(&self, bounds: NSRect) -> NSRect { line_rect(bounds) }
                #[unsafe(method(editWithFrame:inView:editor:delegate:event:))]
                fn edit(&self, frame: NSRect, view: &NSView, editor: &NSText, delegate: Option<&AnyObject>, event: Option<&NSEvent>) {
                    unsafe { msg_send![super(self), editWithFrame: line_rect(frame), inView: view, editor: editor, delegate: delegate, event: event] }
                }
                #[unsafe(method(selectWithFrame:inView:editor:delegate:start:length:))]
                fn select(&self, frame: NSRect, view: &NSView, editor: &NSText, delegate: Option<&AnyObject>, start: isize, length: isize) {
                    unsafe { msg_send![super(self), selectWithFrame: line_rect(frame), inView: view, editor: editor, delegate: delegate, start: start, length: length] }
                }
                // The shared field editor would paint its own ground over the field.
                #[unsafe(method_id(setUpFieldEditorAttributes:))]
                fn set_up(&self, editor: &NSText) -> Retained<NSText> {
                    let editor: Retained<NSText> = unsafe { msg_send![super(self), setUpFieldEditorAttributes: editor] };
                    editor.setDrawsBackground(false);
                    if let Some(text) = editor.downcast_ref::<NSTextView>() {
                        text.setInsertionPointColor(Some(&color(Role::Accent)));
                    }
                    editor
                }
                #[unsafe(method(drawWithFrame:inView:))]
                fn draw(&self, frame: NSRect, view: &NSView) {
                    paint(frame, Paint { fill: Some(Role::Fill), line: Some(Role::Line), radius: radius::CONTROL });
                    if self.showsFirstResponder() {
                        focus_ring(frame, radius::CONTROL);
                    }
                    unsafe { let _: () = msg_send![super(self), drawInteriorWithFrame: frame, inView: view]; }
                }
                #[unsafe(method(drawInteriorWithFrame:inView:))]
                fn interior(&self, frame: NSRect, view: &NSView) {
                    unsafe { let _: () = msg_send![super(self), drawInteriorWithFrame: frame, inView: view]; }
                }
            }
        );
    };
}
field_cell!(FieldCell, NSTextFieldCell);
field_cell!(SecretCell, NSSecureTextFieldCell);
/// Gives a one-line text field the shared look and centers its text.
pub fn dress_field(main: MainThreadMarker, field: &NSTextField) {
    let cell = FieldCell::alloc(main).set_ivars(());
    let cell: Retained<FieldCell> = unsafe { msg_send![super(cell), initTextCell: &*field.stringValue()] };
    dress_cell(field, &cell);
}
/// The same for a password: AppKit shows dots, refuses to copy it and keeps
/// other apps from reading the keys.
pub fn dress_secret(main: MainThreadMarker, field: &NSTextField) {
    let cell = SecretCell::alloc(main).set_ivars(());
    let cell: Retained<SecretCell> = unsafe { msg_send![super(cell), initTextCell: &*field.stringValue()] };
    dress_cell(field, &cell);
}
fn dress_cell(field: &NSTextField, cell: &NSTextFieldCell) {
    cell.setEditable(field.isEditable());
    cell.setSelectable(true);
    cell.setEnabled(field.isEnabled());
    cell.setScrollable(true);
    cell.setWraps(false);
    cell.setUsesSingleLineMode(true);
    cell.setBezeled(false);
    cell.setBordered(false);
    cell.setDrawsBackground(false);
    cell.setFont(Some(&font(Type::Body)));
    cell.setTextColor(Some(&color(Role::Ink)));
    if let Some(hint) = field.placeholderString() {
        cell.setPlaceholderAttributedString(Some(&styled(&hint.to_string(), Type::Body, Role::Muted)));
    }
    // SAFETY: the action keeps the target that was set for it.
    unsafe {
        cell.setTarget(field.target().as_deref());
        cell.setAction(field.action());
    }
    field.setCell(Some(cell));
    field.setFocusRingType(NSFocusRingType::None);
    redraw(field);
}

// Rows -----------------------------------------------------------------------

pub enum Accessory {
    /// Plain muted text, such as the kind of a result.
    Note(String),
    /// A shortcut and how VoiceOver says it.
    Keys(String, String),
    /// A shortcut that is shown but does nothing here.
    IdleKeys(String, String),
    /// A short label in a shape, such as an alias.
    Tag(String),
}
pub struct Row<'a> {
    pub icon: Option<&'a NSImage>,
    pub title: &'a str,
    /// Beside the title, or below it on a two-line row.
    pub subtitle: Option<&'a str>,
    pub two_lines: bool,
    pub enabled: bool,
    pub accessories: Vec<Accessory>,
}
impl Row<'_> {
    pub fn height(&self) -> f64 {
        if self.two_lines && self.subtitle.is_some() { size::ROW_TWO_LINES } else { size::ROW }
    }
}
/// A row of a table that only has an icon and a name. It can be filled again
/// for another row, which costs a fraction of building one.
pub fn name_row(main: MainThreadMarker) -> Retained<Shape> {
    let root = Shape::group(main, rect(0., 0., 1., size::ROW));
    let tile = Shape::group(main, rect(0., 0., size::ICON, size::ICON));
    tile.setAccessibilityElement(false);
    let icon = NSImageView::new(main);
    icon.setImageScaling(NSImageScaling::ScaleProportionallyUpOrDown);
    icon.setContentTintColor(Some(&color(Role::Ink)));
    icon.setAccessibilityElement(false);
    tile.addSubview(&icon);
    center(&tile, space::M, size::ROW);
    root.addSubview(&tile);
    root.addSubview(&text(main, "", Type::BodyStrong, Role::Ink));
    root
}
pub fn fill_name_row(root: &Shape, icon: Option<&NSImage>, title: &str, enabled: bool, width: f64) {
    root.setFrameSize(NSSize::new(width, size::ROW));
    let parts = root.subviews();
    let (tile, name) = (parts.objectAtIndex(0), parts.objectAtIndex(1));
    tile.setHidden(icon.is_none());
    let view = tile.subviews().objectAtIndex(0);
    if let (Some(icon), Some(tile), Some(view)) = (icon, tile.downcast_ref::<Shape>(), view.downcast_ref::<NSImageView>()) {
        // A symbol gets a tile, so that it weighs as much as an app icon.
        let (side, fill) = if icon.isTemplate() { (size::GLYPH, Some(Role::Fill)) } else { (size::ICON, None) };
        tile.set(Paint { fill, line: None, radius: radius::CAP });
        view.setImage(Some(icon));
        view.setFrameSize(NSSize::new(side, side));
        center(view, (size::ICON - side) / 2., size::ICON);
    }
    let Some(name) = name.downcast_ref::<NSTextField>() else { return };
    let x = 2. * space::M + size::ICON;
    refill(name, title, if enabled { Role::Ink } else { Role::Muted }, width - space::M - x);
    center(name, x, size::ROW);
}
/// Another text in a label of one line, cut off when it is wider than `room`.
pub fn refill(label: &NSTextField, value: &str, tone: Role, room: f64) {
    let text = NSString::from_str(value);
    label.setStringValue(&text);
    label.setTextColor(Some(&color(tone)));
    label.setAccessibilityLabel(Some(&text));
    label.sizeToFit();
    let own = label.frame().size;
    label.setFrameSize(NSSize::new(own.width.ceil().min(room.max(0.)), own.height));
    label.setToolTip((own.width > room).then_some(&*text));
}
/// Where the title of a button stands that draws it in this role, centered.
fn title_baseline(button: &NSButton, role: Type) -> f64 {
    let own = styled(&button.title().to_string(), role, Role::Ink).size().height;
    ((button.bounds().size.height - own) / 2.).round() + NSLayoutManager::new().defaultBaselineOffsetForFont(&font(role))
}
/// Where the one line of text of a control stands, from the top of it: of a
/// label, a field or a button with a title.
pub fn control_baseline(view: &NSView) -> Option<f64> {
    if let Some(button) = view.downcast_ref::<NSButton>() {
        // One that draws its title smaller or larger says so with its font.
        let size = button.font().map_or(Type::Body.size(), |font| font.pointSize());
        let role = [Type::Secondary, Type::Heading].into_iter().find(|role| role.size() == size).unwrap_or(Type::Body);
        return (button.title().length() > 0).then(|| title_baseline(button, role));
    }
    let field = view.downcast_ref::<NSTextField>()?;
    let cell: Option<Retained<NSCell>> = field.cell();
    // Ours centers its text, which AppKit does not know.
    let own = cell.filter(|cell| cell.downcast_ref::<FieldCell>().is_some() || cell.downcast_ref::<SecretCell>().is_some());
    Some(own.map_or_else(|| field.firstBaselineOffsetFromTop(), |_| line_rect(field.bounds()).origin.y + NSLayoutManager::new().defaultBaselineOffsetForFont(&font(Type::Body))))
}
/// Where the first text in a view stands, from the top of that view.
fn baseline(view: &NSView) -> Option<f64> {
    if let Some(label) = view.downcast_ref::<NSTextField>() {
        return Some(label.firstBaselineOffsetFromTop());
    }
    view.subviews().iter().find_map(|child| Some(child.frame().origin.y + baseline(&child)?))
}
/// Icon, title, subtitle and accessories on one line. When space runs out the
/// subtitle goes first, then the title is shortened; accessories stay whole
/// while they leave the title a third of the row.
pub fn list_row(main: MainThreadMarker, row: &Row<'_>, width: f64) -> Retained<Shape> {
    list_row_titled(main, row, width, Type::BodyStrong)
}
/// A row whose title is more than a name, such as an answer.
pub fn list_row_titled(main: MainThreadMarker, row: &Row<'_>, width: f64, role: Type) -> Retained<Shape> {
    let height = row.height();
    let root = Shape::group(main, rect(0., 0., width, height));
    let mut x = space::M;
    if let Some(icon) = row.icon {
        let view = NSImageView::imageViewWithImage(icon, main);
        view.setImageScaling(NSImageScaling::ScaleProportionallyUpOrDown);
        view.setContentTintColor(Some(&color(Role::Ink)));
        view.setAccessibilityElement(false);
        // A symbol gets a tile, so that it weighs as much as an app icon.
        let side = if icon.isTemplate() { size::GLYPH } else { size::ICON };
        view.setFrameSize(NSSize::new(side, side));
        if icon.isTemplate() {
            let tile = Shape::new(main, rect(0., 0., size::ICON, size::ICON), Paint { fill: Some(Role::Fill), line: None, radius: radius::CAP });
            tile.setAccessibilityElement(false);
            center(&view, (size::ICON - side) / 2., size::ICON);
            tile.addSubview(&view);
            center(&tile, x, height);
            root.addSubview(&tile);
        } else {
            center(&view, x, height);
            root.addSubview(&view);
        }
    }
    x += size::ICON + space::M;
    let mut right = width - space::M;
    let mut shown: Vec<Retained<NSView>> = vec![];
    for accessory in row.accessories.iter().rev() {
        let view: Retained<NSView> = match accessory {
            Accessory::Note(note) => text(main, note, Type::Secondary, Role::Muted).into_super().into_super(),
            Accessory::Keys(keys, spoken) => key_caps(main, keys, spoken).into_super(),
            Accessory::IdleKeys(keys, spoken) => {
                // An outline: fading them would make them hard to read.
                let caps = caps(main, keys, spoken, Paint { fill: None, line: Some(Role::Line), radius: radius::CAP });
                caps.setToolTip(Some(&NSString::from_str(spoken)));
                caps.into_super()
            }
            Accessory::Tag(tag) => {
                let label = text(main, tag, Type::Caption, Role::Cap);
                let own = label.frame().size.width.min(140.).ceil();
                label.setFrameSize(NSSize::new(own, label.frame().size.height));
                let shape = Shape::new(main, rect(0., 0., own + 2. * space::S, size::CAP), Paint { fill: Some(Role::Fill), line: None, radius: radius::CAP });
                center(&label, space::S, size::CAP);
                shape.addSubview(&label);
                shape.into_super()
            }
        };
        let own = view.frame().size.width.ceil();
        if right - own - space::M < x + width / 3. {
            continue;
        }
        right -= own;
        center(&view, right, height);
        root.addSubview(&view);
        shown.push(view);
        right -= space::S;
    }
    let room = (right - x).max(0.);
    let title = text(main, row.title, role, if row.enabled { Role::Ink } else { Role::Muted });
    let own = title.frame().size;
    let title_width = own.width.ceil().min(room);
    title.setFrameSize(NSSize::new(title_width, own.height));
    if own.width > room {
        title.setToolTip(Some(&NSString::from_str(row.title)));
    }
    root.addSubview(&title);
    let subtitle = row.subtitle.filter(|value| !value.is_empty()).map(|value| text(main, value, Type::Secondary, Role::Muted));
    match subtitle {
        Some(subtitle) if row.two_lines => {
            let line = subtitle.frame().size;
            let top = ((height - own.height - line.height) / 2.).round();
            title.setFrameOrigin(NSPoint::new(x, top));
            subtitle.setFrame(rect(x, top + own.height, line.width.ceil().min(room), line.height));
            root.addSubview(&subtitle);
        }
        Some(subtitle) if room - title_width - space::S >= 48. => {
            center(&title, x, height);
            let line = subtitle.frame().size;
            // On the title's baseline, not on its middle.
            let drop = title.baselineOffsetFromBottom() - subtitle.baselineOffsetFromBottom();
            let bottom = title.frame().origin.y + own.height - drop;
            subtitle.setFrame(rect(x + title_width + space::S, bottom - line.height, line.width.ceil().min(room - title_width - space::S), line.height));
            root.addSubview(&subtitle);
        }
        _ => center(&title, x, height),
    }
    // Beside two lines the accessories only follow each other.
    let two = row.two_lines && row.subtitle.is_some_and(|value| !value.is_empty());
    let line = shown.first().filter(|_| two).map_or(&**title as &NSView, |view| view);
    if let Some(stands) = baseline(line).map(|own| line.frame().origin.y + own) {
        for view in &shown {
            if let Some(own) = baseline(view) {
                view.setFrameOrigin(NSPoint::new(view.frame().origin.x, stands - own));
            }
        }
    }
    root
}
pub fn section_header(main: MainThreadMarker, title: &str, width: f64) -> Retained<Shape> {
    let root = Shape::group(main, rect(0., 0., width, size::SECTION));
    let label = text(main, title, Type::Caption, Role::Muted);
    let own = label.frame().size;
    label.setFrame(rect(space::M, size::SECTION - own.height - space::XS, (width - 2. * space::M).max(0.), own.height));
    root.addSubview(&label);
    root
}
/// Draws the selection of a list row, inset so that rows do not touch.
pub fn draw_selection(bounds: NSRect) {
    paint(
        rect(bounds.origin.x, bounds.origin.y + 1., bounds.size.width, (bounds.size.height - 2.).max(0.)),
        Paint { fill: Some(Role::Selected), line: None, radius: radius::ROW },
    );
}

const FACT: f64 = 24.;
pub fn facts_height(rows: usize) -> f64 {
    rows as f64 * FACT
}
/// Names and values of one thing, a line each: the name on the left and the
/// value on the right, with a hairline above every line.
pub fn facts(main: MainThreadMarker, rows: &[(&str, &str)], width: f64) -> Retained<Shape> {
    let root = Shape::group(main, rect(0., 0., width, facts_height(rows.len())));
    for (index, (name, value)) in rows.iter().enumerate() {
        let line = Shape::group(main, rect(0., index as f64 * FACT, width, FACT));
        line.addSubview(&divider(main, 0., 0., width));
        let label = text(main, name, Type::Secondary, Role::Muted);
        let taken = label.frame().size.width.ceil();
        center(&label, 0., FACT);
        line.addSubview(&label);
        let shown = text(main, value, Type::Secondary, Role::Ink);
        shown.setAlignment(NSTextAlignment::Right);
        shown.setAccessibilityLabel(Some(&NSString::from_str(&format!("{name}: {value}"))));
        shown.setToolTip(Some(&NSString::from_str(value)));
        shown.setFrameSize(NSSize::new((width - taken - space::M).max(0.), shown.frame().size.height));
        center(&shown, taken + space::M, FACT);
        line.addSubview(&shown);
        root.addSubview(&line);
    }
    root
}
define_class!(
    // SAFETY: a drawing-only view without a Drop implementation.
    #[unsafe(super = NSView)]
    #[thread_kind = MainThreadOnly]
    #[ivars = [f64; 4]]
    struct Swatch;
    impl Swatch {
        #[unsafe(method(drawRect:))]
        fn draw(&self, _: NSRect) {
            let [red, green, blue, alpha] = *self.ivars();
            let bounds = self.bounds();
            let path = NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(rect(0.5, 0.5, bounds.size.width - 1., bounds.size.height - 1.), radius::CONTROL, radius::CONTROL);
            solid(Rgba(red, green, blue, alpha)).setFill();
            path.fill();
            color(Role::Line).setStroke();
            path.setLineWidth(size::HAIRLINE);
            path.stroke();
        }
    }
);
/// A sample of a color that belongs to the content, not to the theme.
pub fn swatch(main: MainThreadMarker, value: [f64; 4], frame: NSRect) -> Retained<NSView> {
    let view = Swatch::alloc(main).set_ivars(value);
    let view: Retained<Swatch> = unsafe { msg_send![super(view), initWithFrame: frame] };
    view.setAccessibilityElement(false);
    view.into_super()
}

// Feedback -------------------------------------------------------------------

/// The one bar at the bottom of every launcher screen: what happened on the
/// left, what Return does and the actions on the right.
pub struct ActionBar {
    pub view: Retained<Shape>,
    pub primary: Retained<PushButton>,
    pub actions: Retained<PushButton>,
    feedback: Retained<NSTextField>,
    line: Retained<Shape>,
    shown: RefCell<Option<BarState>>,
}
type BarState = (String, Tone, Option<(String, String)>, bool);
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Plain,
    Success,
    Failure,
}
/// Has VoiceOver say something that is not about the focused control.
pub fn announce(window: &NSWindow, text: &str, urgent: bool) {
    let priority = if urgent { NSAccessibilityPriorityLevel::High } else { NSAccessibilityPriorityLevel::Medium };
    let (text, priority) = (NSString::from_str(text), objc2_foundation::NSNumber::new_isize(priority.0));
    unsafe {
        let info = objc2_foundation::NSDictionary::<NSString, objc2::runtime::AnyObject>::from_slices(
            &[NSAccessibilityAnnouncementKey, NSAccessibilityPriorityKey],
            &[&*text as &objc2::runtime::AnyObject, &*priority as &objc2::runtime::AnyObject],
        );
        NSAccessibilityPostNotificationWithUserInfo(window, NSAccessibilityAnnouncementRequestedNotification, Some(&info));
    }
}
impl ActionBar {
    pub fn new(main: MainThreadMarker, width: f64) -> Self {
        let view = Shape::group(main, rect(0., 0., width, size::ACTION_BAR));
        let line = divider(main, 0., 0., width);
        let feedback = text(main, "", Type::Secondary, Role::Muted);
        let primary = PushButton::new(main, "", "↵", Emphasis::Quiet);
        let actions = PushButton::new(main, "Actions", "⌘K", Emphasis::Quiet);
        for button in [&primary, &actions] {
            // A click leaves the typing where it is.
            button.setRefusesFirstResponder(true);
        }
        feedback.setUsesSingleLineMode(false);
        for child in [&*line as &NSView, &feedback, &primary, &actions] {
            view.addSubview(child);
        }
        let bar = Self { view, primary, actions, feedback, line, shown: RefCell::new(None) };
        bar.layout(width);
        bar
    }
    pub fn set(&self, feedback: &str, tone: Tone, primary: Option<(&str, &str)>, actions: bool) {
        let next = (feedback.to_owned(), tone, primary.map(|(title, keys)| (title.to_owned(), keys.to_owned())), actions);
        if self.shown.borrow().as_ref() == Some(&next) {
            return;
        }
        *self.shown.borrow_mut() = Some(next);
        self.feedback.setStringValue(&NSString::from_str(feedback));
        self.feedback.setAccessibilityLabel(Some(&NSString::from_str(feedback)));
        self.feedback.setTextColor(Some(&color(match tone {
            Tone::Plain => Role::Muted,
            Tone::Success => Role::Success,
            Tone::Failure => Role::Danger,
        })));
        self.primary.setHidden(primary.is_none());
        if let Some((title, keys)) = primary {
            self.primary.label(title, keys);
        }
        self.actions.setHidden(!actions);
        self.layout(self.view.frame().size.width);
    }
    pub fn feedback(&self) -> String {
        self.feedback.stringValue().to_string()
    }
    pub fn layout(&self, width: f64) {
        self.view.setFrameSize(NSSize::new(width, size::ACTION_BAR));
        self.line.setFrame(rect(0., 0., width, size::HAIRLINE));
        // The titles of the buttons end where the rows above them end.
        let mut right = width - space::GUTTER + space::M;
        for button in [&self.actions, &self.primary] {
            if button.isHidden() {
                continue;
            }
            // The message keeps at least a quarter of the bar.
            let own = button.fitting_width().min((right - width / 4.).max(0.));
            button.setFrameSize(NSSize::new(own, size::CONTROL));
            center(button, right - own, size::ACTION_BAR);
            right -= own + space::XS;
        }
        let room = (right - space::GUTTER - space::M).max(0.);
        // A long message takes a second line; the rest is in its tool tip.
        self.feedback.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
        self.feedback.setMaximumNumberOfLines(1);
        self.feedback.sizeToFit();
        let own = self.feedback.frame().size;
        let fits = own.width <= room;
        if !fits {
            self.feedback.setMaximumNumberOfLines(2);
            self.feedback.setPreferredMaxLayoutWidth(room);
        }
        let height = if fits { own.height } else { self.feedback.sizeThatFits(NSSize::new(room, size::ACTION_BAR)).height.min(2. * Type::Secondary.line()) };
        self.feedback.setFrameSize(NSSize::new(if fits { own.width.ceil() } else { room }, height));
        self.feedback.setToolTip((!fits).then(|| self.feedback.stringValue()).as_deref());
        center(&self.feedback, space::GUTTER, size::ACTION_BAR);
    }
}
/// The height of a bar that shows all of a message, on as many lines as needed.
pub fn message_height(message: &str, width: f64) -> f64 {
    let room = NSSize::new((width - 4.).max(1.), 10_000.);
    let text = styled(message, Type::Secondary, Role::Muted);
    let style = NSMutableParagraphStyle::new();
    style.setLineBreakMode(NSLineBreakMode::ByWordWrapping);
    let wrapped = objc2_foundation::NSMutableAttributedString::from_attributed_nsstring(&text);
    let all = objc2_foundation::NSRange::new(0, wrapped.length());
    // SAFETY: a paragraph style is the value of this attribute.
    unsafe { wrapped.addAttribute_value_range(NSParagraphStyleAttributeName, &style, all) };
    let need = wrapped.boundingRectWithSize_options(room, NSStringDrawingOptions::UsesLineFragmentOrigin).size.height.ceil();
    (need + 2. * space::M).max(size::ACTION_BAR)
}
/// What a button of a notice does.
pub type Act = Rc<dyn Fn()>;
define_class!(
    // SAFETY: a button that acts on the first click, as its panel never
    // becomes key; no Drop implementation.
    #[unsafe(super = NSButton)]
    #[thread_kind = MainThreadOnly]
    #[ivars = Act]
    pub struct ToastButton;
    impl ToastButton {
        #[unsafe(method(acceptsFirstMouse:))]
        fn first_mouse(&self, _: Option<&NSEvent>) -> bool { true }
        #[unsafe(method(drawRect:))]
        fn draw(&self, _: NSRect) { draw_button(self, Emphasis::Normal, ""); }
        #[unsafe(method(act:))]
        fn act(&self, _: Option<&AnyObject>) { (self.ivars())(); }
    }
);
impl ToastButton {
    fn new(main: MainThreadMarker, title: &str, act: Act) -> Retained<Self> {
        let button = Self::alloc(main).set_ivars(act);
        let button: Retained<Self> = unsafe { msg_send![super(button), initWithFrame: rect(0., 0., button_width(title, ""), size::CONTROL)] };
        button.setBordered(false);
        button.setTitle(&NSString::from_str(title));
        button.setAccessibilityLabel(Some(&NSString::from_str(title)));
        // SAFETY: the button is its own target and has this method.
        unsafe {
            button.setTarget(Some(&*button));
            button.setAction(Some(sel!(act:)));
        }
        button
    }
}
/// The content of a notice above other apps: how it went, what happened on at
/// most three lines, and one thing to do about it.
pub struct Toast {
    pub view: Retained<Shape>,
    pub message: Retained<NSTextField>,
    pub button: Option<Retained<ToastButton>>,
}
impl Toast {
    pub fn new(main: MainThreadMarker, message: &str, success: bool, action: Option<(&str, Act)>) -> Self {
        const LINES: u8 = 3;
        let button = action.map(|(title, act)| ToastButton::new(main, title, act));
        let x = space::L + size::GLYPH + space::M;
        let right = button.as_ref().map_or(space::L, |button| button.frame().size.width + 2. * space::L);
        let message = paragraph(main, message, Type::Body, Role::Ink, size::TOAST - x - right);
        // What does not fit ends in an ellipsis.
        if let Some(cell) = message.cell() {
            cell.setTruncatesLastVisibleLine(true);
        }
        message.setMaximumNumberOfLines(LINES.into());
        // Lines break at this whole width when they are drawn. `paragraph` keeps
        // a margin that can be a line more, with the text above the middle.
        let own = NSSize::new(message.frame().size.width, message.sizeThatFits(NSSize::new(message.frame().size.width, 10_000.)).height.ceil());
        let tall = own.height.min(f64::from(LINES) * Type::Body.line());
        message.setFrameSize(NSSize::new(own.width, tall));
        let height = (tall + 2. * space::L).max(size::CONTROL + 2. * space::M);
        let view = Shape::new(main, rect(0., 0., size::TOAST, height), Paint { fill: Some(Role::Raised), line: Some(Role::Line), radius: radius::MENU });
        let (name, tone) = if success { ("checkmark.circle.fill", Role::Success) } else { ("exclamationmark.triangle.fill", Role::Danger) };
        if let Some(image) = NSImage::imageWithSystemSymbolName_accessibilityDescription(&NSString::from_str(name), None) {
            let icon = NSImageView::imageViewWithImage(&image, main);
            icon.setContentTintColor(Some(&color(tone)));
            icon.setAccessibilityElement(false);
            icon.setFrameSize(NSSize::new(size::GLYPH, size::GLYPH));
            center(&icon, space::L, height);
            view.addSubview(&icon);
        }
        center(&message, x, height);
        view.addSubview(&message);
        if let Some(button) = &button {
            center(button, size::TOAST - space::L - button.frame().size.width, height);
            view.addSubview(button);
        }
        Self { view, message, button }
    }
}
/// What a list shows when it has nothing: why, what to do, and a way to do it.
pub fn empty_state(main: MainThreadMarker, symbol: &str, title: &str, hint: &str, action: Option<&NSButton>, frame: NSRect) -> Retained<Shape> {
    let root = Shape::group(main, frame);
    let width = (frame.size.width - 2. * space::XL).clamp(0., 380.);
    let heading = paragraph(main, title, Type::Heading, Role::Ink, width);
    let body = paragraph(main, hint, Type::Body, Role::Muted, width);
    let icon = NSImage::imageWithSystemSymbolName_accessibilityDescription(&NSString::from_str(symbol), None)
        .map(|image| {
            let view = NSImageView::imageViewWithImage(&image, main);
            view.setImageScaling(NSImageScaling::ScaleProportionallyUpOrDown);
            view.setContentTintColor(Some(&color(Role::Muted)));
            view.setAccessibilityElement(false);
            view.setFrameSize(NSSize::new(Type::Figure.line(), Type::Figure.line()));
            view
        });
    let mut parts: Vec<(&NSView, f64)> = vec![];
    if let Some(icon) = &icon {
        parts.push((icon, space::M));
    }
    parts.push((&heading, space::XS));
    if !hint.is_empty() {
        parts.push((&body, space::L));
    }
    if let Some(action) = action {
        parts.push((action, 0.));
    }
    let total: f64 = parts.iter().map(|(view, gap)| view.frame().size.height + gap).sum();
    let mut y = ((frame.size.height - total) / 2.).max(space::M).round();
    for (view, gap) in parts {
        let own = view.frame().size;
        view.setFrameOrigin(NSPoint::new(((frame.size.width - own.width) / 2.).round(), y));
        root.addSubview(view);
        y += own.height + gap;
    }
    for label in [&heading, &body] {
        label.setAlignment(NSTextAlignment::Center);
    }
    root
}

// Evidence -------------------------------------------------------------------

/// Draws a view, which need not be in a window, to a PNG at twice its size.
#[cfg(any(test, feature = "test-tools"))]
pub fn png(view: &NSView, appearance: &str) -> Option<Vec<u8>> {
    let appearance = NSAppearance::appearanceNamed(&NSString::from_str(appearance))?;
    view.setAppearance(Some(&appearance));
    let bounds = view.bounds();
    let image = view.bitmapImageRepForCachingDisplayInRect(bounds)?;
    view.cacheDisplayInRect_toBitmapImageRep(bounds, &image);
    let data = unsafe { image.representationUsingType_properties(NSBitmapImageFileType::PNG, &NSDictionary::new()) }?;
    Some(data.to_vec())
}
/// Problems in the direct children of a container: overlapping each other,
/// sticking out, or text that is cut off.
#[cfg(any(test, feature = "test-tools"))]
pub fn layout_problems(root: &NSView) -> Vec<String> {
    let bounds = root.bounds();
    let views: Vec<_> = root.subviews().iter().filter(|view| !view.isHidden() && view.frame().size.width > 0.).collect();
    let name = |view: &NSView| view.accessibilityLabel().map_or_else(|| "unnamed".into(), |label| label.to_string());
    let mut problems = vec![];
    for (index, view) in views.iter().enumerate() {
        let a = view.frame();
        if a.origin.x < -0.5 || a.origin.y < -0.5 || a.origin.x + a.size.width > bounds.size.width + 0.5 || a.origin.y + a.size.height > bounds.size.height + 0.5 {
            problems.push(format!("{} sticks out", name(view)));
        }
        for other in &views[index + 1..] {
            let b = other.frame();
            let overlap = |a0: f64, a1: f64, b0: f64, b1: f64| a1.min(b1) - a0.max(b0) > 0.5;
            if overlap(a.origin.x, a.origin.x + a.size.width, b.origin.x, b.origin.x + b.size.width)
                && overlap(a.origin.y, a.origin.y + a.size.height, b.origin.y, b.origin.y + b.size.height)
            {
                problems.push(format!("{} overlaps {}", name(view), name(other)));
            }
        }
    }
    problems
}
