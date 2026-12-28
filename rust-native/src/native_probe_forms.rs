//! Editors, forms and the input of a command.
use super::*;

pub(super) fn probe(controller: &Controller, connection: &std::sync::Arc<ruycast_native::connected::Connection>, request: &serde_json::Value) -> Result<serde_json::Value, String> {
    let state = controller.ivars();
    match request["action"].as_str() {
        Some("alias-main-gap-arm") => {
            return alias_gap_arm(controller,connection,AliasGapDispatch::CapturedStale).map(|result|serde_json::json!({"ok":true,"result":result}));
        }
        Some("alias-main-gap-ack-arm") => {
            return alias_gap_arm(controller,connection,AliasGapDispatch::Acknowledged).map(|result|serde_json::json!({"ok":true,"result":result}));
        }
        Some("form-focus") => return Ok(serde_json::json!({"ok":true,"result":state.surface.focus_probe(&state.panel, request)?})),
        Some("snippet-link")=>{
            let mut result=state.surface.command.snippet_probe(request)?;
            result["parentSaveEnabled"]=serde_json::json!(state.surface.save.isEnabled());
            result["parentSaveHidden"]=serde_json::json!(state.surface.save.isHidden());
            result["parentCancelEnabled"]=serde_json::json!(state.surface.cancel.isEnabled());
            result["parentRecordEnabled"]=serde_json::json!(state.surface.record.isEnabled());
            result["parentTabsEnabled"]=serde_json::json!(state.toolbar.as_ref().is_none_or(|bar|bar.tabs.iter().all(|b|b.isEnabled())));
            result["parentFieldsEnabled"]=serde_json::json!(state.surface.command.fields.borrow().iter().all(|f|f.input.isEnabled())&&state.surface.command.output.isEnabled()&&state.surface.command.enabled.isEnabled());
            result["parentFieldsLocked"]=serde_json::json!(state.surface.command.fields.borrow().iter().all(|f|!f.input.isEnabled())&&!state.surface.command.output.isEnabled()&&!state.surface.command.enabled.isEnabled());
            result["parentTabsLocked"]=serde_json::json!(state.toolbar.as_ref().is_some_and(|bar|bar.tabs.iter().all(|b|!b.isEnabled())));
            return Ok(serde_json::json!({"ok":true,"result":result}));
        },
        Some("snippet-fixture-control") => {
            let home = std::env::var_os("RUYCAST_WORKSPACE_FIXTURE_HOME")
                .map(std::path::PathBuf::from)
                .ok_or("Snippet fixture missing")?;
            if !ruycast_native::workspace::fixture_installed(&home) {
                return Err("Snippet fixture missing".into());
            }
            let ready = unsafe {
                libc::dlsym(
                    libc::RTLD_DEFAULT,
                    c"ruycast_snippet_fixture_ready".as_ptr(),
                )
            };
            let control = unsafe {
                libc::dlsym(
                    libc::RTLD_DEFAULT,
                    c"ruycast_snippet_fixture_control".as_ptr(),
                )
            };
            if ready.is_null() || control.is_null() {
                return Err("Complete snippet fixture unavailable".into());
            }
            let ready: unsafe extern "C" fn() -> u64 = unsafe { std::mem::transmute(ready) };
            if unsafe { ready() } != 0x5255504153544531 {
                return Err("Complete snippet fixture unavailable".into());
            }
            let operation = request["operation"]
                .as_u64()
                .filter(|n| [1, 2, 3].contains(n))
                .ok_or("Unknown own snippet control")?;
            let control: unsafe extern "C" fn(u32) = unsafe { std::mem::transmute(control) };
            unsafe { control(operation as u32) };
        }
        Some("alias-ime") | Some("command-ime") => {
            let field = if request["action"] == "command-ime" {
                state
                    .surface
                    .command
                    .fields
                    .borrow()
                    .first()
                    .ok_or("Command editor is not open")?
                    .input
                    .clone()
            } else {
                state.surface.alias.clone()
            };
            state.panel.makeFirstResponder(Some(&*field));
            let editor = field.currentEditor().ok_or("Missing alias field editor")?;
            let text = editor
                .downcast_ref::<NSTextView>()
                .ok_or("Wrong alias editor")?;
            unsafe {
                let _: () = msg_send![text,setMarkedText:ns_string!("に"),selectedRange:objc2_foundation::NSRange::new(1,0),replacementRange:objc2_foundation::NSRange::new(usize::MAX,0)];
            }
            let marked: bool = unsafe { msg_send![text, hasMarkedText] };
            if !marked {
                return Err("Alias composition was not established".into());
            }
            for (code, flags, selector) in [
                (36, NSEventModifierFlags::Command, sel!(insertNewline:)),
                (53, NSEventModifierFlags::empty(), sel!(cancelOperation:)),
            ] {
                let event=NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(NSEventType::KeyDown,NSPoint::new(0.,0.),flags,0.,state.panel.windowNumber(),None,ns_string!(""),ns_string!(""),false,code).ok_or("Local key allocation")?;
                if controller.route_key(&event) {
                    return Err("Alias shortcut bypassed native composition".into());
                }
                let handled: bool = unsafe {
                    msg_send![controller,control:&*field,textView:text,doCommandBySelector:selector]
                };
                if handled {
                    return Err("Alias delegate bypassed composition".into());
                }
            }
            unsafe {
                let _: () = msg_send![text, unmarkText];
            }
            if state.surface.pending.get().is_some() {
                return Err("Alias composition submitted a save".into());
            }
        }
        Some("alias-type") => {
            if state.surface.alias.isHidden() || !state.surface.alias.isEnabled() {
                return Err("Alias editor is not editable".into());
            }
            let editor = state
                .surface
                .alias
                .currentEditor()
                .ok_or("Alias field lost focus")?;
            let responder = state
                .panel
                .firstResponder()
                .ok_or("Missing alias responder")?;
            if !std::ptr::eq::<objc2::runtime::AnyObject>(
                &*editor as *const _ as *const _,
                &*responder as *const _ as *const _,
            ) {
                return Err("Alias field is not the current responder".into());
            }
            let text = editor
                .downcast_ref::<NSTextView>()
                .ok_or("Wrong alias field editor")?;
            let value =
                NSString::from_str(request["text"].as_str().ok_or("Missing alias text")?);
            unsafe {
                let _: () = msg_send![text,insertText:&*value,replacementRange:objc2_foundation::NSRange::new(usize::MAX,0)];
            }
        }
        Some("retain-argument") => {
            *state.stale_text.borrow_mut() = Some(
                state
                    .surface
                    .command
                    .arguments
                    .borrow()
                    .first()
                    .ok_or("No argument to retain")?
                    .clone(),
            );
        }
        Some("old-text-command") => {
            let old = state
                .stale_text
                .borrow_mut()
                .take()
                .ok_or("No retained text view")?;
            unsafe {
                let _: () = msg_send![&*old,doCommandBySelector:sel!(cancelOperation:)];
            }
        }
        Some("editor-text-command") => {
            let text = if let Some(index) = request["argument"].as_u64() {
                state
                    .surface
                    .command
                    .arguments
                    .borrow()
                    .get(index as usize)
                    .ok_or("No such argument")?
                    .clone()
            } else {
                state.surface.command.text.clone()
            };
            state.panel.makeFirstResponder(Some(&*text));
            if request["marked"] == true {
                unsafe {
                    let _: () = msg_send![&*text,setMarkedText:ns_string!("に"),selectedRange:objc2_foundation::NSRange::new(1,0),replacementRange:objc2_foundation::NSRange::new(usize::MAX,0)];
                }
                let marked: bool = unsafe { msg_send![&*text, hasMarkedText] };
                if !marked {
                    return Err("Text composition not established".into());
                }
            }
            unsafe {
                let _: () = msg_send![&*text,doCommandBySelector:sel!(cancelOperation:)];
            }
            if request["marked"] == true {
                unsafe {
                    let _: () = msg_send![&*text, unmarkText];
                }
            }
        }
        #[cfg(feature = "test-tools")]
        Some("schedule-input-submit") => {
            state.timers.borrow_mut().retain(|timer| timer.valid());
            if state.timers.borrow().len() >= 16 {
                return Err("Native scheduler is busy".into());
            }
            let expire = request["expire"] == true;
            let marker = state
                .probe_output
                .borrow()
                .as_ref()
                .ok_or("Missing fixture path")?
                .with_file_name("input-submit-fired");
            let ui = connection.clone();
            let owner = Weak::new(controller);
            state.timers.borrow_mut().push(crate::main_loop::Timer::new(
                controller.mtm(),
                0.1,
                move || {
                    if let Some(owner) = owner.load() {
                        owner.save_editor();
                        let witnessed = if expire {
                            ui.expire_input_for_test()
                        } else {
                            owner.cancel_editor();
                            true
                        };
                        if witnessed {
                            let _ = std::fs::write(&marker, b"witnessed");
                        }
                    }
                },
            )?);
        }
        Some("run-input-new-query") => {
            connection.query(request["query"].as_str().ok_or("Missing query")?);
        }
        Some("run-input-ime") => {
            let text = &state.surface.command.text;
            unsafe {
                let _: () = msg_send![&**text,setMarkedText:ns_string!("に"),selectedRange:objc2_foundation::NSRange::new(1,0),replacementRange:objc2_foundation::NSRange::new(usize::MAX,0)];
            }
            let marked: bool = unsafe { msg_send![&**text, hasMarkedText] };
            let before = connection.latest_intent();
            let mut handled = false;
            for (code, flags) in [
                (36, NSEventModifierFlags::Command),
                (53, NSEventModifierFlags::empty()),
            ] {
                let event=NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(NSEventType::KeyDown,NSPoint::new(0.,0.),flags,0.,state.panel.windowNumber(),None,ns_string!(""),ns_string!(""),false,code).ok_or("Missing fixture event")?;
                handled |= controller.route_key(&event);
            }
            controller.save_editor();
            unsafe {
                let _: () = msg_send![&**text, unmarkText];
            }
            if !marked || handled || before != connection.latest_intent() {
                return Err("Run input interrupted native composition".into());
            }
            return Ok(serde_json::json!({"ok":true,"result":{"runAndEscapeIgnored":true}}));
        }
        Some("retain-input-button") => {
            if !state.session.borrow().input_menu_open() {
                return Err("No input menu".into());
            }
            *state.stale_input_menu.borrow_mut() = state
                .surface
                .actions
                .buttons()
                .into_iter()
                .filter(|b| !b.isHidden())
                .nth(request["index"].as_u64().unwrap_or(1) as usize);
        }
        Some("old-input-button") => {
            if let Some(button) = state.stale_input_menu.borrow().as_ref() {
                unsafe {
                    button.performClick(None);
                }
            }
        }
        Some("run-inline-selector") => {
            let editor = state.input.currentEditor().ok_or("No field editor")?;
            let text = editor.downcast_ref::<NSTextView>().ok_or("Wrong editor")?;
            let selector = match request["selector"].as_str() {
                Some("line-break") => sel!(insertLineBreak:),
                Some("newline-ignore") => sel!(insertNewlineIgnoringFieldEditor:),
                _ => return Err("Unknown input selector".into()),
            };
            let handled: bool = unsafe {
                msg_send![controller,control:&*state.input,textView:text,doCommandBySelector:selector]
            };
            if !handled {
                return Err("Expand selector was not handled".into());
            }
        }
        #[cfg(feature = "test-tools")]
        Some("defer-input-child") => {
            state.defer_input_child.set(request["defer"] == true);
            return Ok(
                serde_json::json!({"ok":true,"result":{"pendingChild":connection.view().editor.as_ref().is_some_and(|e| e.suspended_input_token.is_some())}}),
            );
        }
        #[cfg(feature = "test-tools")]
        Some("schedule-input-action-cancel") => {
            state.timers.borrow_mut().retain(|timer| timer.valid());
            if state.timers.borrow().len() >= 16 {
                return Err("Native scheduler is busy".into());
            }
            let owner = Weak::new(controller);
            let marker = state
                .probe_output
                .borrow()
                .as_ref()
                .ok_or("Missing fixture path")?
                .with_file_name("input-action-cancel-fired");
            state.timers.borrow_mut().push(crate::main_loop::Timer::new(controller.mtm(), 0.1, move || {
                if let Some(owner) = owner.load() { owner.guard_callback(|| {
                    owner.ivars().session.borrow().input_menu(Some("set-alias".into()), None, vec![]);
                    owner.ivars().session.borrow_mut().key("cancelOperation:", false);
                    owner.reconcile();
                    if owner.ivars().input.isEnabled() {
                        if let Some(text) = owner.ivars().input.currentEditor().and_then(|e| e.downcast::<NSTextView>().ok()) {
                            unsafe { let _: () = msg_send![&*text,insertText:ns_string!(" continued"),replacementRange:objc2_foundation::NSRange::new(usize::MAX,0)]; }
                            let _ = std::fs::write(&marker, b"typed before owner acknowledgement");
                        }
                    }
                }); }
            })?);
        }
        #[cfg(feature = "test-tools")]
        Some("schedule-inline-control") => {
            state.timers.borrow_mut().retain(|timer| timer.valid());
            if state.timers.borrow().len() >= 16 {
                return Err("Native scheduler is busy".into());
            }
            let operation = match request["operation"].as_str() {
                Some("expand") => ruycast_native::connected::InputOperation::Expand,
                Some("menu") => ruycast_native::connected::InputOperation::Menu,
                _ => return Err("Unknown input operation".into()),
            };
            let expire = request["expire"] == true;
            let cancel = request["cancel"] == true;
            let owner = Weak::new(controller);
            let ui = connection.clone();
            let marker = state
                .probe_output
                .borrow()
                .as_ref()
                .ok_or("Missing fixture path")?
                .with_file_name("inline-control-fired");
            state.timers.borrow_mut().push(crate::main_loop::Timer::new(controller.mtm(),0.1,move||{if let Some(owner)=owner.load(){owner.guard_callback(||{
                owner.inline_input_control(operation);
                let witnessed=if expire {ui.expire_input_for_test()} else if cancel {
                    let cancelled=owner.cancel_pending_input_menu();
                    let text=owner.ivars().input.currentEditor().and_then(|e|e.downcast::<NSTextView>().ok());
                    if let Some(text)=text {unsafe{let _:()=msg_send![&*text,insertText:ns_string!(" continued"),replacementRange:objc2_foundation::NSRange::new(usize::MAX,0)];}}
                    cancelled && owner.ivars().input.isEnabled()
                } else {false};
                if witnessed {let _=std::fs::write(&marker,b"witnessed");}
            });}})?);
        }
        Some("run-inline-mark") | Some("query-composing") => {
            let editor = state
                .input
                .currentEditor()
                .ok_or("No native field editor")?;
            let text = editor
                .downcast_ref::<NSTextView>()
                .ok_or("Wrong field editor")?;
            let value = NSString::from_str(request["text"].as_str().unwrap_or("に"));
            unsafe {
                let _: () = msg_send![text,setMarkedText:&*value,selectedRange:objc2_foundation::NSRange::new(value.length(),0),replacementRange:objc2_foundation::NSRange::new(0,text.string().length())];
            }
            if request["action"] == "query-composing" {
                let note = unsafe {
                    NSNotification::notificationWithName_object(
                        ns_string!("NSControlTextDidChangeNotification"),
                        Some(&state.input),
                    )
                };
                unsafe {
                    let _: () = msg_send![controller,controlTextDidChange:&*note];
                }
            }
        }
        Some("run-inline-unmark") | Some("query-commit") => {
            if let Some(text) = state
                .input
                .currentEditor()
                .and_then(|e| e.downcast::<NSTextView>().ok())
            {
                unsafe {
                    let _: () = msg_send![&*text, unmarkText];
                }
            }
            if request["action"] == "query-commit" {
                let note = unsafe {
                    NSNotification::notificationWithName_object(
                        ns_string!("NSControlTextDidChangeNotification"),
                        Some(&state.input),
                    )
                };
                unsafe {
                    let _: () = msg_send![controller,controlTextDidChange:&*note];
                }
            }
        }
        Some("run-inline-ime-guards") => {
            let editor = state
                .input
                .currentEditor()
                .ok_or("No inline field editor")?;
            let text = editor.downcast_ref::<NSTextView>().ok_or("Wrong editor")?;
            let marked: bool = unsafe { msg_send![text, hasMarkedText] };
            if !marked {
                return Err("Fixture has no marked text".into());
            }
            let intent = connection.latest_intent();
            for operation in [
                ruycast_native::connected::InputOperation::Run,
                ruycast_native::connected::InputOperation::Expand,
                ruycast_native::connected::InputOperation::Menu,
            ] {
                controller.inline_input_control(operation);
            }
            for (code, flags) in [
                (36, NSEventModifierFlags::Command),
                (53, NSEventModifierFlags::empty()),
            ] {
                let event=NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(NSEventType::KeyDown,NSPoint::new(0.,0.),flags,0.,state.panel.windowNumber(),None,ns_string!(""),ns_string!(""),false,code).ok_or("No fixture key")?;
                if controller.route_key(&event) {
                    return Err("Inline composition key was intercepted".into());
                }
            }
            if intent != connection.latest_intent() || state.surface.pending.get().is_some() {
                return Err("Inline composition submitted input".into());
            }
        }
        Some("run-inline-read") => {
            let editor = state
                .input
                .currentEditor()
                .ok_or("No inline field editor")?;
            let text = editor
                .downcast_ref::<NSTextView>()
                .ok_or("Wrong inline field editor")?;
            let marked: bool = unsafe { msg_send![text, hasMarkedText] };
            return Ok(
                serde_json::json!({"ok":true,"result":{"text":text.string().to_string(),"marked":marked,"canUndo":text.undoManager().is_some_and(|u|u.canUndo()),"editorAddress":text as *const _ as usize,"focused":state.panel.firstResponder().is_some_and(|r|std::ptr::eq::<objc2::runtime::AnyObject>(&*r as *const _ as *const _,text as *const _ as *const _)),"selectedLocation":text.selectedRange().location,"selectedLength":text.selectedRange().length,"pending":state.surface.pending.get().is_some(),"enabled":state.input.isEnabled(),"query":state.session.borrow().query(),"token":state.run_inline_token.get()}}),
            );
        }
        Some("run-inline-type") => {
            if !state.input.isEnabled() || state.run_inline_token.get() == 0 {
                return Err("Inline input is not editable".into());
            }
            let editor = state
                .input
                .currentEditor()
                .ok_or("Inline input lost native focus")?;
            let text = editor
                .downcast_ref::<NSTextView>()
                .ok_or("Wrong inline field editor")?;
            let value =
                NSString::from_str(request["text"].as_str().ok_or("Missing inline text")?);
            unsafe {
                let _: () = msg_send![text,insertText:&*value,replacementRange:objc2_foundation::NSRange::new(usize::MAX,0)];
            }
        }
        Some("template-mark") => {
            state.surface.template.mark_field(
                request["index"].as_u64().unwrap_or(0) as usize,
                request["text"].as_str().ok_or("Missing text")?,
            )?;
        }
        Some("template-unmark") => {
            state.surface.template.unmark();
        }
        Some("template-scroll") => {
            state
                .surface
                .template
                .scroll_to(request["y"].as_f64().unwrap_or(0.));
        }
        Some("template-retain") => {
            state
                .surface
                .template
                .retain_field(request["index"].as_u64().unwrap_or(0) as usize)?;
        }
        Some("template-stale") => {
            return Ok(
                serde_json::json!({"ok":true,"result":state.surface.template.stale_callbacks()?}),
            )
        }
        Some("template-read") => {
            return Ok(serde_json::json!({"ok":true,"result":state.surface.template.inspect()}))
        }
        Some("app-picker") => {
            if request["command"].as_str() == Some("read") {
                return Ok(
                    serde_json::json!({"ok":true,"result":state.surface.command.app_read()}),
                );
            }
            state.surface.command.app_probe(
                request["command"]
                    .as_str()
                    .ok_or("Missing app choice action")?,
                request["index"].as_u64().unwrap_or(0) as usize,
            )?;
        }
        Some("template-choice") => state.surface.template.choice_probe(
            request["command"].as_str().ok_or("Missing choice action")?,
            request["index"].as_u64().unwrap_or(0) as usize,
        )?,
        Some("template-type") => {
            state.surface.template.type_field(
                request["index"].as_u64().ok_or("Missing field index")? as usize,
                request["text"].as_str().ok_or("Missing text")?,
                request["append"].as_bool().unwrap_or(false),
            )?;
        }
        Some("template-choose") => {
            state.surface.template.choose_field(
                request["index"].as_u64().ok_or("Missing field index")? as usize,
                request["selected"].as_u64().ok_or("Missing choice")? as usize,
            )?;
        }
        Some("run-input-read") => {
            if !state
                .session
                .borrow()
                .surface()
                .editor
                .is_some_and(|e| e.mode == ruycast_native::actions::Mode::Input)
            {
                return Err("No run input is open".into());
            }
            let text = &state.surface.command.text;
            let focused = state.panel.firstResponder().is_some_and(|r| {
                std::ptr::eq::<objc2::runtime::AnyObject>(
                    &*r as *const _ as *const _,
                    &**text as *const _ as *const _,
                )
            });
            // Observe the real selector without adding an NSTextStorage feature dependency.
            let has_text_storage = unsafe {
                let storage: Option<Retained<NSObject>> = msg_send![&**text, textStorage];
                storage.is_some()
            };
            return Ok(
                serde_json::json!({"ok":true,"result":{"text":text.string().to_string(),"editable":text.isEditable(),"focused":focused,"allowsUndo":text.allowsUndo(),"hasTextStorage":has_text_storage,"hasTextContainer":unsafe{text.textContainer()}.is_some(),"canUndo":text.undoManager().is_some_and(|m|m.canUndo()),"pending":state.surface.pending.get().is_some()}}),
            );
        }
        Some("run-input-type") => {
            let text = &state.surface.command.text;
            if !text.isEditable()
                || !state.panel.firstResponder().is_some_and(|r| {
                    std::ptr::eq::<objc2::runtime::AnyObject>(
                        &*r as *const _ as *const _,
                        &**text as *const _ as *const _,
                    )
                })
            {
                return Err("Run input has no native typing focus".into());
            }
            let value =
                NSString::from_str(request["text"].as_str().ok_or("Missing run input")?);
            unsafe {
                let _: () = msg_send![&**text,insertText:&*value,replacementRange:objc2_foundation::NSRange::new(usize::MAX,0)];
            }
        }
        Some("snippet-type") => {
            if state.surface.command.scroll.isHidden() {
                return Err("Command editor is not open".into());
            }
            let text = &state.surface.command.text;
            state.panel.makeFirstResponder(Some(&**text));
            let value =
                NSString::from_str(request["text"].as_str().ok_or("Missing snippet text")?);
            unsafe {
                let _: () = msg_send![&**text,insertText:&*value,replacementRange:objc2_foundation::NSRange::new(usize::MAX,0)];
            }
        }
        Some("snippet-undo-state") => {
            return Ok(
                serde_json::json!({"ok":true,"result":{"canUndo":state.surface.command.text.undoManager().is_some_and(|m|m.canUndo())}}),
            );
        }
        Some("command-read") => {
            if state.surface.command.scroll.isHidden() {
                return Err("Command editor is not open".into());
            }
            return Ok(
                serde_json::json!({"ok":true,"result":{"value":state.surface.command.value(state.surface.record.value())?,"recording":state.surface.record.recording()}}),
            );
        }
        Some("editor-record") => {
            let record = &state.surface.record;
            let clip = state.surface.command.scroll.contentView();
            let frame = record.convertRect_toView(record.bounds(), Some(&clip));
            let bounds = clip.bounds();
            let point = NSPoint::new(frame.origin.x + frame.size.width / 2., frame.origin.y + frame.size.height / 2.);
            let parent = unsafe { record.superview() }.ok_or("Recorder detached")?;
            let content = state.panel.contentView().ok_or("Missing content")?;
            let local = record.convertPoint_toView(NSPoint::new(record.bounds().size.width/2.,record.bounds().size.height/2.), Some(&content));
            let hit = content.hitTest(local).is_some_and(|v| std::ptr::eq::<NSView>(&*v, &**record as *const _ as *const NSView));
            if request["click"].as_bool() == Some(true) { unsafe { record.performClick(None); } }
            return Ok(serde_json::json!({"ok":true,"result":{"frame":[record.frame().origin.x,record.frame().origin.y,record.frame().size.width,record.frame().size.height],"identity":format!("{:p}",&**record),"inDocument":state.surface.command.scroll.documentView().is_some_and(|doc|std::ptr::eq::<NSView>(&*parent,&*doc)),"hit":hit,"visibleCenter":point.x>=bounds.origin.x&&point.x<bounds.origin.x+bounds.size.width&&point.y>=bounds.origin.y&&point.y<bounds.origin.y+bounds.size.height,"recording":record.recording(),"preparing":record.preparing(),"help":record.accessibilityHelp().map(|s|s.to_string())}}));
        }
        Some("editor-layout") => { return Ok(serde_json::json!({"ok":true,"result":state.surface.command.geometry(request)})); }
        Some("editor-mark") | Some("editor-unmark") => {
            let text=&state.surface.command.text;state.panel.makeFirstResponder(Some(&**text));
            unsafe{if request["action"]=="editor-mark"{let _:()=msg_send![&**text,setMarkedText:ns_string!("日本"),selectedRange:objc2_foundation::NSRange::new(2,0),replacementRange:objc2_foundation::NSRange::new(usize::MAX,0)];}else{let _:()=msg_send![&**text,unmarkText];}}
            return Ok(serde_json::json!({"ok":true,"result":state.surface.command.geometry(request)}));
        }
        Some("command-input") => {
            if state.surface.command.scroll.isHidden() {
                return Err("Command editor is not open".into());
            }
            let key = request["key"].as_str().ok_or("Missing command field")?;
            match key {
                "target"
                    if state
                        .session
                        .borrow()
                        .surface()
                        .editor
                        .is_some_and(|e| e.command["kind"] == "snippet") =>
                {
                    state.surface.command.text.setString(&NSString::from_str(
                        request["text"].as_str().ok_or("Missing text")?,
                    ))
                }
                "snippetOutput" => state.surface.command.output.selectItemAtIndex(
                    match request["text"].as_str() {
                        Some("teams") => 1,
                        Some("html") => 2,
                        _ => 0,
                    },
                ),
                "enabled" => {
                    state
                        .surface
                        .command
                        .enabled
                        .setState(if request["value"] == false {
                            NSControlStateValueOff
                        } else {
                            NSControlStateValueOn
                        })
                }
                "autoQuit" | "autoQuitRisk" => {
                    let button = if key == "autoQuit" { &state.surface.command.auto_quit } else { &state.surface.command.auto_quit_risk };
                    if (button.state() == NSControlStateValueOn) != (request["value"] == true) {
                        unsafe { button.performClick(None); }
                    }
                }
                _ => {
                    let fields = state.surface.command.fields.borrow();
                    let field = fields
                        .iter()
                        .find(|f| f.key == key)
                        .ok_or("No such command field")?;
                    field.input.setStringValue(&NSString::from_str(
                        request["text"].as_str().ok_or("Missing text")?,
                    ));
                }
            }
        }
        Some("command-argument") => {
            let args = state.surface.command.arguments.borrow();
            let arg = args
                .get(request["index"].as_u64().ok_or("Missing argument")? as usize)
                .ok_or("No such argument")?;
            arg.setString(&NSString::from_str(
                request["text"].as_str().ok_or("Missing argument text")?,
            ));
        }
        // Only a button that can be seen can be pressed.
        Some("add-argument") if state.surface.command.add_argument.isHiddenOrHasHiddenAncestor() => return Err("The arguments are folded away".into()),
        Some("add-argument") => unsafe {
            state.surface.command.add_argument.performClick(None);
        },
        Some("remove-argument") => {
            let args = state.surface.command.remove_arguments.borrow();
            let button = args
                .get(request["index"].as_u64().ok_or("Missing argument")? as usize)
                .ok_or("No such argument")?
                .clone();
            drop(args);
            unsafe {
                button.performClick(None);
            }
        }
        Some("command-type") => {
            let field = state.surface.command.fields.borrow();
            let field = field.first().ok_or("Command editor is not open")?;
            let editor = field
                .input
                .currentEditor()
                .ok_or("Command name lost focus")?;
            let text = editor
                .downcast_ref::<NSTextView>()
                .ok_or("Wrong name editor")?;
            let value = NSString::from_str(request["text"].as_str().ok_or("Missing text")?);
            unsafe {
                let _: () = msg_send![text,insertText:&*value,replacementRange:objc2_foundation::NSRange::new(usize::MAX,0)];
            }
        }
        Some("command-scroll") => {
            let clip = state.surface.command.scroll.contentView();
            let mut bounds = clip.bounds();
            bounds.origin = NSPoint::new(0., request["y"].as_f64().unwrap_or(0.));
            clip.scrollToPoint(clip.constrainBoundsRect(bounds).origin);
            state.surface.command.scroll.reflectScrolledClipView(&clip);
        }
        Some("alias-input") => {
            if state.surface.alias.isHidden() {
                return Err("Alias editor is not open".into());
            }
            state.surface.alias.setStringValue(&NSString::from_str(
                request["text"].as_str().ok_or("Missing alias")?,
            ));
        }
        Some("save-editor") => unsafe {
            state.surface.save.performClick(None);
        },
        Some("remove-hotkey") => {
            if state.surface.remove.isHiddenOrHasHiddenAncestor() || !state.surface.remove.isEnabled() {
                return Err("There is no hotkey to remove".into());
            }
            unsafe { state.surface.remove.performClick(None); }
        }
        Some("cancel-editor") => unsafe {
            state.surface.cancel.performClick(None);
        },
        Some("alias-undo-state") => {
            let editor = state
                .surface
                .alias
                .currentEditor()
                .ok_or("Alias lost focus")?;
            let text = editor
                .downcast_ref::<NSTextView>()
                .ok_or("Wrong alias editor")?;
            return Ok(
                serde_json::json!({"ok":true,"result":{"canUndo":text.undoManager().is_some_and(|m|m.canUndo())}}),
            );
        }
        _ => return Err(UNKNOWN.into()),
    }
    read(controller, connection)
}
