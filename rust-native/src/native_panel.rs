//! The window of the launcher and of Settings: when it may show, the keys it
//! passes on, and the hidden one that waits to open fast.
use super::*;

define_class!(
    // SAFETY: NSView drawing remains on AppKit's main thread.
    #[unsafe(super = NSView)]
    #[thread_kind = MainThreadOnly]
    #[ivars=PaletteStyle]
    pub(super) struct PaletteContent;
    impl PaletteContent {
        #[unsafe(method(drawRect:))]
        fn draw(&self, _dirty: NSRect) {
            let _timing = ruycast_native::performance_trace::shared().scope(ruycast_native::performance_trace::Stage::HostDraw);
            let bounds=self.bounds();
            // The launcher's ground is a view of its own below the content.
            if self.ivars().launcher { return; }
            ui::color(ui::Role::Window).setFill();
            NSRectFill(bounds);
        }
    }
);
pub(super) struct PaletteStyle {
    pub(super) launcher: bool,
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ResidentWindow {
    Unordered,
    Parked,
    Revealing,
}
#[derive(PartialEq, Eq)]
pub(super) enum LauncherOpening {
    Ordered,
    Reused,
    Dismissed,
}
pub(super) struct PanelState {
    pub(super) failed: Cell<bool>,
    pub(super) owner: RefCell<Option<Weak<Controller>>>,
    pub(super) management: bool,
    pub(super) ordering_allowed: bool,
    pub(super) resident: Cell<ResidentWindow>,
    pub(super) blocked_orders: Cell<u64>,
    /// Where the caret was in a search field, and its text, when the text beside
    /// the list took the keyboard.
    pub(super) caret: RefCell<Option<(usize, Retained<NSString>)>>,
    #[cfg(feature = "test-tools")]
    pub(super) hidden_repairs: Cell<u64>,
    #[cfg(feature = "test-tools")]
    pub(super) last_hidden_repair: RefCell<Option<serde_json::Value>>,
}
define_class!(
    // SAFETY: NSPanel subclass with no additional ivars or Drop implementation.
    #[unsafe(super = NSPanel)]
    #[thread_kind = MainThreadOnly]
    #[ivars = PanelState]
    pub(super) struct PalettePanel;
    impl PalettePanel {
        #[unsafe(method(makeFirstResponder:))]
        fn focus(&self, next: Option<&NSResponder>) -> bool {
            if next.is_some_and(crate::native_clipboard::is_text) {
                let field = self.firstResponder().and_then(|old| old.downcast::<NSTextView>().ok()).filter(|text| text.isFieldEditor());
                if let Some(text) = field {
                    let range = text.selectedRange();
                    // A new selection would not say where typing goes on.
                    *self.ivars().caret.borrow_mut() = (range.length == 0).then(|| (range.location, objc2_foundation::NSCopying::copy(&*text.string())));
                }
            }
            unsafe { msg_send![super(self), makeFirstResponder: next] }
        }
        #[unsafe(method(orderBack:))]
        fn order_back(&self,sender:Option<&objc2::runtime::AnyObject>){
            if !self.ivars().ordering_allowed {self.ivars().blocked_orders.set(self.ivars().blocked_orders.get()+1);return;}
            unsafe{let _:()=msg_send![super(self),orderBack:sender];}
        }
        #[unsafe(method(orderFront:))]
        fn order_front(&self,sender:Option<&objc2::runtime::AnyObject>){
            if !self.ivars().ordering_allowed {self.ivars().blocked_orders.set(self.ivars().blocked_orders.get()+1);return;}
            unsafe{let _:()=msg_send![super(self),orderFront:sender];}
        }
        #[unsafe(method(makeKeyAndOrderFront:))]
        fn key_front(&self,sender:Option<&objc2::runtime::AnyObject>){
            if !self.ivars().ordering_allowed {self.ivars().blocked_orders.set(self.ivars().blocked_orders.get()+1);return;}
            unsafe{let _:()=msg_send![super(self),makeKeyAndOrderFront:sender];}
        }
        #[unsafe(method(orderFrontRegardless))]
        fn front_regardless(&self){
            if !self.ivars().ordering_allowed {self.ivars().blocked_orders.set(self.ivars().blocked_orders.get()+1);return;}
            unsafe{let _:()=msg_send![super(self),orderFrontRegardless];}
        }
        #[unsafe(method(makeKeyWindow))]
        fn make_key(&self) {
            let state = self.ivars();
            if !state.ordering_allowed {
                state.blocked_orders.set(state.blocked_orders.get() + 1);
                return;
            }
            let _timing = (!state.management).then(|| {
                use ruycast_native::performance_trace::{shared, Stage};
                shared().scope(Stage::LauncherMakeKey)
            });
            unsafe { let _: () = msg_send![super(self), makeKeyWindow]; }
        }
        #[unsafe(method(orderWindow:relativeTo:))]
        fn order(&self, place: NSWindowOrderingMode, relative: objc2_foundation::NSInteger) {
            let state = self.ivars();
            if !state.ordering_allowed && place != NSWindowOrderingMode::Out {
                state.blocked_orders.set(state.blocked_orders.get() + 1);
                return;
            }
            let _timing = (!state.management && place == NSWindowOrderingMode::Above).then(|| {
                use ruycast_native::performance_trace::{shared, Stage};
                shared().scope(Stage::LauncherOrderFront)
            });
            unsafe { let _: () = msg_send![super(self), orderWindow:place, relativeTo:relative]; }
        }
        #[unsafe(method(performKeyEquivalent:))]
        fn edit_key(&self, event: &NSEvent) -> bool {
            if self.ivars().failed.get() { false } else { match catch_unwind(AssertUnwindSafe(|| {
                let owner=self.ivars().owner.borrow().as_ref().and_then(Weak::load);
                if let Some(owner)=&owner {owner.leave_preview(event);}
                if owner.as_ref().is_some_and(|owner|owner.route_key(event)){return true;}
                if crate::native_edit::perform(event, self.firstResponder().as_deref()) { if let Some(owner)=owner{owner.menu_edited();} true }
                else { unsafe { msg_send![super(self), performKeyEquivalent: event] } }
            })) {
                Ok(handled) => handled,
                Err(_) => { self.ivars().failed.set(true); self.orderOut(None); false }
            }}
        }
        #[unsafe(method(sendEvent:))]
        fn send(&self, event: &NSEvent) {
            let owner = self.ivars().owner.borrow().as_ref().and_then(Weak::load);
            if !owner.is_some_and(|owner| owner.guest_event(event) || owner.hold_key(event)) {
                unsafe { let _: () = msg_send![super(self), sendEvent: event]; }
            }
        }
        #[unsafe(method(keyDown:))]
        fn route_down(&self,event:&NSEvent){let owner=self.ivars().owner.borrow().as_ref().and_then(Weak::load);if !owner.is_some_and(|owner|owner.route_key(event)){unsafe{let _:()=msg_send![super(self),keyDown:event];}}}
        #[unsafe(method(orderOut:))]
        fn hide(&self,sender:Option<&NSObject>){
            let owner=self.ivars().owner.borrow().as_ref().and_then(Weak::load);
            if let Some(owner) = owner.as_ref() { owner.stop_outside_monitors(); }
            if let Some(owner) = owner.as_ref() { owner.cancel_performance_input(); }
            if let Some(owner)=owner{owner.ivars().dashboard.retire_dialog();owner.ivars().settings.retire_dialog();owner.ivars().settings.stop_recording();owner.ivars().surface.stop();}
            unsafe{let _:()=msg_send![super(self),orderOut:sender];}
            if self.ivars().resident.replace(ResidentWindow::Unordered) != ResidentWindow::Unordered {
                self.restore_resident_surface();
            }
        }
        #[unsafe(method(resignKeyWindow))]
        fn resigned(&self){
            let owner=self.ivars().owner.borrow().as_ref().and_then(Weak::load);
            if let Some(owner)=owner{owner.ivars().inline_autosave_allowed.set(false);owner.ivars().settings.stop_recording();owner.ivars().surface.stop();}
            unsafe{let _:()=msg_send![super(self),resignKeyWindow];}
        }
        #[unsafe(method(becomeKeyWindow))]
        fn became_key(&self) {
            let state = self.ivars();
            if state.ordering_allowed {
                let _timing = (!state.management).then(|| {
                    use ruycast_native::performance_trace::{shared, Stage};
                    shared().scope(Stage::LauncherBecomeKey)
                });
                unsafe { let _: () = msg_send![super(self), becomeKeyWindow]; }
            } else {
                state.blocked_orders.set(state.blocked_orders.get() + 1);
            }
            if let Some(owner) = state.owner.borrow().as_ref().and_then(Weak::load) {
                owner.ivars().inline_autosave_allowed.set(true);
            }
        }
        #[unsafe(method(canBecomeKeyWindow))]
        fn can_become_key(&self) -> bool {
            self.ivars().ordering_allowed && self.ivars().resident.get() != ResidentWindow::Parked
        }
        #[unsafe(method(canBecomeMainWindow))]
        fn can_become_main(&self) -> bool {self.ivars().management && self.ivars().ordering_allowed}
        #[unsafe(method(close))]
        fn close_window(&self){
            let owner=self.ivars().owner.borrow().as_ref().and_then(Weak::load);
            if let Some(owner)=owner{owner.guard_callback(||{
                owner.cancel_resident_preparation();
                owner.ivars().session.borrow_mut().hide_palette();
                owner.ivars().surface.stop();
                owner.reconcile();
            });}
            if self.ivars().resident.get() != ResidentWindow::Unordered {
                self.orderOut(None);
            }
            unsafe{let _:()=msg_send![super(self),close];}
        }
    }
);
impl PalettePanel {
    fn restore_resident_surface(&self) {
        if let Some(content) = self.contentView() {
            content.setHidden(false);
        }
        self.setIgnoresMouseEvents(false);
        self.setAlphaValue(1.);
    }

