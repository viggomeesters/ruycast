//! What the Settings window sends: pages, settings, the dashboard and edits in
//! a row.
use super::*;
use crate::connected::Input;

/// A setting that was changed in the Settings window.
pub(super) fn change_setting(state: &mut SharedState, window: &mut WindowRuntime, ui: &Arc<Connection>, input: &Input) {
    let Action::Setting {revision,navigation_revision,operation} = &input.action else { return };
    let valid=ui.is_management && window.session.visible && window.editing.token().is_none()
        && window.session.library.as_ref().is_some_and(|n|["general","advanced","clipboard","welcome"].contains(&n.tab.as_str()))
        && *revision==state.configuration.revision && *navigation_revision==window.session.navigation_revision && input.epoch==window.epoch
        && input.dismissal==ui.latest_dismissal() && Instant::now()<input.deadline;
    if valid {
        use crate::settings_surface::Operation;
        let operation=operation.clone();
        let result=match operation {
            Operation::ClipboardPause(paused)=>{
                if window.session.library.as_ref().is_some_and(|n|n.tab=="clipboard") {
                    match state.clipboard.as_mut() {
                        Some(store)=>store.pause(paused,||!ui.stop_requested()&&ui.latest_epoch()==input.epoch&&ui.latest_dismissal()==input.dismissal&&Instant::now()<input.deadline).map(|receipt|{window.message=receipt.warning.unwrap_or_default();window.stamp=None;}),
                        None=>Err("Clipboard history is unavailable.".into()),
                    }
                }else{Err("Clipboard settings are unavailable.".into())}
            },
            Operation::Set{key,value:serde_json::Value::String(value)} if ["launcherHotkey","clipboardHotkey"].contains(&key.as_str())=>start_hotkey(state,window,ui,input.deadline,key,value,None),
            Operation::Set{key,value}=>start_configuration_edit(state,window,ui,input.deadline,move |store,_,_,_|Ok((crate::settings_surface::update(store,&key,value)?,ConfigAfter::None))),
            Operation::Take(offer)=>start_hotkey(state,window,ui,input.deadline,offer.key,offer.conflict.key.clone(),Some(offer.conflict)),
            Operation::Reload=>start_configuration_edit(state,window,ui,input.deadline,move |store,_,_,_|{store.reload()?;Ok((store.problem(),ConfigAfter::None))}),
            Operation::Directory(directory)=>start_configuration_edit(state,window,ui,input.deadline,move |store,_,_,_|Ok((store.relocate(&directory)?.warning,ConfigAfter::None))),
            Operation::FailureDays(days)=>state.activity.set_failure_days(days).map(|()|{window.message.clear();window.stamp=None;}),
            Operation::Feedback(message)=>{window.message=message;Ok(())}
            Operation::Guide(step)=>welcome::step(state,window,step),
        };
        if let Err(error)=result{window.message=error;}
    }
}
/// A new hotkey for the launcher or the clipboard history.
fn start_hotkey(state: &mut SharedState, window: &mut WindowRuntime, ui: &Arc<Connection>, deadline: Instant, key: String, value: String, accepted: Option<crate::hotkey_conflict::Conflict>) -> Result<(), String> {
    start_configuration_edit(state, window, ui, deadline, move |store, _, _, _| {
        Ok(match crate::settings_surface::set_hotkey(store, &key, &value, accepted.as_ref())? {
            Ok(warning) => (warning, ConfigAfter::None),
            Err(conflict) => (Some(conflict.text.clone()), ConfigAfter::Offer(crate::settings_surface::Offer { key, conflict })),
        })
    })
}
/// A choice in the dashboard.
pub(super) fn use_dashboard(state: &mut SharedState, window: &mut WindowRuntime, ui: &Arc<Connection>, input: &Input) {
    let Action::Dashboard { token, operation } = &input.action else { return };
    let valid = ui.is_management && window.session.visible
        && window.session.library.as_ref().is_some_and(|n|n.tab=="dashboard")
        && *token == window.dashboard.token() && input.epoch==window.epoch
        && input.dismissal==ui.latest_dismissal() && Instant::now()<input.deadline;
    use crate::analytics_dashboard::Operation;
    if let (true, Operation::OpenLauncher, Some(peer)) = (valid, operation, ui.peer()) {
        peer.action(Action::Open);
    } else if let (true, Operation::Shortcut { .. } | Operation::ShowUnused) = (valid, operation) {
        let shortcut = if let Operation::Shortcut { id } = operation { Some(id.as_str()) } else { None };
        if let Err(error) = window.follow_suggestion(state, ui, shortcut) { window.dashboard.fail(error); }
    } else if valid {
        let result=window.dashboard.operation(&state.analytics.client(),operation,state.diagnostics.busy());
        let result=result.and_then(|()|if let Operation::Export(path)=operation {
            state.diagnostics.begin(&state.analytics.client(),path.clone(),*token,input.dismissal,state.events.clone())
        } else {Ok(())});
        if let Err(error)=result { window.dashboard.fail(error); }
    }
}
/// Another page, filter or group in Settings.
pub(super) fn navigate(state: &mut SharedState, window: &mut WindowRuntime, ui: &Arc<Connection>, input: &Input, inline_ack: bool) {
    let Action::Library {
    kind,
    value,
    catalog_revision,
    previous,
} = &input.action else { return };
    let valid = window.session.library.is_some()
        && window.session.visible
        && input.dismissal == ui.latest_dismissal()
        && Instant::now() < input.deadline
        && (kind != "group"
            || (*catalog_revision == window.session.results_revision()
                && input.epoch == window.epoch
                && (window.editing.token().is_none() || previous.is_some())));
    if !valid {
        if inline_ack {
            window.editing.fail("Selection changed. Try again.".into());
        }
        return;
    }
    if kind=="tab" && window.session.library.as_ref().is_some_and(|n|n.tab!=*value) {
        window.dashboard.retire();
        welcome::turning(state, window, value);
    }
    if previous.is_some() {
        let previous = previous.clone();
        let kind = kind.clone();
        let value = value.clone();
        if let Err(error) = start_configuration_edit(
            state,
            window,
            ui,
            input.deadline,
            move |store, editing, _, _| {
                let warning = editing.commit_inline(store, previous)?;
                Ok((warning, ConfigAfter::Navigate { kind, value }))
            },
        ) {
            window.editing.fail(error.clone());
            window.message = error;
        }
    } else {
        window.editing.cancel_all();
        window.session.actions_open = false;
        match window.navigate_library(state, kind, value) {
            Ok(()) => ui.adopt_query(&window.session.query, window.epoch),
            Err(error) => window.message = error,
        }
    }
}
/// Creates something after the open inline edit was saved.
pub(super) fn create_after_inline(state: &mut SharedState, window: &mut WindowRuntime, ui: &Arc<Connection>, input: Input, inline_ack: bool) {
    let Action::InlineGlobal { name, previous } = input.action else { return };
    if !ui.is_management
        || !crate::action_menu::CREATE.contains(&name.as_str())
        || window.editing.cancelled(ui)
        || input.dismissal != ui.latest_dismissal()
    {
        if inline_ack {
            window
                .editing
                .fail("This action is unavailable. Try again.".into());
        }
        return;
    }
    let origin = previous.as_ref().map(|p| p.token);
    if let Err(error) = start_configuration_edit(
        state,
        window,
        ui,
        input.deadline,
        move |store, editing, _, _| {
            let warning = editing.commit_inline(store, previous)?;
            Ok((warning, ConfigAfter::Named { name, origin }))
        },
    ) {
        window.editing.fail(error.clone());
        window.message = error;
    }
}
/// Edits an alias or hotkey in its row, after the previous one was saved.
pub(super) fn begin_inline(state: &mut SharedState, window: &mut WindowRuntime, ui: &Arc<Connection>, input: Input, inline_ack: bool) {
    let Action::BeginInline {
    target,
    mode,
    previous,
} = input.action else { return };
    if !ui.is_management
        || input.dismissal != ui.latest_dismissal()
        || target.epoch != window.epoch
        || target.catalog_revision != window.session.results_revision()
        || previous
            .as_ref()
            .is_some_and(|p| ui.editor_cancelled(p.token))
    {
        if inline_ack {
            window.editing.fail("Selection changed. Try again.".into());
        }
        return;
    }
    let command = window.session.rows().find(|c| c.id == target.id).cloned();
    if let Some(command) = command {
        if let Err(error) = start_configuration_edit(
            state,
            window,
            ui,
            input.deadline,
            move |store, editing, _, live| {
                let outcome = editing.transition_inline(
                    store,
                    &command,
                    mode,
                    previous,
                    || live(),
                )?;
                if let Some(error) = outcome.error {
                    // The previous inline save may already be published.
                    editing.fail(error.clone());
                    return Ok((
                        Some(
                            [outcome.warning.unwrap_or_default(), error]
                                .into_iter()
                                .filter(|s| !s.is_empty())
                                .collect::<Vec<_>>()
                                .join("\n"),
                        ),
                        ConfigAfter::None,
                    ));
                }
                Ok((
                    outcome.warning,
                    if outcome.opened {
                        ConfigAfter::Select(command.id)
                    } else {
                        ConfigAfter::None
                    },
                ))
            },
        ) {
            window.editing.fail(error.clone());
            window.message = error;
        }
    } else if inline_ack {
        window.editing.fail("Command changed. Try again.".into());
    }
}
/// Turns a command on or off in its row.
pub(super) fn set_enabled(state: &mut SharedState, window: &mut WindowRuntime, ui: &Arc<Connection>, input: Input, inline_ack: bool) {
    let Action::SetEnabled {
    target,
    expected,
    enabled,
    previous,
} = input.action else { return };
    if !ui.is_management
        || window.session.actions_open
        || previous
            .as_ref()
            .is_some_and(|p| ui.editor_cancelled(p.token))
        || input.dismissal != ui.latest_dismissal()
        || target.epoch != window.epoch
        || target.catalog_revision != window.session.results_revision()
    {
        if inline_ack {
            window.editing.fail("Selection changed. Try again.".into());
        }
        return;
    }
    let command = window.session.rows().find(|c| c.id == target.id).cloned();
    if let Some(command) = command.filter(|c| (c.enabled != Some(false)) == expected) {
        if let Err(error) = start_configuration_edit(
            state,
            window,
            ui,
            input.deadline,
            move |store, editing, apps, live| {
                let first = editing.commit_inline(store, previous)?;
                if !live() {
                    return Ok((first, ConfigAfter::None));
                }
                let receipt = crate::actions::set_enabled_with_apps(
                    store, &command, enabled, apps,
                )
                .map_err(|error| {
                    [first.clone().unwrap_or_default(), error]
                        .into_iter()
                        .filter(|s| !s.is_empty())
                        .collect::<Vec<_>>()
                        .join("\n")
                })?;
                let warning = [
                    first.unwrap_or_default(),
                    receipt.warning.unwrap_or_default(),
                ]
                .into_iter()
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join("\n");
                Ok(((!warning.is_empty()).then_some(warning), ConfigAfter::None))
            },
        ) {
            window.editing.fail(error.clone());
            window.message = error;
        }
    }
}
#[cfg(test)]
mod tests {
    use super::inline_tests::*;
    use super::*;
    #[test]
    fn obsolete_inline_target_acknowledges_and_retains_typed_draft() {
        let (_temp, mut shared, mut w, ui, mut target) = setup();
        let token = w.editing.token().unwrap();
        target.catalog_revision = target.catalog_revision.wrapping_sub(1);
        let (_, attempt) = ui
            .begin_inline(
                target,
                crate::actions::Mode::Alias,
                Some((token, Some("retained".into()), None)),
            )
            .unwrap();
        let before = std::fs::read(&shared.configuration.file).unwrap();
        assert!(!process_inputs(&mut shared, &mut w, &ui));
        let d = w.editing.view().unwrap();
        assert_eq!(d.attempt, attempt);
        assert_eq!(d.aliases, "retained");
        assert!(!d.error.is_empty());
        assert_eq!(std::fs::read(&shared.configuration.file).unwrap(), before);
    }
    #[test]
    fn expired_inline_transition_acknowledges_without_losing_draft() {
        let (_temp, mut shared, mut w, ui, target) = setup();
        let token = w.editing.token().unwrap();
        let (_, attempt) = ui
            .begin_inline(
                target,
                crate::actions::Mode::Alias,
                Some((token, Some("retained".into()), None)),
            )
            .unwrap();
        ui.expire_test_transition();
        let before = std::fs::read(&shared.configuration.file).unwrap();
        process_inputs(&mut shared, &mut w, &ui);
        let d = w.editing.view().unwrap();
        assert_eq!(d.attempt, attempt);
        assert_eq!(d.aliases, "retained");
        assert!(d.error.contains("expired"));
        assert_eq!(std::fs::read(&shared.configuration.file).unwrap(), before);
    }
}
