//! The Settings window, the monitor and the clipboard history.
use super::*;

pub(super) fn probe(controller: &Controller, connection: &std::sync::Arc<ruycast_native::connected::Connection>, request: &serde_json::Value) -> Result<serde_json::Value, String> {
    let state = controller.ivars();
    match request["action"].as_str() {
        Some("notice-undo") => {
            let click = state.toast.borrow().as_ref().ok_or("Notice busy")?.button_under_mouse()?;
            click.press()?;
            return Ok(serde_json::json!({"ok":true,"result":{}}));
        }
        // The question as it would be asked, without a window on screen.
        Some("question-screenshot") => {
            use ruycast_native::outside::{alert, Question, Reason};
            let word = |name: &str| request[name].as_str().map(str::to_owned).ok_or("Missing question");
            let button = [Reason::Approve, Reason::Confirm].map(Reason::button).into_iter().find(|button| request["button"] == *button).ok_or("Unknown button")?;
            let (alert, run) = alert(controller.mtm(), &Question { title: word("title")?, detail: word("detail")?, button });
            let window = alert.window();
            window.setAppearance(state.panel.appearance().as_deref());
            let content = window.contentView().ok_or("The question is empty")?;
            content.layoutSubtreeIfNeeded();
            let output = state.probe_output.borrow().as_ref().ok_or("Own question output unavailable")?.with_file_name("native-question-probe.png");
            snapshot_view(&content, &output)?;
            let layout = ruycast_native::layout_parts::read(&content, None);
            // Space presses the button with the focus.
            let space = window.firstResponder().and_then(|first| first.downcast::<NSButton>().ok()).map(|button| button.title().to_string());
            return Ok(serde_json::json!({"ok":true,"result":{"layout":layout,"windowShown":window.isVisible(),"spacePresses":space,"runEnabled":run.isEnabled()}}));
        }
        Some("notice-read") | Some("notice-screenshot") => {
            let output = if request["action"] == "notice-screenshot" {
                Some(
                    state
                        .probe_output
                        .borrow()
                        .as_ref()
                        .ok_or("Own notice output unavailable")?
                        .with_file_name("native-notice-probe.png"),
                )
            } else {
                None
            };
            let value = state
                .toast
                .borrow()
                .as_ref()
                .ok_or("Notice busy")?
                .probe(output.as_deref())?;
            return Ok(serde_json::json!({"ok":true,"result":value}));
        }

        Some("inline-control-read") => {
            let data = state.session.borrow().surface();
            let editor = data
                .editor
                .filter(|e| e.inline)
                .ok_or("Missing inline editor")?;
            let field: &NSView = if editor.mode == ruycast_native::actions::Mode::Alias {
                &state.surface.alias
            } else {
                &state.surface.record
            };
            let visible =
                objc2_foundation::NSIntersectionRect(field.visibleRect(), field.bounds());
            let shown = visible.size.width > 0. && visible.size.height > 0.;
            let content = state.panel.contentView().ok_or("Missing content")?;
            let mut hit_editor = false;
            if shown {
                let point = content.convertPoint_fromView(
                    NSPoint::new(
                        visible.origin.x + visible.size.width / 2.,
                        visible.origin.y + visible.size.height / 2.,
                    ),
                    Some(field),
                );
                let hit = content.hitTest(point).ok_or("Inline editor was not hit")?;
                hit_editor = std::ptr::eq::<objc2::runtime::AnyObject>(
                    &*hit as *const _ as *const _,
                    field as *const _ as *const _,
                ) || state.surface.alias.currentEditor().is_some_and(|e| {
                    std::ptr::eq::<objc2::runtime::AnyObject>(
                        &*hit as *const _ as *const _,
                        &*e as *const _ as *const _,
                    )
                });
                if !hit_editor {
                    return Err(format!(
                        "Inline input intercepted by {:?}",
                        hit.class().name()
                    ));
                }
            }
            let anchor = {
                let model = state.session.borrow();
                (0..model.row_count()).find(|&i| {
                    model
                        .row(i)
                        .is_some_and(|r| !r.is_group && r.id == editor.id)
                })
            };
            let underlying_hidden = anchor
                .and_then(|row| {
                    state.table.viewAtColumn_row_makeIfNecessary(
                        if editor.mode == ruycast_native::actions::Mode::Alias {
                            1
                        } else {
                            2
                        },
                        row as isize,
                        true,
                    )
                })
                .map(|view| view.isHidden());
            return Ok(
                serde_json::json!({"ok":true,"result":{"visible":shown,"hitEditor":hit_editor,"underlyingHidden":underlying_hidden,"autosaveSlots":usize::from(state.inline_autosave.borrow().is_some())}}),
            );
        }
        Some("inline-repeat-focus") => {
            for _ in 0..50 {
                state.panel.makeFirstResponder(Some(&state.input));
                state.panel.makeFirstResponder(Some(&state.surface.alias));
            }
        }
        Some("inline-tracking-switch") => {
            let trace = state
                .probe_output
                .borrow()
                .as_ref()
                .ok_or("Own trace output missing")?
                .with_file_name("inline-tracking-trace.jsonl");
            std::fs::write(trace, b"").map_err(|e| e.to_string())?;
            inline_tracking_trace(controller, "tracking-probe-start");
            use objc2_core_foundation::{CFRunLoop, CFString};
            let mode = CFString::from_static_str("NSEventTrackingRunLoopMode");
            let run_loop = CFRunLoop::main().ok_or("Missing main loop")?;
            run_loop.add_common_mode(Some(&mode));
            let tick = std::rc::Rc::new(Cell::new(false));
            let fired = tick.clone();
            let _timer =
                crate::main_loop::Timer::new(controller.mtm(), 0.005, move || fired.set(true))?;
            state.panel.makeFirstResponder(Some(&state.input));
            CFRunLoop::run_in_mode(Some(&mode), 0.02, false);
            if !tick.get() || state.surface.pending.get().is_some() {
                return Err(
                    "Autosave ran during native tracking mode or tracking was not exercised"
                        .into(),
                );
            }
            inline_tracking_trace(controller, "tracking-probe-end");
            return Ok(native_probe(
                controller,
                connection,
                &serde_json::json!({"action":"inline-alias","id":request["id"]}),
            ));
        }
        Some("schedule-inline-cancel") => {
            state.timers.borrow_mut().retain(|timer| timer.valid());
            if state.timers.borrow().len() >= 16 {
                return Err("Native scheduler is busy".into());
            }
            let owner = Weak::new(controller);
            let timer = crate::main_loop::Timer::new(controller.mtm(), 0.1, move || {
                if let Some(owner) = owner.load() {
                    owner.cancel_editor();
                }
            })?;
            state.timers.borrow_mut().push(timer);
        }
        Some("cancel-inline-origin") => {
            let origin = state
                .session
                .borrow()
                .surface()
                .editor
                .and_then(|e| e.origin_inline)
                .ok_or("Missing inline origin")?;
            connection
                .action(ruycast_native::connected::Action::CancelEditor { token: origin });
            apply_view(
                controller,
                connection,
                connection.view(),
                true,
                &NSApplication::sharedApplication(controller.mtm()),
            );
        }
        Some("inline-stale-switch") => {
            let data = state.session.borrow().surface();
            let editor = data.editor.filter(|e| e.inline).ok_or("No inline draft")?;
            let target = ruycast_native::actions::Target {
                id: "app.safari".into(),
                epoch: connection.latest_epoch(),
                catalog_revision: 0,
            };
            let request = connection
                .begin_inline(
                    target,
                    ruycast_native::actions::Mode::Alias,
                    Some((
                        editor.token,
                        Some(state.surface.alias.stringValue().to_string()),
                        None,
                    )),
                )
                .ok_or("Missing transition acknowledgement")?;
            state.surface.pending.set(Some(request));
            state.surface.set_alias_enabled(false);
        }
        Some("inline-mark") | Some("inline-unmark") | Some("inline-marked-read") => {
            let editor = state
                .surface
                .alias
                .currentEditor()
                .ok_or("Inline alias lost focus")?;
            let text = editor
                .downcast_ref::<NSTextView>()
                .ok_or("Wrong inline editor")?;
            if request["action"] == "inline-mark" {
                let value = NSString::from_str(request["text"].as_str().unwrap_or("に"));
                unsafe {
                    let _: () = msg_send![text,setMarkedText:&*value,selectedRange:objc2_foundation::NSRange::new(value.length(),0),replacementRange:objc2_foundation::NSRange::new(usize::MAX,0)];
                }
            }
            if request["action"] == "inline-unmark" {
                unsafe {
                    let _: () = msg_send![text, unmarkText];
                }
            }
            let marked: bool = unsafe { msg_send![text, hasMarkedText] };
            return Ok(
                serde_json::json!({"ok":true,"result":{"marked":marked,"text":text.string().to_string(),"inlineVisible":state.surface.inline_visible.get(),"formVisible":!state.surface.form.isHidden(),"saveEnabled":state.surface.save.isEnabled(),"runInputInline":state.session.borrow().surface().editor.is_some_and(|e|e.run_inline),"editorToken":state.session.borrow().surface().editor.map(|e|e.token)}}),
            );
        }
        Some("inline-focus-search") => {
            state.panel.makeFirstResponder(Some(&state.input));
        }
        Some("inline-scroll") => {
            let clip = state.scroll.contentView();
            let mut bounds = clip.bounds();
            bounds.origin.y = request["y"].as_f64().unwrap_or(0.);
            clip.scrollToPoint(clip.constrainBoundsRect(bounds).origin);
            state.scroll.reflectScrolledClipView(&clip);
        }
        Some("inline-alias") | Some("inline-hotkey") => {
            let id = request["id"].as_str().ok_or("Missing command ID")?;
            let index = {
                let model = state.session.borrow();
                (0..model.row_count())
                    .find(|&i| model.row(i).is_some_and(|r| !r.is_group && r.id == id))
                    .ok_or("Missing library command")?
            };
            state.table.scrollRowToVisible(index as isize);
            let column = if request["action"] == "inline-alias" {
                1
            } else {
                2
            };
            let view = state
                .table
                .viewAtColumn_row_makeIfNecessary(column, index as isize, true)
                .ok_or("Missing binding control")?;
            let button = view
                .downcast::<crate::native_library::BindingButton>()
                .map_err(|_| "Wrong binding control")?;
            let content = state.panel.contentView().ok_or("Missing content")?;
            let bounds = button.bounds();
            let point = content.convertPoint_fromView(
                NSPoint::new(
                    bounds.origin.x + bounds.size.width / 2.,
                    bounds.origin.y + bounds.size.height / 2.,
                ),
                Some(&button),
            );
            let hit = content.hitTest(point).ok_or("Binding was not hit")?;
            if !std::ptr::eq::<objc2::runtime::AnyObject>(
                &*hit as *const _ as *const _,
                &*button as *const _ as *const _,
            ) {
                return Err(format!("Binding intercepted by {:?}", hit.class().name()));
            }
            inline_tracking_trace(controller, "before-performClick");
            unsafe {
                button.performClick(None);
            }
            inline_tracking_trace(controller, "after-performClick");
        }
        Some("old-library-enable") => {
            let button = state
                .stale_enabled
                .borrow()
                .clone()
                .ok_or("No retained enabled control")?;
            unsafe {
                button.performClick(None);
            }
        }
        Some("library-enable")
        | Some("retain-library-enabled")
        | Some("library-enabled-read") => {
            let id = request["id"].as_str().ok_or("Missing command ID")?;
            let index = {
                let model = state.session.borrow();
                (0..model.row_count())
                    .find(|&i| model.row(i).is_some_and(|r| !r.is_group && r.id == id))
                    .ok_or("Missing library command")?
            };
            state.table.scrollRowToVisible(index as isize);
            let view = state
                .table
                .viewAtColumn_row_makeIfNecessary(4, index as isize, true)
                .ok_or("Missing enabled control")?;
            let button = view
                .downcast::<crate::native_library::EnabledButton>()
                .map_err(|_| "Wrong enabled control")?;
            let content = state.panel.contentView().ok_or("Missing native content")?;
            let bounds = button.bounds();
            let center = NSPoint::new(
                bounds.origin.x + bounds.size.width / 2.,
                bounds.origin.y + bounds.size.height / 2.,
            );
            let point = content.convertPoint_fromView(center, Some(&button));
            let hit = content.hitTest(point).ok_or("Checkbox was not hit")?;
            if !std::ptr::eq::<objc2::runtime::AnyObject>(
                &*hit as *const _ as *const _,
                &*button as *const _ as *const _,
            ) {
                return Err(format!("Checkbox intercepted by {:?}", hit.class().name()));
            }
            if request["action"] == "library-enabled-read" {
                return Ok(
                    serde_json::json!({"ok":true,"result":{"checked":button.state()==NSControlStateValueOn,"label":NSAccessibility::accessibilityLabel(&**button).map(|s|s.to_string()),"hitCheckbox":true}}),
                );
            }
            if request["action"] == "retain-library-enabled" {
                // As if the mouse went down on it and is still there.
                button.press();
                *state.stale_enabled.borrow_mut() = Some(button);
            } else {
                unsafe {
                    button.performClick(None);
                }
            }
        }
        // What the list costs, in microseconds for each step.
        Some("library-cost") => {
            let (table, steps) = (&state.table, request["steps"].as_u64().unwrap_or(200).clamp(1, 2000) as isize);
            let show = || {
                let rows = table.rowsInRect(table.visibleRect());
                for row in rows.location..rows.location + rows.length {
                    for column in 0..table.numberOfColumns() {
                        table.viewAtColumn_row_makeIfNecessary(column, row as isize, true);
                    }
                }
            };
            let each = |work: &dyn Fn(isize)| {
                let start = std::time::Instant::now();
                for step in 0..steps {
                    objc2::rc::autoreleasepool(|_| work(step));
                }
                start.elapsed().as_micros() as u64 / steps as u64
            };
            let last = (table.numberOfRows() - 1).max(1);
            let scroll = each(&|step| {
                table.scrollRowToVisible(step * 17 % last);
                show();
            });
            let reload = each(&|_| {
                table.reloadData();
                show();
            });
            return Ok(serde_json::json!({"ok":true,"result":{"scroll":scroll,"reload":reload,"rows":table.numberOfRows()}}));
        }
        Some("library-read") => {
            let model = state.session.borrow();
            let Model::Live { view, .. } = &*model else {
                return Err("Live library is unavailable".into());
            };
            if !model.management() {
                return Err("Not a Settings window".into());
            }
            let rows=view.rows.iter().map(|r|serde_json::json!({"id":r.id,"title":r.title,"group":r.is_group,"enabled":r.enabled,"aliases":r.aliases,"hotkey":r.hotkey})).collect::<Vec<_>>();
            return Ok(
                serde_json::json!({"ok":true,"result":{"rows":rows,"tab":view.library.as_ref().map(|n|&n.tab),"filter":view.library.as_ref().map(|n|&n.filter),"query":view.query,"visible":view.visible,"editorToken":view.editor.as_ref().map(|e|e.token),"selectedRow":state.table.selectedRow()}}),
            );
        }
        Some("library-tab") => {
            let bar = state.toolbar.as_ref().ok_or("Not a Settings window")?;
            let index = crate::native_library::TABS
                .iter()
                .position(|tab| Some(*tab) == request["tab"].as_str())
                .ok_or("Unknown library tab")?;
            unsafe {
                bar.tabs[index].performClick(None);
            }
        }
        Some("library-filter") => {
            let bar = state.toolbar.as_ref().ok_or("Not a Settings window")?;
            let index = crate::native_library::FILTERS
                .iter()
                .position(|f| Some(*f) == request["filter"].as_str())
                .ok_or("Unknown filter")?;
            bar.filter.selectItemAtIndex(index as isize);
            unsafe {
                let _: () = msg_send![controller,filterLibrary:&*bar.filter];
            }
        }
        Some("library-add") => {
            let bar = state.toolbar.as_ref().ok_or("Not a Settings window")?;
            let index = match request["kind"].as_str() {
                Some("snippet") => 1,
                Some("url") => 2,
                Some("script") => 3,
                _ => return Err("Unknown creation kind".into()),
            };
            bar.add.selectItemAtIndex(index);
            unsafe {
                let _: () = msg_send![controller,addLibraryCommand:&*bar.add];
            }
        }
        Some("menu-bar-read")=>return Ok(serde_json::json!({"ok":true,"result":state.menu_bar.probe()})),
        Some("menu-health-fixture-enable")=>{if !state.menu_bar.fixture_enable(controller){return Err("Menu health fixture unavailable".into());}},
        Some("menu-health-fixture-change")=>{if !state.menu_bar.fixture_change(controller, request){return Err("Menu health fixture unavailable".into());}},
        Some("menu-health-fixture-pump")=>state.menu_bar.pump(controller),
        Some("menu-health-fixture-stop")=>state.menu_bar.stop(),
        Some("menu-bar-click")=>{if !state.menu_bar.click(request["index"].as_u64().unwrap_or(0) as usize){return Err("Menu item unavailable".into());}},
        Some("menu-bar-retain")=>state.menu_bar.retain(),
        Some("menu-bar-stale")=>state.menu_bar.stale(),
        Some("settings-read") => return Ok(serde_json::json!({"ok":true,"result":state.settings.probe()})),
        Some("settings-retain")=>state.settings.retain(request["index"].as_u64().unwrap_or(0) as usize),
        Some("settings-stale")=>state.settings.stale(),
        Some("settings-control")=>{if !state.settings.click(request["index"].as_u64().unwrap_or(0) as usize){return Err("Setting unavailable".into());}},
        Some("settings-theme")=>{if !state.settings.theme(request["index"].as_i64().unwrap_or(0) as isize){return Err("Theme unavailable".into());}},
        Some("settings-focus")=>{if !state.settings.focus_on(request["label"].as_str().unwrap_or("")){return Err("Setting cannot take the keyboard".into());}},
        Some("settings-menu")=>{if !state.settings.choose_from(request["label"].as_str().unwrap_or(""),request["index"].as_i64().unwrap_or(0) as isize){return Err("Setting unavailable".into());}},
        Some("empty-press")=>{if !controller.press_empty(){return Err("Nothing to do here".into());}},
        Some("empty-focus")=>{if !controller.focus_empty(){return Err("Nothing to do here".into());}},
        Some("guide-allowed")=>{state.settings.set_allowed(request["accessibility"]==true,request["inputMonitoring"]==true);controller.look_at_guide();},
        Some("settings-record")=>state.settings.record(controller,request["index"].as_u64().unwrap_or(0) as usize),
        Some("settings-folder-complete")=>{
            let accepted=state.settings.finish_dialog(request["serial"].as_u64().unwrap_or(0));
            if accepted&&request["accepted"]==true{if let Some(path)=request["path"].as_str(){controller.settings_directory(path.into());}}
            return Ok(serde_json::json!({"ok":true,"result":{"accepted":accepted}}));
        },
        Some("settings-screenshot")=>{let path=state.probe_output.borrow().clone().ok_or("Missing owned output")?.with_file_name("native-settings-preferences-probe.png");state.settings.snapshot(&path)?;return Ok(serde_json::json!({"ok":true,"result":state.settings.probe()}));},
        Some("clipboard-fixture")=>{let callback=state.clipboard_fixture.borrow().clone().ok_or("Owned clipboard fixture unavailable.")?;return Ok(serde_json::json!({"ok":true,"result":callback(request)?}));},
        Some("clipboard-preferences-save")=>{if !state.clipboard_preferences.fixture_save(request){return Err("Clipboard preferences unavailable.".into());}},
        Some("clipboard-preferences-probe")=>{return Ok(serde_json::json!({"ok":true,"result":state.clipboard_preferences.probe(request["operation"].as_str().unwrap_or("read"),request["y"].as_f64().or_else(||request["at"].as_f64()).unwrap_or(0.),request["text"].as_str().unwrap_or(""))?}));},
        Some("clipboard-preferences-screenshot")=>{let path=state.probe_output.borrow().clone().ok_or("Missing owned probe output")?.with_file_name("native-clipboard-preferences-probe.png");state.clipboard_preferences.snapshot(&path)?;return Ok(serde_json::json!({"ok":true,"result":state.clipboard_preferences.probe("read",0.,"")?}));},
        Some("clipboard-preferences")=>{controller.library_navigate("tab","clipboard");},
        Some("clipboard-control")=>{let model=state.session.borrow();let s=model.clipboard().ok_or("Clipboard unavailable.")?;model.clipboard_action(request["operation"].as_str().unwrap_or(""),s.selected_id.clone(),s.revision,model.epoch(),model.dismissal());},
        Some("clipboard-reach")=>{return state.clipboard_panel.reach_probe(controller,request["way"].as_str().unwrap_or("")).map(|result|serde_json::json!({"ok":true,"result":result}));},
        Some("clipboard-keyboard")=>{return state.clipboard_panel.keyboard_probe(request["take"]==true).map(|result|serde_json::json!({"ok":true,"result":result}));},
        Some("clipboard-retained-control")=>{state.clipboard_panel.probe(request["operation"].as_str().unwrap_or("read"))?;},
        Some("dashboard-read") => return Ok(serde_json::json!({"ok":true,"result":state.dashboard.probe()})),
        Some("process-sort")=>state.process_controls.choose(request["index"].as_i64().unwrap_or(0) as isize),
        Some("monitor-read")=>return state.monitor.borrow().as_ref().map(|m|serde_json::json!({"ok":true,"result":m.probe()})).ok_or("Monitor window unavailable".into()),
        Some("monitor-control")=>{if !state.monitor.borrow().as_ref().is_some_and(|m|m.click(request["index"].as_u64().unwrap_or(0) as usize)){return Err("Monitor control unavailable".into());}},
        Some("monitor-return")=>{
            let event=NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(NSEventType::KeyDown,NSPoint::new(0.,0.),NSEventModifierFlags::from_bits_retain(request["flags"].as_u64().unwrap_or(0) as usize),0.,0,None,ns_string!("\r"),ns_string!("\r"),false,36).ok_or("Local key allocation failed")?;
            state.monitor.borrow().as_ref().ok_or("System Monitor is not open")?.press(&event);
        }
        Some("monitor-lifecycle")=>{if !state.monitor.borrow().as_ref().is_some_and(|m|m.lifecycle(request["event"].as_str().unwrap_or(""))){return Err("Monitor lifecycle unavailable".into());}},
        Some("monitor-render-state")=>{let path=state.probe_output.borrow().clone().ok_or("Missing owned output")?.with_file_name("native-monitor-probe.png");return state.monitor.borrow().as_ref().ok_or("Monitor unavailable")?.render_state(request["state"].as_str().unwrap_or(""),&path).map(|result|serde_json::json!({"ok":true,"result":result}));},
        Some("monitor-size")=>{let width=request["width"].as_f64().filter(|v|(740.0..=1200.0).contains(v)).ok_or("Invalid monitor width")?;let height=request["height"].as_f64().filter(|v|(500.0..=900.0).contains(v)).ok_or("Invalid monitor height")?;state.monitor.borrow().as_ref().ok_or("Monitor unavailable")?.resize(width,height);},
        Some("monitor-screenshot")=>{let path=state.probe_output.borrow().clone().ok_or("Missing owned output")?.with_file_name("native-monitor-probe.png");let monitor=state.monitor.borrow();let monitor=monitor.as_ref().ok_or("Monitor unavailable")?;monitor.snapshot(&path)?;return Ok(serde_json::json!({"ok":true,"result":monitor.probe()}));},
        Some("dashboard-control") => {
            if !state.dashboard.click(request["index"].as_u64().unwrap_or(0) as usize){return Err("Dashboard control unavailable".into());}
        }
        Some("dashboard-suggestion") => {if !state.dashboard.click_suggestion(request["index"].as_u64().unwrap_or(0) as usize){return Err("Suggestion unavailable".into());}}
        Some("dashboard-focus")=>{state.dashboard.focus(request["index"].as_u64().unwrap_or(0) as usize);},
        Some("dashboard-next-focus")=>state.dashboard.advance_focus(false),
        Some("dashboard-retention") => {if !state.dashboard.retention(request["days"].as_i64().unwrap_or(0)){return Err("Retention control unavailable".into());}}
        Some("dashboard-retain") => state.dashboard.retain_control(request["index"].as_u64().unwrap_or(1) as usize),
        Some("dashboard-stale") => {state.dashboard.click_stale();}
        Some("dashboard-dialog-complete") => {
            let path=request["path"].as_str().map(std::path::PathBuf::from);
            let accepted=state.dashboard.complete_fixture(controller,request["serial"].as_u64().unwrap_or(0),request["token"].as_u64().unwrap_or(0),request["accepted"]==true,path);
            return Ok(serde_json::json!({"ok":true,"result":{"accepted":accepted}}));
        }
        Some("dashboard-scroll") => state.dashboard.scroll_to(request["y"].as_f64().unwrap_or(0.)),
        Some("dashboard-size") => {
            let width=request["width"].as_f64().filter(|v|(600.0..=1200.0).contains(v)).ok_or("Invalid owned dashboard width")?;
            let height=request["height"].as_f64().filter(|v|(480.0..=900.0).contains(v)).unwrap_or(650.);
            state.panel.setContentSize(NSSize::new(width,height));controller.reconcile();
        }
        Some("dashboard-screenshot") => {
            let path=state.probe_output.borrow().clone().ok_or("Missing owned probe output")?.with_file_name("native-dashboard-probe.png");
            state.dashboard.snapshot(&path)?;
            return Ok(serde_json::json!({"ok":true,"result":state.dashboard.probe()}));
        }
        _ => return Err(UNKNOWN.into()),
    }
    read(controller, connection)
}