    pub(super) fn prepare_resident(&self) {
        let state = self.ivars();
        if !state.ordering_allowed || state.management || self.isVisible() || self.isKeyWindow() {
            return;
        }
        state.resident.set(ResidentWindow::Parked);
        self.setAlphaValue(0.);
        self.setIgnoresMouseEvents(true);
        if let Some(content) = self.contentView() {
            content.setHidden(true);
        }
        self.orderFrontRegardless();
        if !self.isVisible() || self.isKeyWindow() {
            self.orderOut(None);
        }
    }

    pub(super) fn show_launcher(&self, reuse: bool, run: Option<ruycast_native::performance_trace::OpeningRun>) -> LauncherOpening {
        let state = self.ivars();
        if state.resident.get() == ResidentWindow::Parked {
            let eligible = ruycast_native::performance_trace::shared().measure(
                ruycast_native::performance_trace::Stage::LauncherParkedCheck,
                || reuse && self.isVisible() && self.isOnActiveSpace(),
            );
            if eligible {
                state.resident.set(ResidentWindow::Revealing);
                self.makeKeyWindow();
                // A synchronous window callback may already have dismissed it.
                if state.resident.get() != ResidentWindow::Revealing {
                    return LauncherOpening::Dismissed;
                }
                if self.isKeyWindow() {
                    // Another window of this level, such as the webcam, may have
                    // come in front meanwhile, and the key window does not move.
                    ruycast_native::performance_trace::shared().measure_opening(
                        run, ruycast_native::performance_trace::OpeningPhase::Raise, || self.orderFrontRegardless(),
                    );
                    if state.resident.get() != ResidentWindow::Revealing {
                        return LauncherOpening::Dismissed;
                    }
                    state.resident.set(ResidentWindow::Unordered);
                    self.restore_resident_surface();
                    return LauncherOpening::Reused;
                }
            }
            // This is the hidden window only. Preserve the newly reconciled
            // views and outside-click monitor for the ordinary open below.
            ruycast_native::performance_trace::shared().measure(ruycast_native::performance_trace::Stage::LauncherParkedFallback, || {
                unsafe { let _: () = msg_send![super(self), orderOut:Option::<&NSObject>::None]; }
                state.resident.set(ResidentWindow::Unordered);
                self.restore_resident_surface();
            });
        }
        self.makeKeyAndOrderFront(None);
        LauncherOpening::Ordered
    }

