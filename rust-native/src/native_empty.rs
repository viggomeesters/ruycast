//! The one button of an empty list, in the launcher and in Settings. ⌘Return
//! does the same. Plain Return only when the button itself has the keyboard: it
//! may be held down, typed twice, or meant for the rows that are on their way.
use super::*;
use ruycast_native::empty_states::{Act, Clipboard, Empty, List};
use ruycast_native::system_search::Scope;

/// What the launcher lists now, for the words of its empty state.
pub(super) fn launcher(model: &Model, data: &crate::native_surface::SurfaceData, problem: Option<&str>) -> Empty {
    let query = model.query();
    let utility = model.utility_scope().as_deref().and_then(rustcast_core::builtins::history);
    if let Some(clipboard) = model.clipboard() {
        let filtered = clipboard.filter != ruycast_native::clipboard_items::Filter::All;
        let list = Clipboard { enabled: clipboard.enabled, held: clipboard.held, paused: clipboard.paused, filtered, why: &clipboard.empty("") };
        return ruycast_native::empty_states::launcher(List::Clipboard(list), query, problem, data.denied, data.file_index);
    }
    let list = if model.script_result().is_some() {
        List::Results
    } else if let Some(mode) = utility {
        List::Utility(mode)
    } else {
        List::Launcher(data.launcher_scope, data.system_scope.filter(|scope| *scope != Scope::MainTabs))
    };
    ruycast_native::empty_states::launcher(list, query, problem, data.denied, data.file_index)
}
/// The empty list that is on screen.
pub(crate) struct Shown {
    empty: Empty,
    frame: NSRect,
    view: Retained<ui::Shape>,
    button: Option<Retained<ui::PushButton>>,
}
/// Keeps what is already there; else `attach` puts the new view in its window.
pub(crate) fn show(shown: &RefCell<Option<Shown>>, owner: &Controller, next: Option<(Empty, NSRect)>, attach: impl FnOnce(&NSView)) {
    if shown.borrow().as_ref().map(|old| (&old.empty, old.frame)) == next.as_ref().map(|(empty, frame)| (empty, *frame)) {
        return;
    }
    if let Some(old) = shown.take() {
        old.view.removeFromSuperview();
    }
    let Some((empty, frame)) = next else { return };
    let button = empty.action.map(|(label, _)| {
        let button = ui::PushButton::new(owner.mtm(), label, "⌘↵", ui::Emphasis::Primary);
        button.setFrameSize(NSSize::new(button.fitting_width(), ruycast_native::theme::size::CONTROL));
        // SAFETY: the controller owns the window of the button and outlives it.
        unsafe {
            button.setTarget(Some(owner));
            button.setAction(Some(sel!(emptyAction:)));
        }
        button
    });
    let view = ui::empty_state(owner.mtm(), empty.symbol, &empty.title, &empty.hint, button.as_deref().map(|button| &***button), frame);
    attach(&view);
    shown.replace(Some(Shown { empty, frame, view, button }));
}
impl Shown {
    pub(crate) fn view(&self) -> &NSView {
        &self.view
    }
    pub(crate) fn text(&self) -> Vec<String> {
        self.empty.text()
    }
    pub(crate) fn act(&self) -> Option<Act> {
        self.empty.action.map(|(_, act)| act)
    }
    pub(crate) fn button(&self) -> Option<Retained<ui::PushButton>> {
        self.button.clone()
    }
}
impl Controller {
    fn empty_act(&self) -> Option<Act> {
        let state = self.ivars();
        match &state.toolbar {
            Some(toolbar) => toolbar.empty.borrow().as_ref().and_then(Shown::act),
            None => state.chrome.as_ref().and_then(|chrome| chrome.empty.borrow().as_ref().and_then(Shown::act)),
        }
    }
    fn empty_button(&self) -> Option<Retained<ui::PushButton>> {
        let state = self.ivars();
        match &state.toolbar {
            Some(toolbar) => toolbar.empty.borrow().as_ref().and_then(Shown::button),
            None => state.chrome.as_ref().and_then(|chrome| chrome.empty.borrow().as_ref().and_then(Shown::button)),
        }
    }
    #[cfg(feature = "test-tools")]
    pub(super) fn focus_empty(&self) -> bool {
        self.empty_button().is_some_and(|button| self.ivars().panel.makeFirstResponder(Some(&button)))
    }
    #[cfg(feature = "test-tools")]
    pub(super) fn press_empty(&self) -> bool {
        // SAFETY: the owned button targets this live controller.
        self.empty_button().map(|button| unsafe { button.performClick(None) }).is_some()
    }
    /// The button was pressed. A click is taking part in what a link opened,
    /// unless it may still have been meant for the app with the link.
    pub(super) fn empty_clicked(&self) {
        use ruycast_native::connected::Action;
        let (waits, connection) = match &*self.ivars().session.borrow() {
            Model::Live { view, connection } => (view.waits, connection.clone()),
            Model::Fixture(_) => return,
        };
        if let Some(since) = waits {
            connection.action(Action::Join);
            if since.elapsed() < ruycast_native::session::GUEST_WAIT {
                return;
            }
        }
        self.empty_action();
    }
    fn empty_action(&self) {
        let Some(act) = self.empty_act() else { return };
        let state = self.ivars();
        let clipboard = |operation: &str| {
            let model = state.session.borrow();
            if let Some(clipboard) = model.clipboard() {
                model.clipboard_action(operation, None, clipboard.revision, model.epoch(), model.dismissal());
            }
        };
        match act {
            Act::Named(name) => state.session.borrow_mut().named(name, false, None),
            Act::ClearSearch => {
                state.input.setStringValue(ns_string!(""));
                state.session.borrow_mut().set_query("");
                self.reconcile();
            }
            Act::SearchAll => self.leave_scope(),
            Act::ClipboardFilter => clipboard("filter:All"),
            Act::ClipboardResume => clipboard("pause"),
            Act::Reload => {
                let token = state.session.borrow().script_result().map(|result| result.token);
                if let Some(token) = token {
                    self.result_control(token, "reload");
                }
            }
            Act::Accessibility => {
                state.settings.open_accessibility(self.hidden_fixture());
            }
            Act::Spotlight => {
                state.settings.open_spotlight(self.hidden_fixture());
            }
            Act::AllCommands => self.library_navigate("filter", "all"),
        }
    }
    /// The keys of the button. True when the key is used up.
    pub(super) fn empty_key(&self, event: &NSEvent) -> bool {
        let state = self.ivars();
        if event.r#type() != NSEventType::KeyDown || ![36, 76].contains(&event.keyCode()) || self.empty_act().is_none() {
            return false;
        }
        let flags = event.modifierFlags().intersection(NSEventModifierFlags::DeviceIndependentFlagsMask) & !(NSEventModifierFlags::Function | NSEventModifierFlags::NumericPad);
        let focused = state.panel.firstResponder().is_some_and(|first| {
            self.empty_button().is_some_and(|button| {
                let view: &NSView = &button;
                std::ptr::eq(Retained::as_ptr(&first).cast::<NSView>(), view)
            })
        });
        if !(flags == NSEventModifierFlags::Command || focused && flags.is_empty()) || self.menu_composing() {
            return false;
        }
        let model = state.session.borrow();
        let Model::Live { view, connection } = &*model else { return false };
        if view.editor.is_some() || view.actions_open {
            return false;
        }
        // Only for exactly the text that is typed, and never for a link.
        let current = !event.isARepeat()
            && view.visible
            && connection.view().waits.is_none()
            && model.row_count() == 0
            && model.query() == state.input.stringValue().to_string()
            && view.epoch == connection.latest_epoch()
            && view.dismissal == connection.latest_dismissal();
        drop(model);
        if current {
            self.empty_action();
        }
        true
    }
}
