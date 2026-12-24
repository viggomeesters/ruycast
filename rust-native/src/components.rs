//! The building blocks of every screen, drawn only from `theme`. Colors follow
//! the appearance by themselves: light, dark, graphite and Increase Contrast.
//! Main thread only, as all of AppKit.
use crate::theme::{radius, size, space, Colors, Look, Rgba, Type};
use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{define_class, msg_send, AnyThread, DefinedClass, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::*;
use objc2_foundation::{
    NSAttributedString, NSDictionary, NSPoint, NSRect, NSSize, NSString,
};
use std::cell::{Cell, RefCell};
use std::ptr::NonNull;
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
    Fill,
    Selected,
    Line,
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
            Self::Fill => c.fill,
            Self::Selected => c.selected,
            Self::Line => c.line,
            Self::Accent => c.accent,
            Self::OnAccent => c.on_accent,
            Self::Success => c.success,
            Self::Danger => c.danger,
        }
    }
}
fn look(appearance: &NSAppearance) -> Look {
    let name = appearance.name().to_string().to_lowercase();
    let workspace = NSWorkspace::sharedWorkspace();
    #[cfg(any(test, feature = "test-tools"))]
    let asked = MORE_CONTRAST.load(Ordering::Relaxed);
    #[cfg(not(any(test, feature = "test-tools")))]
    let asked = false;
    Look {
        dark: name.contains("dark"),
        graphite: GRAPHITE.load(Ordering::Relaxed),
        more_contrast: asked || workspace.accessibilityDisplayShouldIncreaseContrast(),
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
fn redraw(view: &NSView) {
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
fn paint(bounds: NSRect, paint: Paint) {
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
            // Text keeps its contrast: only a little of the desktop shows.
            let alpha = if look.less_transparency || look.more_contrast { 1. } else { 0.90 };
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

/// Key caps for a shortcut as `presentation::shortcut` writes it, with spaces
/// between the keys. VoiceOver reads `spoken` once.
pub fn key_caps(main: MainThreadMarker, keys: &str, spoken: &str) -> Retained<Shape> {
    let group = Shape::group(main, rect(0., 0., 0., size::CAP));
    let mut x = 0.;
    for key in keys.split_whitespace() {
        let label = text(main, key, Type::Caption, Role::Muted);
        label.setAccessibilityElement(false);
        let own = label.frame().size;
        let width = (own.width + 2. * space::XS).max(size::CAP).ceil();
        let cap = Shape::new(main, rect(x, 0., width, size::CAP), Paint { fill: Some(Role::Fill), line: None, radius: radius::CAP });
        cap.setAccessibilityElement(false);
        center(&label, ((width - own.width) / 2.).round(), size::CAP);
        cap.addSubview(&label);
        group.addSubview(&cap);
        x += width + space::XS / 2.;
    }
    group.setFrameSize(NSSize::new((x - space::XS / 2.).max(0.), size::CAP));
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
fn styled(value: &str, role: Type, tone: Role) -> Retained<NSAttributedString> {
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
fn focused(view: &NSView) -> bool {
    view.window().is_some_and(|window| {
        window.isKeyWindow() && window.firstResponder().is_some_and(|first| std::ptr::eq(Retained::as_ptr(&first).cast::<NSView>(), view))
    })
}
fn focus_ring(bounds: NSRect, corner: f64) {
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
    #[unsafe(super = NSButton)]
    #[thread_kind = MainThreadOnly]
    #[ivars = ButtonState]
    pub struct PushButton;
    impl PushButton {
        #[unsafe(method(acceptsFirstResponder))]
        fn accepts(&self) -> bool { self.isEnabled() }
        #[unsafe(method(becomeFirstResponder))]
        fn become_first(&self) -> bool { redraw(self); unsafe { msg_send![super(self), becomeFirstResponder] } }
        #[unsafe(method(resignFirstResponder))]
        fn resign_first(&self) -> bool { redraw(self); unsafe { msg_send![super(self), resignFirstResponder] } }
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
    pub fn emphasize(&self, emphasis: Emphasis) {
        self.ivars().emphasis.set(emphasis);
        redraw(self);
    }
    /// The width that shows the whole title and shortcut.
    pub fn fitting_width(&self) -> f64 {
        let keys = self.ivars().keys.borrow();
        let hint = if keys.is_empty() { 0. } else { styled(&keys, Type::Secondary, Role::Ink).size().width + space::S };
        (styled(&self.title().to_string(), Type::Body, Role::Ink).size().width + hint + 2. * space::M).ceil()
    }
}

// Fields ---------------------------------------------------------------------

define_class!(
    // SAFETY: a cell that only changes where and on what its text is drawn.
    #[unsafe(super = NSTextFieldCell)]
    #[thread_kind = MainThreadOnly]
    #[ivars = ()]
    struct FieldCell;
    impl FieldCell {
        #[unsafe(method(drawingRectForBounds:))]
        fn drawing(&self, bounds: NSRect) -> NSRect {
            let height = (Type::Body.line() + 1.).min(bounds.size.height);
            rect(
                bounds.origin.x + space::S - 2.,
                bounds.origin.y + ((bounds.size.height - height) / 2.).round(),
                (bounds.size.width - 2. * space::S + 4.).max(0.),
                height,
            )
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
/// Gives a one-line text field the shared look and centers its text.
pub fn dress_field(main: MainThreadMarker, field: &NSTextField) {
    let cell = FieldCell::alloc(main).set_ivars(());
    let cell: Retained<FieldCell> = unsafe { msg_send![super(cell), initTextCell: &*field.stringValue()] };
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
    field.setCell(Some(&cell));
    field.setFocusRingType(NSFocusRingType::None);
    redraw(field);
}

// Rows -----------------------------------------------------------------------

pub enum Accessory {
    /// Plain muted text, such as the kind of a result.
    Note(String),
    /// A shortcut and how VoiceOver says it.
    Keys(String, String),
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
/// Icon, title, subtitle and accessories on one line. When space runs out the
/// subtitle goes first, then the title is shortened; accessories stay whole
/// while they leave the title a third of the row.
pub fn list_row(main: MainThreadMarker, row: &Row<'_>, width: f64) -> Retained<Shape> {
    let height = row.height();
    let root = Shape::group(main, rect(0., 0., width, height));
    let mut x = space::M;
    if let Some(icon) = row.icon {
        let view = NSImageView::imageViewWithImage(icon, main);
        view.setImageScaling(NSImageScaling::ScaleProportionallyUpOrDown);
        view.setContentTintColor(Some(&color(Role::Muted)));
        view.setAccessibilityElement(false);
        let side = if icon.isTemplate() { size::GLYPH } else { size::ICON };
        view.setFrameSize(NSSize::new(side, side));
        center(&view, x + (size::ICON - side) / 2., height);
        root.addSubview(&view);
    }
    x += size::ICON + space::M;
    let mut right = width - space::M;
    for accessory in row.accessories.iter().rev() {
        let view: Retained<NSView> = match accessory {
            Accessory::Note(note) => text(main, note, Type::Secondary, Role::Muted).into_super().into_super(),
            Accessory::Keys(keys, spoken) => key_caps(main, keys, spoken).into_super(),
            Accessory::Tag(tag) => {
                let label = text(main, tag, Type::Caption, Role::Muted);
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
        right -= space::S;
    }
    let room = (right - x).max(0.);
    let title = text(main, row.title, Type::BodyStrong, if row.enabled { Role::Ink } else { Role::Muted });
    let own = title.frame().size;
    let title_width = own.width.ceil().min(room);
    title.setFrameSize(NSSize::new(title_width, own.height));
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

// Feedback -------------------------------------------------------------------

/// The one bar at the bottom of every launcher screen: what happened on the
/// left, what Return does and the actions on the right.
pub struct ActionBar {
    pub view: Retained<Shape>,
    pub primary: Retained<PushButton>,
    pub actions: Retained<PushButton>,
    feedback: Retained<NSTextField>,
    line: Retained<Shape>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Plain,
    Success,
    Failure,
}
impl ActionBar {
    pub fn new(main: MainThreadMarker, width: f64) -> Self {
        let view = Shape::group(main, rect(0., 0., width, size::ACTION_BAR));
        let line = divider(main, 0., 0., width);
        let feedback = text(main, "", Type::Secondary, Role::Muted);
        let primary = PushButton::new(main, "", "↵", Emphasis::Quiet);
        let actions = PushButton::new(main, "Actions", "⌘K", Emphasis::Quiet);
        for child in [&*line as &NSView, &feedback, &primary, &actions] {
            view.addSubview(child);
        }
        let bar = Self { view, primary, actions, feedback, line };
        bar.layout(width);
        bar
    }
    pub fn set(&self, feedback: &str, tone: Tone, primary: Option<(&str, &str)>, actions: bool) {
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
    pub fn layout(&self, width: f64) {
        self.view.setFrameSize(NSSize::new(width, size::ACTION_BAR));
        self.line.setFrame(rect(0., 0., width, size::HAIRLINE));
        let mut right = width - space::S;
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
        self.feedback.sizeToFit();
        let own = self.feedback.frame().size;
        self.feedback.setFrameSize(NSSize::new((right - space::GUTTER - space::M).clamp(0., own.width.ceil()), own.height));
        center(&self.feedback, space::GUTTER, size::ACTION_BAR);
    }
}
/// What a list shows when it has nothing: why, what to do, and a way to do it.
pub fn empty_state(main: MainThreadMarker, symbol: &str, title: &str, hint: &str, action: Option<&PushButton>, frame: NSRect) -> Retained<Shape> {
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
        action.setFrameSize(NSSize::new(action.fitting_width(), size::CONTROL));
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
