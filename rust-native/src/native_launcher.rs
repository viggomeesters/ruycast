//! The launcher window of the controller: how tall it is, what surrounds the
//! list, and the keys and buttons of the action bar and actions menu.
use super::*;
use crate::native_results::{Bar, Empty, Scope as RowScope};
use crate::native_surface::SurfaceData;
use objc2::Message;
use ruycast_native::components::{self as ui, Tone};
use ruycast_native::connected::InputOperation;
use ruycast_native::launcher_layout::{self, Content, Middle};
use ruycast_native::theme::{size, space};

/// The width of the sort control behind the search field.
const SORT: f64 = 124.;

/// How long a key waits for a menu that does not come.
const MENU_WAIT: f64 = 0.4;
/// Keys typed before the list they are meant for is on screen.
pub(super) struct Held {
    page: u64,
    events: Vec<Retained<NSEvent>>,
}
/// What VoiceOver was told last.
#[derive(Clone, Default)]
pub(super) struct Spoken {
    page: u64,
    item: String,
    problem: String,
}

/// What the rows share, so that a row need not say it again.
pub(super) fn row_scope(model: &Model) -> RowScope {
    if model.clipboard().is_some() {
        RowScope::Clipboard
    } else if model.script_result().is_some() {
        RowScope::Choices
    } else if model.scope_title().is_some() && !model.run_inline() {
        RowScope::Named
    } else {
        RowScope::All
    }
}
fn message(model: &Model, data: &SurfaceData) -> (String, Tone) {
    let text = model.message().to_owned();
    if text.is_empty() {
        if model.waits() {
            return (ruycast_native::session::LINK_NOTICE.into(), Tone::Plain);
        }
        let input = data.editor.as_ref().filter(|editor| editor.run_inline);
        if input.is_some_and(|editor| editor.input_disabled) {
            return ("This command is disabled".into(), Tone::Plain);
        }
        let date = input.and_then(|editor| editor.task_date.as_ref());
        return (date.map(|date| date.label.clone()).unwrap_or_default(), Tone::Plain);
    }
    let progress = text == "Loading…" || text == ruycast_native::empty_states::KEYCHAIN || text == "Searching…" || (text == "Running…" && model.execution_running());
    let notice = progress || text == ruycast_native::session::LINK_NOTICE || ruycast_native::file_index::is_warning(&text)
        || ruycast_native::password_history::is_loss(&text);
    let tone = if notice { Tone::Plain } else { Tone::Failure };
    (text, tone)
}
/// The bar, unless a form or an empty search field has the window.
fn bar(model: &Model, data: &SurfaceData) -> Option<Bar> {
    let inline = data.editor.as_ref().filter(|editor| editor.run_inline);
    if data.editor.is_some() && inline.is_none() {
        return None;
    }
    let (mut feedback, tone) = message(model, data);
    if tone == Tone::Failure && middle(model, data) == Middle::Empty {
        // The empty list explains it, with more room.
        feedback.clear();
    }
    let primary = if let Some(result) = model.script_result() {
        let ready = !result.detail_visible && !result.busy && result.query_valid && result.selection.is_some();
        ready.then(|| ("Choose".into(), "↵"))
    } else if let Some(editor) = inline {
        Some(if editor.input_disabled {
            ("Expand".into(), "⌘↵")
        } else if editor.command["captureInput"] == true {
            ("Save".into(), "↵")
        } else {
            ("Run".into(), "↵")
        })
    } else {
        model.selected().filter(|row| !row.action.is_empty()).map(|row| (row.action.into(), "↵"))
    };
    let resting = primary.is_none() && feedback.is_empty() && !data.actions_open && model.scope_title().is_none() && model.query().is_empty();
    (!resting).then_some(Bar { feedback, tone, primary, actions: !data.items.is_empty() })
}
fn empty(model: &Model, data: &SurfaceData) -> Empty {
    let running = model.script_result().is_some_and(|result| result.busy && result.error.is_empty());
    if model.utility_busy() && model.message() == ruycast_native::empty_states::KEYCHAIN {
        return ruycast_native::empty_states::keychain();
    }
    if running || data.system_busy || model.utility_busy() || model.clipboard().is_some_and(|clipboard| clipboard.searching) {
        return ruycast_native::empty_states::loading();
    }
    let (problem, tone) = message(model, data);
    empty_list::launcher(model, data, (tone == Tone::Failure).then_some(problem.as_str()))
}
fn middle(model: &Model, data: &SurfaceData) -> Middle {
    if let Some(editor) = data.editor.as_ref().filter(|editor| !editor.run_inline) {
        return ruycast_native::form_rules::body_height(editor).map_or(Middle::Full, Middle::Form);
    }
    if model.script_result().is_some_and(|result| result.detail_visible) {
        return Middle::Full;
    }
    if model.run_inline() {
        // Other rows have nothing to do with what is being filled in.
        return Middle::Nothing;
    }
    let count = model.row_count();
    if count == 0 {
        let main = model.scope_title().is_none() && model.query().is_empty();
        return if main { Middle::Nothing } else { Middle::Empty };
    }
    let scope = row_scope(model);
    // The window is never taller than this many rows.
    let shown = (size::LAUNCHER_HEIGHT / size::SECTION) as usize + 1;
    Middle::Rows((0..count.min(shown)).filter_map(|index| model.row(index)).map(|row| crate::native_results::height(&row, scope)).sum())
}

