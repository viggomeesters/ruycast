//! Forms, edits in a row of Settings and the input of a command.
use super::*;
use ruycast_native::hotkey_conflict::Conflict;

impl Controller {
    pub(crate) fn snippet_link_changed(&self){self.guard_callback(||self.reconcile());}
    /// Rechecks an open form after typing in it.
    pub(crate) fn form_edited(&self) {
        let state = self.ivars();
        if !state.surface.form.isHidden() {
            let editor = state.session.borrow().surface().editor;
            state.surface.edited(&state.notice, editor.as_ref());
        }
    }
    /// Shows why this window did not save the open form.
    pub(super) fn form_refused(&self, error: &str) {
        let state = self.ivars();
        state.notice.setStringValue(&NSString::from_str(error));
        state.notice.setHidden(false);
        let editor = state.session.borrow().surface().editor;
        state.surface.feedback(&state.notice, editor.as_ref(), true);
    }
    pub(crate) fn date_input_changed(&self, sender: &crate::native_editor::CommandText) {
        self.guard_callback(|| {
            if !self.ivars().reconciling.get() { self.form_edited(); }
            if !self.ivars().reconciling.get()
                && std::ptr::eq(sender, &*self.ivars().surface.command.text)
                && !self.ivars().session.borrow().run_inline()
                && !unsafe{msg_send![sender,hasMarkedText]}
            {
                self.ivars().session.borrow().preview_input(sender.string().to_string());
            }
        });
    }
    pub(super) fn sync_query(&self) {
        if self.ivars().session.borrow().surface().editor.is_none() {
            let text = self.ivars().input.stringValue().to_string();
            if self.ivars().session.borrow().query() != text {
                self.ivars().session.borrow_mut().set_query(&text);
            }
        }
    }
    pub(crate) fn save_editor(&self) {
        self.save_form(None);
    }
    /// Sends the open form. `take` is the conflict whose hotkey it takes over.
    pub(super) fn save_form(&self, take: Option<Conflict>) {
        self.guard_callback(|| {
            if self.ivars().surface.command.finish_link(true){return;}
            if self.ivars().surface.template.choice_open()
                || self.ivars().surface.command.app_list.is_open()
            {
                return;
            }
            if self.ivars().surface.pending.get().is_some() {
                return;
            }
            let data = self.ivars().session.borrow().surface();
            if data.editor.as_ref().is_some_and(|e| e.saving) {
                return;
            }
            if data
                .editor
                .as_ref()
                .is_some_and(|e| e.mode == ruycast_native::actions::Mode::Input)
            {
                // The Return that opened the form may still be down.
                if self.repeats() || data.execution_running
                    || (data
                        .editor
                        .as_ref()
                        .is_none_or(|e| e.template_fields.is_none())
                        && unsafe { msg_send![&*self.ivars().surface.command.text, hasMarkedText] })
                {
                    return;
                }
                if let Some(editor) = data.editor.as_ref().filter(|e| e.template_fields.is_some()) {
                    if self.ivars().surface.template.marked() {
                        return;
                    }
                    match self.ivars().surface.template.capture(editor.token) {
                        Ok(values) => {
                            if let Some(request) =
                                self.ivars().session.borrow().submit_template(values)
                            {
                                self.ivars().surface.pending.set(Some(request));
                                self.ivars().surface.template.set_enabled(false);
                                self.ivars().surface.save.setEnabled(false);
                            }
                        }
                        Err(error) => {
                            self.form_refused(&error);
                        }
                    }
                    return;
                }
                let string = self.ivars().surface.command.text.string();
                let value = string.to_string();
                if let Some(request) = self.ivars().session.borrow().submit_input(value) {
                    self.ivars().surface.pending.set(Some(request));
                    self.ivars().surface.command.set_enabled(false);
                    self.ivars().surface.save.setEnabled(false);
                }
                return;
            }
            if data
                .editor
                .as_ref()
                .is_some_and(|e| e.mode == ruycast_native::actions::Mode::Edit)
            {
                match self
                    .ivars()
                    .surface
                    .command
                    .value(self.ivars().surface.record.value())
                {
                    Ok(value) => {
                        let request = match take.clone() {
                            Some(conflict) => self.ivars().session.borrow().save_taking(Some(value), conflict),
                            None => self.ivars().session.borrow().save_command(value),
                        };
                        if let Some(request) = request {
                            self.ivars().surface.pending.set(Some(request));
                            self.ivars()
                                .surface
                                .command
                                .remember_focus(&self.ivars().panel);
                            self.ivars().surface.command.set_enabled(false);
                            self.ivars().surface.record.setEnabled(false);
                            self.ivars().surface.save.setEnabled(false);
                        }
                    }
                    Err(error) => {
                        self.form_refused(&error);
                    }
                }
                return;
            }
            let aliases = data
                .editor
                .filter(|e| e.mode == ruycast_native::actions::Mode::Alias)
                .map(|_| self.ivars().surface.alias.stringValue().to_string());
            let request = match take.clone() {
                Some(conflict) => self.ivars().session.borrow().save_taking(None, conflict),
                None => self.ivars().session.borrow().save_editor(aliases, None),
            };
            if let Some(request) = request {
                self.ivars().surface.pending.set(Some(request));
                self.ivars().surface.record.setEnabled(false);
                self.ivars().surface.set_alias_enabled(false);
                self.ivars().surface.save.setEnabled(false);
            }
        });
    }
    pub(crate) fn cancel_editor(&self) {
        self.guard_callback(|| {
            if self.ivars().surface.command.finish_link(false){return;}
            let state = self.ivars();
            if state.session.borrow_mut().cancel_deferred_alias_child(state.run_inline_token.get()) {
                self.reconcile();
                return;
            }
            self.ivars().surface.stop();
            self.ivars().session.borrow_mut().cancel_editor();
            self.reconcile();
        });
    }
    pub(super) fn change_argument(&self, index: Option<usize>) {
        self.guard_callback(|| {
            let surface = &self.ivars().surface;
            if surface.pending.get().is_some()
                || !self
                    .ivars()
                    .session
                    .borrow()
                    .surface()
                    .editor
                    .is_some_and(|e| e.mode == ruycast_native::actions::Mode::Edit)
            {
                return;
            }
            if let Err(error) = surface.change_argument(self.mtm(), index) {
                self.form_refused(&error);
            }
        });
    }
    pub(super) fn cancel_pending_input_menu(&self) -> bool {
        let Some(attempt) = self.ivars().pending_input_menu.take() else {
            return false;
        };
        self.ivars().session.borrow().cancel_input_control(attempt);
        if self
            .ivars()
            .surface
            .pending
            .get()
            .is_some_and(|(_, a)| a == attempt)
        {
            self.ivars().surface.pending.set(None);
        }
        self.reconcile();
        // No menu comes, so what was typed for it goes on where it was.
        if self.ivars().held.borrow().is_some() {
            self.release_keys_after(0.001);
        }
        true
    }
    pub(super) fn toggle_input_menu(&self) {
        if self.cancel_pending_input_menu() {
            return;
        }
        if self.ivars().session.borrow().surface().actions_open {
            self.ivars()
                .session
                .borrow_mut()
                .key("cancelOperation:", false);
            self.reconcile();
        } else {
            self.inline_input_control(ruycast_native::connected::InputOperation::Menu);
        }
    }
    pub(super) fn inline_input_control(&self, operation: ruycast_native::connected::InputOperation) {
        self.guard_callback(|| {
            let state = self.ivars();
            let data = state.session.borrow().surface();
            if !data.visible
                || data.execution_running
                || state.surface.pending.get().is_some()
                || !data.editor.as_ref().is_some_and(|e| e.run_inline)
            {
                return;
            }
            let arguments = &state.surface.arguments;
            if arguments.visible() {
                if self.menu_composing() {
                    return;
                }
                let request = state.session.borrow().input_control(String::new(), arguments.capture(), operation);
                if let Some(request) = request {
                    if operation == ruycast_native::connected::InputOperation::Menu {
                        self.hold_keys();
                        state.pending_input_menu.set(Some(request.1));
                    }
                    state.surface.pending.set(Some(request));
                    arguments.set_enabled(false);
                }
                return;
            }
            let text = state
                .input
                .currentEditor()
                .and_then(|e| e.downcast::<NSTextView>().ok());
            if text
                .as_ref()
                .is_some_and(|t| unsafe { msg_send![&**t, hasMarkedText] })
            {
                return;
            }
            let string = text
                .as_ref()
                .map(|t| t.string())
                .unwrap_or_else(|| state.input.stringValue());
            let value = string.to_string();
            let request = state.session.borrow().input_control(value, vec![], operation);
            if let Some(request) = request {
                state
                    .run_inline_selection
                    .set(text.as_ref().map(|t| t.selectedRange()));
                if operation == ruycast_native::connected::InputOperation::Menu {
                    self.hold_keys();
                    state.pending_input_menu.set(Some(request.1));
                }
                state.surface.pending.set(Some(request));
                state.run_inline_disabled.set(true);
                state.input.setEnabled(false);
            }
        });
    }
    fn inline_alias_value(&self) -> Option<String> {
        self.ivars()
            .session
            .borrow()
            .surface()
            .editor
            .filter(|e| e.inline && e.mode == ruycast_native::actions::Mode::Alias)
            .map(|_| self.ivars().surface.alias.stringValue().to_string())
    }
    pub(super) fn inline_has_marked_text(&self) -> bool {
        self.ivars()
            .surface
            .alias
            .currentEditor()
            .and_then(|e| {
                e.downcast_ref::<NSTextView>()
                    .map(|t| unsafe { msg_send![t, hasMarkedText] })
            })
            .unwrap_or(false)
    }
    fn mark_inline_pending(&self, request: Option<(u64, u64)>) {
        if let Some(request) = request {
            let surface = &self.ivars().surface;
            surface.pending.set(Some(request));
            surface.set_alias_enabled(false);
            surface.record.setEnabled(false);
        }
    }
    pub(super) fn inline_focus_ended(&self) {
        let state = self.ivars();
        if state.reconciling.get()
            || !state.inline_autosave_allowed.get()
            || state.surface.pending.get().is_some()
        {
            return;
        }
        let data = state.session.borrow().surface();
        let Some(editor) = data
            .editor
            .filter(|e| e.inline && !e.saving && e.mode == ruycast_native::actions::Mode::Alias)
        else {
            return;
        };
        if !data.visible || (!state.panel.isKeyWindow() && !data.allow_hidden) {
            return;
        }
        let token = editor.token;
        let owner = Weak::new(self);
        match crate::main_loop::Timer::new_default(self.mtm(), 0., move || {
            if let Some(owner) = owner.load() {
                owner.guard_callback(|| {
                    #[cfg(feature = "test-tools")]
                    inline_tracking_trace(&owner, "autosave-timer-fired");
                    let state = owner.ivars();
                    let data = state.session.borrow().surface();
                    if state.reconciling.get()
                        || !state.inline_autosave_allowed.get()
                        || state.surface.pending.get().is_some()
                        || !data.visible
                        || (!state.panel.isKeyWindow() && !data.allow_hidden)
                        || state.surface.alias.currentEditor().is_some()
                    {
                        return;
                    }
                    let Some(_editor) = data.editor.filter(|e| {
                        e.token == token
                            && e.inline
                            && !e.saving
                            && e.mode == ruycast_native::actions::Mode::Alias
                    }) else {
                        return;
                    };
                    if state.surface.alias.stringValue().to_string()
                        == *state.surface.alias_initial.borrow()
                    {
                        owner.cancel_editor();
                    } else {
                        #[cfg(feature = "test-tools")]
                        inline_tracking_trace(&owner, "autosave-dispatch");
                        owner.save_editor();
                    }
                });
            }
        }) {
            Ok(timer) => *state.inline_autosave.borrow_mut() = Some(timer),
            Err(_) => {
                state.notice.setStringValue(ns_string!(
                    "Could not save alias. Press Enter to try again."
                ));
                state.notice.setHidden(false);
                state.panel.makeFirstResponder(Some(&state.surface.alias));
            }
        }
    }
    pub(super) fn library_navigate(&self, kind: &str, value: &str) {
        self.guard_callback(|| {
            if self.ivars().surface.pending.get().is_some() || self.inline_has_marked_text() {
                return;
            }
            self.ivars().dashboard.retire_dialog();
            self.ivars().settings.retire_dialog();self.ivars().settings.stop_recording();
            let aliases = self.inline_alias_value();
            let request = self
                .ivars()
                .session
                .borrow_mut()
                .library_action(kind, value, aliases);
            self.mark_inline_pending(request);
            self.reconcile();
        });
    }
    pub(super) fn library_create(&self, name: &str) {
        self.guard_callback(|| {
            if self.ivars().surface.pending.get().is_some() || self.inline_has_marked_text() {
                return;
            }
            let request = self
                .ivars()
                .session
                .borrow()
                .inline_global(name, self.inline_alias_value());
            self.mark_inline_pending(request);
        });
    }
    pub(crate) fn library_inline(
        &self,
        target: ruycast_native::actions::Target,
        dismissal: u64,
        mode: ruycast_native::actions::Mode,
    ) {
        self.guard_callback(|| {
            #[cfg(feature = "test-tools")]
            inline_tracking_trace(self, "binding-action-entry");
            let state = self.ivars();
            if state.surface.pending.get().is_some() {
                return;
            }
            let marked = state
                .surface
                .alias
                .currentEditor()
                .and_then(|e| {
                    e.downcast_ref::<NSTextView>()
                        .map(|t| unsafe { msg_send![t, hasMarkedText] })
                })
                .unwrap_or(false);
            if marked {
                return;
            }
            let aliases = state
                .session
                .borrow()
                .surface()
                .editor
                .filter(|e| e.inline && e.mode == ruycast_native::actions::Mode::Alias)
                .map(|_| state.surface.alias.stringValue().to_string());
            if let Some(request) = state
                .session
                .borrow()
                .begin_inline(target, dismissal, mode, aliases)
            {
                state.surface.pending.set(Some(request));
                state.surface.set_alias_enabled(false);
                state.surface.record.setEnabled(false);
            }
        });
    }
    pub(crate) fn library_enabled(
        &self,
        target: ruycast_native::actions::Target,
        dismissal: u64,
        expected: bool,
        enabled: bool,
    ) {
        self.guard_callback(|| {
            let state = self.ivars();
            if state.surface.pending.get().is_some() {
                return;
            }
            let marked = state
                .surface
                .alias
                .currentEditor()
                .and_then(|e| {
                    e.downcast_ref::<NSTextView>()
                        .map(|t| unsafe { msg_send![t, hasMarkedText] })
                })
                .unwrap_or(false);
            if marked {
                return;
            }
            let aliases = state
                .session
                .borrow()
                .surface()
                .editor
                .filter(|e| e.inline && e.mode == ruycast_native::actions::Mode::Alias)
                .map(|_| state.surface.alias.stringValue().to_string());
            if let Some(request) = state
                .session
                .borrow()
                .library_enabled(target, dismissal, expected, enabled, aliases)
            {
                state.surface.pending.set(Some(request));
                state.surface.set_alias_enabled(false);
                state.surface.record.setEnabled(false);
            }
        });
    }
    pub(crate) fn current_template_token(&self) -> Option<u64> {
        let state = self.ivars();
        if state.surface.form.isHidden() {
            return None;
        }
        state
            .session
            .borrow()
            .template_token()
            .filter(|token| *token == state.surface.shown_token.get())
    }
    pub(crate) fn template_choice_changed(&self, token: u64, open: bool) {
        if self.current_template_token() != Some(token) {
            return;
        }
        self.ivars().surface.save.setEnabled(
            !open
                && self.ivars().surface.pending.get().is_none()
                && !self.ivars().session.borrow().surface().execution_running,
        );
    }
    pub(crate) fn current_app_editor_token(&self) -> Option<u64> {
        let s = self.ivars();
        if s.surface.form.isHidden() || s.surface.command.scroll.isHidden() {
            return None;
        }
        s.session
            .borrow()
            .edit_token()
            .filter(|t| *t == s.surface.shown_token.get())
    }
    pub(crate) fn app_choice_valid(&self, token: u64) -> bool {
        self.current_app_editor_token() == Some(token)
            && self.ivars().surface.pending.get().is_none()
            && self.ivars().surface.command.app_valid(token)
    }
    pub(super) fn app_save_state(&self, token: u64) {
        if self.current_app_editor_token() == Some(token) {
            let s = self.ivars();
            s.surface.save.setEnabled(
                s.surface.pending.get().is_none() && !s.surface.command.app_list.is_open(),
            );
        }
    }
    pub(crate) fn app_choice_closed(&self, token: u64, restore: bool) {
        self.ivars()
            .surface
            .command
            .close_app(restore && self.app_choice_valid(token));
        self.app_save_state(token);
    }
    pub(crate) fn app_choice_committed(&self, token: u64, value: String) {
        if self.app_choice_valid(token) {
            self.ivars().surface.command.commit_app(value);
        }
    }
    pub(crate) fn app_choice_tab(&self, back: bool) {
        self.ivars().surface.command.tab_app(back);
    }
    pub(crate) fn app_button_key(&self, button: &crate::native_editor::AppButton, event: &NSEvent) {
        self.guard_callback(|| {
            if !self.app_choice_valid(button.ivars().token.get()) || !button.isEnabled() {
                return;
            }
            match event.keyCode() {
                48 => {
                    self.app_choice_tab(event.modifierFlags().contains(NSEventModifierFlags::Shift))
                }
                49 | 36 | 76 | 125 | 126 => {
                    self.ivars()
                        .surface
                        .command
                        .open_app(button.ivars().token.get());
                    self.app_save_state(button.ivars().token.get());
                }
                53 => self.cancel_editor(),
                _ => {}
            }
        });
    }
}
