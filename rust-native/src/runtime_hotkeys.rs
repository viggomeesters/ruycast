//! Hotkeys of commands and of the launcher.
use super::*;

pub(super) fn handle_hotkey(
    state: &mut SharedState,
    window: &mut WindowRuntime,
    ui: &Arc<Connection>,
    event: crate::hotkeys::RoutedPress,
) {
    let queued = event.received.elapsed();
    let _performance = crate::performance_trace::shared()
        .scope(crate::performance_trace::Stage::HotkeyHandler);
    let Some(keyboard) = state.keyboard.clone() else {
        return;
    };
    if ui.stop_requested()
        || !keyboard.running()
        || keyboard.paused()
        || event
            .hook_epoch
            .is_some_and(|epoch| epoch != keyboard.hook_epoch() || !keyboard.hooks_available())
        || keyboard.recording()
        || event.recording_epoch != keyboard.recording_epoch()
        || event.ui_epoch != ui.latest_epoch()
        || event.ui_intent != ui.routing_revision()
        || event.ui_dismissal != ui.latest_dismissal()
        || event.received.elapsed() > Duration::from_secs(5)
    {
        keyboard.note_dropped();
        return;
    }
    let press = &event.press;
    if press.generation == 0
        || press.generation != state.configuration.keyboard_generation()
        || press.generation != keyboard.accepted_generation()
    {
        // Registry routes can switch inside commit before Carbon returns and
        // before the main-thread ACK reaches either client or state owner.
        // Retain one event while a writer is active; final generation checks
        // still run after adoption, so obsolete routes cannot execute.
        if state.config_busy() {
            if state.deferred_hotkey.replace(event).is_some() {
                keyboard.note_dropped();
            }
        } else {
            keyboard.note_dropped();
        }
        return;
    }
    let key = if press.action == "@launcher" {
        Some(&state.configuration.current().launcher_hotkey)
    } else if press.action == "@clipboard" {
        Some(&state.configuration.current().clipboard_hotkey)
    } else {
        state
            .configuration
            .current()
            .commands
            .iter()
            .find(|c| c.id == press.action && c.enabled != Some(false))
            .and_then(|c| c.hotkey.as_ref())
    };
    if key.and_then(|k| rustcast_core::shortcut(k).ok()).as_ref() != Some(&press.canonical) {
        keyboard.note_dropped();
        return;
    }
    if press.action == "@launcher" {
        crate::performance_trace::shared()
            .record(crate::performance_trace::Stage::HotkeyQueue, queued);
        window.input_intent = ui.global_action();
        window.dismissal = ui.latest_dismissal();
        if window.session.visible && window.results.token().is_none()
            && !window.session.clipboard_mode && window.session.launcher_scope.is_none()
            && window.utility.mode.is_none() && window.session.library.is_none()
            && window.system.scope == crate::system_search::Scope::MainTabs
        {
            window.retire_creation();
            window.field_preparation.cancel();
            window.field_request = None;
            window.editing.cancel_all();
            window.session.actions_open = false;
            window.session.visible = false;
            window.visibility_intent = Some(event.received);
            ui.cancel_open_hide();
        } else if let Err(error) = window.show(Some(""), event.received, ui) {
            window.message = error;
        } else if !ui.is_management {
            system::consent_on_open(state, window, ui);
        }
        return;
    }
    if press.action == "@clipboard" {
        window.input_intent = ui.global_action();
        window.dismissal = ui.latest_dismissal();
        // Under the command that opens the same history, so it is not "never used".
        let command = state.configuration.current().commands.iter().find(|c| rustcast_core::builtins::runs(c, rustcast_core::builtins::Run::Open(rustcast_core::builtins::View::Clipboard))).map(|c| c.id.clone());
        let span = command.and_then(|id| crate::analytics::Span::new(state.analytics.client(), &id, "hotkey"));
        let shown = show_clipboard(state, window, ui, event.received);
        if let Some(span) = span { span.finish(shown.is_ok(), "unavailable"); }
        if let Err(error) = shown { window.message = error; }
        return;
    }
    if state.config_busy() || state.config_dirty {
        if state.deferred_hotkey.replace(event).is_some() {
            keyboard.note_dropped();
        }
        return;
    }
    if state.reload_watched().is_err() {
        if state.config_busy() {
            state.deferred_hotkey = Some(event);
        } else {
            keyboard.note_dropped();
        }
        return;
    }
    // Revalidation may have adopted a new generation. Never resolve this ID as
    // an alias or substitute whatever happens to be the selected result row.
    if press.generation != state.configuration.keyboard_generation() {
        keyboard.note_dropped();
        return;
    }
    let Some(command) = state
        .configuration
        .current()
        .commands
        .iter()
        .find(|c| c.id == press.action && c.enabled != Some(false))
        .cloned()
    else {
        keyboard.note_dropped();
        return;
    };
    admit_hotkey_command(state, window, ui, command);
}
pub(super) fn admit_hotkey_command(
    state: &mut SharedState,
    window: &mut WindowRuntime,
    ui: &Arc<Connection>,
    command: rustcast_core::Command,
) {
    if state.execution.any(|c|matches!(&c.destination,ExecutionDestination::Native{ui:owner,..} if owner.ptr_eq(&Arc::downgrade(ui)))) {
        window.notify("A command is already running in this window.".into(),false);return;
    }
    if command.kind == "window" && window.system.action_running() {
        // Neither a queued nor a rejected press may touch the running action.
        if window.system.queue_window(command) {
            return;
        }
        window.notify("A system action is already running.".into(), false);
        return;
    }
    window.input_intent = ui.global_action();
    window.dismissal = ui.latest_dismissal();
    window.retire_creation();
    window.editing.cancel_all();
    window.field_preparation.cancel();
    window.field_request = None;
    if let Some(token) = window.results.token() {
        ui.cancel_result(token);
    }
    window.results.clear();
    window.session.actions_open = false;
    window.native_source = "hotkey";
    if let Err(error) = admit_native_command(state, window, ui, ui.latest_dismissal(), command) {
        window.message = error.clone();
        window.notify(error, false);
    }
}