impl Controller {
    /// Shared Show/mode-switch geometry. Hidden fixtures branch before screen
    /// inventory and cursor reads; injected geometry is never window ordering.
    pub(super) fn layout_for_mode(&self, clipboard: bool, injected: Option<NSRect>, run: Option<OpeningRun>) {
        let state = self.ivars();
        let hidden = !state.panel.ivars().ordering_allowed;
        let trace = ruycast_native::performance_trace::shared();
        let geometry = trace.opening_layout(run, OpeningLayoutPhase::ResultGeometry);
        let wanted = self.launcher_height();
        drop(geometry);
        let display = trace.opening_layout(run, OpeningLayoutPhase::DisplayLookup);
        let visible = if let Some(frame) = injected {
            Some(frame)
        } else if hidden {
            let width = std::env::var("RUYCAST_NATIVE_TEST_WIDTH").ok().and_then(|s| s.parse::<f64>().ok()).filter(|w| (480.0..=1200.0).contains(w));
            Some(rect(-20000., -20000., width.map_or(1440., |w| w + 48.), 900.))
        } else {
            let mouse = NSEvent::mouseLocation();
            NSScreen::screens(self.mtm()).iter()
                .find(|s| objc2_foundation::NSPointInRect(mouse, s.frame()))
                .or_else(|| NSScreen::mainScreen(self.mtm()))
                .map(|s| s.visibleFrame())
        };
        drop(display);
        let Some(frame) = visible else { return };
        if state.session.borrow().management() {
            if !hidden {
                let size = state.panel.frame().size;
                state.panel.setFrameOrigin(NSPoint::new(frame.origin.x + (frame.size.width - size.width) / 2., frame.origin.y + (frame.size.height - size.height) / 2.));
            }
            return;
        }
        let screen = [frame.origin.x, frame.origin.y, frame.size.width, frame.size.height];
        let [x, y, width, height] = presentation::palette_frame(screen, clipboard, wanted);
        let target = rect(x, y, width, height);
        if state.panel.frame() != target {
            let _frame = trace.opening_layout(run, OpeningLayoutPhase::PanelFrame);
            state.panel.setFrame_display(target, false);
        }
        state.launcher_height.set(wanted);
        if !clipboard {
            state.opened_frame.set(Some(target));
        }
        if hidden {
            state.hidden_launcher_screen.set(visible);
        }
        let _chrome = trace.opening_layout(run, OpeningLayoutPhase::Chrome);
        self.layout_launcher();
    }
    fn launcher_height(&self) -> f64 {
        let model = self.ivars().session.borrow();
        let data = model.surface();
        launcher_layout::height(Content {
            middle: middle(&model, &data),
            bar: bar(&model, &data).is_some(),
            // Typing in the menu makes it shorter, not the window.
            menu: data.actions_open.then(|| crate::native_actions::height(match &data.menu.whole {
                Some(items) => items,
                None if data.menu.submenu.is_some() => &[],
                None => &data.items,
            })),
        })
        // While a submenu loads it stays as it is: one step, not two.
        .max(if data.menu.submenu.is_some() && data.menu.whole.is_none() { self.ivars().launcher_height.get() } else { 0. })
    }
    /// Follows the content; true when the size of the window changed.
    pub(super) fn fit_launcher(&self) -> bool {
        let state = self.ivars();
        let listed = {
            let model = state.session.borrow();
            model.visible() && !model.management() && model.clipboard().is_none()
        };
        if !listed {
            return false;
        }
        let wanted = self.launcher_height();
        if state.launcher_height.replace(wanted) == wanted {
            return false;
        }
        let frame = state.panel.frame();
        let center = NSPoint::new(frame.origin.x + frame.size.width / 2., frame.origin.y + frame.size.height / 2.);
        let visible = if state.panel.ivars().ordering_allowed {
            NSScreen::screens(self.mtm()).iter()
                .find(|screen| objc2_foundation::NSPointInRect(center, screen.frame()))
                .or_else(|| NSScreen::mainScreen(self.mtm()))
                .map(|screen| screen.visibleFrame())
        } else {
            state.hidden_launcher_screen.get()
        }
        .map(|visible| [visible.origin.x, visible.origin.y, visible.size.width, visible.size.height]);
        let [x, y, width, height] = launcher_layout::resized([frame.origin.x, frame.origin.y, frame.size.width, frame.size.height], wanted, visible);
        let next = rect(x, y, width, height);
        if next != frame {
            state.panel.setFrame_display(next, false);
            // The shadow follows the rounded shape at its new size.
            state.panel.invalidateShadow();
        }
        next.size != frame.size
    }
    /// Puts the parts of the launcher in their places.
    pub(super) fn layout_launcher(&self) {
        let state = self.ivars();
        let (Some(chrome), Some(content)) = (&state.chrome, state.panel.contentView()) else { return };
        let window = content.bounds().size;
        let (title, after, clipboard) = {
            let model = state.session.borrow();
            let after = model.clipboard().map(crate::native_clipboard::controls_width).or(model.process_state().map(|_| SORT));
            (model.scope_title(), after, model.clipboard().is_some())
        };
        let editing = state.session.borrow().surface().editor.is_some_and(|editor| !editor.run_inline);
        let back = chrome.name_scope(title.as_deref().filter(|_| !editing), window.width);
        let parts = launcher_layout::parts(window.width, window.height, back, after);
        state.surface.arguments.place(crate::native_arguments::frame(parts.search, parts.back));
        let bare = window.height <= size::SEARCH_BAR || editing;
        state.notice.setFrame(notice_frame(state, window.width));
        if state.placed.replace(Some((parts, bare))) == Some((parts, bare)) {
            return;
        }
        let frame = |[x, y, w, h]: [f64; 4]| rect(x, y, w, h);
        chrome.place(&parts, bare);
        state.input.setFrame(frame(parts.search));
        state.result_panel.layout(&parts);
        state.scroll.setFrame(frame(parts.list));
        let [x, _, width, _] = parts.search;
        state.process_controls.place(rect(x + width + space::M, parts.back[1], SORT, size::CONTROL));
        if !clipboard {
            for column in state.table.tableColumns() {
                column.setWidth(parts.list[2]);
            }
        }
    }
    /// Shows what the runtime published, after the shared parts are set.
    pub(super) fn apply_launcher(&self, data: &SurfaceData) {
        let state = self.ivars();
        let Some(chrome) = &state.chrome else { return };
        self.layout_launcher();
        let model = state.session.borrow();
        let form = data.editor.as_ref().is_some_and(|editor| !editor.run_inline);
        let detail = model.script_result().is_some_and(|result| result.detail_visible);
        for unused in [&*state.heading, &*state.footer, &*state.empty] {
            unused.setHidden(true);
        }
        // A form shows its own error; everywhere else the bar does.
        let (text, _) = message(&model, data);
        state.notice.setStringValue(&NSString::from_str(&text));
        state.notice.setHidden(!form || text.is_empty());
        state.notice.setTextColor(Some(&ui::color(ui::Role::Danger)));
        let mut bar = bar(&model, data);
        let hint = state.argument_hint.borrow();
        if let Some(bar) = bar.as_mut().filter(|_| !hint.is_empty()) {
            (bar.feedback, bar.tone) = (hint.clone(), Tone::Failure);
        }
        drop(hint);
        chrome.show_bar(bar.as_ref());
        let window = state.panel.contentView().map_or(NSSize::new(0., 0.), |view| view.bounds().size);
        // Beside an open menu the message has less room.
        let width = if data.actions_open {
            window.width - size::MENU_WIDTH - space::S
        } else {
            window.width
        };
        let blank = model.visible() && middle(&model, data) == Middle::Empty && width >= size::MENU_WIDTH / 2.;
        let height = (window.height - size::SEARCH_BAR - size::ACTION_BAR).max(1.);
        chrome.show_empty(self, blank.then(|| empty(&model, data)), [0., size::ACTION_BAR, width, height]);
        state.scroll.setHidden(form || detail || model.run_inline() || model.row_count() == 0);
        drop(model);
        self.speak(data, bar.as_ref());
    }
    pub(crate) fn fill_clipboard_text(&self) {
        self.guard_callback(|| self.ivars().clipboard_panel.fill());
    }
    pub(crate) fn menu_typed(&self, text: &str) {
        self.guard_callback(|| {
            self.ivars().surface.actions.typed.set(true);
            self.ivars().session.borrow().menu_text(text);
        });
    }
    /// Undo and redo change the search field of the menu without telling it.
    pub(crate) fn menu_edited(&self) {
        if self.menu_open() && self.ivars().surface.actions.focused() {
            self.menu_typed(&self.ivars().surface.actions.search.stringValue().to_string());
        }
    }
    pub(crate) fn menu_key(&self, key: &str) -> bool {
        self.guard_callback(|| {
            let known = ["moveDown:", "moveUp:", "moveRight:", "moveLeft:", "deleteBackward:", "insertTab:", "insertBacktab:", "insertNewline:", "cancelOperation:"];
            if !known.contains(&key) {
                return false;
            }
            if key == "insertNewline:" && self.repeats() {
                return true;
            }
            self.hold_for_submenu(key);
            self.ivars().session.borrow_mut().key(key, false);
            self.reconcile();
            true
        })
        .unwrap_or(false)
    }
    /// A Return that is held down must not also run what appears next.
    pub(crate) fn repeats(&self) -> bool {
        #[cfg(feature = "test-tools")]
        if self.ivars().key_event_repeats.get() {
            return true;
        }
        NSApplication::sharedApplication(self.mtm()).currentEvent().is_some_and(|event| event.r#type() == NSEventType::KeyDown && event.isARepeat())
    }

    /// Opens the actions menu. Keys typed before it is there wait for it.
    pub(super) fn open_menu(&self) {
        let data = self.ivars().session.borrow().surface();
        // Nothing comes while a form is open.
        if data.visible && data.editor.is_none() && !data.items.is_empty() {
            self.hold_keys();
        }
        self.ivars().session.borrow_mut().toggle_actions();
    }
    pub(super) fn hold_for_submenu(&self, key: &str) {
        let enters = ["insertNewline:", "moveRight:"].contains(&key)
            && self.ivars().session.borrow().highlighted().is_some_and(|item| item.submenu().is_some());
        if enters {
            self.hold_keys();
        }
    }
    pub(super) fn hold_keys(&self) {
        let state = self.ivars();
        let page = state.session.borrow().menu_page();
        state.held.borrow_mut().get_or_insert_with(|| Held { page, events: vec![] });
        self.release_keys_after(MENU_WAIT);
    }
    pub(super) fn release_keys_after(&self, seconds: f64) {
        let owner = Weak::new(self);
        let timer = crate::main_loop::Timer::new_default(self.mtm(), seconds, move || {
            if let Some(owner) = owner.load() {
                owner.release_keys();
            }
        });
        *self.ivars().held_timer.borrow_mut() = timer.ok();
        if self.ivars().held_timer.borrow().is_none() {
            self.release_keys();
        }
    }
    /// What a link led to waits for the person: the next key or click may be
    /// meant for the app that had the keyboard a moment ago. True when this one
    /// goes no further. Return and shortcuts never count as taking part, except
    /// Paste; the other shortcuts for text only work. Escape always closes. The
    /// search field of the launcher tells the runtime itself what is typed.
    pub(crate) fn guest_event(&self, event: &NSEvent) -> bool {
        use ruycast_native::{connected::Action, session::GuestKey};
        let connection = match &*self.ivars().session.borrow() {
            Model::Live { connection, .. } => connection.clone(),
            Model::Fixture(_) => return false,
        };
        let shown = connection.view();
        let Some(since) = shown.waits.filter(|_| shown.visible) else { return false };
        let early = since.elapsed() < ruycast_native::session::GUEST_WAIT;
        let page = connection.is_management;
        let takes_part = match event.r#type() {
            NSEventType::LeftMouseDown | NSEventType::RightMouseDown => true,
            NSEventType::KeyDown if event.keyCode() != 53 && (page || shown.editor.is_some() || shown.script_result.is_some()) => {
                let command = event.modifierFlags().intersects(NSEventModifierFlags::Command | NSEventModifierFlags::Control);
                let letter = event.charactersIgnoringModifiers().map(|text| text.to_string().to_lowercase()).unwrap_or_default();
                let form = shown.editor.is_some();
                match ruycast_native::session::guest_key([36, 76].contains(&event.keyCode()), command, &letter, form, page) {
                    GuestKey::Works if !early => return false,
                    key => key == GuestKey::TakesPart,
                }
            }
            _ => return false,
        };
        if takes_part || early {
            connection.action(Action::Join);
        }
        early || !takes_part
    }
    /// True when the key waits for the next list of the menu.
    pub(crate) fn hold_key(&self, event: &NSEvent) -> bool {
        let command = NSEventModifierFlags::Command | NSEventModifierFlags::Control;
        if event.r#type() != NSEventType::KeyDown || event.modifierFlags().intersects(command) {
            return false;
        }
        let mut held = self.ivars().held.borrow_mut();
        let Some(held) = held.as_mut() else { return false };
        held.events.push(event.retain());
        true
    }
    /// A key that was typed while a text beside the list has the keyboard. The
    /// field that it is meant for takes the keyboard back and gets the key.
    pub(crate) fn key_to_launcher(&self, event: &NSEvent) -> bool {
        let Some(Some(field)) = self.guard_callback(|| self.focus_typing()) else { return false };
        field.keyDown(event);
        true
    }
    /// A shortcut goes past the window before any text gets it. One that is not
    /// for the text beside the list then finds the keyboard where it belongs.
    pub(crate) fn leave_preview(&self, event: &NSEvent) {
        let shortcut = NSEventModifierFlags::Command | NSEventModifierFlags::Control;
        let beside = event.r#type() == NSEventType::KeyDown
            && event.modifierFlags().intersects(shortcut)
            && self.ivars().panel.firstResponder().is_some_and(|text| crate::native_clipboard::is_beside(&text, event));
        if beside {
            self.guard_callback(|| self.focus_typing());
        }
    }
    /// Gives the keyboard to the search field, or to that of the open menu.
    /// Taking the keyboard selects everything, and the next letter would then
    /// replace it: the caret goes back to where it was, or behind the text.
    fn focus_typing(&self) -> Option<Retained<NSResponder>> {
        let state = self.ivars();
        let menu = state.session.borrow().actions_open();
        if !state.panel.makeFirstResponder(Some(if menu { &state.surface.actions.search } else { &state.input })) {
            return None;
        }
        let field = state.panel.firstResponder()?;
        if let Some(text) = field.downcast_ref::<NSTextView>() {
            let now = text.string();
            let caret = state.panel.ivars().caret.borrow_mut().take().filter(|(_, before)| **before == *now);
            text.setSelectedRange(objc2_foundation::NSRange::new(caret.map_or(now.length(), |(at, _)| at), 0));
        }
        Some(field)
    }
    /// Lets the keys go on when the list they waited for is on screen, or when
    /// something else came instead. In the launcher and in Settings.
    pub(super) fn menu_shown(&self, data: &SurfaceData) {
        let page = if data.actions_open { data.menu.page } else { 0 };
        let other = data.editor.as_ref().is_some_and(|editor| !editor.run_inline);
        let arrived = self.ivars().held.borrow().as_ref().is_some_and(|held| other || page != 0 && held.page != page);
        if arrived {
            // Not from here: a key may change what is being shown now.
            self.release_keys_after(0.001);
        }
    }
    fn release_keys(&self) {
        let state = self.ivars();
        let held = state.held.borrow_mut().take();
        if !state.session.borrow().visible() {
            return;
        }
        for event in held.into_iter().flat_map(|held| held.events) {
            self.deliver(&event);
        }
    }
    /// Gives a key to the window as AppKit does.
    fn deliver(&self, event: &NSEvent) {
        let state = self.ivars();
        if self.hold_key(event) {
            return;
        }
        #[cfg(feature = "test-tools")]
        if !state.panel.ivars().ordering_allowed {
            return self.deliver_hidden(event);
        }
        state.panel.sendEvent(event);
    }
    #[cfg(feature = "test-tools")]
    pub(super) fn deliver_hidden(&self, event: &NSEvent) {
        let state = self.ivars();
        state.key_event_repeats.set(event.isARepeat());
        // A window that is never shown gets no events of its own.
        let handled: bool = unsafe { msg_send![&*state.panel, performKeyEquivalent: event] };
        state.key_event_handled.set(Some(handled));
        if let Some(responder) = state.panel.firstResponder().filter(|_| !handled) {
            unsafe { let _: () = msg_send![&*responder, keyDown: event]; }
        }
        state.key_event_repeats.set(false);
    }
    /// The search field keeps the focus, so VoiceOver has to be told what is
    /// highlighted in the menu and what went wrong.
    pub(super) fn speak(&self, data: &SurfaceData, bar: Option<&Bar>) {
        let state = self.ivars();
        let item = data.actions_open.then(|| match data.menu.selected.and_then(|index| data.menu.items.get(index)) {
            Some(item) => crate::native_actions::spoken(item),
            None => data.menu.note.to_owned(),
        });
        let problem = bar.filter(|bar| bar.tone == Tone::Failure).map(|bar| bar.feedback.clone());
        let next = Spoken { page: data.menu.page, item: item.unwrap_or_default(), problem: problem.unwrap_or_default() };
        let last = state.spoken.replace(next.clone());
        if !next.problem.is_empty() && next.problem != last.problem {
            self.announce(&next.problem, true);
        }
        if !next.item.is_empty() && (next.item != last.item || next.page != last.page) {
            self.announce(&next.item, false);
        }
    }
    fn announce(&self, text: &str, urgent: bool) {
        let state = self.ivars();
        #[cfg(feature = "test-tools")]
        state.announced.borrow_mut().push(text.into());
        if state.panel.ivars().ordering_allowed {
            ui::announce(&state.panel, text, urgent);
        }
    }
    /// Return in the fields of the search row: runs the command, or goes to the
    /// first value that is still missing.
    pub(crate) fn run_arguments(&self) {
        self.guard_callback(|| {
            let arguments = &self.ivars().surface.arguments;
            if let Some(index) = arguments.missing() {
                let hint = arguments.name(index).map(|name| format!("Enter {name}.")).unwrap_or_default();
                *self.ivars().argument_hint.borrow_mut() = hint;
                arguments.focus(index);
                self.reconcile();
                return;
            }
            self.inline_input_control(InputOperation::Run);
        });
    }
    pub(crate) fn arguments_edited(&self) {
        self.guard_callback(|| {
            if !std::mem::take(&mut *self.ivars().argument_hint.borrow_mut()).is_empty() {
                self.reconcile();
            }
        });
    }
    /// What Return does, for the button that says it.
    pub(super) fn run_primary(&self) {
        let state = self.ivars();
        let inline = state.session.borrow().surface().editor.filter(|editor| editor.run_inline);
        // The label is about the row, not about the highlighted action.
        state.session.borrow_mut().close_menu();
        let model = state.session.borrow();
        if let Some(clipboard) = model.clipboard() {
            model.clipboard_action("paste", clipboard.selected_id.clone(), clipboard.revision, model.epoch(), model.dismissal());
            drop(model);
            self.reconcile();
            return;
        }
        drop(model);
        if let Some(editor) = inline {
            if editor.template_fields.is_some() && !editor.input_disabled {
                self.run_arguments();
            } else {
                self.inline_input_control(if editor.input_disabled { InputOperation::Expand } else { InputOperation::Run });
            }
            return;
        }
        if state.session.borrow().script_result().is_none() {
            self.sync_query();
        }
        state.session.borrow_mut().key("insertNewline:", false);
        self.reconcile();
        if !state.session.borrow().visible() {
            state.panel.orderOut(None);
        }
    }
    /// One step back from the scope that is named before the search field.
    pub(super) fn leave_scope(&self) {
        let state = self.ivars();
        if state.session.borrow().script_result().is_some() {
            self.result_back();
        } else if state.session.borrow().run_inline() {
            if !self.cancel_pending_input_menu() {
                self.cancel_editor();
            }
        } else {
            let model = state.session.borrow();
            if let Some(clipboard) = model.clipboard() {
                model.clipboard_action("back", clipboard.selected_id.clone(), clipboard.revision, model.epoch(), model.dismissal());
            } else {
                model.launcher_back();
            }
        }
    }
    /// ⌘1 to ⌘9 while nothing is typed.
    pub(super) fn open_home_row(&self, event: &NSEvent) -> bool {
        let digit = event.charactersIgnoringModifiers().and_then(|text| text.to_string().parse::<usize>().ok());
        let state = self.ivars();
        // What was typed a moment ago counts, also before its results are here.
        let empty = state.input.stringValue().length() == 0;
        let Some(row) = digit.filter(|_| empty).and_then(|digit| state.session.borrow().home_row(digit)) else { return false };
        if !event.isARepeat() {
            state.session.borrow_mut().activate_row(Some(row));
            self.reconcile();
        }
        true
    }
    /// Runs an item of the open menu.
    pub(super) fn run_menu_item(&self, item: &ruycast_native::action_menu::Item, menu: bool) {
        let state = self.ivars();
        let inline = state.session.borrow().run_inline();
        if inline {
            let arguments = &state.surface.arguments;
            let values = if arguments.visible() { arguments.capture() } else { vec![("input".into(), state.input.stringValue().to_string())] };
            state.session.borrow().input_menu(Some(item.name()), None, values);
            return;
        }
        let result = state.session.borrow().script_result().map(|result| result.token);
        if let (Some(token), Some(name)) = (result, item.id.strip_prefix("result.")) {
            self.result_control(token, name);
            return;
        }
        let row = usize::try_from(state.table.selectedRow()).ok();
        state.session.borrow_mut().named(&item.name(), menu, row);
    }
}
