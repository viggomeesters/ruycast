//! Bounded, nonactivating completion notice. No application activation or
//! keyboard responder changes. Hidden fixtures only render its own content.
use crate::main_loop::Timer;
use objc2::rc::Retained;
use objc2::{define_class, msg_send, sel, DefinedClass, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::*;
use objc2_foundation::{ns_string, NSPoint, NSRect, NSSize};
use ruycast_native::components::{color, draw_button, paragraph, rect, Emphasis, Paint, PushButton, Role, Shape};
use ruycast_native::connected::PassiveNotice;
use ruycast_native::theme::{radius, size, space, Type};
use std::rc::Rc;

const WIDTH: f64 = 380.;
/// Time to read one line; a notice that can be undone stays longer.
const SECONDS: f64 = 5.;
const UNDO_SECONDS: f64 = 10.;

define_class!(
    // SAFETY: a button that acts on the first click, as its panel never
    // becomes key; no Drop implementation.
    #[unsafe(super=NSButton)]
    #[thread_kind=MainThreadOnly]
    #[ivars=Rc<dyn Fn()>]
    struct UndoButton;
    impl UndoButton {
        #[unsafe(method(acceptsFirstMouse:))]
        fn first_mouse(&self, _: Option<&NSEvent>) -> bool { true }
        #[unsafe(method(drawRect:))]
        fn draw(&self, _: NSRect) { draw_button(self, Emphasis::Normal, ""); }
        #[unsafe(method(undo:))]
        fn undo(&self, _: Option<&objc2_foundation::NSObject>) { (self.ivars())(); }
    }
);
fn undo_button(main: MainThreadMarker, act: Rc<dyn Fn()>) -> Retained<UndoButton> {
    let button = UndoButton::alloc(main).set_ivars(act);
    let width = PushButton::new(main, "Undo", "", Emphasis::Normal).fitting_width();
    let button: Retained<UndoButton> = unsafe { msg_send![super(button), initWithFrame: rect(0., 0., width, size::CONTROL)] };
    button.setBordered(false);
    button.setTitle(ns_string!("Undo"));
    button.setAccessibilityLabel(Some(ns_string!("Undo")));
    unsafe {
        button.setTarget(Some(&*button));
        button.setAction(Some(sel!(undo:)));
    }
    button
}
pub struct Service {
    main: MainThreadMarker,
    seen: Option<u64>,
    panel: Option<Retained<NSPanel>>,
    label: Option<Retained<NSTextField>>,
    timer: Option<Timer>,
    success: bool,
}
impl Service {
    pub fn new(main: MainThreadMarker) -> Self {
        Self {
            main,
            seen: None,
            panel: None,
            label: None,
            timer: None,
            success: false,
        }
    }
    pub fn show(
        &mut self,
        notice: &PassiveNotice,
        hidden: bool,
        appearance: &NSAppearance,
        undo: impl Fn(u64) + 'static,
        live: impl Fn() -> bool,
    ) -> Result<(), String> {
        if !live() || self.seen == Some(notice.serial) {
            return Ok(());
        }
        self.timer.take();
        if let Some(panel) = self.panel.take() {
            panel.orderOut(None);
        }
        let bounds = NSRect::new(NSPoint::new(-20000., -20000.), NSSize::new(WIDTH, 88.));
        let panel = NSPanel::initWithContentRect_styleMask_backing_defer(
            NSPanel::alloc(self.main),
            bounds,
            NSWindowStyleMask::Borderless | NSWindowStyleMask::NonactivatingPanel,
            NSBackingStoreType::Buffered,
            false,
        );
        unsafe {
            panel.setReleasedWhenClosed(false);
        }
        panel.setTitle(ns_string!("Ruycast"));
        panel.setOpaque(false);
        panel.setBackgroundColor(Some(&NSColor::clearColor()));
        panel.setLevel(NSStatusWindowLevel);
        panel.setHasShadow(true);
        panel.setAppearance(Some(appearance));
        let button = notice.undo.map(|removal| {
            let hide = panel.clone();
            undo_button(self.main, Rc::new(move || {
                hide.orderOut(None);
                undo(removal);
            }))
        });
        panel.setIgnoresMouseEvents(button.is_none());
        let text_at = space::L + size::GLYPH + space::M;
        let right = button.as_ref().map_or(space::L, |button| button.frame().size.width + 2. * space::L);
        let label = paragraph(self.main, &notice.text, Type::Body, Role::Ink, WIDTH - text_at - right);
        label.setMaximumNumberOfLines(3);
        let text_height = label.frame().size.height.min(3. * Type::Body.line());
        label.setFrameSize(NSSize::new(label.frame().size.width, text_height));
        let height = (text_height + 2. * space::L).max(size::CONTROL + 2. * space::M);
        let content = Shape::new(self.main, rect(0., 0., WIDTH, height), Paint { fill: Some(Role::Raised), line: Some(Role::Line), radius: radius::MENU });
        let symbol = if notice.success { ns_string!("checkmark.circle.fill") } else { ns_string!("exclamationmark.triangle.fill") };
        if let Some(image) = NSImage::imageWithSystemSymbolName_accessibilityDescription(symbol, None) {
            let icon = NSImageView::imageViewWithImage(&image, self.main);
            icon.setContentTintColor(Some(&color(if notice.success { Role::Success } else { Role::Danger })));
            icon.setAccessibilityElement(false);
            icon.setFrame(rect(space::L, ((height - size::GLYPH) / 2.).round(), size::GLYPH, size::GLYPH));
            content.addSubview(&icon);
        }
        label.setFrameOrigin(NSPoint::new(text_at, ((height - text_height) / 2.).round()));
        content.addSubview(&label);
        if let Some(button) = &button {
            button.setFrameOrigin(NSPoint::new(WIDTH - space::L - button.frame().size.width, ((height - size::CONTROL) / 2.).round()));
            content.addSubview(button);
        }
        panel.setContentSize(NSSize::new(WIDTH, height));
        panel.setContentView(Some(&content));
        let later = panel.clone();
        let timer = Timer::new_default(self.main, if notice.undo.is_some() { UNDO_SECONDS } else { SECONDS }, move || later.orderOut(None))?;
        if !live() {
            return Ok(());
        }
        if !hidden {
            let mouse = NSEvent::mouseLocation();
            let screens = NSScreen::screens(self.main);
            let screen = screens
                .iter()
                .find(|screen| {
                    let f = screen.frame();
                    mouse.x >= f.origin.x
                        && mouse.x < f.origin.x + f.size.width
                        && mouse.y >= f.origin.y
                        && mouse.y < f.origin.y + f.size.height
                })
                .or_else(|| screens.firstObject());
            if let Some(screen) = screen {
                let f = screen.visibleFrame();
                panel.setFrameOrigin(NSPoint::new(
                    f.origin.x + f.size.width - 400.,
                    f.origin.y + f.size.height - height - 20.,
                ));
            }
            panel.orderFrontRegardless();
        } else {
            panel.orderOut(None);
        }
        self.success = notice.success;
        self.seen = Some(notice.serial);
        self.label = Some(label);
        self.panel = Some(panel);
        self.timer = Some(timer);
        Ok(())
    }
    #[cfg(feature = "test-tools")]
    pub fn probe(&self, path: Option<&std::path::Path>) -> Result<serde_json::Value, String> {
        let Some(panel) = &self.panel else {
            return Ok(serde_json::json!({"present":false}));
        };
        if let Some(path) = path {
            let view = panel.contentView().ok_or("Notice content unavailable")?;
            view.layoutSubtreeIfNeeded();
            let bitmap = view
                .bitmapImageRepForCachingDisplayInRect(view.bounds())
                .ok_or("Notice render allocation failed")?;
            view.cacheDisplayInRect_toBitmapImageRep(view.bounds(), &bitmap);
            let data = unsafe {
                bitmap.representationUsingType_properties(
                    NSBitmapImageFileType::PNG,
                    &objc2_foundation::NSDictionary::new(),
                )
            }
            .ok_or("Notice PNG encoding failed")?;
            std::fs::write(path, unsafe { data.as_bytes_unchecked() })
                .map_err(|e| e.to_string())?;
        }
        let layout = panel.contentView().map(|view| ruycast_native::layout_parts::read(&view, None));
        Ok(
            serde_json::json!({"present":true,"layout":layout,"success":self.success,"text":self.label.as_ref().map(|l|l.stringValue().to_string()),"serial":self.seen,"windowShown":panel.isVisible(),"appearance":panel.effectiveAppearance().name().to_string(),"canBecomeKey":panel.canBecomeKeyWindow(),"nonactivating":panel.styleMask().contains(NSWindowStyleMask::NonactivatingPanel),"undo":!panel.ignoresMouseEvents(),"ignoresMouse":panel.ignoresMouseEvents(),"height":panel.contentView().map(|v|v.bounds().size.height),"level":panel.level(),"timer":self.timer.as_ref().is_some_and(Timer::valid)}),
        )
    }
}
impl Drop for Service {
    fn drop(&mut self) {
        self.timer.take();
        if let Some(panel) = &self.panel {
            panel.orderOut(None);
        }
    }
}
