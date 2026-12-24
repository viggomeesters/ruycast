//! Clicks outside the launcher, which close it.
use super::*;

// Main-thread-owned subscriptions. Taking this value out of the controller
// precedes removal, so a callback during removal cannot observe a live lease.
pub(super) struct OutsideMonitors {
    pub(super) generation: u64,
    pub(super) binding: (u64, u64),
    pub(super) global: Option<Retained<objc2::runtime::AnyObject>>,
    pub(super) local: Option<Retained<objc2::runtime::AnyObject>>,
}
impl Drop for OutsideMonitors {
    fn drop(&mut self) {
        if let Some(token) = self.global.take() { unsafe { NSEvent::removeMonitor(&token); } }
        if let Some(token) = self.local.take() { unsafe { NSEvent::removeMonitor(&token); } }
    }
}
impl Controller {
    fn outside_binding(&self) -> Option<(u64, u64)> {
        let state = self.ivars();
        if state.failed.get() || state.outside_stopped.get() || state.panel.ivars().failed.get()
            || state.panel.ivars().management { return None; }
        let model = state.session.borrow();
        if !model.visible() { return None; }
        if let Model::Live { view, connection } = &*model {
            if connection.stop_requested() || connection.stopped()
                || connection.latest_dismissal() != view.dismissal { return None; }
        }
        // Query epochs govern data/actions, not ownership of the still-visible
        // presentation. An outside click must also cancel its pending query.
        Some((model.show_serial(), model.dismissal()))
    }
    pub(super) fn stop_outside_monitors(&self) {
        let old = self.ivars().outside.borrow_mut().take();
        // No RefCell or model borrow spans AppKit's removal call.
        drop(old);
    }
    pub(super) fn reconcile_outside_monitors(&self) {
        let binding = self.outside_binding();
        if self.ivars().outside.borrow().as_ref().map(|m| m.binding) == binding { return; }
        self.stop_outside_monitors();
        let Some(binding) = binding else { return; };
        let Some(generation) = self.ivars().outside_generation.get().checked_add(1) else {
            self.ivars().outside_stopped.set(true);
            return;
        };
        self.ivars().outside_generation.set(generation);
        *self.ivars().outside.borrow_mut() = Some(OutsideMonitors {
            generation, binding, global: None, local: None,
        });
        // Offscreen fixtures exercise the same owned callback route, never OS
        // event subscriptions or somebody else's input/window inventory.
        if !self.ivars().panel.ivars().ordering_allowed { return; }
        let _timing = {
            use ruycast_native::performance_trace::{shared, Stage};
            shared().scope(Stage::LauncherOutsideMonitors)
        };
        let owner = Weak::new(self);
        let global = block2::RcBlock::new(move |_: std::ptr::NonNull<NSEvent>| {
            if MainThreadMarker::new().is_none() { return; }
            if let Some(owner) = owner.load() {
                owner.guard_callback(|| owner.outside_click(generation, None, true));
            }
        });
        let mask = NSEventMask::LeftMouseDown | NSEventMask::RightMouseDown;
        let global = NSEvent::addGlobalMonitorForEventsMatchingMask_handler(mask, &global);
        let owner = Weak::new(self);
        let local = block2::RcBlock::new(move |event: std::ptr::NonNull<NSEvent>| {
            if MainThreadMarker::new().is_some() {
                if let Some(owner) = owner.load() {
                    owner.guard_callback(|| {
                        // AppKit owns this event for the callback's duration.
                        let event = unsafe { event.as_ref() };
                        owner.outside_local_event(generation, event);
                    });
                }
            }
            event.as_ptr()
        });
        let local = unsafe { NSEvent::addLocalMonitorForEventsMatchingMask_handler(mask, &local) };
        // Registration can reenter. Publish handles only to their same live
        // generation; otherwise remove the newly obtained handles immediately.
        let mut pending = OutsideMonitors { generation, binding, global, local };
        if self.outside_binding() == Some(binding) {
            let mut slot = self.ivars().outside.borrow_mut();
            if let Some(current) = slot.as_mut().filter(|m| m.generation == generation) {
                current.global = pending.global.take();
                current.local = pending.local.take();
            }
        }
        drop(pending);
    }
    pub(super) fn outside_click(&self, generation: u64, window: Option<&NSWindow>, global: bool) {
        let captured = self.ivars().outside.borrow().as_ref()
            .filter(|m| m.generation == generation).map(|m| m.binding);
        if captured.is_none() || captured != self.outside_binding() { return; }
        if !global {
            let own: &NSWindow = &self.ivars().panel;
            if window.is_some_and(|window| std::ptr::eq(window, own)) { return; }
            // The Rust action-key view is this exact owned SurfaceBackground,
            // normally inside our panel. No foreign view identifier/class name
            // can claim the action-menu exemption.
            if window.and_then(NSWindow::contentView)
                .is_some_and(|view| self.contains_action_menu(&view)) { return; }
        }
        self.stop_outside_monitors();
        self.ivars().inline_autosave_allowed.set(false);
        self.ivars().session.borrow_mut().hide_palette();
        self.ivars().surface.stop();
        self.ivars().panel.orderOut(None);
        self.reconcile();
    }
    fn contains_action_menu(&self, view: &NSView) -> bool {
        std::ptr::eq(view, &*self.ivars().surface.actions.view as &NSView)
            || view.subviews().iter().any(|child| self.contains_action_menu(&child))
    }
    pub(super) fn outside_local_event(&self, generation: u64, event: &NSEvent) -> *mut NSEvent {
        if matches!(event.r#type(), NSEventType::LeftMouseDown | NSEventType::RightMouseDown) {
            self.outside_click(generation, event.window(self.mtm()).as_deref(), false);
        }
        std::ptr::from_ref(event).cast_mut()
    }
}
