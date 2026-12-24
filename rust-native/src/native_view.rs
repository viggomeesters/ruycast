//! Takes over what the runtime published.
use super::*;

pub(super) fn ordinary_search_view(view: &ruycast_native::connected::View) -> bool {
    view.clipboard.is_none() && view.dashboard.is_none() && view.settings.is_none()
        && view.monitor.is_none() && view.utility_scope.is_none()
        && view.script_result.is_none() && view.editor.is_none() && view.launcher_scope.is_none()
        && matches!(view.system_scope, None | Some(ruycast_native::system_search::Scope::MainTabs))
}
/// Whether this view is still about what the user sees and does. What was
/// cancelled in the meantime is taken out of it.
fn still_wanted(controller: &Controller, connection: &ruycast_native::connected::Connection, next: &mut ruycast_native::connected::View) -> bool {
    #[cfg(feature = "test-tools")]
    if controller.ivars().defer_input_child.get()
        && next
            .editor
            .as_ref()
            .is_some_and(|e| e.suspended_input_token.is_some())
    {
        return false;
    }
    if next
        .script_result
        .as_ref()
        .is_some_and(|r| connection.result_cancelled(r.token))
    {
        return false;
    }
    if next
        .completion_intent
        .is_some_and(|intent| intent != connection.latest_intent())
    {
        return false;
    }
    if next.epoch < connection.latest_epoch() {
        return false;
    }
    if connection.open_hide_masks(next.epoch) {
        next.visible = false;
    }
    if next.dismissal < connection.latest_dismissal() {
        next.visible = false;
    }
    if next.editor.as_ref().is_some_and(|e| {
        connection.editor_cancelled(e.token)
            || e.origin_inline
                .is_some_and(|t| connection.editor_cancelled(t))
            || e.origin_menu
                .is_some_and(|token| connection.menu_cancelled(token))
    }) {
        if next.editor.as_ref().is_some_and(|e| {
            e.suspended_input_token == Some(controller.ivars().run_inline_token.get())
        }) {
            // Child cancelled before presentation. Keep the live local Input
            // editor until the owner's fresh resume arrives (including IME/Undo).
            return false;
        }
        next.editor = None;
    }
    if connection.menu_cancelled(next.menu_token) {
        next.actions_open = false;
    }
    if next
        .editor
        .as_ref()
        .and_then(|e| e.input_menu_attempt)
        .is_some_and(|a| connection.input_control_cancelled(a))
    {
        next.actions_open = false;
    }

    let state = controller.ivars();
    if let Some(editor) = next.editor.as_ref().filter(|e| {
        e.run_inline
            && state.run_inline_token.get() != e.token
            && e.resumed_input_from != Some(state.run_inline_token.get())
    }) {
        if state
            .input
            .currentEditor()
            .and_then(|e| {
                e.downcast_ref::<NSTextView>()
                    .map(|t| unsafe { msg_send![t, hasMarkedText] })
            })
            .unwrap_or(false)
        {
            connection.action(ruycast_native::connected::Action::CancelEditor {
                token: editor.token,
            });
            return false;
        }
    }
    true
}
pub(super) fn apply_view(
    controller: &Controller,
    connection: &ruycast_native::connected::Connection,
    mut next: ruycast_native::connected::View,
    hidden: bool,
    app: &NSApplication,
) -> bool {
    let typing_appkit_started = std::time::Instant::now();
    if !still_wanted(controller, connection, &mut next) {
        return false;
    }
    let state = controller.ivars();
    let leaving_detail = state.restore_result_focus.get()
        || state
            .session
            .borrow()
            .script_result()
            .is_some_and(|r| r.detail_visible)
            && !next
                .script_result
                .as_ref()
                .is_some_and(|r| r.detail_visible);
    let visible = state.session.borrow().visible();
    let repeated_show = next.show_serial > state.session.borrow().show_serial();
    let opening = next.visible && (!visible || repeated_show);
    let mode_changed = next.clipboard.is_some() != state.session.borrow().clipboard().is_some();
    let theme_changed = state.session.borrow().theme() != next.theme.as_deref();
    let run = opening.then(|| connection.apply_open_trace(next.show_serial)).flatten();
    controller
        .guard_callback(|| {
            use ruycast_native::performance_trace::{shared, OpeningPhase, Stage};
            let ordinary_search = !connection.is_management && ordinary_search_view(&next);
            let search_opening = opening && ordinary_search;
            let run = run.filter(|_| search_opening && (!hidden || cfg!(feature = "test-tools")));
            let _opening_sample = (search_opening && !hidden).then(|| shared().launcher_open_for(run));
            #[cfg(feature = "test-tools")]
            if search_opening && hidden {
                shared().trace_hidden_opening(run);
            }
            if opening || !next.visible {
                state.opening_for_input.set(run);
            }
            let measure = |phase| opening.then(|| shared().opening_scope(run, phase));
            let layout = |phase| shared().opening_layout(run, phase);
            #[cfg(feature = "test-tools")]
            let layouts_before = state.result_panel.layout_calls.get();
            let layout_timing = measure(OpeningPhase::Layout);
            let model_application = layout(OpeningLayoutPhase::ApplyModel);
            let mut open_ready = false;
            if next
                .script_result
                .as_ref()
                .is_some_and(|r| r.detail_visible)
            {
                state.surface.command.text.breakUndoCoalescing();
            }
            #[cfg(not(feature = "test-tools"))]
            state.session.borrow_mut().apply(next.clone());
            #[cfg(feature = "test-tools")]
            let view_copy = {
                let mut session = state.session.borrow_mut();
                let copy_started = std::time::Instant::now();
                let copied_view = next.clone();
                let elapsed = copy_started.elapsed();
                session.apply(copied_view);
                elapsed
            };
            drop(model_application);
            if next.visible && (mode_changed || !visible || repeated_show) {
                controller.layout_for_mode(next.clipboard.is_some(), None, run);
            }
            if theme_changed || opening {
                state.search_layout.set(None);
            }
            if theme_changed {
                let _appearance = layout(OpeningLayoutPhase::Appearance);
                let appearance = match next.theme.as_deref() {
                    Some("dark" | "graphite") => {
                        NSAppearance::appearanceNamed(ns_string!("NSAppearanceNameDarkAqua"))
                    }
                    Some("light") => {
                        NSAppearance::appearanceNamed(ns_string!("NSAppearanceNameAqua"))
                    }
                    _ => None,
                };
                state.panel.setAppearance(appearance.as_deref());
            }
            let field_sync = layout(OpeningLayoutPhase::FieldSync);
            let marked = state
                .input
                .currentEditor()
                .and_then(|editor| {
                    editor
                        .downcast_ref::<NSTextView>()
                        .map(|text| unsafe { msg_send![text, hasMarkedText] })
                })
                .unwrap_or(false);
            if next.script_result.is_none()
                && !marked
                && next
                    .script_result
                    .as_ref()
                    .is_none_or(|r| r.query.is_some())
            {
                connection.adopt_query(&next.query, next.epoch);
            }
            if next.script_result.is_none()
                && !marked
                && next
                    .script_result
                    .as_ref()
                    .is_none_or(|r| r.query.is_some())
                && !next.editor.as_ref().is_some_and(|e| e.run_inline)
                && state.run_inline_token.get() == 0
                && state.input.stringValue().to_string() != next.query
            {
                state.input.setStringValue(&NSString::from_str(&next.query));
            }
            drop(field_sync);
            drop(layout_timing);
            #[cfg(feature = "test-tools")]
            let frame_before_reconcile = opening.then(|| state.panel.frame());
            let reconcile_timing = measure(OpeningPhase::Reconcile);
            controller.reconcile();
            if leaving_detail
                && next.visible
                && !next
                    .script_result
                    .as_ref()
                    .is_some_and(|r| r.detail_visible)
            {
                state.restore_result_focus.set(false);
                if next.script_result.is_some() {
                    state.result_panel.focus_query();
                } else if next.editor.as_ref().is_some_and(|e| {
                    e.mode == ruycast_native::actions::Mode::Input && !e.run_inline
                }) {
                    state
                        .panel
                        .makeFirstResponder(Some(&state.surface.command.text));
                    state.surface.command.text.breakUndoCoalescing();
                } else {
                    state.panel.makeFirstResponder(Some(&state.input));
                }
            }
            drop(reconcile_timing);
            #[cfg(feature = "test-tools")]
            if let Some(frame) = frame_before_reconcile {
                state.last_opening_geometry.set(Some((
                    frame == state.panel.frame(), state.result_panel.layout_calls.get() - layouts_before,
                )));
            }
            if opening {
                controller.cancel_resident_preparation();
                state.inline_autosave_allowed.set(true);
                let mut presentation = LauncherOpening::Ordered;
                let still_open = || {
                    state.session.borrow().visible() && connection.latest_dismissal() == next.dismissal
                };
                if !hidden {
                    let search = !connection.is_management
                        && next.clipboard.is_none()
                        && next.dashboard.is_none()
                        && next.settings.is_none()
                        && next.monitor.is_none()
                        && next.utility_scope.is_none()
                        && next.script_result.is_none()
                        && next.editor.is_none();
                    presentation = shared().measure_opening(run, OpeningPhase::InitialOrder, || state.panel.show_launcher(search));
                    if presentation != LauncherOpening::Dismissed && still_open() {
                        shared().measure_opening(run, OpeningPhase::Activate, || app.activate());
                    }
                }
                let _focus_timing = measure(OpeningPhase::Focus);
                if presentation == LauncherOpening::Dismissed || !still_open() {
                    // A synchronous AppKit callback already dismissed this opening.
                } else if next
                    .script_result
                    .as_ref()
                    .is_some_and(|r| r.detail_visible)
                {
                    state.result_panel.focus();
                } else if next.script_result.is_some() {
                    state.result_panel.focus_query();
                } else if next.dashboard.is_some() {
                    state.panel.makeFirstResponder(Some(&state.dashboard.scroll));
                } else if next.settings.as_ref().is_some_and(|settings| settings.guide.is_some()) {
                    state.settings.focus_guide();
                } else if next.editor.is_none() {
                    open_ready = if !connection.is_management && next.clipboard.is_none() {
                        let focus_search = || {
                            shared().measure(Stage::LauncherFieldFocus, || controller.focus_launcher_search(run))
                                && (hidden || shared().measure(Stage::LauncherActiveSpace, || state.panel.isKeyWindow() && state.panel.isOnActiveSpace()))
                                && still_open()
                        };
                        let focused = focus_search();
                        if presentation == LauncherOpening::Reused && !focused && still_open() {
                            shared().measure(Stage::LauncherFocusFallback, || {
                                shared().measure_opening(run, OpeningPhase::FallbackOrder, || state.panel.reorder_launcher());
                                still_open() && focus_search()
                            })
                        } else {
                            focused
                        }
                    } else {
                        state.panel.makeFirstResponder(Some(&state.input))
                    };
                }
            } else if !next.visible {
                connection.finish_open_trace(next.show_serial, false);
                if state.panel.ivars().resident.get() == ResidentWindow::Unordered {
                    state.panel.orderOut(None);
                }
            }
            #[cfg(feature = "test-tools")]
            if hidden {
                // A real AppKit focus/reconciliation operation may mark an
                // offscreen fixture visible without a public ordering call.
                // Enforce its policy here; reads and screenshots stay passive.
                state.panel.enforce_hidden_fixture();
            }
            connection.applied(next.revision);
            connection.finish_typing_probe(
                &next,
                typing_appkit_started,
                state.source_callback_started.get(),
                #[cfg(feature = "test-tools")]
                ruycast_native::connected::TypingAppKitDetail {
                    layout: state.typing_layout_time.get(),
                    rows: state.typing_rows_time.get(),
                    copy: view_copy,
                    full_reloads: state.typing_full_reloads.get(),
                },
            );
            if opening { connection.finish_open_trace(next.show_serial, open_ready); }
        })
        .is_some()
}
// Preserve the production apply/notice ordering; the owned probe frontdoor
// also uses this exact guarded adoption before it injects a native input.
pub(super) fn apply_connected_view(current: &Controller, connected: &ruycast_native::connected::Connection, next: ruycast_native::connected::View, hidden: bool, application: &NSApplication) -> bool {
    let notice = next.passive_notice.clone();
    if !apply_view(current, connected, next, hidden, application) { return false; }
    if let Some(notice) = notice.filter(|n| n.live(connected)) {
        let service = current.ivars().toast.borrow_mut().take();
        if let Some(mut service) = service {
            let result = service.show(
                &notice,
                hidden,
                &current.ivars().panel.effectiveAppearance(),
                current.undo_action(),
                || notice.live(connected),
            );
            *current.ivars().toast.borrow_mut() = Some(service);
            if result.is_err() {
                current.ivars().failed.set(true);
                connected.request_stop();
            }
        }
    }
    true
}
