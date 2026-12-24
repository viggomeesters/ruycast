//! Running commands, their results and what is timed around them.
use super::*;

pub(super) fn probe(controller: &Controller, connection: &std::sync::Arc<ruycast_native::connected::Connection>, request: &serde_json::Value) -> Result<serde_json::Value, String> {
    let state = controller.ivars();
    match request["action"].as_str() {
        Some("utility-board") => {
            use sha2::Digest;
            let board=crate::native_services::shared_fixture_board().ok_or("Complete owned Utility board required.")?;
            let text=board.stringForType(unsafe{NSPasteboardTypeString}).map(|s|s.to_string()).unwrap_or_default();
            let concealed=board.dataForType(&NSString::from_str("org.nspasteboard.ConcealedType")).is_some();
            return Ok(serde_json::json!({"ok":true,"result":{"privateNamedBoard":true,"concealed":concealed,"textLength":text.chars().count(),"textSHA256":format!("{:x}",sha2::Sha256::digest(text.as_bytes())),"changeCount":board.changeCount()}}));
        }
        Some("workspace-release-callbacks") => {
            let home = std::env::var_os("RUYCAST_WORKSPACE_FIXTURE_HOME")
                .map(std::path::PathBuf::from)
                .ok_or("Workspace fixture missing")?;
            if !ruycast_native::workspace::fixture_installed(&home) {
                return Err("Workspace fixture boundary unavailable".into());
            }
            let symbol = unsafe {
                libc::dlsym(
                    libc::RTLD_DEFAULT,
                    c"ruycast_workspace_fixture_release".as_ptr(),
                )
            };
            if symbol.is_null() {
                return Err("Workspace fixture release unavailable".into());
            }
            let release: unsafe extern "C" fn() = unsafe { std::mem::transmute(symbol) };
            unsafe {
                release();
            }
        }
        Some("execution-ime-escape") => {
            let editor = state.input.currentEditor().ok_or("Missing native editor")?;
            let text = editor
                .downcast_ref::<NSTextView>()
                .ok_or("Wrong native editor")?;
            unsafe {
                let _: () = msg_send![text,setMarkedText:ns_string!("に"),selectedRange:objc2_foundation::NSRange::new(1,0),replacementRange:objc2_foundation::NSRange::new(usize::MAX,0)];
            }
            let marked: bool = unsafe { msg_send![text, hasMarkedText] };
            let before = connection.latest_dismissal();
            let event=NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(NSEventType::KeyDown,NSPoint::new(0.,0.),NSEventModifierFlags::empty(),0.,state.panel.windowNumber(),None,ns_string!(""),ns_string!(""),false,53).ok_or("Missing local Escape")?;
            let handled = controller.route_key(&event);
            unsafe {
                let _: () = msg_send![text, unmarkText];
            }
            if !marked || handled || before != connection.latest_dismissal() {
                return Err("Running Escape interrupted native composition".into());
            }
            return Ok(serde_json::json!({"ok":true,"result":{"imeEscapeIgnored":true}}));
        }
        Some("schedule-execution-intent") => {
            state.timers.borrow_mut().retain(|timer| timer.valid());
            if state.timers.borrow().len() >= 16 {
                return Err("Native scheduler is busy".into());
            }
            let mode = request["mode"].as_str().ok_or("Missing mode")?.to_string();
            if !["query", "menu", "editor", "selection", "stop"].contains(&mode.as_str()) {
                return Err("Unknown execution intent".into());
            }
            let marker = state
                .probe_output
                .borrow()
                .as_ref()
                .ok_or("Missing fixture path")?
                .with_file_name("execution-intent-fired");
            let owner = Weak::new(controller);
            let connected = connection.clone();
            let timer = crate::main_loop::Timer::new(controller.mtm(), 0.1, move || {
                if let Some(owner) = owner.load() {
                    owner.guard_callback(|| {
                        match mode.as_str() {
                            "query" => {
                                owner.ivars().input.setStringValue(ns_string!("finder"));
                                let note = unsafe {
                                    NSNotification::notificationWithName_object(
                                        ns_string!("NSControlTextDidChangeNotification"),
                                        Some(&owner.ivars().input),
                                    )
                                };
                                unsafe {
                                    let _: () = msg_send![&*owner,controlTextDidChange:&*note];
                                }
                            }
                            "menu" => owner.ivars().session.borrow_mut().toggle_actions(),
                            "editor" => {
                                let row =
                                    usize::try_from(owner.ivars().table.selectedRow()).ok();
                                owner.ivars().session.borrow_mut().named(
                                    "set-alias",
                                    false,
                                    row,
                                );
                            }
                            "selection" => {
                                owner.ivars().session.borrow_mut().select_row(Some(1))
                            }
                            "stop" => connected.request_stop(),
                            _ => unreachable!(),
                        }
                        owner.reconcile();
                        std::fs::write(&marker, b"fired")
                            .expect("own execution intent witness");
                    });
                }
            })?;
            state.timers.borrow_mut().push(timer);
        }
        Some("reject-stale-execution-view") => {
            let mut stale = connection.view();
            stale.completion_intent = Some(connection.latest_intent());
            stale.visible = false;
            state.session.borrow_mut().toggle_actions();
            let applied = apply_view(
                controller,
                connection,
                stale,
                true,
                &NSApplication::sharedApplication(controller.mtm()),
            );
            if applied || !state.session.borrow().visible() {
                return Err("Stale execution view changed native state".into());
            }
        }
        Some("schedule-save-cancel")
        | Some("schedule-save-hide")
        | Some("schedule-menu-cancel") => {
            state.timers.borrow_mut().retain(|timer| timer.valid());
            if state.timers.borrow().len() >= 16 {
                return Err("Native scheduler is busy".into());
            }
            let owner = Weak::new(controller);
            let mode = request["action"].as_str().unwrap().to_string();
            let timer = crate::main_loop::Timer::new(controller.mtm(), 0.2, move || {
                if let Some(owner) = owner.load() {
                    owner.guard_callback(|| {
                        if mode == "schedule-menu-cancel" {
                            owner
                                .ivars()
                                .session
                                .borrow_mut()
                                .key("insertNewline:", false);
                            owner
                                .ivars()
                                .session
                                .borrow_mut()
                                .key("cancelOperation:", false);
                            owner.reconcile();
                        } else {
                            owner.save_editor();
                            owner.cancel_editor();
                            if mode == "schedule-save-hide" {
                                owner.ivars().session.borrow_mut().hide_palette();
                                owner.ivars().panel.orderOut(None);
                                owner.reconcile();
                            }
                        }
                    });
                }
            })?;
            state.timers.borrow_mut().push(timer);
        }
        Some("arm-slow-prefill") => {
            if !connection.arm_test_prefill() {
                return Err("Hidden prefill fixture unavailable".into());
            }
        }
        Some("cancel-creation-origin") => {
            let token = state
                .session
                .borrow()
                .surface()
                .editor
                .and_then(|e| e.origin_menu)
                .ok_or("Editor has no originating menu")?;
            connection.action(ruycast_native::connected::Action::CloseActions { token });
            apply_view(
                controller,
                connection,
                connection.view(),
                true,
                &NSApplication::sharedApplication(controller.mtm()),
            );
        }
        Some("schedule-menu-escape") => {
            state.timers.borrow_mut().retain(|timer| timer.valid());
            if state.timers.borrow().len() >= 16 {
                return Err("Native scheduler is busy".into());
            }
            let owner = Weak::new(controller);
            let timer = crate::main_loop::Timer::new(controller.mtm(), 0.2, move || {
                if let Some(owner) = owner.load() {
                    owner.guard_callback(|| {
                        owner
                            .ivars()
                            .session
                            .borrow_mut()
                            .key("cancelOperation:", false);
                        owner.reconcile();
                    });
                }
            })?;
            state.timers.borrow_mut().push(timer);
        }
        Some("schedule-escape") => {
            state.timers.borrow_mut().retain(|timer| timer.valid());
            if state.timers.borrow().len() >= 16 {
                return Err("Native scheduler is busy".into());
            }
            let connection = connection.clone();
            let timer = crate::main_loop::Timer::new(controller.mtm(), 0.2, move || {
                connection.action(ruycast_native::connected::Action::Key(
                    "cancelOperation:".into(),
                ))
            })?;
            state.timers.borrow_mut().push(timer);
        }
        Some("rich-query-type")
        | Some("rich-query-read")
        | Some("rich-query-mark")
        | Some("rich-query-unmark") => {
            if !state
                .session
                .borrow()
                .script_result()
                .is_some_and(|r| !r.detail_visible && !r.busy)
            {
                return Err("Result search unavailable".into());
            }
            return Ok(
                serde_json::json!({"ok":true,"result":state.result_panel.query_probe(request["action"].as_str().unwrap_or(""),request["text"].as_str())}),
            );
        }
        Some("rich-query-native-event") => {
            let event=NSEvent::otherEventWithType_location_modifierFlags_timestamp_windowNumber_context_subtype_data1_data2(NSEventType::ApplicationDefined,NSPoint::new(0.,0.),NSEventModifierFlags::empty(),0.,0,None,0,0,0).ok_or("Own application event unavailable")?;
            NSApplication::sharedApplication(controller.mtm()).postEvent_atStart(&event, false);
        }
        Some("retain-result-query") => state.result_panel.retain_query(),
        Some("stale-result-query") => {
            return Ok(
                serde_json::json!({"ok":true,"result":state.result_panel.exercise_stale_query()}),
            )
        }
        Some("retain-result-text") => state.result_panel.retain_text(),
        Some("stale-result-text") => state.result_panel.stale_text_escape(),
        Some("schedule-result-close") => {
            let query_before = request["queryBeforeClose"] == true;
            let snapshot = connection.view();
            let token = snapshot
                .script_result
                .as_ref()
                .ok_or("Missing result")?
                .token;
            let path = state
                .probe_output
                .borrow()
                .as_ref()
                .and_then(|p| p.parent())
                .ok_or("Missing fixture profile")?
                .join("result-close-barrier.json");
            let weak = Weak::new(controller);
            let connection = connection.clone();
            let timer = crate::main_loop::Timer::new(controller.mtm(), 0.1, move || {
                if let Some(owner) = weak.load() {
                    let before = connection.latest_epoch();
                    if query_before {
                        let _ = owner
                            .ivars()
                            .result_panel
                            .query_probe("rich-query-type", Some("queued input"));
                    }
                    let query_advanced = connection.latest_epoch() > before;
                    owner.result_control(token, "close");
                    let rejected = !apply_view(
                        &owner,
                        &connection,
                        snapshot.clone(),
                        true,
                        &NSApplication::sharedApplication(owner.mtm()),
                    );
                    let _=std::fs::write(&path,serde_json::json!({"rejected":rejected,"windowShown":owner.ivars().panel.isVisible(),"queryBeforeClose":query_before,"queryEpochAdvanced":query_advanced}).to_string());
                }
            })?;
            state.timers.borrow_mut().push(timer);
        }
        Some("result-control") => {
            let name = format!("result.{}", request["name"].as_str().unwrap_or(""));
            let item = state.session.borrow().surface().items.into_iter().find(|item| item.id == name).ok_or("Result control unavailable")?;
            controller.run_menu_item(&item, false);
        }
        Some("retain-result-button") => {
            let name = format!("result.{}", request["name"].as_str().unwrap_or(""));
            let model = state.session.borrow();
            let item = model.surface().items.into_iter().find(|item| item.id == name).ok_or("Result control unavailable")?;
            state.result_panel.stale.set(model.script_result().map(|result| (result.token, item)));
        }
        Some("stale-result-button") => {
            let (token, item) = state.result_panel.stale.take().ok_or("No result control retained")?;
            controller.result_control(token, item.id.trim_start_matches("result."));
        }
        Some("result-query-event") => connection.query_result(
            request["token"].as_u64().unwrap_or(0),
            request["query"].as_str().unwrap_or(""),
            false,
        ),
        Some("result-event") => connection.action(ruycast_native::connected::Action::Result {
            token: request["token"].as_u64().unwrap_or(0),
            epoch: request["epoch"].as_u64().unwrap_or(0),
            name: request["name"].as_str().unwrap_or("").into(),
            id: request["id"].as_str().map(str::to_owned),
        }),
        _ => return Err(UNKNOWN.into()),
    }
    read(controller, connection)
}
