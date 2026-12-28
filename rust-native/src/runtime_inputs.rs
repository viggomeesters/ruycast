//! What a window of the app sends: typed text, keys, choices and menus.
use super::*;
use crate::connected::{Input, QueryInput};

/// Handles everything a window sent since the last pass. True when it stops.
pub(super) fn process_inputs(
    state: &mut SharedState,
    window: &mut WindowRuntime,
    ui: &Arc<Connection>,
) -> bool {
    if ui.stop_requested() {
        return true;
    }
    let cancelled_active = retire_cancelled(state, window, ui);
    let (query, mut actions, overflow) = ui.drain();
    resume_save(state, window, ui, &mut actions);
    if let Some(query) = query {
        apply_query(state, window, ui, query);
    }
    if overflow {
        window.message = "Busy. Try again.".into();
    }
    for input in actions {
        process_input(state, window, ui, input, cancelled_active);
    }

    utilities::refresh(state,window,ui);
    false
}
/// Ends what the window cancelled meanwhile. Gives back the editor that went.
fn retire_cancelled(state: &mut SharedState, window: &mut WindowRuntime, ui: &Arc<Connection>) -> Option<u64> {
    // Revoke an old creation before processing a replacement action/query.
    if window
        .creation_request
        .as_ref()
        .is_some_and(|r| !creation_live(r, state, window, ui))
    {
        let token = window.creation_request.take().unwrap().token;
        window.editing.cancel(token);
        window.stamp = None;
    }
    if let Some((intent, visible)) = window.execution_effect {
        if ui.latest_intent() != intent {
            window.execution_effect = None;
            // Keys that do not count yet leave the message where it is.
            let waits = window.session.waits();
            if !waits {
                window.session.visible = visible;
            }
            // A failure Return can still copy keeps its message on screen.
            // Once it no longer applies the report is gone for good, so moving
            // back to the failed row runs it again.
            if !waits && window.copyable_failure().is_none() {
                window.message.clear();
                window.failure_report = None;
            }
            if visible && window.session.clipboard_mode && window.clipboard_hidden_cleared { window.sync(state); }
        }
    }
    let cancelled_active = if window.editing.cancelled(ui) {
        let token = window.editing.token().expect("cancelled editor");
        window.editing.cancel(token);
        Some(token)
    } else {
        None
    };
    if ui.menu_cancelled(window.editing.menu_token) {
        window.session.actions_open = false;
    }
    if window
        .editing
        .input_menu_attempt()
        .is_some_and(|a| ui.input_control_cancelled(a))
    {
        window.session.actions_open = false;
    }
    if let Some(t) = window.results.token().filter(|t| ui.result_cancelled(*t)) {
        window.results.back(t);
        window.message.clear();
    }
    cancelled_active
}
/// Puts a save that waited for the configuration first in line again.
fn resume_save(state: &SharedState, window: &mut WindowRuntime, ui: &Connection, actions: &mut Vec<Input>) {
    if let Some(input) = window.deferred_save.take() {
        let token = match &input.action {
            Action::SaveEditor { token, .. } => *token,
            _ => unreachable!("only editor saves are deferred"),
        };
        if window.editing.token() != Some(token)
            || input.dismissal != ui.latest_dismissal()
            || !window.session.visible
        {
            // Cancellation/replacement has already retired the old draft.
            if window.editing.token() == Some(token) {
                window.editing.set_saving(false);
            }
        } else if Instant::now() >= input.deadline {
            window.editing.set_saving(false);
            window
                .editing
                .fail("Save request expired. Try again.".into());
        } else if state.config_busy() || state.config_dirty {
            window.deferred_save = Some(input);
        } else {
            window.editing.set_saving(false);
            actions.insert(0, input);
        }
    }
}
/// Searches for what was typed, or starts to fill in a command.
fn apply_query(state: &mut SharedState, window: &mut WindowRuntime, ui: &Arc<Connection>, (next, query, received, marked, result_token): QueryInput) {
    window.settle();
    if window.session.clipboard_mode && window.session.visible { window.sync(state); }
    window.epoch = next;
    if window.session.clipboard_mode && !window.session.visible {
        // A retired editor query must not supersede an explicit future show.
    } else if let Some(token) = result_token {
        window.input_intent = ui.latest_intent();
        window.query_intent = Some(received);
        if window.results.token() == Some(token) && !ui.result_cancelled(token) {
            let joined = !window.session.waits() || window.session.join(received);
            if let Err(error) = window.results.query(token, &query) {
                window.message = error;
            }
            if !joined {
                // These letters may have been meant for another app.
                window.results.unselect();
            }
        }
    } else if window.results.token().is_none() {
        window.input_intent = ui.latest_intent();
        window.query_intent = Some(received);
        // The window sends a search only until it shows the fields, so this
        // is what was typed in the meantime. It starts them again.
        let typed = window.typed_editor.take().filter(|typed| window.editing.token() == Some(typed.token));
        if let Some(typed) = &typed {
            window.editing.cancel(typed.token);
        }
        let before = typed.map(|typed| (typed.command, typed.from_start))
            .or_else(|| window.field_request.as_ref().filter(|request| request.alias).map(|request| (request.command.id.clone(), request.from_start)));
        if window.session.clipboard_mode { window.session.join(received); window.begin_clipboard_scan(&query, None); window.advance_clipboard_scan(ui); }
        else {
            window.session.extras_allowed = !ui.is_management && window.utility.mode.is_none()
                && window.system.scope == crate::system_search::Scope::MainTabs;
            window.session.typed(&query, received);
        }
        if !marked && !window.session.clipboard_mode && !window.session.foreign_text() {
            capture_inline_query(state, window, ui, before);
        }
        window.message.clear();
    }
}
/// One action of the user. The order of the checks decides what still counts.
fn process_input(state: &mut SharedState, window: &mut WindowRuntime, ui: &Arc<Connection>, mut input: Input, cancelled_active: Option<u64>) {
    window.settle();
    if let Action::ClipboardDeferred { action, show_serial, store_revision, results_revision } = &input.action {
        if !window.session.clipboard_mode || !window.session.visible || window.clipboard_unpublished
            || *show_serial != window.show_serial || *results_revision != window.session.results_revision()
            || state.clipboard.as_ref().map(|s|s.revision) != Some(*store_revision)
            || input.epoch != ui.latest_epoch() || input.dismissal != ui.latest_dismissal() { return; }
        input.action = *action.clone();
    }
    if let Some(id) = match &input.action { Action::Named { name, .. } => clipboard::undo_id(name), _ => None } {
        // Also from the notice, after the launcher has closed. The key may be
        // meant for the app with the link; the button of the notice is not.
        if id.is_none() && window.session.waits() {
            window.session.ignore(input.received);
            return;
        }
        window.input_intent = input.intent;
        if let Err(error) = clipboard::undo(state, window, ui, id, input.deadline) { window.message = error; }
        return;
    }
    // A native request can already be queued when its result is closed or
    // replaced. Retired tokens have no UI/message/intent authority.
    if matches!(&input.action, Action::Result { token, .. } if window.results.token() != Some(*token))
    {
        return;
    }
    window.input_intent = input.intent;
    if let Some(request) = window.field_request.as_mut().filter(|request| {
        input.intent >= request.intent
            && input.epoch >= request.epoch
            && Instant::now() < input.deadline
    }) {
        if matches!(&input.action,Action::Key(key) if key=="insertNewline:")
            && input.dismissal == request.dismissal
            && input.epoch == request.epoch
            && Instant::now() < input.deadline
        {
            request.launch = true;
            request.intent = input.intent;
            return;
        }
        window.field_request = None;
        window.field_preparation.cancel();
        if window.message == "Loading…" {
            window.message.clear();
        }
    }
    if window.session.waits() {
        // In a result or a form that a link led to nothing runs either.
        let runs = match &input.action {
            Action::Result { name, .. } => match name.as_str() {
                "close" => false,
                "up" | "down" | "select" => !window.session.join(input.received),
                _ => true,
            },
            action => matches!(action, Action::SubmitTemplate { .. } | Action::SubmitInput { .. } | Action::InputControl { .. } | Action::InputMenu { .. } | Action::SaveEditor { .. }),
        };
        if runs {
            window.session.ignore(input.received);
            return;
        }
    }
    if matches!(input.action, Action::Join) {
        window.session.join(input.received);
        window.stamp = None;
        return;
    }
    if let Action::Result {
        token,
        name,
        id,
        epoch: view_epoch,
    } = &input.action
    {
        if input.dismissal == ui.latest_dismissal()
            && *view_epoch == window.epoch
            && input.epoch == window.epoch
            && Instant::now() < input.deadline
            && window.session.visible
        {
            if let Err(error) = result_action(
                state,
                window,
                ui,
                *token,
                name,
                id.as_deref(),
                input.dismissal,
            ) {
                window.results.fail(*token, &error);
                window.message = error;
            }
        }
        return;
    }
    if let Action::Monitor{token,operation}=input.action {
        if !ui.stop_requested()&&Instant::now()<input.deadline{system::monitor_operation(state,token,operation);}
        return;
    }
    // Keep dismissal usable while a single save owns this draft. New
    // mutations must not change its completion identity or repeat a write.
    if window.editing.is_saving()
        && !matches!(
            &input.action,
            Action::CancelEditor { .. } | Action::CloseActions { .. } | Action::Show
        )
        && !matches!(&input.action, Action::Key(key) if key == "cancelOperation:")
    {
        return;
    }
    let previous = match &input.action {
        Action::BeginInline { previous, .. }
        | Action::SetEnabled { previous, .. }
        | Action::Library { previous, .. }
        | Action::InlineGlobal { previous, .. } => previous.as_ref(),
        _ => None,
    };
    let inline_ack = previous
        .is_some_and(|p| !window.editing.cancelled(ui) && window.editing.acknowledge_inline(p));
    if matches!(input.action, Action::Setting { .. }) {
        change_setting(state, window, ui, &input);
        return;
    }
    if matches!(input.action, Action::Dashboard { .. }) {
        use_dashboard(state, window, ui, &input);
        return;
    }
    if matches!(input.action, Action::Show | Action::Open | Action::Page(_) | Action::OpenDashboard) {
        change_visibility(state, window, ui, &input);
        return;
    }
    if matches!(input.action, Action::Library { .. }) {
        navigate(state, window, ui, &input, inline_ack);
        return;
    }
    let closing = matches!(&input.action,Action::Key(key) if key=="cancelOperation:");
    if closing {
        window.dismissal = window.dismissal.max(input.dismissal);
        if window
            .visibility_intent
            .is_none_or(|last| input.received >= last)
        {
            window.visibility_intent = Some(input.received);
            window.session.visible = false;
            window.session.actions_open = false;
            window.execution_effect = None;
            window.editing.cancel_all();
            welcome::closed(state, window);
        }
        return;
    }
    if window.session.library.as_ref().is_some_and(|n|["dashboard","general","advanced","welcome"].contains(&n.tab.as_str())) {return;}
    match &input.action {
        Action::CancelEditor { token } => {
            let current =
                window.editing.token() == Some(*token) || cancelled_active == Some(*token);
            window.editing.cancel(*token);
            if current {
                window.message.clear();
            }
            return;
        }
        Action::CloseActions { token } => {
            if window.editing.menu_token == *token {
                window.session.actions_open = false;
            }
            return;
        }
        _ => {}
    }
    if matches!(input.action, Action::SubmitTemplate { .. }) {
        submit_fields(state, window, ui, &input);
        return;
    }
    if matches!(input.action, Action::PreviewInput { .. }) {
        preview_input(state, window, ui, &input);
        return;
    }
    if matches!(input.action, Action::SubmitInput { .. } | Action::InputControl { .. }) {
        submit_input(state, window, ui, &input);
        return;
    }
    if matches!(input.action, Action::InputMenu { .. }) {
        use_input_menu(state, window, ui, &input);
        return;
    }
    if let Action::SaveEditor {
        token,
        attempt,
        aliases,
        hotkey,
        command,
        take: _,
    } = &input.action
    {
        if window.editing.token() != Some(*token) || window.editing.cancelled(ui) {
            return;
        }
        window
            .editing
            .update_draft(*token, *attempt, aliases.clone(), hotkey.clone());
        if let Some(command) = command {
            window.editing.update_command(*token, command.clone());
        }
        if Instant::now() >= input.deadline {
            window
                .editing
                .fail("Save request expired. Try again.".into());
            return;
        }
    }
    if (input.epoch != window.epoch && !matches!(&input.action, Action::SaveEditor { .. }))
        || Instant::now() >= input.deadline
        || !window.session.visible
    {
        if inline_ack {
            window
                .editing
                .fail("This change expired. Try again.".into());
        }
        return;
    }
    if matches!(&input.action, Action::SaveEditor { .. })
        && state.config_busy()
        && matches!(state.config_context, Some(ConfigContext::Watch))
    {
        // A coalesced notification from the previous save can start a
        // reload after its ACK. Do not reject the user's next save for
        // that internal work. Draft Saving suppresses duplicate mutations;
        // cancel/hide and the original expiry remain effective while held.
        window.editing.set_saving(true);
        window.deferred_save = Some(input);
        return;
    }
    if let Action::MenuText { menu_token, page, text } = &input.action {
        if window.session.actions_open && window.editing.menu_token == *menu_token && !ui.menu_cancelled(*menu_token) {
            menu::type_text(window, *page, text);
        }
        return;
    }
    if window.session.clipboard_mode && window.clipboard_unpublished {
        if matches!(&input.action, Action::Clipboard { id: None, operation, .. } if matches!(operation.as_str(), "copy" | "paste" | "delete")) {
            window.message = "Searching…".into(); window.stamp = None; return;
        }
        let deferred = matches!(&input.action, Action::ToggleActions)
            || matches!(&input.action, Action::Key(key) if matches!(key.as_str(), "insertNewline:" | "moveDown:" | "moveUp:" | "insertTab:" | "insertBacktab:"));
        if deferred {
            if window.clipboard_deferred.len() < 32 { window.clipboard_deferred.push_back(input); }
            else { window.message = "Busy. Try again.".into(); }
            return;
        }
    }
    if window.session.waits() {
        // A link opened this view. Only a choice of the user goes on.
        let choice = matches!(&input.action, Action::Key(key) if ["moveDown:", "moveUp:"].contains(&key.as_str()))
            || matches!(&input.action, Action::Select { id: Some(_), .. } | Action::LauncherBack);
        if !choice { window.session.ignore(input.received); }
        if !choice || !window.session.join(input.received) { return; }
        window.stamp = None;
    }
    if window.session.clipboard_mode && clipboard_input(state,window,ui,&input) {return;}
    if matches!(input.action, Action::LauncherBack) {
        let scoped = window.session.launcher_scope.is_some() || window.utility.mode.is_some()
            || window.system.scope != crate::system_search::Scope::MainTabs;
        if !ui.is_management && scoped && window.editing.token().is_none() && window.results.token().is_none() {
            if let Err(error) = window.show(Some(""), input.received, ui) { window.message = error; }
            window.stamp = None;
        }
        return;
    }
    match input.action {
        Action::ClipboardDeferred { .. } => {},
        Action::LauncherBack => {},
        Action::ProcessSort(sort)=>{if window.system.scope==crate::system_search::Scope::Processes && window.editing.token().is_none(){system::process_sort(window,sort);}},
        Action::InlineGlobal { .. } => create_after_inline(state, window, ui, input, inline_ack),
        Action::BeginInline { .. } => begin_inline(state, window, ui, input, inline_ack),
        Action::SetEnabled { .. } => set_enabled(state, window, ui, input, inline_ack),
        Action::Join => {}
        Action::Show | Action::Open | Action::Page(_) | Action::OpenDashboard | Action::Dashboard {..} | Action::Setting {..} | Action::Monitor {..} | Action::Library { .. } => {}
        Action::ToggleActions => {
            if window.editing.token().is_none() {
                window.session.actions_open = !window.session.actions_open;
                if window.session.actions_open {
                    window.editing.begin_menu();
                }
            }
        }
        Action::Named { .. } => run_named(state, window, ui, input),
        Action::MenuKey { .. } => press_menu_key(state, window, ui, input),
        Action::MenuText { .. } => {}
        Action::SaveEditor { .. } => save_editor(state, window, ui, input),
        Action::PreviewInput { .. }
        | Action::Result { .. }
        | Action::Clipboard { .. }
        | Action::InputControl { .. }
        | Action::InputMenu { .. }
        | Action::SubmitInput { .. }
        | Action::SubmitTemplate { .. }
        | Action::CancelEditor { .. }
        | Action::CloseActions { .. } => {}
        Action::Key(_) => press_key(state, window, ui, input),
        Action::Select { .. } => select_row(window, ui, input),
        Action::Activate { .. } => activate_row(state, window, ui, input),
    }
}
/// Shows or hides this window.
fn change_visibility(state: &mut SharedState, window: &mut WindowRuntime, ui: &Arc<Connection>, input: &Input) {
    if Instant::now() < input.deadline
        && input.dismissal == ui.latest_dismissal()
        && window
            .visibility_intent
            .is_none_or(|last| input.received >= last)
    {
        window.visibility_intent = Some(input.received);
        let guest = ui.is_management && outside::take_page(state);
        if let Action::Page(page) = &input.action {
            if ui.is_management {
                let _ = welcome::open_page(state, window, page, input.received, ui);
            }
        } else if matches!(input.action, Action::Open) && window.session.visible {
            // It is there already.
        } else if matches!(input.action, Action::Show | Action::Open) && !ui.is_management {
            if window.session.visible && window.results.token().is_none()
                && !window.session.clipboard_mode && window.session.launcher_scope.is_none()
                && window.utility.mode.is_none() && window.session.library.is_none()
                && window.system.scope == crate::system_search::Scope::MainTabs
            {
                window.put_away(ui);
            } else if let Err(error) = window.show(Some(""), input.received, ui) {
                window.message = error;
            } else {
                system::consent_on_open(state, window, ui);
            }
        } else {
            if !ui.is_management { window.system.enter(crate::system_search::Scope::MainTabs); }
            if matches!(input.action,Action::OpenDashboard) && ui.is_management {
                let serial=window.dashboard_request.map(|v|v.0).unwrap_or(0).checked_add(1);
                window.dashboard_request=serial.map(|s|(s,input.intent,input.dismissal));
            }
            window.session.visible = true;
            window.show_serial = window.show_serial.wrapping_add(1);
        }
        if guest {
            window.arrive();
        }
    }
}
/// Runs with the values of a form or of the search row.
fn submit_fields(state: &mut SharedState, window: &mut WindowRuntime, ui: &Arc<Connection>, input: &Input) {
    let Action::SubmitTemplate {
    token,
    attempt,
    values,
} = &input.action else { return };
    if window.editing.input(*token).is_none() || window.editing.cancelled(ui) {
        return;
    }
    let result = window
        .editing
        .update_input(*token, *attempt, "")
        .and_then(|_| {
            if Instant::now() >= input.deadline
                || input.epoch != window.epoch
                || input.dismissal != ui.latest_dismissal()
                || !window.session.visible
            {
                Err("Run request expired. Try again.".into())
            } else {
                submit_template(state, window, ui, *token, input.dismissal, values)
            }
        });
    if let Err(error) = result {
        window.editing.fail(error.clone());
        window.message = error;
    }
}
/// Says what a typed date means.
fn preview_input(state: &mut SharedState, window: &mut WindowRuntime, ui: &Arc<Connection>, input: &Input) {
    let Action::PreviewInput { token, value } = &input.action else { return };
    if input.epoch == window.epoch
        && input.dismissal == ui.latest_dismissal()
        && Instant::now() < input.deadline
        && window.session.visible
        && !window.editing.cancelled(ui)
        && !state.execution.any(|c|matches!(&c.destination,ExecutionDestination::Native{ui:owner,..} if std::ptr::eq(owner.as_ptr(),Arc::as_ptr(ui))))
    {
        if let Some(editor) = window.editing.view().filter(|e| e.token == *token && e.task_date.is_some()) {
            match window.editing.update_input(*token, editor.attempt, value) {
                Ok(()) => window.message.clear(),
                Err(error) => window.editing.fail(error),
            }
        }
    }
}
/// Runs, expands or opens the menu of the input in the search row.
fn submit_input(state: &mut SharedState, window: &mut WindowRuntime, ui: &Arc<Connection>, input: &Input) {
    let submission = match &input.action {
        Action::SubmitInput {
            token,
            attempt,
            value,
        } => Some((
            *token,
            *attempt,
            value,
            &[][..],
            crate::connected::InputOperation::Run,
        )),
        Action::InputControl {
            token,
            attempt,
            value,
            values,
            operation,
        } => Some((*token, *attempt, value, values.as_slice(), *operation)),
        _ => None,
    };
    if let Some((token, attempt, value, values, operation)) = submission {
        if window.editing.input(token).is_none() || window.editing.cancelled(ui) {
            return;
        }
        let update = window.editing.update_input(token, attempt, value);
        window.editing.keep_values(token, values);
        let result = if let Err(error) = update {
            Err(error)
        } else if Instant::now() >= input.deadline
            || input.epoch != window.epoch
            || input.dismissal != ui.latest_dismissal()
            || !window.session.visible
        {
            Err("Run request expired. Try again.".into())
        } else {
            input_operation(
                state,
                window,
                ui,
                token,
                operation,
                input.dismissal,
                attempt,
            )
        };
        if let Err(error) = result {
            window.editing.fail(error.clone());
            window.message = error;
        }
    }
}
/// A key, shortcut or item of the menu that belongs to the search row.
fn use_input_menu(state: &mut SharedState, window: &mut WindowRuntime, ui: &Arc<Connection>, input: &Input) {
    let Action::InputMenu {
    token,
    menu_token,
    page,
    key,
    name,
    values,
} = &input.action else { return };
    if !window.editing.run_inline()
        || window.editing.token() != Some(*token)
        || menu_token.map_or(window.session.actions_open || name.is_none(), |menu| {
            window.editing.menu_token != menu || !window.session.actions_open || ui.menu_cancelled(menu)
        })
        || ui.editor_cancelled(*token)
        || window
            .editing
            .input_menu_attempt()
            .is_some_and(|a| ui.input_control_cancelled(a))
        || input.dismissal != ui.latest_dismissal()
        || input.epoch != window.epoch
        || Instant::now() >= input.deadline
    {
        return;
    }
    let chosen = match name {
        // A shortcut works for the actions that the menu would show.
        Some(name) => menu::available(state, window).into_iter().find(|item| item.name() == *name),
        None => key.as_deref().and_then(|key| menu::key(state, window, *page, key)),
    }
    .map(|item| item.name());
    if let Some(chosen) = chosen {
        window.session.actions_open = false;
        if !values.is_empty() {
            window.editing.keep_values(*token, values);
        }
        let result = match chosen.as_str() {
            "input-run" => input_operation(
                state,
                window,
                ui,
                *token,
                crate::connected::InputOperation::Run,
                input.dismissal,
                0,
            ),
            "input-expand" => input_operation(
                state,
                window,
                ui,
                *token,
                crate::connected::InputOperation::Expand,
                input.dismissal,
                0,
            ),
            "input-cancel" => {
                ui.action(Action::CancelEditor { token: *token });
                window.editing.cancel(*token);
                window.session.actions_open = false;
                Ok(())
            }
            "edit" | "rename" | "auto-quit" | "set-alias" | "set-hotkey" | "remove" => {
                let scope = edit_scope(chosen.as_str());
                let mode = match chosen.as_str() {
                    "edit" | "rename" | "auto-quit" => crate::actions::Mode::Edit,
                    "set-alias" => crate::actions::Mode::Alias,
                    "set-hotkey" => crate::actions::Mode::Hotkey,
                    _ => crate::actions::Mode::Remove,
                };
                let menu = *menu_token;
                start_configuration_edit(
                    state,
                    window,
                    ui,
                    input.deadline,
                    move |store, editing, _, _| {
                        editing.edit_input(store, mode)?;
                        if let Some(scope) = scope {
                            editing.scope(scope);
                        }
                        editing.bind_origin_menu(menu);
                        Ok((None, ConfigAfter::None))
                    },
                )
            }
            "disable" | "enable" => {
                let enabled = chosen == "enable";
                start_configuration_edit(
                    state,
                    window,
                    ui,
                    input.deadline,
                    move |store, editing, _, _| {
                        let receipt = editing.enable_input(store, enabled)?;
                        Ok((saved_warning(receipt), ConfigAfter::None))
                    },
                )
            }
            "settings" => {
                if let Some(peer) = ui.peer() {
                    peer.action(Action::Show);
                    window.session.actions_open = false;
                    Ok(())
                } else {
                    Err("Settings window is unavailable.".into())
                }
            }
            _ => Err("This input action is unavailable.".into()),
        };
        if let Err(error) = result {
            window.editing.fail(error.clone());
            window.message = error;
        }
    }
}
/// An action by its name: from the menu, a button or a shortcut.
fn run_named(state: &mut SharedState, window: &mut WindowRuntime, ui: &Arc<Connection>, input: Input) {
    let Action::Named {
    name,
    target,
    menu_token,
} = input.action else { return };
    if target.is_none() && !crate::action_menu::global(&name) && !name.starts_with("result.") {
        return;
    }
    if menu_token.is_some_and(|token| {
        token != window.editing.menu_token
            || !window.session.actions_open
            || ui.menu_cancelled(token)
    }) {
        return;
    }
    if let Some(target) = &target {
        if !crate::actions::matches(target, &window.session, window.epoch) {
            #[cfg(feature = "test-tools")]
            {
                let published = ui.view();
                // Scalar-only diagnostics for an actual rejected
                // intent. Never record command IDs, text or paths.
                window.last_named_refusal = Some(json!({
                    "alias":name=="set-alias","hotkey":name=="set-hotkey",
                    "targetEpoch":target.epoch,"currentEpoch":window.epoch,
                    "targetCatalog":target.catalog_revision,"currentCatalog":window.session.results_revision(),
                    "publishedEpoch":published.epoch,"publishedCatalog":published.catalog_revision,
                    "inputEpoch":input.epoch,"inputIntent":window.input_intent,
                    "sameSelectedId":window.session.selected().is_some_and(|command|command.id==target.id),
                    "configurationRevision":state.configuration.revision,"cachedConfigurationRevision":window.config_revision,
                    "applicationsRevision":state.applications_revision,"cachedApplicationsRevision":window.applications_revision,
                    "rankingRevision":state.ranking.revision,"cachedRankingRevision":window.ranking_revision,
                    "configurationBusy":state.config_busy(),"configurationDirty":state.config_dirty
                }));
            }
            window.message = "Selection changed. Try again.".into();
            return;
        }
    }
    match perform_named(
        state,
        window,
        &name,
        ui,
        menu_token,
        input.dismissal,
        input.deadline,
    ) {
        Ok(warning) => window.message = warning.unwrap_or_default(),
        Err(error) => window.message = error,
    }
}
/// A key in the actions menu.
fn press_menu_key(state: &mut SharedState, window: &mut WindowRuntime, ui: &Arc<Connection>, input: Input) {
    let Action::MenuKey {
    key,
    target,
    menu_token,
    page,
} = input.action else { return };
    if !window.session.actions_open
        || menu_token != window.editing.menu_token
        || ui.menu_cancelled(menu_token)
    {
        return;
    }
    if let Some(target) = &target {
        if !crate::actions::matches(target, &window.session, window.epoch) {
            window.message = "Selection changed. Try again.".into();
            return;
        }
    }
    let Some(item) = menu::key(state, window, page, &key) else { return };
    match perform_named(state, window, &item.name(), ui, Some(menu_token), input.dismissal, input.deadline) {
        Ok(warning) => window.message = warning.unwrap_or_default(),
        Err(error) => window.message = error,
    }
}
/// Saves the open editor, or does what it asked to confirm.
fn save_editor(state: &mut SharedState, window: &mut WindowRuntime, ui: &Arc<Connection>, input: Input) {
    let Action::SaveEditor {
    token,
    aliases: _,
    hotkey: _,
    attempt: _,
    command: _,
    take,
} = input.action else { return };
    if window.editing.cancelled(ui) {
        return;
    }
    if let Some(command) = window.editing.force_quit(token).cloned() {
        window.editing.cancel(token);
        if let Err(error) = system::force_quit(state, window, ui, &command) {
            window.message = error;
        }
        return;
    }
    if let Some(saved) = clipboard::save_text(state, window, ui, token) {
        if let Err(error) = saved {
            window.editing.fail(error.clone());
            window.message = error;
        }
        return;
    }
    if let Some((row, name)) = window.editing.name_form(token) {
        if let Err(error) = utilities::change(state, window, ui, crate::utilities::TextChange::Name { row, name }, Some(token)) {
            window.editing.fail(error.clone());
            window.message = error;
        }
        return;
    }
    let undo = state.undo.clone();
    if let Err(error) = start_configuration_edit(
        state,
        window,
        ui,
        input.deadline,
        move |store, editing, apps, _| {
            let receipt = editing.save_taking(store, token, apps, take.as_ref())?;
            let after = editing.removed.take().map_or(ConfigAfter::None, |(index, value)| {
                let title = format!("“{}”", value["title"].as_str().unwrap_or("Command"));
                let removed = crate::undo::Removed::Command { file: store.file.clone(), index, value };
                let offered = undo.offer(format!("Remove {title}"), removed);
                ConfigAfter::Notify(format!("{title} removed."), offered)
            });
            Ok((saved_warning(receipt), after))
        },
    ) {
        window.editing.fail(error.clone());
        window.message = error;
    }
}
/// A key in the search field.
fn press_key(state: &mut SharedState, window: &mut WindowRuntime, ui: &Arc<Connection>, input: Input) {
    let Action::Key(selector) = input.action else { return };
    if let Some(token) = window.typed_editor.as_ref().map(|typed| typed.token).filter(|token| selector == "insertNewline:" && window.editing.token() == Some(*token) && !window.session.actions_open) {
        window.typed_editor = None;
        launch_typed(state, window, ui, token, input.dismissal);
        return;
    }
    if window.editing.token().is_some() || window.session.actions_open {
        return;
    }
    if selector == "cancelOperation:" {
        if let Some(t) = window.results.token() {
            ui.cancel_result(t);
            window.results.clear();
        }
        window.visibility_intent = Some(input.received);
    }
    if selector == "insertNewline:" && copy_failure_report(state, window, ui, input.dismissal) {
        return;
    }
    if window.session.library.is_some() && selector == "insertNewline:" {
        if let Err(error) = perform_named(
            state,
            window,
            "edit",
            ui,
            None,
            input.dismissal,
            input.deadline,
        ) {
            window.message = error;
        }
        return;
    }
    if selector == "insertTab:"
        && window
            .session
            .selected()
            .is_some_and(|c| c.input_prompt.is_some())
    {
        if let Err(error) = admit_native(state, window, ui, input.dismissal) {
            window.message = error;
        }
        return;
    }
    window.session.key(&selector, false);
    if window.session.clipboard_mode&&matches!(selector.as_str(),"moveUp:"|"moveDown:") {
        window.clipboard_selection=window.session.selection.map_or(0,|i|i as isize);
    }
    if matches!(selector.as_str(), "moveUp:" | "moveDown:")
        && window.session.library.is_none()
        && window.session.launcher_scope.is_none()
        && !window.session.clipboard_mode
        && window.utility.mode.is_none()
    {
        ui.note_palette_selection();
    }
    if window.session.activated_id.take().is_some() {
        window.session.visible = true;
        if let Err(error) = admit_native(state, window, ui, input.dismissal) {
            window.message = error;
        }
    }
}
/// Selects a row.
fn select_row(window: &mut WindowRuntime, ui: &Arc<Connection>, input: Input) {
    let Action::Select {
    id,
    catalog_revision,
    epoch: view_epoch,
} = input.action else { return };
    if window.editing.token().is_some()
        || catalog_revision != window.session.results_revision()
        || view_epoch != window.epoch
    {
        return;
    }
    let index = id.and_then(|id| window.session.rows().position(|c| c.id == id));
    window.session.select_row(index);
    if window.session.clipboard_mode {window.clipboard_selection=index.map_or(-1,|i|i as isize);}
    if window.session.library.is_none()
        && window.session.launcher_scope.is_none()
        && !window.session.clipboard_mode
        && window.utility.mode.is_none()
    {
        ui.note_palette_selection();
    }
}
/// Runs a row that was clicked.
fn activate_row(state: &mut SharedState, window: &mut WindowRuntime, ui: &Arc<Connection>, input: Input) {
    let Action::Activate {
    id,
    catalog_revision,
    epoch: view_epoch,
} = input.action else { return };
    if window.editing.token().is_some()
        || catalog_revision != window.session.results_revision()
        || view_epoch != window.epoch
    {
        return;
    }
    let index = window.session.rows().position(|c| c.id == id);
    if index.is_some() {
        window.session.select_row(index);
        if copy_failure_report(state, window, ui, input.dismissal) {
            return;
        }
        if window.session.library.is_some() {
            if let Err(error) = perform_named(
                state,
                window,
                "edit",
                ui,
                None,
                input.dismissal,
                input.deadline,
            ) {
                window.message = error;
            }
        } else if let Err(error) = admit_native(state, window, ui, input.dismissal) {
            window.message = error;
        }
    }
}
#[cfg(test)]
mod tests {
    use super::inline_tests::*;
    use super::*;
    fn gesture_consent_fixture() -> (Temp, SharedState, WindowRuntime, Arc<Connection>, Arc<crate::system_search::fixture::Fixture>) {
        let (temp, state, _, _, _) = setup();
        let ui = Connection::new(state.events.clone(), true);
        let fixture = state.system.fixture.as_ref().unwrap().clone();
        *fixture.apps.lock().unwrap() = crate::system_search::fixture::Fixture::default().apps.into_inner().unwrap();
        let window = WindowRuntime::new(crate::session::Session::new(state.configuration.current().commands.clone()), Default::default(), &state);
        (temp, state, window, ui, fixture)
    }
    fn gesture_consent_count(fixture: &crate::system_search::fixture::Fixture) -> usize {
        fixture.effects.lock().unwrap().iter().filter(|effect| effect.as_str() == "consent").count()
    }
    #[test]
    fn launcher_user_gesture_show_requests_owned_consent_once() {
        let (_temp, mut state, mut window, ui, fixture) = gesture_consent_fixture();
        assert_eq!(gesture_consent_count(&fixture), 0);
        ui.action(Action::Show);
        process_inputs(&mut state, &mut window, &ui);
        assert!(window.session.visible);
        let until = Instant::now() + Duration::from_millis(250);
        while gesture_consent_count(&fixture) == 0 && Instant::now() < until { std::thread::sleep(Duration::from_millis(1)); }
        assert_eq!(gesture_consent_count(&fixture), 1);
        // The owner has not polled the completion yet. This is the first view
        // a physical shortcut can publish while optional tab consent is pending.
        window.publish(&state, &ui);
        let pending = ui.view();
        assert!(pending.execution_running && pending.background_tab_consent_only);
        assert!(pending.message.is_empty() && pending.query.is_empty());
        assert!(window.message.is_empty());
    }
    #[test]
    fn closed_safari_preserves_local_search_and_reports_explicit_tab_failure() {
        use crate::system_search::Scope;
        for (scope, automatic, prior_notice) in [
            (Scope::MainTabs, true, ""),
            (Scope::MainTabs, true, "Existing notice"),
            (Scope::MainTabs, false, ""),
            (Scope::Tabs, false, ""),
        ] {
            let (_temp, mut state, mut window, ui, fixture) = gesture_consent_fixture();
            fixture.apps.lock().unwrap().clear();
            if automatic {
                ui.action(Action::Show);
                process_inputs(&mut state, &mut window, &ui);
            } else {
                window.session.visible = true;
                window.system.enter(scope);
                system::consent(&state, &mut window, &ui, system::ConsentOrigin::Explicit).unwrap();
            }
            window.message = prior_notice.into();
            assert!(window.system.action_running());
            let deadline = Instant::now() + Duration::from_secs(3);
            while window.system.action_running() {
                assert!(Instant::now() < deadline, "owned consent did not complete");
                system::poll_native(&mut state, &mut window, &ui);
                std::thread::yield_now();
            }
            window.publish(&state, &ui);
            let view = ui.view();
            assert!(view.visible && !view.execution_running);
            let expected = if automatic { prior_notice } else { "Open Safari to search its tabs." };
            assert_eq!(view.message, expected);
            assert!(view.query.is_empty());
        }
    }
    #[test]
    fn launcher_non_gesture_and_management_routes_never_request_owned_consent() {
        for route in ["cli-show", "query", "management", "stale-show"] {
            let (_temp, mut state, mut window, ui, fixture) = gesture_consent_fixture();
            if route == "management" {
                let managed = Connection::new_management(state.events.clone(), true);
                managed.action(Action::Show);
                process_inputs(&mut state, &mut window, &managed);
                assert!(window.session.visible);
            } else if route == "stale-show" {
                window.visibility_intent = Some(Instant::now() + Duration::from_secs(1));
                ui.action(Action::Show);
                process_inputs(&mut state, &mut window, &ui);
                assert!(!window.session.visible);
            } else {
                window.show(Some("Owned"), Instant::now(), &ui).unwrap();
                if route == "query" {
                    ui.query("other");
                    process_inputs(&mut state, &mut window, &ui);
                    system::tick(&mut window, &state, &ui);
                }
                assert!(window.session.visible);
            }
            std::thread::sleep(Duration::from_millis(20));
            assert_eq!(gesture_consent_count(&fixture), 0, "{route}");
        }
    }
    #[test]
    fn launcher_user_gesture_resets_hidden_clipboard_query_editor_and_scope_before_consent() {
        let (_temp, mut state, mut window, ui, fixture) = gesture_consent_fixture();
        window.session.clipboard_mode = true;
        window.session.launcher_scope = Some(crate::session::LauncherScope::Snippets);
        window.session.set_query("Owned previous query");
        window.session.actions_open = true;
        window.utility.mode = Some("text-history".into());
        let command = state.configuration.current().commands[0].clone();
        window.editing.open(&state.configuration, &command, crate::actions::Mode::Alias);
        assert!(window.editing.token().is_some());
        ui.action(Action::Show);
        process_inputs(&mut state, &mut window, &ui);
        assert!(window.session.visible);
        assert!(!window.session.clipboard_mode);
        assert!(window.session.launcher_scope.is_none());
        assert!(window.utility.mode.is_none());
        assert!(window.editing.token().is_none());
        assert!(window.session.query.is_empty());
        assert!(!window.session.actions_open);
        let until = Instant::now() + Duration::from_millis(250);
        while gesture_consent_count(&fixture) == 0 && Instant::now() < until { std::thread::sleep(Duration::from_millis(1)); }
        assert_eq!(gesture_consent_count(&fixture), 1);
    }
    #[test]
    fn launcher_user_gesture_toggles_visible_commands_without_requesting_consent() {
        let (_temp, mut state, mut window, ui, fixture) = gesture_consent_fixture();
        window.session.visible = true;
        ui.action(Action::Show);
        process_inputs(&mut state, &mut window, &ui);
        assert!(!window.session.visible);
        std::thread::sleep(Duration::from_millis(20));
        assert_eq!(gesture_consent_count(&fixture), 0);
    }
    #[test]
    fn launcher_user_gesture_keeps_show_when_owned_consent_is_busy() {
        let (_temp, mut state, mut window, ui, fixture) = gesture_consent_fixture();
        system::consent(&state, &mut window, &ui, system::ConsentOrigin::Explicit).unwrap();
        let until = Instant::now() + Duration::from_secs(1);
        while gesture_consent_count(&fixture) == 0 && Instant::now() < until { std::thread::sleep(Duration::from_millis(1)); }
        assert_eq!(gesture_consent_count(&fixture), 1);
        ui.action(Action::Show);
        process_inputs(&mut state, &mut window, &ui);
        assert!(window.session.visible);
        assert!(window.message.is_empty());
        std::thread::sleep(Duration::from_millis(20));
        assert_eq!(gesture_consent_count(&fixture), 1);
    }
    #[test]
    fn newer_query_or_menu_restores_visibility_after_rejected_completion_effect() {
        for query in [false, true] {
            let (_temp, mut state, mut window, ui, _target) = setup();
            window.editing.cancel_all();
            window.session.visible = false;
            window.execution_effect = Some((ui.latest_intent(), true));
            if query {
                ui.query("safari");
            } else {
                ui.action(Action::ToggleActions);
            }
            assert!(!process_inputs(&mut state, &mut window, &ui));
            assert!(window.session.visible);
            assert!(window.execution_effect.is_none());
            if query {
                assert_eq!(window.session.query, "safari");
            } else {
                assert!(window.session.actions_open);
            }
        }
    }
    #[test]
    fn retired_result_actions_cannot_change_restored_or_replacement_intent() {
        for replacement in [false, true] {
            for name in [
                "close", "details", "choices", "up", "down", "select", "choose", "activate",
                "reload",
            ] {
                let (_temp, mut state, mut window, ui, _target) = setup();
                window.editing.cancel_all();
                let command: rustcast_core::Command = serde_json::from_value(json!({
                    "id":"fixture","title":"Fixture","kind":"script","target":"/usr/bin/true"
                }))
                .unwrap();
                window
                    .results
                    .present(
                        &command,
                        &state.configuration.file,
                        crate::script_result::Interpreted {
                            response: json!({"ok":true}),
                            choices: None,
                            detail: Some("Old report".into()),
                            envelope: true,
                        },
                        None,
                    )
                    .unwrap();
                // Model a request accepted while the old view still existed,
                // then retired/replaced on the owner before queue drainage.
                ui.publish(crate::connected::View {
                    script_result: window.results.surface(),
                    ..Default::default()
                });
                if replacement {
                    window
                        .results
                        .present(
                            &command,
                            &state.configuration.file,
                            crate::script_result::Interpreted {
                                response: json!({"ok":true}),
                                choices: None,
                                detail: Some("Current report".into()),
                                envelope: true,
                            },
                            None,
                        )
                        .unwrap();
                } else {
                    window.results.back(1);
                }
                let before = window.results.surface();
                window.message = "Current warning".into();
                window.input_intent = 54;
                ui.action(Action::Result {
                    token: 1,
                    name: name.into(),
                    id: Some("retired".into()),
                    epoch: window.epoch,
                });
                assert!(!process_inputs(&mut state, &mut window, &ui));
                assert_eq!(
                    window.results.surface(),
                    before,
                    "{name} replacement={replacement}"
                );
                assert_eq!(
                    window.message, "Current warning",
                    "{name} replacement={replacement}"
                );
                assert_eq!(window.input_intent, 54, "{name} replacement={replacement}");
                assert_eq!(state.execution.count(), 0);
            }
        }
    }
}
