//! Recording a hotkey.
use super::*;

pub(super) fn probe(controller: &Controller, connection: &std::sync::Arc<ruycast_native::connected::Connection>, request: &serde_json::Value) -> Result<serde_json::Value, String> {
    let state = controller.ivars();
    match request["action"].as_str() {
        Some("record") => unsafe {
            state.surface.record.performClick(None);
        },
        Some("recorder-priority-prepare") | Some("recorder-priority-read") | Some("recorder-priority-release") => {
            let content=state.panel.contentView().ok_or("Missing owned recorder panel content")?;
            let existing=content.subviews().iter().find_map(|view| {
                view.downcast::<NSTextView>().ok().filter(|text|text.identifier().is_some_and(|id|id.to_string()=="owned-recorder-priority"))
            });
            if request["action"]=="recorder-priority-prepare" {
                if existing.is_some() || !state.surface.record.recording() {
                    return Err("An active recorder without an old priority fixture is required".into());
                }
                let text=NSTextView::initWithFrame(NSTextView::alloc(controller.mtm()),rect(0.,0.,200.,40.));
                text.setIdentifier(Some(ns_string!("owned-recorder-priority")));
                content.addSubview(&text);
                text.setString(ns_string!("Recorder text"));
                text.setAllowsUndo(true);
                if !state.panel.makeFirstResponder(Some(&text)) {
                    text.removeFromSuperview();
                    return Err("Owned recorder text responder did not acquire focus".into());
                }
                let undo=text.undoManager().ok_or("Owned recorder text has no undo manager")?;
                undo.removeAllActions();undo.setGroupsByEvent(false);undo.beginUndoGrouping();
                unsafe{let _:()=msg_send![&*text,insertText:ns_string!(" Ω"),replacementRange:objc2_foundation::NSRange::new(13,0)];}
                undo.endUndoGrouping();
                text.setSelectedRange(objc2_foundation::NSRange::new(2,3));
                let text_focused=state.panel.firstResponder().is_some_and(|r|std::ptr::eq::<objc2::runtime::AnyObject>(&*r as *const _ as *const _,&*text as *const _ as *const _));
                if !text_focused || state.surface.record.recording() || !undo.canUndo() {
                    state.panel.makeFirstResponder(None);text.removeFromSuperview();
                    return Err("Owned text focus did not retire recording or establish undo".into());
                }
                // Follow the real button/focus transfer; never force simultaneous text focus.
                unsafe{state.surface.record.performClick(None);}
                let recorder_focused=state.panel.firstResponder().is_some_and(|r|std::ptr::eq::<objc2::runtime::AnyObject>(&*r as *const _ as *const _,&*state.surface.record as *const _ as *const _));
                return Ok(serde_json::json!({"ok":true,"result":{"textFocusedBefore":text_focused,"recorderFocusedAfter":recorder_focused,"text":text.string().to_string(),"selection":[text.selectedRange().location,text.selectedRange().length],"canUndo":undo.canUndo()}}));
            }
            let text=existing.ok_or("Owned recorder priority text is absent")?;
            let value=serde_json::json!({"text":text.string().to_string(),"selection":[text.selectedRange().location,text.selectedRange().length],"canUndo":text.undoManager().is_some_and(|u|u.canUndo()),"textFocused":state.panel.firstResponder().is_some_and(|r|std::ptr::eq::<objc2::runtime::AnyObject>(&*r as *const _ as *const _,&*text as *const _ as *const _)),"recorderFocused":state.panel.firstResponder().is_some_and(|r|std::ptr::eq::<objc2::runtime::AnyObject>(&*r as *const _ as *const _,&*state.surface.record as *const _ as *const _)),"recording":state.surface.record.recording()});
            if request["action"]=="recorder-priority-release" {
                if value["textFocused"]==true {state.panel.makeFirstResponder(None);}
                text.removeFromSuperview();
            }
            return Ok(serde_json::json!({"ok":true,"result":value}));
        }
        Some("recorder-menu") => {
            let record = match request["record"].as_str() {
                Some("launcher") => state.settings.records[0].clone(),
                Some("clipboard") => state.settings.records[1].clone(),
                Some("inline") => state.surface.record.clone(),
                _ => return Err("Unknown owned recorder".into()),
            };
            let menu = if request["held"].as_bool().unwrap_or(false) {
                state.held_record_menu.borrow().clone()
            } else {
                let event = NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
                    NSEventType::RightMouseDown, NSPoint::new(0., 0.),
                    NSEventModifierFlags::empty(), 0., state.panel.windowNumber(),
                    None, 1, 1, 1.,
                ).ok_or("Owned menu event allocation failed")?;
                let menu: Option<Retained<NSMenu>> = unsafe {
                    msg_send![&*record, menuForEvent: &*event]
                };
                *state.held_record_menu.borrow_mut() = menu.clone();
                menu
            };
            let mut items = Vec::new();
            if let Some(menu) = menu {
                menu.update();
                items = menu.itemArray().iter().map(|item| serde_json::json!({
                    "title": item.title().to_string(), "enabled": item.isEnabled(),
                })).collect();
                if request["force"].as_bool().unwrap_or(false) {
                    let item = menu.itemAtIndex(0).ok_or("Owned menu item absent")?;
                    let target = item.target().ok_or("Owned menu target absent")?;
                    unsafe { let _: () = msg_send![&*target, useEitherCommand: &*item]; }
                } else if request["invoke"].as_bool().unwrap_or(false) && menu.numberOfItems() > 0 {
                    menu.performActionForItemAtIndex(0);
                }
            }
            return Ok(serde_json::json!({"ok":true,"result":{"menuItems": items, "value": record.value()}}));
        }
        Some("queued-recorder-hide") => {
            if state.panel.ivars().ordering_allowed || state.panel.ivars().management {
                return Err("Queued recorder probes require an own hidden launcher".into());
            }
            let own: &NSWindow = &state.panel;
            let attached = || state.surface.record.window()
                .is_some_and(|window| std::ptr::eq::<NSWindow>(&*window, own));
            let attached_before = attached();
            let (index, target_id, target_epoch, target_revision) = {
                let model = state.session.borrow();
                if !model.visible() || model.surface().editor.is_some()
                    || model.script_result().is_some() || model.dashboard().is_some()
                    || model.clipboard().is_some()
                    || !model.surface().items.iter().any(|item| item.id == "set-hotkey")
                    || state.surface.record.active() || !attached_before {
                    return Err("An attached idle recorder and eligible current target are required".into());
                }
                let index = model.selection().ok_or("Missing owned selected row")?;
                let row = model.row(index).filter(|row| !row.is_group)
                    .ok_or("Missing owned selected target")?;
                let Model::Live { view, .. } = &*model else {
                    return Err("Queued recorder probe requires the real live owner".into());
                };
                (index, row.id.to_string(), view.epoch, view.catalog_revision)
            };
            let pending_before = connection.pending_owned_inputs();
            if ["query", "actions", "close", "surface_cancel", "save", "preview", "transition", "native_probes"]
                .iter().any(|key| pending_before[*key] != 0) || pending_before["overflow"] != false {
                return Err("Queued recorder probe requires drained owned inputs".into());
            }
            let owner_before = connection.view();
            if !owner_before.visible || owner_before.editor.is_some()
                || owner_before.epoch != target_epoch || owner_before.catalog_revision != target_revision {
                return Err("Queued recorder probe requires an applied current owner snapshot".into());
            }
            let owner_revision_before = owner_before.revision;
            let intent_before = connection.latest_intent();
            let routing_before = connection.routing_revision();
            let dismissal_before = connection.latest_dismissal();
            let starts_before = state.recorder_acquire_starts.get();
            state.session.borrow_mut().named("set-hotkey", false, Some(index));
            // The model worker may prepare the draft concurrently. This
            // same main-thread turn cannot apply it or start its recorder.
            let intent_queued = connection.latest_intent();
            let routing_queued = connection.routing_revision();
            let dismissal_queued = connection.latest_dismissal();
            let pending_queued = connection.pending_owned_inputs();
            let attached_queued = attached();
            let native_editor_queued = state.session.borrow().surface().editor.is_some();
            let starts_queued = state.recorder_acquire_starts.get();
            state.session.borrow_mut().hide_palette();
            state.surface.stop();
            state.panel.orderOut(None);
            controller.reconcile();
            return Ok(serde_json::json!({"ok":true,"result":{
                "phase":"pre-native-main-apply", "targetId":target_id,
                "targetEpoch":target_epoch,"targetCatalogRevision":target_revision,
                "ownerRevisionBefore":owner_revision_before,
                "intentBefore":intent_before,"intentQueued":intent_queued,
                "routingBefore":routing_before,"routingQueued":routing_queued,
                "dismissalBefore":dismissal_before,"dismissalQueued":dismissal_queued,
                "dismissalAfterHide":connection.latest_dismissal(),
                "attachedBefore":attached_before,"attachedAfterQueue":attached_queued,
                "nativeEditorAfterQueue":native_editor_queued,
                "startsBefore":starts_before,"startsAfterQueue":starts_queued,
                "startsAfterHide":state.recorder_acquire_starts.get(),
                "pendingBefore":pending_before,"pendingQueued":pending_queued
            }}));
        }
        Some("schedule-begin-recorder") => {
            if state.keyboard.borrow().is_none() {
                return Err("Owned keyboard service required".into());
            }
            state.timers.borrow_mut().retain(|timer| timer.valid());
            if state.timers.borrow().len() >= 16 {
                return Err("Native scheduler is busy".into());
            }
            let home = std::path::PathBuf::from(
                std::env::var_os("RUYCAST_KEYBOARD_FIXTURE_HOME")
                    .ok_or("Missing owned keyboard fixture home")?,
            );
            let owner = Weak::new(controller);
            let timer = crate::main_loop::Timer::new(controller.mtm(), 0.1, move || {
                if let Some(owner) = owner.load() {
                    owner.guard_callback(|| {
                        owner.ivars().surface.record.begin();
                        let status = crate::native_keyboard::fixture_emit(49,6144,None);
                        let proof = serde_json::json!({"preparing":owner.ivars().surface.record.preparing(),"recording":owner.ivars().surface.record.recording(),"blockedCallback":status,"physicalHold":home.join("keyboard-register-entered").exists()});
                        std::fs::write(home.join("keyboard-nested-begin.json"),proof.to_string()).expect("Own nested recorder witness");
                        std::fs::write(home.join("keyboard-register-release"),b"release").expect("Own keyboard release");
                    });
                }
            })?;
            state.timers.borrow_mut().push(timer);
        }
        Some("schedule-pending-recorder") => {
            if state.keyboard.borrow().is_none() {
                return Err("Owned keyboard service required".into());
            }
            state.timers.borrow_mut().retain(|timer| timer.valid());
            if state.timers.borrow().len() >= 16 {
                return Err("Native scheduler is busy".into());
            }
            let home = std::path::PathBuf::from(
                std::env::var_os("RUYCAST_KEYBOARD_FIXTURE_HOME")
                    .ok_or("Missing owned keyboard fixture home")?,
            );
            let close = request["close"] == true;
            let owner = Weak::new(controller);
            let timer = crate::main_loop::Timer::new(controller.mtm(), 0.1, move || {
                if let Some(owner) = owner.load() {
                    owner.guard_callback(|| {
                        let state = owner.ivars();
                        let preparing = state.surface.record.preparing();
                        let recording = state.surface.record.recording();
                        snapshot(&owner, Some(&home.join("keyboard-pending.png")))
                            .expect("Own pending recorder render");
                        let text = screen_text(&owner);
                        let accessibility = accessibility_text(&owner);
                        let token = owner.recording_owner();
                        let mut consumed = vec![];
                        for (code, flags, chars) in [
                            (36, NSEventModifierFlags::Command, "\r"),
                            (36, NSEventModifierFlags::empty(), "\r"),
                        ] {
                            let event=NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(NSEventType::KeyDown,NSPoint::new(0.,0.),flags,0.,state.panel.windowNumber(),None,&NSString::from_str(chars),&NSString::from_str(chars),false,code).expect("Own pending recorder event");
                            consumed.push(owner.route_key(&event));
                        }
                        let unchanged = token == owner.recording_owner()
                            && state.surface.pending.get().is_none()
                            && state.surface.record.preparing();
                        let (code, flags, chars) = if close {
                            (13, NSEventModifierFlags::Command, "w")
                        } else {
                            (53, NSEventModifierFlags::empty(), "")
                        };
                        let event=NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(NSEventType::KeyDown,NSPoint::new(0.,0.),flags,0.,state.panel.windowNumber(),None,&NSString::from_str(chars),&NSString::from_str(chars),false,code).expect("Own pending recorder cancellation");
                        let cancelled = owner.route_key(&event)
                            && !state.surface.record.active();
                        let proof = serde_json::json!({"preparing":preparing,"recording":recording,"consumed":consumed,"unchanged":unchanged,"cancelled":cancelled,"physicalHold":home.join("keyboard-unregister-entered").exists(),"screenText":text,"accessibilityText":accessibility});
                        std::fs::write(home.join("keyboard-pending.json"),proof.to_string()).expect("Own pending recorder witness");
                        std::fs::write(home.join("keyboard-unregister-release"),b"release").expect("Own keyboard release");
                    });
                }
            })?;
            state.timers.borrow_mut().push(timer);
        }
        _ => return Err(UNKNOWN.into()),
    }
    read(controller, connection)
}
