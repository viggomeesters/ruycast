//! Recording a hotkey: who asked for it, its menu and saving it.
use super::*;

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum RecordMenuContext {
    Settings {
        index: usize,
        revision: u64,
        epoch: u64,
        dismissal: u64,
        navigation_revision: u64,
    },
    Inline {
        token: u64,
        id: String,
        mode: ruycast_native::actions::Mode,
        catalog_revision: u64,
        config_revision: u64,
        epoch: u64,
        dismissal: u64,
    },
}
impl Controller {
    pub(crate) fn cancel_recording(&self) {
        if self.ivars().settings.recording_token().is_some(){self.ivars().settings.stop_recording();return;}
        if self
            .ivars()
            .session
            .borrow()
            .surface()
            .editor
            .is_some_and(|e| e.mode == ruycast_native::actions::Mode::Edit)
        {
            self.ivars().surface.stop();
        } else {
            self.cancel_editor();
        }
    }
    pub(crate) fn preparing_record_key(&self, event: &NSEvent) -> bool {
        self.guard_callback(|| {
            let record=self.ivars().settings.recorder().unwrap_or_else(||self.ivars().surface.record.clone());
            if !record.preparing() {
                return false;
            }
            if event.r#type() != NSEventType::KeyDown {
                return true;
            }
            let flags = event
                .modifierFlags()
                .intersection(NSEventModifierFlags::DeviceIndependentFlagsMask);
            // Preparing is not capture: CmdW remains a window close, whereas
            // active recording intentionally captures it as a possible shortcut.
            if self.ivars().session.borrow().management()
                && flags == NSEventModifierFlags::Command
                && event
                    .charactersIgnoringModifiers()
                    .is_some_and(|s| s.to_string().eq_ignore_ascii_case("w"))
            {
                if !event.isARepeat() {
                    self.ivars().panel.close();
                }
            } else if event.keyCode() == 53 && (flags & !NSEventModifierFlags::Function).is_empty()
            {
                record.stop();
                self.cancel_recording();
            }
            true
        })
        .unwrap_or(true)
    }
    pub(crate) fn recording_lease(
        &self,
    ) -> Result<Option<ruycast_native::keyboard_service::RecorderLease>, String> {
        #[cfg(feature = "test-tools")]
        self.ivars().recorder_acquire_starts.set(
            self.ivars().recorder_acquire_starts.get().saturating_add(1),
        );
        self.ivars()
            .keyboard
            .borrow()
            .as_ref()
            .map(|c| c.recorder())
            .transpose()
    }
    pub(crate) fn recording_owner(&self) -> Option<u64> {
        if let Some(token)=self.ivars().settings.recording_token(){return self.ivars().settings.live(self).then_some(token);}
        if self.ivars().surface.pending.get().is_some() {
            return None;
        }
        self.ivars().session.borrow().recording_owner()
    }
    pub(crate) fn recording_error(&self, token: u64, message: &str) {
        if self.recording_owner() == Some(token) {
            self.form_refused(message);
        }
    }
    pub(crate) fn recorder_menu_context(
        &self,
        record: &crate::native_surface::RecordButton,
    ) -> Option<RecordMenuContext> {
        let state = self.ivars();
        if state.failed.get() || !record.isEnabled() || record.active()
            || record.isHiddenOrHasHiddenAncestor() || state.surface.pending.get().is_some()
            || !record.window().is_some_and(|window| {
                let parent: &NSWindow = &state.panel;
                std::ptr::eq(&*window, parent)
            })
        {
            return None;
        }
        let model = state.session.borrow();
        let Model::Live { view, connection } = &*model else { return None; };
        if !(state.panel.isVisible() || cfg!(feature = "test-tools") && connection.hidden_tests) {
            return None;
        }
        let latest = connection.view();
        if !view.visible || !latest.visible || connection.stop_requested() || connection.stopped()
            || connection.latest_epoch() != view.epoch
            || connection.latest_dismissal() != view.dismissal
            || latest.config_revision != view.config_revision
        {
            return None;
        }
        if let Some(index) = state.settings.records.iter().position(|button| std::ptr::eq(&**button, record)) {
            let surface = state.settings.surface()?;
            let current = latest.settings.as_ref()?;
            if !state.settings.visible() || state.settings.dialog_open()
                || state.settings.records.iter().any(|button| button.active())
                || !["general", "welcome"].contains(&surface.tab.as_str()) || surface.busy || current.busy
                || current.tab != surface.tab || current.revision != surface.revision
                || current.epoch != surface.epoch || current.dismissal != surface.dismissal
                || current.navigation_revision != surface.navigation_revision
                || !self.settings_live(&surface)
            {
                return None;
            }
            return Some(RecordMenuContext::Settings {
                index, revision: surface.revision, epoch: surface.epoch,
                dismissal: surface.dismissal, navigation_revision: surface.navigation_revision,
            });
        }
        if !std::ptr::eq(&*state.surface.record, record) || self.inline_has_marked_text() {
            return None;
        }
        let editor = view.editor.as_ref()?;
        let current = latest.editor.as_ref()?;
        if editor.saving || current.saving || editor.input_disabled || current.input_disabled
            || !matches!(editor.mode, ruycast_native::actions::Mode::Edit | ruycast_native::actions::Mode::Hotkey)
            || current.token != editor.token || current.id != editor.id || current.mode != editor.mode
            || latest.catalog_revision != view.catalog_revision
        {
            return None;
        }
        Some(RecordMenuContext::Inline {
            token: editor.token, id: editor.id.clone(), mode: editor.mode,
            catalog_revision: view.catalog_revision, config_revision: view.config_revision,
            epoch: view.epoch, dismissal: view.dismissal,
        })
    }
    pub(crate) fn apply_recorder_menu(
        &self,
        record: &crate::native_surface::RecordButton,
        context: &RecordMenuContext,
        expected: &str,
    ) {
        self.guard_callback(|| {
            if record.value().as_deref() != Some(expected)
                || self.recorder_menu_context(record).as_ref() != Some(context)
            {
                return;
            }
            let Some(value) = crate::native_surface::either_command(expected) else { return; };
            match context {
                RecordMenuContext::Settings { index, revision, epoch, dismissal, .. } => {
                    let Some(key) = ["launcherHotkey", "clipboardHotkey"].get(*index) else { return; };
                    self.settings_control_bound(*revision, *epoch, *dismissal, key, serde_json::json!(value));
                }
                RecordMenuContext::Inline { .. } => self.save_hotkey(Some(value)),
            }
        });
    }
    pub(crate) fn save_hotkey(&self, value: Option<String>) {
        self.guard_callback(|| {
            if self.ivars().settings.recording_token().is_some(){
                if let Some((revision,key,value))=self.ivars().settings.recorded(value){self.settings_control(revision,&key,value);}
                return;
            }
            if self
                .ivars()
                .session
                .borrow()
                .surface()
                .editor
                .is_some_and(|e| e.mode == ruycast_native::actions::Mode::Edit)
            {
                self.ivars().surface.record.configure(value);
                self.form_edited();
                return;
            }
            if self.ivars().surface.pending.get().is_none() {
                if let Some(request) = self.ivars().session.borrow().save_editor(None, Some(value))
                {
                    self.ivars().surface.pending.set(Some(request));
                    self.ivars().surface.record.setEnabled(false);
                }
            }
        });
    }
}
