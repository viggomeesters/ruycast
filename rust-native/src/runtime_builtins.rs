//! Native and CLI builtin composition over the existing owner/effect lanes.
use super::*;
use rustcast_core::builtins::{self, Effect, Need, Run, View};

fn run(command: &rustcast_core::Command) -> Option<Run> {
    builtins::of(command).map(|builtin| builtin.run)
}
/// Runs here. The Dashboard, the utilities and the layouts have owners of their own.
pub(crate) fn known(command: &rustcast_core::Command) -> bool {
    match run(command) {
        Some(Run::Open(_) | Run::Search(_) | Run::Settings | Run::Welcome | Run::Monitor | Run::Effect(_) | Run::SaveArrangement) => true,
        Some(Run::Dashboard | Run::Utility(_) | Run::Layout) | None => false,
    }
}
/// Settings as it was, or on one of its pages.
pub(crate) fn show_settings(ui: &Connection, page: Option<&str>) -> Result<(), String> {
    let peer = ui.peer().ok_or("Settings window is unavailable.")?;
    peer.action(page.map_or(Action::Show, |page| Action::Page(page.into())));
    Ok(())
}
fn navigate(state: &SharedState, w: &mut WindowRuntime, ui: &Arc<Connection>, view: View) -> Result<(), String> {
    match view {
        View::Clipboard => show_clipboard(state, w, ui, Instant::now()),
        View::Snippets => show_launcher_scope(w, ui, "snippets", None, Instant::now()),
        View::Quicklinks => show_launcher_scope(w, ui, "quicklinks", None, Instant::now()),
        View::CreateSnippet | View::CreateQuicklink => {
            if !w.session.visible { w.show(Some(""), Instant::now(), ui)?; }
            w.session.actions_open = false;
            w.message.clear();
            w.retire_creation();
            w.editing.cancel_all();
            w.editing.create(&state.configuration, if view == View::CreateSnippet { "snippet" } else { "url" }, None)?;
            if view == View::CreateQuicklink {
                start_creation(state, w, ui, None, ui.latest_dismissal(), Instant::now() + Duration::from_secs(5));
            }
            w.stamp = None;
            Ok(())
        }
    }
}
fn command(state: &SharedState, query: &str) -> Option<rustcast_core::Command> {
    let key = command_key(query);
    crate::management_commands::catalog(&state.configuration.current().commands)
        .into_iter().find(|c| name_matches(c, &key))
}
fn prepare(
    state: &SharedState,
    c: &rustcast_core::Command,
) -> Result<rustcast_core::Command, String> {
    let resolved = command(state, &c.id)
        .filter(|candidate| execution_identity(c, candidate))
        .ok_or("Selection changed. Try again.")?;
    if resolved.enabled == Some(false) {
        return Err("Command is disabled.".into());
    }
    Ok(resolved)
}
fn effect(
    state: &SharedState,
    effect: Effect,
    ticket: Ticket,
) -> Result<Pending<()>, String> {
    let root = state.configuration.paths.root.clone();
    let file = state.configuration.file.clone();
    let services = state.services.as_ref().map(|s| s.system.clone());
    #[cfg(any(test, feature = "test-tools"))]
    let fixture = state.system.fixture.is_some();
    #[cfg(not(any(test, feature = "test-tools")))]
    let fixture = false;
    state
        .system
        .service
        .effect(ticket, wake(state), move |ticket| {
            let value = match effect {
                Effect::ReloadConfiguration => return crate::builtin_effects::reload(&root, &ticket),
                Effect::Restart => return crate::builtin_effects::restart(&root, &ticket, fixture),
                Effect::LockScreen if !fixture && crate::system_actions::legacy_lock(&ticket)? => return Ok(()),
                Effect::LockScreen => crate::system_actions::Effect::Lock,
                Effect::OpenConfiguration => crate::system_actions::Effect::Configuration(file),
                Effect::Webcam => crate::system_actions::Effect::Webcam,
            };
            services
                .ok_or("Native system service unavailable.")?
                .effect(value, &ticket)
        })
}
pub(crate) fn native(
    state: &mut SharedState,
    w: &mut WindowRuntime,
    ui: &Arc<Connection>,
    c: &rustcast_core::Command,
    values: &Value,
    input_token: Option<u64>,
) -> Result<(), String> {
    let command = prepare(state, c)?;
    crate::builtin_effects::validate(&command, values)?;
    if w.system.action.is_some() {
        return Err("A system action is already running.".into());
    }
    let run = run(&command).ok_or("Selection changed. Try again.")?;
    if let Run::Open(view) = run {
        let record = record_new(state, &command, w.native_source, values);
        if let Some(token) = input_token { w.editing.cancel(token); }
        let result = navigate(state, w, ui, view);
        account_later(state, w, record, result.clone(), |w, accounting| {
            if let Err(error) = accounting {
                w.message = format!("Action completed, but usage could not be saved: {error}");
                w.stamp = None;
            }
        });
        learn(state, w, &command.id, result.is_ok());
        return result;
    }
    if run == Run::Monitor {
        if let Some(token) = input_token {
            w.editing.cancel(token);
        }
        let result = open_monitor(state, w, &command);
        learn(state, w, &command.id, result.is_ok());
        return result;
    }
    if matches!(run, Run::Settings | Run::Welcome | Run::Search(_)) {
        let record = record_new(state, &command, w.native_source, values);
        let result = (|| -> Result<(), String> {
            if let Some(token) = input_token {
                w.editing.cancel(token);
            }
            if let Run::Search(search) = run {
                w.show(Some(""), Instant::now(), ui)?;
                w.system.enter(Scope::of(search));
                if builtins::of(&command).is_some_and(|builtin| builtin.needs(Need::Safari)) {
                    consent(state, w, ui, ConsentOrigin::Explicit)?;
                }
            } else {
                show_settings(ui, (run == Run::Welcome).then_some("welcome"))?;
                w.session.visible = false;
            }
            Ok(())
        })();
        account_later(state, w, record, result.clone(), |_, _| {});
        learn(state, w, &command.id, result.is_ok());
        return result;
    }
    let background = match run {
        Run::Effect(effect) => Some(effect),
        Run::SaveArrangement => None,
        Run::Open(_) | Run::Search(_) | Run::Settings | Run::Welcome | Run::Monitor | Run::Dashboard | Run::Utility(_) | Run::Layout => return Err("This command runs somewhere else.".into()),
    };
    let captured = background.is_none().then(|| (values["input"].as_str().unwrap_or("").to_owned(), Captured::default()));
    let epoch = ui.latest_epoch();
    let intent = ui.latest_intent();
    let dismissal = ui.latest_dismissal();
    let revision = state.configuration.revision;
    let allow_revision = run == Run::Effect(Effect::ReloadConfiguration);
    let config = state.system.pin(revision);
    let scope_live = w.system.scope_live.clone();
    let ticket_scope_live = scope_live.clone();
    let weak = Arc::downgrade(ui);
    let ticket = Ticket {
        deadline: Instant::now() + Duration::from_secs(5),
        live: Arc::new(move || {
            ticket_scope_live.load(Ordering::Acquire)
                && (allow_revision || config.load(Ordering::Acquire) == revision)
                && weak.upgrade().is_some_and(|ui| {
                    !ui.stop_requested()
                        && ui.latest_epoch() == epoch
                        && ui.latest_intent() == intent
                        && ui.latest_dismissal() == dismissal
                        && input_token.is_none_or(|token| !ui.editor_cancelled(token))
                })
        }),
    };
    let record = record_start(state, &command, w.native_source, values);
    let started = match (background, &captured) {
        (None, Some((_, windows))) => {
            let foreground = state.services.as_ref().map(|s| s.system.clone());
            state.system.service.capture(windows.clone(), foreground, ticket, wake(state))
        }
        (Some(value), _) => effect(state, value, ticket),
        (None, None) => Err("Unknown builtin effect.".into()),
    };
    let pending = match started {
        Ok(p) => p,
        Err(e) => {
            let _ = record_finish(state, record, &mut json!({"ok":false,"error":e}), true);
            return Err(e);
        }
    };
    w.system.action = Some(ActionJob {
        scope_live,
        pending: ActionPending::Action(pending),
        epoch,
        intent,
        dismissal,
        revision,
        consent: None,
            consent_selection_revision: 0,
        record: Some(record),
        hide_key: None,
        hidden: Arc::new(AtomicBool::new(false)),
        superseded: false,
        captured,
        process_notice: None,
        allow_revision,
        keep_palette: allow_revision,
        input_token,
    });
    w.session.actions_open = false;
    w.message.clear();
    w.stamp = None;
    Ok(())
}
pub(crate) fn cli(
    state: &mut SharedState,
    w: &mut WindowRuntime,
    ui: Option<&Arc<Connection>>,
    request: crate::control::Envelope,
) -> Result<(), crate::control::Envelope> {
    let Some(command) = command(state, request.value["id"].as_str().unwrap_or(""))
        .filter(known)
    else {
        return Err(request);
    };
    if command.enabled == Some(false) {
        let _ = request.respond(json!({"ok":false,"error":"Command is disabled."}));
        return Ok(());
    }
    if request.value["dryRun"] == true {
        let _ = request.respond(json!({"ok":true,"result":command,"dryRun":true}));
        return Ok(());
    }
    let values = request
        .value
        .get("values")
        .cloned()
        .unwrap_or_else(|| json!({}));
    if let Err(error) = crate::builtin_effects::validate(&command, &values) {
        let _ = request.respond(json!({"ok":false,"error":error}));
        return Ok(());
    }
    let run = run(&command);
    if run == Some(Run::SaveArrangement) {
        let _ = request.respond(json!({"ok":false,"error":"Save an arrangement from the launcher."}));
        return Ok(());
    }
    if let Some(Run::Effect(value)) = run {
        if ui.is_none() && builtins::of(&command).is_some_and(|builtin| builtin.needs(Need::Interface)) {
            let title = builtins::find(Run::Effect(value)).title;
            let _ = request.respond(json!({"ok":false,"error":format!("{title} requires the app interface.")}));
            return Ok(());
        }
        if state.system.cli.len() >= 8 {
            let _ =
                request.respond(json!({"ok":false,"error":"System action is busy. Try again."}));
            return Ok(());
        }
        let revision = state.configuration.revision;
        let config = state.system.pin(revision);
        let context = request.context.clone();
        let allow_revision = value == Effect::ReloadConfiguration;
        let ticket = Ticket {
            deadline: context
                .deadline()
                .min(Instant::now() + Duration::from_secs(5)),
            live: Arc::new(move || {
                context.is_live() && (allow_revision || config.load(Ordering::Acquire) == revision)
            }),
        };
        let outcome = match value {
            Effect::ReloadConfiguration => "reloaded",
            Effect::Restart => "restarting",
            Effect::OpenConfiguration | Effect::Webcam => "opened",
            Effect::LockScreen => "dispatched",
        };
        let record = record_start(state, &command, "cli", &values);
        match effect(state, value, ticket) {
            Ok(pending) => state.system.cli.push(Cli {
                request,
                pending: CliPending::Builtin(pending, outcome),
                scope: Scope::MainTabs,
                revision,
                record: Some(record),
            }),
            Err(error) => {
                let mut response=json!({"ok":false,"error":error});
                let _ = record_finish(state, record, &mut response, true);
                let _ = request.respond(response);
            }
        }
        return Ok(());
    }
    let mut record = record_new(state, &command, "cli", &values);
    let result = (|| -> Result<(), String> {
        let ui = ui.ok_or_else(|| {
            if run == Some(Run::Monitor) {
                "The monitor window is unavailable in headless mode. Use ruycast monitor for data."
            } else {
                "The palette is unavailable in headless mode."
            }
        })?;
        match run {
            Some(Run::Open(view)) => navigate(state, w, ui, view)?,
            Some(Run::Monitor) => {
                state.system.monitor.open()?;
                w.session.visible = false;
            }
            Some(Run::Settings | Run::Welcome) => {
                show_settings(ui, (run == Some(Run::Welcome)).then_some("welcome"))?;
                w.session.visible = false;
            }
            Some(Run::Search(search)) => {
                w.show(Some(""), Instant::now(), ui)?;
                w.system.enter(Scope::of(search));
            }
            Some(Run::Effect(_) | Run::SaveArrangement | Run::Dashboard | Run::Utility(_) | Run::Layout) | None => {
                return Err("This command runs somewhere else.".into());
            }
        }
        Ok(())
    })();
    record_done(state, &mut record, result.is_ok());
    w.after_publish(move |state, _| {
        record_started(state, &record);
        let mut response = outcome(&result);
        let accounting = record_finish(state, record, &mut response, true);
        let _ = request.respond(match (result, accounting) {
            (Err(_), _) => response,
            (Ok(()), Ok(())) => json!({"ok":true,"result":{"state":"opened"}}),
            (Ok(()), Err(error)) => json!({"ok":false,"error":format!("Action completed, but usage could not be saved: {error}"),"actionCompleted":true}),
        });
    });
    Ok(())
}
fn outcome(result: &Result<(), String>) -> Value {
    match result {
        Ok(()) => json!({"ok":true}),
        Err(error) => json!({"ok":false,"error":error}),
    }
}
/// Writes the log and the usage of what just opened, once it is on its way to
/// the screen: every write waits for the disk, together tens of milliseconds.
fn account_later(state: &mut SharedState, w: &mut WindowRuntime, mut record: ActionRecord, result: Result<(), String>, then: impl FnOnce(&mut WindowRuntime, Result<(), String>) + 'static) {
    record_done(state, &mut record, result.is_ok());
    w.after_publish(move |state, w| {
        record_started(state, &record);
        let accounting = record_finish(state, record, &mut outcome(&result), true);
        then(w, accounting);
    });
}