    pub(super) fn reorder_launcher(&self) {
        if !self.isOnActiveSpace() {
            unsafe { let _: () = msg_send![super(self), orderOut:Option::<&NSObject>::None]; }
        }
        self.makeKeyAndOrderFront(None);
    }

    // Fixture isolation, not a visibility getter: preserve every real transition.
    // The offscreen panel remains unable to become key/main. No editor stop,
    // reconciliation or callbacks are initiated by this policy boundary.
    #[cfg(feature = "test-tools")]
    pub(super) fn enforce_hidden_fixture(&self) {
        if self.ivars().ordering_allowed || !self.isVisible() {
            return;
        }
        let frame = self.frame();
        self.ivars()
            .hidden_repairs
            .set(self.ivars().hidden_repairs.get() + 1);
        *self.ivars().last_hidden_repair.borrow_mut() = Some(serde_json::json!({
            "phase":"apply-view", "visibleBefore":true, "keyBefore":self.isKeyWindow(),
            "mainBefore":self.isMainWindow(),"x":frame.origin.x,"y":frame.origin.y,
            "width":frame.size.width,"height":frame.size.height
        }));
        unsafe {
            let _: () = msg_send![super(self),orderOut:Option::<&NSObject>::None];
        }
    }
    #[cfg(feature = "test-tools")]
    pub(super) fn fixture_force_visible(&self) -> Result<(), String> {
        let frame = self.frame();
        if self.ivars().ordering_allowed || frame.origin.x > -10000. || frame.origin.y > -10000. {
            return Err("Only an own offscreen hidden fixture may exercise ordering.".into());
        }
        unsafe {
            let _: () =
                msg_send![super(self),orderWindow:NSWindowOrderingMode::Above,relativeTo:0isize];
        }
        Ok(())
    }
}
define_class!(
    // SAFETY: Main-thread table; local mouse events resolve the current row
    // before sending the target action. Empty space has no action.
    #[unsafe(super = NSTableView)]
    #[thread_kind = MainThreadOnly]
    #[ivars = Cell<bool>]
    pub(super) struct ResultTable;
    impl ResultTable {
        #[cfg(feature = "test-tools")]
        #[unsafe(method(reloadData))]
        fn count_full_reload(&self) {
            crate::native_rows::record_website_work(|work| work.full_reloads += 1);
            unsafe { let _: () = msg_send![super(self), reloadData]; }
        }
        #[cfg(feature = "test-tools")]
        #[unsafe(method(reloadDataForRowIndexes:columnIndexes:))]
        fn count_partial_reload(&self, rows: &NSIndexSet, columns: &NSIndexSet) {
            crate::native_rows::record_website_work(|work| {
                work.partial_reloads += 1;
                work.requested_rows += rows.count();
            });
            unsafe { let _: () = msg_send![super(self), reloadDataForRowIndexes: rows, columnIndexes: columns]; }
        }
        #[unsafe(method(acceptsFirstResponder))]
        fn accepts_first_responder(&self) -> bool { false }
        #[unsafe(method(mouseDown:))]
        fn clicked(&self, event: &NSEvent) {
            if self.ivars().get() { return; }
            let result = catch_unwind(AssertUnwindSafe(|| {
                let point = self.convertPoint_fromView(event.locationInWindow(), None);
                let row = self.rowAtPoint(point);
                if row < 0 { return; }
                let owner=self.target().and_then(|owner|owner.downcast::<Controller>().ok());
                if let Some(owner)=owner{if owner.ivars().session.borrow().script_result().is_some() && owner.ivars().panel.firstResponder().and_then(|r|r.downcast_ref::<NSTextView>().map(|t|unsafe{msg_send![t,hasMarkedText]})).unwrap_or(false){return;}let group=owner.ivars().session.borrow().row(row as usize).is_some_and(|r|r.is_group);if group{let name=owner.ivars().session.borrow().management().then(||owner.ivars().session.borrow().row(row as usize).map(|r|r.id.to_string())).flatten();if let Some(name)=name{owner.library_navigate("group",&name);}return;}}
                self.selectRowIndexes_byExtendingSelection(&NSIndexSet::indexSetWithIndex(row as usize), false);
                if let Some(action) = self.action() {
                    unsafe { self.sendAction_to(Some(action), self.target().as_deref()); }
                }
            }));
            if result.is_err() { self.ivars().set(true); if let Some(window) = self.window() { window.orderOut(None); } }
        }
    }
);
impl Controller {
    pub(super) fn cancel_resident_preparation(&self) {
        self.ivars().resident_due.set(None);
        self.ivars().resident_timer.borrow_mut().take();
    }
    pub(super) fn schedule_resident_launcher(&self) {
        let state = self.ivars();
        let Some(keyboard) = state.keyboard.borrow().as_ref().cloned().filter(|k| !k.paused()) else {
            return;
        };
        let generation = {
            let model = state.session.borrow();
            let Some(connection) = model.os_connection() else { return; };
            (model.show_serial(), connection.latest_dismissal())
        };
        self.cancel_resident_preparation();
        state.resident_planned.set(Some(generation));
        let weak = Weak::new(self);
        if let Ok(timer) = crate::main_loop::Timer::new_default(self.mtm(), 0.75, move || {
            if let Some(owner) = weak.load() {
                owner.ivars().resident_due.set(Some(generation));
                keyboard.wake_main();
            }
        }) {
            *state.resident_timer.borrow_mut() = Some(timer);
        }
    }
    pub(super) fn pump_resident_launcher(&self, connection: &ruycast_native::connected::Connection, management_open: bool) {
        let state = self.ivars();
        if management_open || state.keyboard.borrow().as_ref().is_none_or(|k| k.paused()) {
            self.cancel_resident_preparation();
            if state.panel.ivars().resident.get() != ResidentWindow::Unordered {
                state.panel.orderOut(None);
            }
            // Try again once Settings is closed or the keyboard is back.
            state.resident_planned.set(None);
            return;
        }
        if state.resident_due.get().is_none() {
            // However it was closed: Escape, a chosen command, its shortcut or
            // a click outside. One attempt per closing.
            let closed = {
                let model = state.session.borrow();
                (!model.visible()).then(|| (model.show_serial(), connection.latest_dismissal()))
            };
            if state.panel.ivars().resident.get() == ResidentWindow::Unordered
                && closed.is_some() && state.resident_planned.get() != closed
            {
                self.schedule_resident_launcher();
            }
        }
        let Some((show, dismissal)) = state.resident_due.take() else { return; };
        state.resident_timer.borrow_mut().take();
        let published = connection.view();
        let ready = {
            let model = state.session.borrow();
            !model.visible() && model.show_serial() == show
        };
        if ready && !published.visible && published.show_serial == show
            && connection.latest_dismissal() == dismissal
            && !connection.stop_requested()
        {
            if let Some(frame) = state.opened_frame.get().filter(|frame| *frame != state.panel.frame()) {
                // Most likely the size of the next opening too.
                state.panel.setFrame_display(frame, false);
                self.layout_launcher();
            }
            state.panel.prepare_resident();
        }
    }
    pub(super) fn focus_launcher_search(&self, run: Option<ruycast_native::performance_trace::OpeningRun>) -> bool {
        let state = self.ivars();
        let has_focus = || {
            state
                .input
                .currentEditor()
                .zip(state.panel.firstResponder())
                .is_some_and(|(editor, responder)| {
                    std::ptr::eq(&*responder, &*editor as &NSResponder)
                })
        };
        ruycast_native::performance_trace::shared().field_focus(run, has_focus, || {
            state.panel.makeFirstResponder(Some(&state.input))
        })
    }
    /// After the menu the cursor is behind the typed text again.
    pub(super) fn end_selection(&self) {
        if let Some(text) = self.ivars().input.currentEditor().and_then(|editor| editor.downcast::<NSTextView>().ok()) {
            text.setSelectedRange(objc2_foundation::NSRange::new(text.string().length(), 0));
        }
    }
}
