//! Which part of a window gets a key.
use super::*;

impl Controller {
    /// Every key goes past here first. The order says who may take it.
    pub(super) fn route_key(&self, event: &NSEvent) -> bool {
        self.guard_callback(|| {
            if self.guest_event(event) || self.choose_page(event) { return true; }
            if self.ivars().settings.visible(){
                return self.settings_key(event);
            }
            if self.ivars().session.borrow().dashboard().is_some() {
                return self.dashboard_key(event);
            }
            if self.empty_key(event) { return true; }
            if self.ivars().surface.command.app_list.key(event)
                || self.ivars().surface.template.choice_key(event)
            {
                return true;
            }
            let result = self.ivars().session.borrow().script_result().cloned();
            if result.is_some() && self.result_menu_key(event) {
                return true;
            }
            if let Some(r) = result {
                return self.script_result_key(event, r);
            }
            if self.ivars().surface.record.preparing() {
                return self.preparing_record_key(event);
            }
            if self.ivars().surface.record.recording() {
                return self.ivars().surface.record.performKeyEquivalent(event);
            }
            if self.ivars().session.borrow().management()
                && event.r#type() == NSEventType::KeyDown
                && event
                    .modifierFlags()
                    .intersection(NSEventModifierFlags::DeviceIndependentFlagsMask)
                    == NSEventModifierFlags::Command
                && event
                    .charactersIgnoringModifiers()
                    .is_some_and(|s| s.to_string().eq_ignore_ascii_case("w"))
            {
                if !event.isARepeat() {
                    self.ivars().panel.close();
                }
                return true;
            }
            if event.r#type() != NSEventType::KeyDown {
                return false;
            }
            let state = self.ivars();
            if event.r#type() == NSEventType::KeyDown
                && event.keyCode() != 53
                && state.surface.alias.currentEditor().is_some()
                && (state.surface.pending.get().is_some() || state.session.borrow().editor_saving())
            {
                return true;
            }

            let flags = event.modifierFlags()
                & (NSEventModifierFlags::Command
                    | NSEventModifierFlags::Option
                    | NSEventModifierFlags::Control
                    | NSEventModifierFlags::Shift
                    | NSEventModifierFlags::Function);
            if self.ivars().session.borrow().run_inline() {
                return self.input_row_key(event, flags);
            }
            let data = self.ivars().session.borrow().surface();
            if let Some(editor) = &data.editor {
                return self.editor_key(event, editor, flags);
            }
            if self.ivars().session.borrow().clipboard().is_some()&&flags==NSEventModifierFlags::Command&&[36,76].contains(&event.keyCode()) {
                if !event.isARepeat(){let model=self.ivars().session.borrow();if let Some(s)=model.clipboard(){model.clipboard_action("copy",s.selected_id.clone(),s.revision,model.epoch(),model.dismissal());}}
                return true;
            }
            if data.execution_running
                && !data.actions_open
                && event.keyCode() == 53
                && (flags & !NSEventModifierFlags::Function).is_empty()
            {
                let marked = self
                    .ivars()
                    .panel
                    .firstResponder()
                    .and_then(|r| {
                        r.downcast_ref::<NSTextView>()
                            .map(|text| unsafe { msg_send![text, hasMarkedText] })
                    })
                    .unwrap_or(false);
                if marked {
                    return false;
                }
                if !event.isARepeat() {
                    self.ivars()
                        .session
                        .borrow_mut()
                        .key("cancelOperation:", false);
                    self.reconcile();
                }
                return true;
            }
            if flags == NSEventModifierFlags::Command
                && event
                    .charactersIgnoringModifiers()
                    .is_some_and(|v| v.to_string().eq_ignore_ascii_case("k"))
            {
                if !event.isARepeat() {
                    self.sync_query();
                    if data.actions_open {
                        self.ivars()
                            .session
                            .borrow_mut()
                            .key("cancelOperation:", false);
                    } else {
                        self.open_menu();
                    }
                    self.reconcile();
                }
                return true;
            }
            let edit_shortcut = flags == NSEventModifierFlags::Command
                && event.charactersIgnoringModifiers().is_some_and(|s| s.to_string().eq_ignore_ascii_case("e"));
            let marked = edit_shortcut && self.ivars().panel.firstResponder().and_then(|r| {
                r.downcast_ref::<NSTextView>().map(|t| unsafe { msg_send![t, hasMarkedText] })
            }).unwrap_or(false);
            let binding = if edit_shortcut && !marked && data.items.iter().any(|item| item.id == "edit" && item.shortcut == Some("cmd+e")) {
                Some("edit")
            } else if event.keyCode() == 43
                && flags == (NSEventModifierFlags::Command | NSEventModifierFlags::Option)
            {
                Some("set-alias")
            } else if event.keyCode() == 43
                && flags == (NSEventModifierFlags::Command | NSEventModifierFlags::Shift)
            {
                Some("set-hotkey")
            } else {
                None
            };
            if let Some(binding) = binding {
                if !event.isARepeat() {
                    self.sync_query();
                    self.ivars().session.borrow_mut().named(
                        binding,
                        binding == "edit" && data.actions_open,
                        usize::try_from(self.ivars().table.selectedRow()).ok(),
                    );
                }
                return true;
            }
            // Every other action shown with a shortcut in the ⌘K menu answers to
            // it too, with the menu open or closed.
            let composing = self.ivars().panel.firstResponder().and_then(|r| {
                r.downcast_ref::<NSTextView>().map(|t| unsafe { msg_send![t, hasMarkedText] })
            }).unwrap_or(false);
            let typed_since = if data.actions_open {
                self.ivars().surface.actions.undoes_typing()
            } else {
                self.ivars().panel.firstResponder()
                    .and_then(|r| r.downcast_ref::<NSTextView>().and_then(|text| text.undoManager()))
                    .is_some_and(|manager| manager.canUndo())
            };
            if let Some(item) = shortcut_action(&data.items, event).filter(|item| !(composing || item.id == "undo" && typed_since)) {
                if !event.isARepeat() {
                    self.sync_query();
                    self.run_menu_item(item, data.actions_open);
                    self.reconcile();
                }
                return true;
            }
            if data.actions_open
                && (flags
                    & (NSEventModifierFlags::Command
                        | NSEventModifierFlags::Control
                        | NSEventModifierFlags::Option))
                    .is_empty()
            {
                if self.menu_composing() {
                    return false;
                }
                let key = match event.keyCode() {
                    125 => "moveDown:",
                    126 => "moveUp:",
                    36 | 76 => "insertNewline:",
                    53 => "cancelOperation:",
                    123 if self.ivars().surface.actions.steps(sel!(moveLeft:)) => "moveLeft:",
                    124 if self.ivars().surface.actions.steps(sel!(moveRight:)) => "moveRight:",
                    48 => {
                        if flags.contains(NSEventModifierFlags::Shift) {
                            "insertBacktab:"
                        } else {
                            "insertTab:"
                        }
                    }
                    _ => return false,
                };
                if key == "insertNewline:" && event.isARepeat() {
                    return true;
                }
                self.hold_for_submenu(key);
                self.ivars().session.borrow_mut().key(key, false);
                self.reconcile();
                return true;
            }
            false
        })
        .unwrap_or(false)
    }
    /// A key on a settings page without a list.
    fn settings_key(&self, event: &NSEvent) -> bool {
        if self.ivars().settings.dialog_open(){return false;}
        if let Some(record)=self.ivars().settings.recorder(){
            if record.preparing(){return self.preparing_record_key(event);}
            if record.recording(){return record.performKeyEquivalent(event);}
        }
        if event.r#type()==NSEventType::KeyDown {
            let flags=event.modifierFlags().intersection(NSEventModifierFlags::DeviceIndependentFlagsMask);
            if flags==NSEventModifierFlags::Command && event.charactersIgnoringModifiers().is_some_and(|s|s.to_string().eq_ignore_ascii_case("w")){
                if !event.isARepeat(){self.ivars().panel.close();}return true;
            }
            if (flags & !NSEventModifierFlags::NumericPad).is_empty() && [36,76].contains(&event.keyCode()) && self.ivars().settings.surface().is_some_and(|s|s.tab=="welcome") {if !event.isARepeat() {self.ivars().settings.guide_return();}return true;}
            if event.keyCode()==53 {self.ivars().session.borrow_mut().hide_palette();self.reconcile();self.ivars().panel.orderOut(None);return true;}
            if takes_hotkey(event,flags) && self.take_hotkey() {return true;}
            if [36,76].contains(&event.keyCode()) || flags.contains(NSEventModifierFlags::Command)&&event.charactersIgnoringModifiers().is_some_and(|s|s.to_string().eq_ignore_ascii_case("k")){return true;}
        }
        false
    }
    /// A key in the dashboard.
    fn dashboard_key(&self, event: &NSEvent) -> bool {
        if self.ivars().dashboard.dialog_open() { return false; }
        if event.r#type()==NSEventType::KeyDown && event.keyCode()==48 {
            self.ivars().dashboard.advance_focus(event.modifierFlags().contains(NSEventModifierFlags::Shift));return true;
        }
        if event.r#type()==NSEventType::KeyDown && event.keyCode()==53 && self.ivars().dashboard.confirming() {
            if let Some(token)=self.ivars().dashboard.token() {self.dashboard_control(token,ruycast_native::analytics_dashboard::Operation::CancelReset{confirmation:self.ivars().dashboard.confirmation_token().unwrap_or(0)});}
            return true;
        }
        false
    }
    /// A key while the choices or the text of a script are open.
    fn script_result_key(&self, event: &NSEvent, r: ruycast_native::script_session::Surface) -> bool {
        if event.r#type() == NSEventType::KeyDown
            && event
                .modifierFlags()
                .intersection(NSEventModifierFlags::DeviceIndependentFlagsMask)
                == NSEventModifierFlags::Command
            && event
                .charactersIgnoringModifiers()
                .is_some_and(|s| s.to_string().eq_ignore_ascii_case("r"))
        {
            if !event.isARepeat() && !r.busy && !r.detail_visible {
                self.result_control(r.token, "reload");
            }
            return true;
        }
        if event.r#type() == NSEventType::KeyDown
            && event
                .modifierFlags()
                .intersection(NSEventModifierFlags::DeviceIndependentFlagsMask)
                == NSEventModifierFlags::Command
            && event
                .charactersIgnoringModifiers()
                .is_some_and(|s| s.to_string().eq_ignore_ascii_case("d"))
        {
            if !event.isARepeat() && !r.busy && !r.detail_visible && r.detail.is_some() {
                self.result_control(r.token, "details");
            }
            return true;
        }
        let flags = event
            .modifierFlags()
            .intersection(NSEventModifierFlags::DeviceIndependentFlagsMask);
        if event.keyCode() == 53 && (flags & !NSEventModifierFlags::Function).is_empty() {
            let marked = self
                .ivars()
                .panel
                .firstResponder()
                .and_then(|r| {
                    r.downcast_ref::<NSTextView>()
                        .map(|t| unsafe { msg_send![t, hasMarkedText] })
                })
                .unwrap_or(false);
            if marked {
                return false;
            }
            if !event.isARepeat() {
                self.result_back();
            }
            return true;
        }
        if event
            .modifierFlags()
            .contains(NSEventModifierFlags::Command)
            && [36, 76].contains(&event.keyCode())
        {
            return true;
        }
        false
    }
    /// A key while the search row asks for the input of a command.
    fn input_row_key(&self, event: &NSEvent, flags: NSEventModifierFlags) -> bool {
        let marked = self
            .ivars()
            .input
            .currentEditor()
            .and_then(|e| {
                e.downcast_ref::<NSTextView>()
                    .map(|t| unsafe { msg_send![t, hasMarkedText] })
            })
            .unwrap_or(false);
        if marked || self.menu_composing() {
            return false;
        }
        if self.ivars().session.borrow().input_menu_open()
            && (flags & !NSEventModifierFlags::Function).is_empty()
        {
            let key = match event.keyCode() {
                125 => Some("moveDown:"),
                126 => Some("moveUp:"),
                36 | 76 => Some("insertNewline:"),
                48 => Some("insertTab:"),
                _ => None,
            };
            if let Some(key) = key {
                if key != "insertNewline:" || !event.isARepeat() {
                    self.ivars().session.borrow_mut().key(key, false);
                }
                return true;
            }
        }
        if flags == NSEventModifierFlags::Command
            && event
                .charactersIgnoringModifiers()
                .is_some_and(|s| s.to_string().eq_ignore_ascii_case("k"))
        {
            if !event.isARepeat() {
                self.toggle_input_menu();
            }
            return true;
        }
        if [36, 76].contains(&event.keyCode()) && flags == NSEventModifierFlags::Command {
            if !event.isARepeat() {
                self.inline_input_control(
                    ruycast_native::connected::InputOperation::Expand,
                );
            }
            return true;
        }
        if event.keyCode() == 53 {
            if !event.isARepeat() {
                if self.cancel_pending_input_menu() {
                    return true;
                }
                if self.ivars().session.borrow().input_menu_open() {
                    self.ivars()
                        .session
                        .borrow_mut()
                        .key("cancelOperation:", false);
                    self.reconcile();
                } else {
                    self.cancel_editor();
                }
            }
            return true;
        }
        let items = self.ivars().session.borrow().surface().items;
        if let Some(item) = shortcut_action(&items, event) {
            if !event.isARepeat() {
                self.run_menu_item(item, self.menu_open());
            }
            return true;
        }
        false
    }
    /// A key while a form is open.
    fn editor_key(&self, event: &NSEvent, editor: &ruycast_native::actions::EditorView, flags: NSEventModifierFlags) -> bool {
        if [
            ruycast_native::actions::Mode::Alias,
            ruycast_native::actions::Mode::Edit,
            ruycast_native::actions::Mode::Input,
        ]
        .contains(&editor.mode)
        {
            let marked = self
                .ivars()
                .panel
                .firstResponder()
                .and_then(|e| {
                    e.downcast_ref::<NSTextView>()
                        .map(|text| unsafe { msg_send![text, hasMarkedText] })
                })
                .unwrap_or(false);
            if marked && [36, 76, 53].contains(&event.keyCode()) {
                return false;
            }
        }
        if event.keyCode() == 53 {
            if !event.isARepeat() {
                self.cancel_editor();
            }
            return true;
        }
        if takes_hotkey(event, flags) && self.take_hotkey() {
            return true;
        }
        if (event.keyCode() == 36 || event.keyCode() == 76)
            && (flags == NSEventModifierFlags::Command
                || ([ruycast_native::actions::Mode::Remove, ruycast_native::actions::Mode::ForceQuit].contains(&editor.mode)
                    && flags.is_empty()))
        {
            if !event.isARepeat() {
                // Return is for the button with the focus.
                if flags.is_empty() && self.ivars().surface.leaves(&self.ivars().panel) {
                    self.cancel_editor();
                } else {
                    self.save_editor();
                }
            }
            return true;
        }
        false
    }
    /// Command and a digit open that settings page, as a click on its tab. In
    /// an empty launcher they open that row.
    fn choose_page(&self, event: &NSEvent) -> bool {
        let state = self.ivars();
        let flags = event.modifierFlags().intersection(NSEventModifierFlags::DeviceIndependentFlagsMask);
        let Some(toolbar) = &state.toolbar else {
            return event.r#type() == NSEventType::KeyDown && flags == NSEventModifierFlags::Command && self.open_home_row(event);
        };
        if event.r#type() != NSEventType::KeyDown || flags != NSEventModifierFlags::Command
            || state.surface.record.active() || state.settings.records.iter().any(|record| record.active())
            || state.settings.dialog_open() || state.dashboard.dialog_open()
        {
            return false;
        }
        let digit = event.charactersIgnoringModifiers().and_then(|text| text.to_string().parse::<usize>().ok());
        let Some(tab) = digit.and_then(|digit| toolbar.tabs.get(digit.checked_sub(1)?)) else { return false };
        if !event.isARepeat() && tab.isEnabled() {
            unsafe { tab.performClick(None) };
        }
        true
    }
    /// The keys of a script result that have to do with its actions menu.
    fn result_menu_key(&self, event: &NSEvent) -> bool {
        if event.r#type() != NSEventType::KeyDown || self.menu_composing() {
            return false;
        }
        let flags = event.modifierFlags().intersection(NSEventModifierFlags::DeviceIndependentFlagsMask) & !(NSEventModifierFlags::Function | NSEventModifierFlags::NumericPad);
        let open = self.menu_open();
        let toggles = flags == NSEventModifierFlags::Command
            && event.charactersIgnoringModifiers().is_some_and(|text| text.to_string().eq_ignore_ascii_case("k"));
        if toggles {
            if !event.isARepeat() {
                if open { self.ivars().session.borrow_mut().key("cancelOperation:", false); } else { self.open_menu(); }
                self.reconcile();
            }
            return true;
        }
        let key = match event.keyCode() {
            125 => "moveDown:",
            126 => "moveUp:",
            36 | 76 => "insertNewline:",
            48 => "insertTab:",
            53 => "cancelOperation:",
            _ => return false,
        };
        if open && flags.is_empty() && key == "insertNewline:" && event.isARepeat() {
            return true;
        }
        open && flags.is_empty() && self.menu_key(key)
    }
    pub(crate) fn menu_open(&self) -> bool {
        self.ivars().session.borrow().actions_open()
    }
    pub(super) fn menu_composing(&self) -> bool {
        self.ivars().panel.firstResponder().and_then(|responder| {
            responder.downcast_ref::<NSTextView>().map(|text| unsafe { msg_send![text, hasMarkedText] })
        }).unwrap_or(false)
    }
}
/// The menu action whose shortcut this key press is. Plain and Shift-only
/// presses (Return, Escape, typing) keep their own handling.
fn shortcut_action<'a>(items: &'a [ruycast_native::action_menu::Item], event: &NSEvent) -> Option<&'a ruycast_native::action_menu::Item> {
    let flags = event.modifierFlags();
    let mods: Vec<&str> = [
        (NSEventModifierFlags::Control, "ctrl"),
        (NSEventModifierFlags::Option, "alt"),
        (NSEventModifierFlags::Shift, "shift"),
        (NSEventModifierFlags::Command, "cmd"),
    ]
    .into_iter()
    .filter(|(flag, _)| flags.contains(*flag))
    .map(|(_, name)| name)
    .collect();
    if !mods.iter().any(|m| matches!(*m, "ctrl" | "alt" | "cmd")) {
        return None;
    }
    // Letters follow the typed character so ⌘N means N on any layout; other
    // keys (Return, comma, period) use their key code.
    let typed = event.charactersIgnoringModifiers().map(|s| s.to_string().to_lowercase()).unwrap_or_default();
    let key = match typed.as_str() {
        letter if letter.len() == 1 && letter.chars().all(|c| c.is_ascii_lowercase()) => letter,
        _ => ruycast_native::recorder::key_name(event.keyCode())?,
    };
    items
        .iter()
        .find(|item| {
            item.shortcut.is_some_and(|shortcut| {
                let mut parts: Vec<&str> = shortcut.split('+').collect();
                parts.pop() == Some(key) && parts.len() == mods.len() && parts.iter().all(|p| mods.contains(p))
            })
        })
}
/// The keys that `hotkey_conflict::TAKE_KEYS` shows.
fn takes_hotkey(event: &NSEvent, flags: NSEventModifierFlags) -> bool {
    [36, 76].contains(&event.keyCode()) && flags & !NSEventModifierFlags::NumericPad == NSEventModifierFlags::Command | NSEventModifierFlags::Shift
}
