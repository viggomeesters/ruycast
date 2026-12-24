//! Bounded, nonactivating completion notice. No application activation or
//! keyboard responder changes. Hidden fixtures only render its own content.
use crate::main_loop::Timer;
use objc2::rc::Retained;
use objc2::{MainThreadMarker, MainThreadOnly};
use objc2_app_kit::*;
use objc2_foundation::{ns_string, NSPoint};
use ruycast_native::components::{rect, Toast};
use ruycast_native::connected::PassiveNotice;
use ruycast_native::theme::space;
use std::rc::Rc;

/// Time to read one line; a notice that can be undone stays longer.
const SECONDS: f64 = 5.;
const UNDO_SECONDS: f64 = 10.;

pub struct Service {
    main: MainThreadMarker,
    seen: Option<u64>,
    panel: Option<Retained<NSPanel>>,
    toast: Option<Toast>,
    timer: Option<Timer>,
    success: bool,
}
impl Service {
    pub fn new(main: MainThreadMarker) -> Self {
        Self {
            main,
            seen: None,
            panel: None,
            toast: None,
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
        let panel = NSPanel::initWithContentRect_styleMask_backing_defer(
            NSPanel::alloc(self.main),
            rect(-20000., -20000., 1., 1.),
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
        let undo = notice.undo.map(|removal| {
            let hide = panel.clone();
            let act: Rc<dyn Fn()> = Rc::new(move || {
                hide.orderOut(None);
                undo(removal);
            });
            ("Undo", act)
        });
        panel.setIgnoresMouseEvents(undo.is_none());
        let toast = Toast::new(self.main, &notice.text, notice.success, undo);
        let size = toast.view.frame().size;
        panel.setContentSize(size);
        panel.setContentView(Some(&toast.view));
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
                    f.origin.x + f.size.width - size.width - space::GUTTER,
                    f.origin.y + f.size.height - size.height - space::GUTTER,
                ));
            }
            panel.orderFrontRegardless();
        } else {
            panel.orderOut(None);
        }
        self.success = notice.success;
        self.seen = Some(notice.serial);
        self.toast = Some(toast);
        self.panel = Some(panel);
        self.timer = Some(timer);
        Ok(())
    }
    /// What a mouse finds in the middle of the Undo button, to click on it.
    #[cfg(feature = "test-tools")]
    pub fn undo_under_mouse(&self) -> Result<UndoClick, String> {
        let panel = self.panel.clone().filter(|panel| !panel.ignoresMouseEvents()).ok_or("The notice takes no clicks")?;
        let button = self.toast.as_ref().and_then(|toast| toast.button.clone()).ok_or("The notice has no Undo")?;
        let size = button.bounds().size;
        let point = button.convertPoint_toView(NSPoint::new(size.width / 2., size.height / 2.), None);
        Ok(UndoClick { main: self.main, panel, button, point })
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
            serde_json::json!({"present":true,"layout":layout,"success":self.success,"text":self.toast.as_ref().map(|toast|toast.message.stringValue().to_string()),"serial":self.seen,"windowShown":panel.isVisible(),"appearance":panel.effectiveAppearance().name().to_string(),"canBecomeKey":panel.canBecomeKeyWindow(),"nonactivating":panel.styleMask().contains(NSWindowStyleMask::NonactivatingPanel),"undo":!panel.ignoresMouseEvents(),"ignoresMouse":panel.ignoresMouseEvents(),"height":panel.contentView().map(|v|v.bounds().size.height),"level":panel.level(),"timer":self.timer.as_ref().is_some_and(Timer::valid)}),
        )
    }
}
/// Apart from the service, because the click can make it show another notice.
#[cfg(feature = "test-tools")]
pub struct UndoClick {
    main: MainThreadMarker,
    panel: Retained<NSPanel>,
    button: Retained<ruycast_native::components::ToastButton>,
    point: NSPoint,
}
#[cfg(feature = "test-tools")]
impl UndoClick {
    pub fn press(self) -> Result<(), String> {
        let content = self.panel.contentView().ok_or("Notice content unavailable")?;
        let hit = content.hitTest(self.point).ok_or("Nothing under the mouse")?;
        let button: &NSView = &self.button;
        if !std::ptr::eq(&*hit, button) {
            return Err("Something covers Undo".into());
        }
        let event = |kind, pressure| {
            NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(kind, self.point, NSEventModifierFlags::empty(), 0., self.panel.windowNumber(), None, 1, 1, pressure).ok_or("Mouse event unavailable")
        };
        let (down, up) = (event(NSEventType::LeftMouseDown, 1.)?, event(NSEventType::LeftMouseUp, 0.)?);
        if !hit.acceptsFirstMouse(Some(&down)) {
            return Err("The first click would only wake the notice".into());
        }
        // The button follows the mouse until it is released.
        NSApplication::sharedApplication(self.main).postEvent_atStart(&up, true);
        hit.mouseDown(&down);
        Ok(())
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
