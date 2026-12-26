//! Typing, keys, clicks and the panel itself.
use super::*;

pub(super) fn probe(controller: &Controller, connection: &std::sync::Arc<ruycast_native::connected::Connection>, request: &serde_json::Value) -> Result<serde_json::Value, String> {
    let state = controller.ivars();
    match request["action"].as_str() {
        Some("keyboard-schedule") => {
            if state.keyboard.borrow().is_none() {
                return Err("Owned keyboard required.".into());
            }
            let steps = request["steps"]
                .as_array()
                .filter(|s| s.len() <= 8)
                .ok_or("Invalid own keyboard steps.")?
                .clone();
            if steps.iter().any(|s| {
                s["after"]
                    .as_f64()
                    .is_none_or(|v| !(0.0..=2.0).contains(&v))
            }) {
                return Err("Invalid keyboard step time.".into());
            }
            let home = std::path::PathBuf::from(
                std::env::var_os("RUYCAST_KEYBOARD_FIXTURE_HOME")
                    .ok_or("Owned keyboard home required.")?,
            );
            let profile = state
                .probe_output
                .borrow()
                .as_ref()
                .and_then(|p| p.parent().map(std::path::Path::to_path_buf))
                .ok_or("Owned profile unavailable.")?;
            schedule_keyboard_fixture(
                controller,
                std::sync::Arc::new(steps),
                home,
                profile,
                std::time::Instant::now() + std::time::Duration::from_secs(3),
            )?;
            return Ok(serde_json::json!({"ok":true,"result":{}}));
        }
        Some("keyboard-source-failure") => {
            let client = state
                .keyboard
                .borrow()
                .as_ref()
                .cloned()
                .ok_or("Owned keyboard required.")?;
            state.source_failure.set(true);
            client.wake_main();
            return Ok(serde_json::json!({"ok":true,"result":{}}));
        }
        Some("keyboard-stop-before-pump" | "keyboard-stop-before-refresh") => {
            if state.shutdown_witness.borrow().is_none() {
                return Err("Owned shutdown witness required.".into());
            }
            let client = state.keyboard.borrow().as_ref().cloned().ok_or("Owned keyboard required.")?;
            if request["action"] == "keyboard-stop-before-pump" {
                state.stop_before_keyboard_pump.set(true);
            } else {
                crate::native_keyboard::fixture_stop_before_refresh();
            }
            client.wake_main();
            return Ok(serde_json::json!({"ok":true,"result":{}}));
        }
        Some("keyboard-shutdown-witness") => {
            return Ok(
                serde_json::json!({"ok":true,"result":arm_shutdown_witness(controller, request["forceVisible"].as_bool().unwrap_or(true))?}),
            );
        }
        Some("keyboard-keyword") => {
            if state.keyboard.borrow().is_none() {
                return Err("Native keyboard fixture is not enabled.".into());
            }
            return Ok(
                serde_json::json!({"ok":true,"result":ruycast_native::keyword_capture::fixture(request)?}),
            );
        }
        Some("keyboard-hid") => {
            if state.keyboard.borrow().is_none() {
                return Err("Native keyboard fixture is not enabled.".into());
            }
            return Ok(
                serde_json::json!({"ok":true,"result":crate::native_keyboard::fixture_hid(request)?}),
            );
        }
        Some("keyboard-press") => {
            if state.keyboard.borrow().is_none() {
                return Err("Native keyboard fixture is not enabled.".into());
            }
            let count = request["count"].as_u64().unwrap_or(1);
            if count > 64 {
                return Err("Own callback burst is limited to64.".into());
            }
            let code = u32::try_from(request["code"].as_u64().unwrap_or(49))
                .map_err(|_| "Invalid own code")?;
            let modifiers = u32::try_from(request["modifiers"].as_u64().unwrap_or(256))
                .map_err(|_| "Invalid own modifiers")?;
            let id = request["id"]
                .as_u64()
                .map(u32::try_from)
                .transpose()
                .map_err(|_| "Invalid own ID")?;
            let mut results = vec![];
            for _ in 0..count {
                results.push(crate::native_keyboard::fixture_emit(code, modifiers, id)?);
            }
            return Ok(serde_json::json!({"ok":true,"result":{"statuses":results}}));
        }
        Some("typing-visible-ids") => {
            let rows = state.table.rowsInRect(state.table.visibleRect());
            let model = state.session.borrow();
            let start = rows.location.min(model.row_count());
            let end = start.saturating_add(rows.length).min(model.row_count());
            let ids: Vec<_> = (start..end).filter_map(|index| model.row(index).map(|row| row.id)).collect();
            return Ok(serde_json::json!({"ok":true,"result":ids}));
        }
        Some("typing-edit") | Some("typing-burst") => {
            let model = state.session.borrow();
            if connection.is_management || !model.visible() || model.clipboard().is_some()
                || model.script_result().is_some() || model.surface().editor.is_some()
            {
                return Err("Expected the owned launcher search field".into());
            }
            drop(model);
            let edits = if request["action"] == "typing-burst" {
                request["queries"].as_array().filter(|edits| (2..=16).contains(&edits.len()))
                    .ok_or("Expected 2 to 16 typing edits")?
                    .iter().map(|value| value.as_str().ok_or("Invalid typing edit"))
                    .collect::<Result<Vec<_>, _>>()?
            } else {
                vec![request["query"].as_str().ok_or("Missing query")?]
            };
            if edits.iter().any(|query| query.len() > 256) {
                return Err("Typing edit is too long".into());
            }
            let initial_epoch = connection.latest_epoch();
            let start = std::time::Instant::now();
            for query in &edits {
                fixture_typing_edit(controller, query);
            }
            let last_epoch = connection.latest_epoch();
            if edits.len() > 1 {
                connection.mark_typing_burst(last_epoch, start);
            }
            return Ok(serde_json::json!({"ok":true,"result":{
                "submitCount":last_epoch - initial_epoch,
                "epoch":last_epoch
            }}));
        }
        Some("query") | Some("burst") | Some("inline-focus-and-query") => {
            if state.session.borrow().script_result().is_some() {
                let value = request["query"].as_str().ok_or("Missing query")?;
                state.result_panel.fixture_query(controller, value);
                return Ok(serde_json::json!({"ok":true,"result":{"query":value}}));
            }
            if request["action"] == "inline-focus-and-query" {
                state.panel.makeFirstResponder(Some(&state.input));
            }
            let query = request["query"].as_str().ok_or("Missing query")?;
            fixture_typing_edit(controller, query);
            if request["action"] == "burst" {
                let editor = state
                    .input
                    .currentEditor()
                    .or_else(|| unsafe { state.panel.fieldEditor_forObject(false,Some(&state.input)) })
                    .ok_or("Missing native field editor")?;
                let text = editor
                    .downcast_ref::<NSTextView>()
                    .ok_or("Wrong field editor")?;
                for _ in 0..request["count"].as_u64().unwrap_or(5).min(32) {
                    unsafe {
                        let _: bool = msg_send![controller,control:&*state.input,textView:text,doCommandBySelector:sel!(moveDown:)];
                    }
                }
            }
        }
        Some("key-event") | Some("flags-event") => {
            state.key_event_handled.set(None);
            let flags = NSEventModifierFlags::from_bits_retain(
                request["flags"].as_u64().unwrap_or(0) as usize,
            );
            let code = u16::try_from(request["code"].as_u64().ok_or("Missing key code")?)
                .map_err(|_| "Invalid key code")?;
            let chars = NSString::from_str(request["chars"].as_str().unwrap_or(""));
            // What the key gives without its modifiers, on another layout.
            let alone = request["alone"].as_str().map_or_else(|| chars.clone(), NSString::from_str);
            let event=NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(if request["action"]=="flags-event"{NSEventType::FlagsChanged}else{NSEventType::KeyDown},NSPoint::new(0.,0.),flags,0.,state.panel.windowNumber(),None,&chars,&alone,request["repeat"]==true,code).ok_or("Local key allocation failed")?;
            if request["action"] == "flags-event" {
                unsafe {
                    let _: () = msg_send![&*state.surface.record,flagsChanged:&*event];
                }
            } else if !controller.hold_key(&event) {
                controller.deliver_hidden(&event);
            }
        }
        Some("select-and-alias") | Some("unseen-selection-and-alias") => {
            let index = request["row"].as_u64().ok_or("Missing row")? as usize;
            if index >= state.table.numberOfRows() as usize {
                return Err("No such row".into());
            }
            if request["action"] == "select-and-alias" {
                state.table.selectRowIndexes_byExtendingSelection(
                    &NSIndexSet::indexSetWithIndex(index),
                    false,
                );
            } else {
                state.session.borrow_mut().select_row(Some(index));
            }
            let event=NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(NSEventType::KeyDown,NSPoint::new(0.,0.),NSEventModifierFlags::Command|NSEventModifierFlags::Option,0.,state.panel.windowNumber(),None,ns_string!(","),ns_string!(","),false,43).ok_or("Local binding key allocation")?;
            let _: bool = unsafe { msg_send![&*state.panel,performKeyEquivalent:&*event] };
        }
        Some("assert-hidden-order-block") => {
            let before = state.panel.ivars().blocked_orders.get();
            state.panel.orderFront(None);
            state.panel.orderBack(None);
            state.panel.makeKeyAndOrderFront(None);
            state.panel.orderFrontRegardless();
            state.panel.makeKeyWindow();
            state
                .panel
                .orderWindow_relativeTo(NSWindowOrderingMode::Above, 0);
            if state.panel.isVisible()
                || state.panel.isKeyWindow()
                || state.panel.isMainWindow()
                || state.panel.canBecomeKeyWindow()
                || state.panel.canBecomeMainWindow()
                || state.panel.ivars().blocked_orders.get() < before + 6
            {
                return Err("Hidden order prohibition failed".into());
            }
        }
        Some("launcher-back") => {
            let back = state.chrome.as_ref().map(|chrome| &chrome.back).filter(|back| !back.isHidden()).ok_or("Launcher Back is unavailable.")?;
            // SAFETY: This owned button targets this live main-thread Controller
            // with the matching launcherBack: signature established at construction.
            unsafe { back.performClick(None); }
        }
        Some("outside-click") => {
            if state.panel.ivars().ordering_allowed || state.panel.ivars().management {
                return Err("Outside-click probes require an own hidden launcher fixture".into());
            }
            let route = request["route"].as_str().ok_or("Missing owned outside-click route")?;
            if !matches!(route, "global-left" | "global-right" | "local-own" | "local-other" | "local-action-menu" | "retired" | "pending-query") {
                return Err("Unknown owned outside-click route".into());
            }
            let before = state.outside.borrow().as_ref().map(|m| m.generation)
                .ok_or("Owned outside-click lease is not armed")?;
            let query_epoch_before = connection.latest_epoch();
            let view_epoch_before = state.session.borrow().epoch();
            if route == "pending-query" {
                connection.query("own pending outside-click query");
            }
            let query_epoch_after = connection.latest_epoch();
            let view_epoch_after = state.session.borrow().epoch();
            let returned = if route.starts_with("global-") || route == "pending-query" {
                controller.outside_click(before, None, true);
                None
            } else if route == "retired" {
                controller.stop_outside_monitors();
                controller.reconcile_outside_monitors();
                controller.outside_click(before, None, true);
                None
            } else {
                let other = if route != "local-own" {
                    let panel = NSPanel::initWithContentRect_styleMask_backing_defer(
                        NSPanel::alloc(controller.mtm()), rect(-20000., -20000., 20., 20.),
                        NSWindowStyleMask::Borderless | NSWindowStyleMask::NonactivatingPanel,
                        NSBackingStoreType::Buffered, false);
                    unsafe { panel.setReleasedWhenClosed(false); }
                    Some(panel)
                } else { None };
                let window: &NSWindow = other.as_deref().map(|p| &**p).unwrap_or(&state.panel);
                let parent = unsafe { state.surface.actions.view.superview() };
                let frame = state.surface.actions.view.frame();
                // Restore even if a callback unwinds. No window is ordered.
                struct RestoreMenu<'a> {
                    menu: &'a NSView, parent: Option<Retained<NSView>>,
                    panel: Option<&'a NSPanel>, frame: NSRect,
                }
                impl Drop for RestoreMenu<'_> {
                    fn drop(&mut self) {
                        if let Some(panel) = self.panel {
                            panel.setContentView(None);
                            if let Some(parent) = &self.parent { parent.addSubview(self.menu); }
                            self.menu.setFrame(self.frame);
                        }
                    }
                }
                let _restore = RestoreMenu { menu: &state.surface.actions.view, parent,
                    panel: (route == "local-action-menu").then_some(other.as_deref()).flatten(), frame };
                if route == "local-action-menu" { window.setContentView(Some(&state.surface.actions.view)); }
                let event = NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
                    NSEventType::LeftMouseDown, NSPoint::new(0., 0.), NSEventModifierFlags::empty(),
                    0., window.windowNumber(), None, 1, 1, 1.,
                ).ok_or("Owned outside-click event allocation failed")?;
                if !event.window(controller.mtm()).as_ref().is_some_and(|actual| std::ptr::eq::<NSWindow>(&**actual, window)) {
                    return Err("Owned outside-click event lost its own window".into());
                }
                Some(controller.outside_local_event(before, &event) == Retained::as_ptr(&event).cast_mut())
            };
            return Ok(serde_json::json!({"ok":true,"result":{
                "callbackReturnedSameEvent":returned,"beforeGeneration":before,
                "afterGeneration":state.outside_generation.get(),
                "queryEpochBefore":query_epoch_before,"queryEpochAfter":query_epoch_after,
                "viewEpochBefore":view_epoch_before,"viewEpochAfter":view_epoch_after,
                "visibleAfter":state.session.borrow().visible(),
                "dismissalAfter":connection.latest_dismissal()
            }}));
        }
        Some("hide-palette") => {
            state.session.borrow_mut().hide_palette();
            state.surface.stop();
            state.panel.orderOut(None);
            controller.reconcile();
        }
        Some("resign-window") => unsafe {
            let _: () = msg_send![&*state.panel, resignKeyWindow];
        },
        Some("resign-app") => {
            let note = unsafe {
                NSNotification::notificationWithName_object(
                    ns_string!("NSApplicationDidResignActiveNotification"),
                    None,
                )
            };
            unsafe {
                let _: () = msg_send![controller,applicationDidResignActive:&*note];
            }
        }
        Some("unfocus") => {
            state.panel.makeFirstResponder(None);
        }
        Some("action-button") => {
            let index = request["index"].as_u64().ok_or("Missing action")? as usize;
            let buttons = state.surface.actions.buttons();
            let button = buttons
                .iter()
                .filter(|b| !b.isHidden() && !state.surface.actions.view.isHidden())
                .nth(index)
                .ok_or("No such visible action")?;
            unsafe {
                button.performClick(None);
            }
        }
        Some("end-of-text") => controller.end_selection(),
        Some("menu-type") => {
            if state.surface.actions.view.isHidden() { return Err("The actions menu is closed".into()); }
            let text = request["text"].as_str().unwrap_or("");
            state.surface.actions.search.setStringValue(&NSString::from_str(text));
            controller.menu_typed(text);
        }
        Some("argument-type") => {
            let index = request["index"].as_u64().unwrap_or(0) as usize;
            state.surface.arguments.type_text(index, request["text"].as_str().unwrap_or(""))?;
        }
        Some("bar-primary") => {
            let chrome = state.chrome.as_ref().ok_or("No launcher bar")?;
            if !chrome.press_primary() { return Err("The bar has no primary action".into()); }
        }
        Some("retain-action-button") => {
            *state.stale_input_menu.borrow_mut() = state.surface.actions.buttons().into_iter()
                .filter(|b| !b.isHidden() && !state.surface.actions.view.isHidden())
                .nth(request["index"].as_u64().unwrap_or(0) as usize);
            if state.stale_input_menu.borrow().is_none() { return Err("No action to retain".into()); }
        }
        Some("key") => {
            let selector = match request["key"].as_str() {
                Some("down") => sel!(moveDown:),
                Some("up") => sel!(moveUp:),
                Some("return") => sel!(insertNewline:),
                Some("escape") => sel!(cancelOperation:),
                _ => return Err("Unknown local key".into()),
            };
            let editor = state
                .input
                .currentEditor()
                .ok_or("Missing native field editor")?;
            let text = editor
                .downcast_ref::<NSTextView>()
                .ok_or("Wrong field editor")?;
            unsafe {
                let _: bool = msg_send![controller,control:&*state.input,textView:text,doCommandBySelector:selector];
            }
        }
        Some("click") => {
            let index = request["row"].as_i64().ok_or("Missing row")? as isize;
            if index < 0 || index >= state.table.numberOfRows() {
                return Err("No such native row".into());
            }
            state.table.scrollRowToVisible(index);
            let row = state.table.rectOfRow(index);
            let point = state.table.convertPoint_toView(
                NSPoint::new(row.origin.x + 10., row.origin.y + 15.),
                None,
            );
            let event=NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(NSEventType::LeftMouseDown,point,NSEventModifierFlags::empty(),0.,state.panel.windowNumber(),None,1,1,1.).ok_or("Local click allocation failed")?;
            unsafe {
                let _: () = msg_send![&*state.table,mouseDown:&*event];
            }
        }
        Some("ime") => {
            let editor = state
                .input
                .currentEditor()
                .ok_or("Missing native field editor")?;
            let text = editor
                .downcast_ref::<NSTextView>()
                .ok_or("Wrong field editor")?;
            unsafe {
                let _: () = msg_send![text,setMarkedText:ns_string!("に"),selectedRange:objc2_foundation::NSRange::new(1,0),replacementRange:objc2_foundation::NSRange::new(usize::MAX,0)];
            }
            let before = state.input.stringValue().to_string();
            let marked: bool = unsafe { msg_send![text, hasMarkedText] };
            if !marked {
                return Err("Native marked text was not established".into());
            }
            let mut pending = connection.view();
            pending.epoch = connection.latest_epoch();
            pending.query = "different pending snapshot".into();
            apply_view(
                controller,
                connection,
                pending,
                true,
                &NSApplication::sharedApplication(controller.mtm()),
            );
            let handled: bool = unsafe {
                msg_send![controller,control:&*state.input,textView:text,doCommandBySelector:sel!(insertNewline:)]
            };
            let preserved = state.input.stringValue().to_string() == before;
            unsafe {
                let _: () = msg_send![text, unmarkText];
            }
            let note = unsafe {
                NSNotification::notificationWithName_object(
                    ns_string!("NSControlTextDidChangeNotification"),
                    None,
                )
            };
            unsafe {
                let _: () = msg_send![controller,controlTextDidChange:&*note];
            }
            apply_view(
                controller,
                connection,
                connection.view(),
                true,
                &NSApplication::sharedApplication(controller.mtm()),
            );
            if handled || !preserved {
                return Err("Pending snapshot/Return changed native composition".into());
            }
        }
        Some("stale-query") => {
            let old = connection.view();
            let query = request["query"].as_str().ok_or("Missing query")?;
            state.input.setStringValue(&NSString::from_str(query));
            let note = unsafe {
                NSNotification::notificationWithName_object(
                    ns_string!("NSControlTextDidChangeNotification"),
                    None,
                )
            };
            unsafe {
                let _: () = msg_send![controller,controlTextDidChange:&*note];
            }
            let applied = apply_view(
                controller,
                connection,
                old,
                true,
                &NSApplication::sharedApplication(controller.mtm()),
            );
            if applied || state.input.stringValue().to_string() != query {
                return Err("Older snapshot replaced newer native query".into());
            }
        }
        Some("select") => {
            let index = request["row"].as_u64().ok_or("Missing row")? as usize;
            if index >= state.table.numberOfRows() as usize {
                return Err("No such native row".into());
            }
            state.table.selectRowIndexes_byExtendingSelection(
                &NSIndexSet::indexSetWithIndex(index),
                false,
            );
        }
        Some("screenshot") => {
            let output = state.probe_output.borrow();
            snapshot(
                controller,
                Some(output.as_deref().ok_or("No hidden probe output")?),
            )?;
        }
        Some("fixture-force-visible") => state.panel.fixture_force_visible()?,
        Some("window-close") => state.panel.close(),
        Some("source-reentry") => {
            #[cfg(feature = "test-tools")]
            {
                let deferrals = crate::main_loop::check_reentry(controller.mtm())?;
                return Ok(
                    serde_json::json!({"ok":true,"result":{"deferredDeliveries":deferrals}}),
                );
            }
            #[cfg(not(feature = "test-tools"))]
            return Err("Test source unavailable".into());
        }
        Some("palette-geometry") => {
            let bounds = request["visible"].as_array().filter(|a| a.len() == 4).ok_or("Invalid fixture geometry")?;
            let mut f = [0.; 4];
            for (i, value) in bounds.iter().enumerate() {
                f[i] = value.as_f64().filter(|v| v.is_finite()).ok_or("Invalid fixture geometry")?;
            }
            controller.layout_for_mode(request["clipboard"] == true, Some(rect(f[0], f[1], f[2], f[3])), None);
            controller.reconcile();
            if request["alignToScreenBottom"] == true {
                state.panel.setFrameOrigin(NSPoint::new(state.panel.frame().origin.x, f[1]));
            }
            let f = state.panel.frame();
            return Ok(serde_json::json!({"ok":true,"result":{"frame":[f.origin.x,f.origin.y,f.size.width,f.size.height]}}));
        }
        Some("selected-shortcut-cell") => {
            let row = state.table.selectedRow();
            let view = (row >= 0).then(|| state.table.viewAtColumn_row_makeIfNecessary(0, row, true)).flatten();
            return Ok(serde_json::json!({"ok":true,"result":view.as_deref().and_then(crate::native_results::shortcut_text)}));
        }
        Some("launcher-layout-read") => {
            let frame = state.panel.frame();
            let input = state.input.frame();
            let results = state.scroll.frame();
            let selected = state.table.selectedRow();
            let row_visible = if selected < 0 {
                false
            } else {
                let row = state.table.rectOfRow(selected);
                let viewport = state.table.visibleRect();
                row.origin.y >= viewport.origin.y
                    && row.origin.y + row.size.height <= viewport.origin.y + viewport.size.height
            };
            let first = (state.table.numberOfRows() > 0 && !state.scroll.isHidden())
                .then(|| state.table.convertRect_toView(state.table.rectOfRow(0), None));
            let in_window = |r: NSRect| [r.origin.x, r.origin.y, r.size.width, r.size.height];
            let mut layout = serde_json::json!({
                "retainedOpeningFrame": state.last_opening_geometry.get().map(|(retained, ..)| retained),
                "openingResultLayouts": state.last_opening_geometry.get().map(|(_, count, _)| count),
                "openingClipboardText": state.last_opening_geometry.get().map(|(.., text)| text),
                "clipboardText": state.clipboard_panel.text_length(),
                "cellsBuilt": state.chrome.as_ref().map(|chrome| chrome.cells.1.get()),
                "resultLayouts": state.result_panel.layout_calls.get(),
                "width": frame.size.width,
                "height": frame.size.height,
                "searchOrigin": [frame.origin.x + input.origin.x, frame.origin.y + input.origin.y],
                "searchToResultsGap": input.origin.y - (results.origin.y + results.size.height),
                "heading": state.chrome.as_ref().filter(|chrome| !chrome.back.isHidden()).map(|chrome| chrome.back.title().to_string()),
                "accessibilitySelectedRows": NSAccessibility::accessibilitySelectedRows(&**state.table).map_or(0, |rows| rows.len()),
                "selectedRowVisible": row_visible,
                "frame": in_window(frame),
                "search": in_window(input),
                "results": in_window(results),
                "firstRow": first.map(in_window),
                "headingFrame": state.chrome.as_ref().map(|chrome| in_window(chrome.back.frame())),
                "bar": state.chrome.as_ref().filter(|chrome| !chrome.bar.view.isHidden()).map(|chrome| in_window(chrome.bar.view.frame()))
            });
            if let Some(content) = state.panel.contentView() {
                let background = crate::native_settings::palette(&content, controller.management_graphite()).background;
                let parts = ruycast_native::layout_parts::read(&content, Some(background));
                layout.as_object_mut().expect("Layout object").extend(parts.as_object().expect("Parts object").clone());
            }
            return Ok(serde_json::json!({"ok":true,"result":layout}));
        }
        _ => return Err(UNKNOWN.into()),
    }
    read(controller, connection)
}
