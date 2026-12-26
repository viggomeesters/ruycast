//! Actions by their name, for the selected row or for a result.
use super::*;
use crate::utilities::TextChange;

/// The small editors an application gets instead of the full form.
pub(super) fn edit_scope(action: &str) -> Option<&'static str> {
    match action {
        "rename" => Some("name"),
        "auto-quit" => Some("autoQuit"),
        _ => None,
    }
}
pub(super) fn perform_named(
    state: &mut SharedState,
    window: &mut WindowRuntime,
    name: &str,
    ui: &Arc<crate::connected::Connection>,
    origin_menu: Option<u64>,
    dismissal: u64,
    deadline: Instant,
) -> Result<Option<String>, String> {
    if window.editing.token().is_some() {
        return Ok(None);
    }
    let command = window.session.selected().cloned();
    if name == "undo" { return clipboard::undo(state, window, ui, None, deadline).map(|()| None); }
    let (name, value) = crate::action_menu::split(name);
    if let Some(submenu) = crate::action_menu::Submenu::of(name) {
        menu::enter(state, window, submenu)?;
        return Ok(None);
    }
    if let Some(name) = name.strip_prefix("result.") {
        let token = window.results.token().ok_or("Action is unavailable.")?;
        if name == "close" {
            ui.cancel_result(token);
        }
        if let Err(error) = result_action(state, window, ui, token, name, None, dismissal) {
            window.results.fail(token, &error);
            return Err(error);
        }
        return Ok(None);
    }
    if name=="safari-access" && window.session.library.is_none(){system::consent(state,window,ui,system::ConsentOrigin::Explicit)?;return Ok(None);}
    if name=="refresh-system" && window.session.library.is_none() {
        state.system.service.refresh();window.system.refresh();window.message.clear();window.session.actions_open=false;return Ok(None);
    }
    // Settings and creation are left out of a selected row's menu, but the
    // Library's own add button and inline drafts still ask for them by name.
    let app_wide = name == "settings" || crate::action_menu::CREATE.contains(&name);
    let chosen = matches!(name, "open-with-app" | "always-open-with-app") && value.is_some();
    if !app_wide && !chosen && !menu::available(state, window).iter().any(|item| item.id == name) {
        return Err("Action is unavailable.".into());
    }
    window.session.actions_open = false;
    match name {
        "open" => {
            admit_native(state, window, ui, dismissal)?;
            Ok(None)
        }
        "open-with-app" => {
            menu::open_with(state, window, ui, dismissal, value.unwrap_or_default())?;
            Ok(None)
        }
        "favorite.add" | "favorite.remove" | "favorite.up" | "favorite.down" => {
            menu::favorite(state, window, ui, deadline, name.trim_start_matches("favorite."))?;
            Ok(None)
        }
        "always-open-with-app" => {
            menu::always_open_with(state, window, ui, deadline, value.unwrap_or_default())?;
            Ok(None)
        }
        "new-snippet" | "new-quicklink" | "new-script" => {
            if ui.latest_dismissal() != dismissal
                || origin_menu.is_some_and(|token| ui.menu_cancelled(token))
            {
                return Ok(None);
            }
            if Instant::now() >= deadline {
                return Err("Creation request expired. Try again.".into());
            }
            window.editing.create(
                &state.configuration,
                match name {
                    "new-snippet" => "snippet",
                    "new-script" => "script",
                    _ => "url",
                },
                None,
            )?;
            window.editing.bind_origin_menu(origin_menu);
            if name == "new-quicklink" {
                start_creation(state, window, ui, origin_menu, dismissal, deadline);
            }
            Ok(None)
        }
        "set-alias" | "set-hotkey" | "remove" | "force-quit" | "edit" | "rename" | "auto-quit" => {
            if let Some(command) = command {
                window.editing.open(
                    &state.configuration,
                    &command,
                    match name {
                        "set-alias" => crate::actions::Mode::Alias,
                        "set-hotkey" => crate::actions::Mode::Hotkey,
                        "edit" | "rename" | "auto-quit" => crate::actions::Mode::Edit,
                        "force-quit" => crate::actions::Mode::ForceQuit,
                        _ => crate::actions::Mode::Remove,
                    },
                );
                if let Some(scope) = edit_scope(name) {
                    window.editing.scope(scope);
                }
                if let Some(crate::system_search::Metadata::Process { process }) = window.system.snapshot.metadata.get(&command.id) {
                    window.editing.process(process.identity.pid);
                }
                window.editing.bind_origin_menu(origin_menu);
            }
            Ok(None)
        }
        "settings" => {
            if ui.is_management {
                ui.action(Action::Show);
            } else if let Some(peer) = ui.peer() {
                peer.action(Action::Show);
            } else {
                return Err("Settings window is unavailable.".into());
            }
            Ok(None)
        }
        name if name.starts_with("file.") => {
            let path = command.and_then(|c| crate::file_actions::path(&c, &state.configuration.paths.home)).ok_or("Select a file.")?;
            clipboard::file_action(state, window, ui, dismissal, name, path)?;
            Ok(None)
        }
        "copy-template" => {
            let command = command.ok_or("No command selected")?;
            if command.target.is_empty() {
                return Err("Nothing to copy.".into());
            }
            start_native_copy(state, window, ui, dismissal, command)?;
            Ok(None)
        }
        "copy-ruycast-link" => {
            let command = command.ok_or("No command selected")?;
            let link = rustcast_core::link::run(&command.id);
            start_native_copy_text(state, window, ui, dismissal, command, link)?;
            Ok(None)
        }
        "text-history" => {
            if window.session.library.is_some() {
                return Err("Open Paste Text from the launcher to type from history.".into());
            }
            utilities::show(state, window, ui, "text-history", Some(""), Instant::now())?;
            Ok(None)
        }
        "text.name" => {
            let row = command.ok_or("No text selected.")?.id;
            let name = window.utility.note(&row).and_then(|note| note.name.clone()).unwrap_or_default();
            window.editing.open_name(&state.configuration, &row, "Name Text", &name);
            window.editing.bind_origin_menu(origin_menu);
            Ok(None)
        }
        "text.mask" | "text.delete" => {
            let row = command.ok_or("No text selected.")?.id;
            let masked = window.utility.note(&row).is_some_and(|note| note.masked);
            let change = if name == "text.mask" { TextChange::Mask { row, masked: !masked } } else { TextChange::Delete { row } };
            utilities::change(state, window, ui, change, None)?;
            Ok(None)
        }
        "type-text" => {
            let command = command
                .as_ref()
                .and_then(crate::utilities::type_command)
                .ok_or("No text selected.")?;
            if ui.latest_dismissal() != dismissal || ui.stop_requested() {
                return Err("Request expired or was cancelled.".into());
            }
            let weak = Arc::downgrade(ui);
            if state.execution.any(|c| matches!(&c.destination,ExecutionDestination::Native{ui,..} if ui.ptr_eq(&weak))) {
                return Err("A command is already running in this window.".into());
            }
            window.native_source = "launcher";
            admit_native_command(state, window, ui, dismissal, command)?;
            Ok(None)
        }
        "set-text" => {
            if let Some(set) = crate::actions::set_text_command(&state.configuration).cloned() {
                if set.enabled == Some(false) {
                    return Err("Set Text is disabled. Enable it in Settings.".into());
                }
                admit_native_command(state, window, ui, dismissal, set)?;
                return Ok(None);
            }
            start_configuration_edit(state, window, ui, deadline, move |store, _, _, _| {
                let warning = crate::actions::add_set_text(store)?;
                Ok((warning, ConfigAfter::Named { name: "set-text".into(), origin: None }))
            })?;
            Ok(None)
        }
        "disable" | "enable" => {
            let command = command.ok_or("No command selected")?;
            let enabled = name == "enable";
            start_configuration_edit(state, window, ui, deadline, move |store, _, apps, _| {
                let receipt =
                    crate::actions::set_enabled_with_apps(store, &command, enabled, apps)?;
                Ok((receipt.warning, ConfigAfter::None))
            })?;
            Ok(None)
        }
        _ => Err("This action is not available for this item.".into()),
    }
}
pub(super) fn result_action(
    state: &mut SharedState,
    window: &mut WindowRuntime,
    ui: &Arc<Connection>,
    token: u64,
    name: &str,
    id: Option<&str>,
    dismissal: u64,
) -> Result<(), String> {
    if window.results.token() != Some(token) {
        return Ok(());
    }
    if !["up", "down", "select"].contains(&name) {
        window.session.actions_open = false;
    }
    if name == "close" {
        window.results.back(token);
        window.message.clear();
        return Ok(());
    }
    match name {
        "details" => {
            window.results.show_detail(token, true);
        }
        "choices" => {
            window.results.show_detail(token, false);
        }
        "up" | "down" => {
            window.results.move_selection(token, if name == "up" { -1 } else { 1 });
            window.session.selection_scroll_serial = window.session.selection_scroll_serial.wrapping_add(1);
        }
        "select" => {
            if let Some(id) = id {
                window.results.select(token, id);
            }
        }
        "reload" | "activate" | "choose" => {
            let chosen = if name == "choose" {
                window.results.selected_id(token).map(str::to_owned)
            } else {
                id.map(str::to_owned)
            };
            let id = chosen.as_deref();
            state.reload_watched()?;
            window.sync(state);
            let command = state
                .configuration
                .current()
                .commands
                .iter()
                .find(|c| Some(c.id.as_str()) == window.results.command_id(token))
                .cloned()
                .ok_or("Command changed. Reopen it before running.")?;
            if name != "reload" && id.is_none() {
                return Err("No choice selected.".into());
            }
            if let Some(id) = id {
                if !window.results.select(token, id) {
                    return Err("Selection changed. Try again.".into());
                }
            }
            let file = state.configuration.file.clone();
            let request = window.results.prepare(
                token,
                if name == "reload" { None } else { id },
                &command,
                &file,
            )?;
            let mut owner = std::mem::take(&mut window.results);
            let admitted = owner.admit(request, &command, &file, |prepared, values, origin| {
                begin_native_job(
                    state,
                    window,
                    ui,
                    dismissal,
                    command.clone(),
                    prepared.clone(),
                    values,
                    None,
                    Some(origin.clone()),
                )
            });
            window.results = owner;
            admitted?;
        }
        _ => return Err("This result action is unavailable.".into()),
    }
    Ok(())
}
