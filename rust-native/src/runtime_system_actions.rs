//! Actions of macOS that take a moment: a window, a tab, a process or a
//! permission, with the notice and the log of how they ended.
use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::runtime) enum ConsentOrigin {
    LauncherOpen,
    Explicit,
}
pub(super) type Captured = Arc<Mutex<Vec<rustcast_core::ArrangedWindow>>>;
pub(super) struct ActionJob {
    pub(super) allow_revision:bool,
    pub(super) keep_palette:bool,
    /// A window hotkey was pressed during an arrangement.
    pub(super) superseded: bool,
    /// Name and windows of an arrangement that is being saved.
    pub(super) captured: Option<(String, Captured)>,
    /// Notice for an ended process; the list refreshes instead of closing.
    pub(super) process_notice:Option<String>,
    pub(super) pending: ActionPending,
    pub(super) scope_live: Arc<AtomicBool>,
    pub(super) epoch: u64,
    pub(super) intent: u64,
    pub(super) dismissal: u64,
    pub(super) revision: u64,
    pub(super) consent: Option<ConsentOrigin>,
    pub(super) consent_selection_revision:u64,
    pub(super) record: Option<ActionRecord>,
    pub(super) hide_key: Option<crate::connected::HideKey>,
    pub(super) hidden: Arc<AtomicBool>,
    pub(super) input_token: Option<u64>,
}
pub(super) enum ActionPending { Action(Pending<()>), Layout(Pending<rustcast_core::Frame>), Arrange(Pending<()>) }
impl ActionPending { fn poll(&self)->Option<Result<(),String>>{match self{Self::Action(p)|Self::Arrange(p)=>p.poll(),Self::Layout(p)=>p.poll().map(|r|r.map(|_|()))}} pub(super) fn deadline(&self)->Instant{match self{Self::Action(p)|Self::Arrange(p)=>p.deadline,Self::Layout(p)=>p.deadline}} }
pub(super) struct ActionRecord {
    pub(super) trace: String,
    pub(super) id: String,
    pub(super) logged_id: String,
    /// See `ExecutionContext::outside`.
    pub(super) outside: bool,
    pub(super) started: Instant,
    /// How long it took, when it is written later.
    pub(super) took: Option<Duration>,
    pub(super) shortcut: bool,
    pub(super) source: &'static str,
    pub(super) span: Option<crate::analytics::Span>,
    pub(super) secrets: Vec<String>,
}
// Only report a single cause when exactly one observed authority changed.
// A revoked authority does not establish whether a native effect occurred.
pub(super) fn interruption_reason(flags: &[(&'static str, bool)]) -> &'static str {
    let mut reasons = flags.iter().filter(|(_, changed)| *changed).map(|(name, _)| *name);
    match (reasons.next(), reasons.next()) {
        (Some(reason), None) => reason,
        (Some(_), Some(_)) => "multiple",
        _ => "unknown",
    }
}
pub(super) fn pending_action_response(done: Option<&Result<(), String>>, current: bool, changes: &[(&'static str, bool)]) -> Value {
    match done {
        Some(Ok(())) => json!({"ok":true}),
        Some(Err(error)) if !current && error == os::CANCELLED => json!({"ok":false,"code":"interrupted","cancellationReason":"unknown","error":"Action interrupted; its outcome may be unknown. Check before retrying."}),
        Some(Err(error)) => json!({"ok":false,"error":error}),
        None => json!({"ok":false,"code":"interrupted","cancellationReason":interruption_reason(changes),"error":"Action interrupted; its outcome may be unknown. Check before retrying."}),
    }
}
pub(super) fn record_start(
    state: &mut SharedState,
    c: &rustcast_core::Command,
    source: &'static str,
    values: &Value,
) -> ActionRecord {
    let record = record_new(state, c, source, values);
    record_started(state, &record);
    record
}
/// Writes that it began. This waits for the disk.
pub(super) fn record_started(state: &mut SharedState, record: &ActionRecord) {
    state.activity.record(&record.trace, &record.logged_id, record.source, None);
}
/// The record of a run that begins now, not written yet.
pub(super) fn record_new(
    state: &SharedState,
    c: &rustcast_core::Command,
    source: &'static str,
    values: &Value,
) -> ActionRecord {
    let id = if c.target.starts_with("system.tab:") {
        "system.tab"
    } else if c.target.starts_with("system.window:") {
        "system.window"
    } else if c.target.starts_with("system.kill:") {
        "system.kill"
    } else if c.target.starts_with("system.menu:") {
        "system.menu"
    } else {
        &c.id
    }
    .to_string();
    let logged_id = crate::activity::Activity::log_id(&id, values, &state.configuration.paths.home);
    ActionRecord {
        trace: uuid(),
        id: id.clone(),
        logged_id,
        outside: state.outside.guest,
        started: Instant::now(),
        took: None,
        shortcut: os::apple_shortcuts::recognizes(c) || c.kind=="window" || (c.kind=="builtin"&&!ephemeral(c)),
        source,
        span: crate::analytics::Span::new(state.analytics.client(), &id, source),
        secrets: log_secrets(values),
    }
}
/// For a record that is written later: ends its time, and counts the use now.
pub(super) fn record_done(state: &mut SharedState, record: &mut ActionRecord, success: bool) {
    record.took = Some(record.started.elapsed());
    if let Some(span) = &mut record.span { span.stop(); }
    if record.shortcut && success {
        note_use(state, &record.id, record.source);
    }
}
/// The rows of a view may not move, nor its revision change, once somebody can
/// click in it. So the use counts at once; only the files wait.
pub(in crate::runtime) fn note_use(state: &mut SharedState, id: &str, source: &str) {
    state.activity.note_success(id);
    if source == "launcher" {
        state.ranking.note_success(id, crate::activity::now());
    }
}
pub(super) fn record_finish(
    state: &mut SharedState,
    mut record: ActionRecord,
    response: &mut Value,
    current: bool,
) -> Result<(), String> {
    let success = response["ok"] == true;
    if !success { response["diagnosticID"] = json!(record.trace); }
    let ms = record.took.unwrap_or_else(|| record.started.elapsed()).as_secs_f64() * 1000.;
    let redaction = (record.secrets.as_slice(), state.configuration.paths.home.as_path());
    if response["code"] == "interrupted" {
        state.activity.record_response_context(
            &record.trace,
            &record.logged_id,
            record.source,
            ms,
            response,
            crate::activity::ResponseLog {
                redaction,
                context: crate::activity::ResponseContext::Interrupted(
                    response["cancellationReason"].as_str().unwrap_or("unknown"),
                ),
            },
        );
    } else {
        state.activity.record_response(&record.trace, &record.logged_id, record.source, ms, response, redaction);
    }
    if let Some(span) = record.span.take() {
        span.finish(
            success,
            if success {
                "success"
            } else if response["code"] == "interrupted" {
                "interrupted"
            } else {
                crate::analytics::failure_code(response["error"].as_str().unwrap_or(""))
            },
        );
    }
    if record.shortcut && success && current {
        let counted = state.activity.success(&record.id);
        if record.source == "launcher" {
            state
                .ranking
                .record_success(&record.id, crate::activity::now())?;
        }
        counted?;
    }
    Ok(())
}
pub(in crate::runtime) fn start_native(
    state: &mut SharedState,
    w: &mut WindowRuntime,
    ui: &Arc<Connection>,
    c: &rustcast_core::Command,
) -> Result<(), String> {
    start_native_input(state, w, ui, c, None)
}
fn start_native_input(
    state: &mut SharedState,
    w: &mut WindowRuntime,
    ui: &Arc<Connection>,
    c: &rustcast_core::Command,
    input_token: Option<u64>,
) -> Result<(), String> {
    if w.system.action.is_some() {
        return Err("A system action is already running.".into());
    }
    if c.enabled == Some(false) {
        return Err("Command is disabled.".into());
    }
    if c.input_prompt.is_some() && input_token.is_none() {
        if w.native_source == "hotkey" && !w.session.visible {
            w.show(Some(""), Instant::now(), ui)?;
            w.native_source = "hotkey";
        }
        w.editing
            .open(&state.configuration, c, crate::actions::Mode::Input);
        w.editing
            .set_run_inline(w.editing.token().ok_or("Input is unavailable.")?, true);
        w.session.actions_open = false;
        w.message.clear();
        return Ok(());
    }
    start_native_values(state, w, ui, c, &json!({}), input_token)
}
pub(super) fn action_budget(command: &rustcast_core::Command) -> Result<Duration, String> {
    if arrangement(command) {
        return Ok(crate::window_arrangement::BUDGET);
    }
    if os::apple_shortcuts::recognizes(command) {
        let seconds = command.timeout.unwrap_or(30.);
        if !seconds.is_finite() || !(0.1..=300.).contains(&seconds) {
            return Err("Script timeout must be between 0.1 and 300 seconds.".into());
        }
        Ok(Duration::from_secs_f64(seconds))
    } else {
        Ok(Duration::from_secs(
            if command.target.starts_with("system.tab:") {
                8
            } else {
                2
            },
        ))
    }
}
pub(super) fn arrangement(command: &rustcast_core::Command) -> bool {
    command.kind == "window" && command.target == rustcast_core::ARRANGEMENT
}
pub(super) fn arrange(state: &SharedState, command: &rustcast_core::Command, ticket: Ticket) -> Result<Pending<()>, String> {
    let foreground = state.services.as_ref().map(|s| s.system.clone());
    state.system.service.arrange(command.windows.clone(), foreground, ticket, wake(state))
}
pub(in crate::runtime) fn start_native_values(
    state: &mut SharedState,
    w: &mut WindowRuntime,
    ui: &Arc<Connection>,
    c: &rustcast_core::Command,
    values: &Value,
    input_token: Option<u64>,
) -> Result<(), String> {
    start_action(state, w, ui, c, values, input_token, false)
}
fn start_action(
    state: &mut SharedState,
    w: &mut WindowRuntime,
    ui: &Arc<Connection>,
    c: &rustcast_core::Command,
    values: &Value,
    input_token: Option<u64>,
    force: bool,
) -> Result<(), String> {
    if w.system.action.is_some() {
        return Err("A system action is already running.".into());
    }
    if c.enabled == Some(false) {
        return Err("Command is disabled.".into());
    }
    let known = state
        .system
        .command(&c.id)
        .filter(|k| execution_identity(c, k))
        .or_else(|| {
            crate::management_commands::catalog(&state.configuration.current().commands)
                .into_iter()
                .find(|k| execution_identity(c, k))
        })
        .ok_or("Selection changed. Try again.")?;
    crate::management_commands::validate_input(&known, values)?;
    let scope_live = w.system.scope_live.clone();
    let ticket_scope_live = scope_live.clone();
    let epoch = ui.latest_epoch();
    let intent = ui.latest_intent();
    let dismissal = ui.latest_dismissal();
    let revision = state.configuration.revision;
    let config = state.system.pin(revision);
    let weak = Arc::downgrade(ui);
    let live = Arc::new(move || {
        ticket_scope_live.load(Ordering::Acquire)
            && config.load(Ordering::Acquire) == revision
            && weak.upgrade().is_some_and(|ui| {
                !ui.stop_requested()
                    && ui.latest_epoch() == epoch
                    && ui.latest_intent() == intent
                    && ui.latest_dismissal() == dismissal
                    && input_token.is_none_or(|token| !ui.editor_cancelled(token))
            })
    });
    let shortcut = os::apple_shortcuts::recognizes(&known);
    let ticket = Ticket {
        deadline: Instant::now() + action_budget(&known)?,
        live,
    };
    let hidden = Arc::new(AtomicBool::new(false));
    let (hide_key, before) = if shortcut || c.target.starts_with("system.tab:") {
        let services = state
            .services
            .as_ref()
            .ok_or("Native window service is unavailable.")?
            .clone();
        let serial = w
            .execution_serial
            .checked_add(1)
            .ok_or("Execution sequence exhausted.")?;
        let key = crate::connected::HideKey {
            trace: uuid(),
            epoch,
            dismissal,
            intent,
            serial,
        };
        let token = ui.arm_open_hide(key.clone())?;
        w.execution_serial = serial;
        let permit = Arc::new(crate::main_services::Permit::default());
        let dispatch = Arc::new(crate::workspace::Dispatch::default());
        let acknowledged = hidden.clone();
        let before: os::Prepare = Arc::new(move |t| {
            t.check()?;
            services.hide(
                token.clone(),
                t.deadline,
                t.live.clone(),
                permit.live(),
                dispatch.clone(),
            )?;
            acknowledged.store(true, Ordering::Release);
            t.check()
        });
        (Some(key), Some(before))
    } else {
        (None, None)
    };
    let pending = if arrangement(&known) {
        arrange(state, &known, ticket).map(ActionPending::Arrange)
    } else if c.kind=="window" {
        state.system.service.layout(c.target.clone(),w.system.presses,state.system.previous(),state.services.as_ref().map(|s|s.system.clone()),ticket,wake(state)).map(ActionPending::Layout)
    } else if force {
        state.system.service.force_quit(c.target.clone(), ticket, wake(state)).map(ActionPending::Action)
    } else if shortcut {
        state.system.service.run_shortcut_prepared(
            known.arguments[1].clone(),
            ticket,
            before,
            wake(state),
        ).map(ActionPending::Action)
    } else {
        let previous = w.system.snapshot.foreground.as_ref().map(|a| a.identity);
        let activate = state.system.activate(
            state,
            c.target
                .starts_with("system.menu:")
                .then_some(previous)
                .flatten(),
        )?;
        state.system.service.execute_prepared(
            c.target.clone(),
            previous,
            ticket,
            activate,
            before,
            wake(state),
        ).map(ActionPending::Action)
    };
    let pending = match pending {
        Ok(p) => p,
        Err(e) => {
            if let Some(key) = &hide_key {
                ui.finish_open_hide(key);
            }
            return Err(e);
        }
    };
    let record = record_start(state, &known, w.native_source, values);
    w.system.action = Some(ActionJob {
        allow_revision:false,keep_palette:false,
        superseded:false,
        captured:None,
        process_notice:c.target.starts_with("system.kill:").then(||if force{format!("Force quit {}",c.title)}else{format!("Asked {} to quit",c.title)}),
        pending,
        scope_live,
        epoch,
        intent,
        dismissal,
        revision,
        consent: None,
        consent_selection_revision:0,
        record: Some(record),
        hide_key,
        hidden,
        input_token,
    });
    w.system.search = None;
    w.session.actions_open = false;
    w.message.clear();
    w.stamp = None;
    Ok(())
}
/// The user confirmed this process in the Force Quit form.
pub(in crate::runtime) fn force_quit(state: &mut SharedState, w: &mut WindowRuntime, ui: &Arc<Connection>, c: &rustcast_core::Command) -> Result<(), String> {
    start_action(state, w, ui, c, &json!({}), None, true)
}
/// Opening the launcher may ask for Safari, but not while the guide is open.
pub(in crate::runtime) fn consent_on_open(state: &SharedState, w: &mut WindowRuntime, ui: &Arc<Connection>) {
    if !state.welcome.unfinished() {
        let _ = consent(state, w, ui, ConsentOrigin::LauncherOpen);
    }
}
pub(in crate::runtime) fn consent(
    state: &SharedState,
    w: &mut WindowRuntime,
    ui: &Arc<Connection>,
    origin: ConsentOrigin,
) -> Result<(), String> {
    if w.session.launcher_scope.is_some() || ![Scope::MainTabs, Scope::Tabs].contains(&w.system.scope) {
        return Err("Safari access is unavailable in this search.".into());
    }
    if w.system.action.is_some() {
        return Err("A system action is already running.".into());
    }
    let scope_live = w.system.scope_live.clone();
    let ticket_scope_live = scope_live.clone();
    let epoch = ui.latest_epoch();
    let intent = ui.latest_intent();
    let main_consent=w.system.scope==Scope::MainTabs;
    let consent_selection_revision=ui.consent_selection_revision();
    let dismissal = ui.latest_dismissal();
    let revision = state.configuration.revision;
    let config = state.system.pin(revision);
    let weak = Arc::downgrade(ui);
    let live = Arc::new(move || {
        ticket_scope_live.load(Ordering::Acquire)
            && config.load(Ordering::Acquire) == revision
            && weak.upgrade().is_some_and(|ui| {
                !ui.stop_requested()
                    && (main_consent || (ui.latest_epoch()==epoch && ui.latest_intent()==intent))
                    && ui.latest_dismissal() == dismissal
            })
    });
    let pending = state.system.service.consent(
        Ticket {
            deadline: Instant::now() + Duration::from_secs(300),
            live,
        },
        wake(state),
    )?;
    w.system.search = None;
    w.system.action = Some(ActionJob {
        allow_revision:false,keep_palette:false,
        superseded:false,
        captured:None,
        process_notice:None,
        pending:ActionPending::Action(pending),
        scope_live,
        epoch,
        intent,
        dismissal,
        revision,
        consent: Some(origin),
        consent_selection_revision,
        record: None,
        hide_key: None,
        hidden: Arc::new(AtomicBool::new(false)),
        input_token: None,
    });
    w.session.actions_open = false;
    w.stamp = None;
    Ok(())
}
pub(in crate::runtime) fn poll_native(state: &mut SharedState, w: &mut WindowRuntime, ui: &Arc<Connection>) {
    finish_native(state, w, ui);
    // The worker of a cancelled move may still be in its last request.
    if w.system.queued.is_none() || w.system.action.is_some() || !state.system.service.action_idle() {
        w.system.queued.take_if(|q| q.at.elapsed() >= QUEUE_LIMIT);
        return;
    }
    if let Some(queued) = w.system.queued.take().filter(|q| q.at.elapsed() < QUEUE_LIMIT && !ui.stop_requested()) {
        w.system.presses = queued.presses;
        super::admit_hotkey_command(state, w, ui, queued.command);
        w.system.presses = 1;
    }
}
fn finish_native(state: &mut SharedState, w: &mut WindowRuntime, ui: &Arc<Connection>) {
    let outside = w.system.action.as_ref().and_then(|action| action.record.as_ref()).is_some_and(|record| record.outside);
    let before = w.shown();
    finish_action(state, w, ui);
    if outside && w.shown() != before {
        w.arrive();
    }
}
fn finish_action(state: &mut SharedState, w: &mut WindowRuntime, ui: &Arc<Connection>) {
    let Some(action) = &w.system.action else {
        return;
    };
    let main_consent=action.consent.is_some() && w.system.scope==Scope::MainTabs;
    let interaction_clear=!w.session.actions_open && w.editing.token().is_none() && w.results.token().is_none() && w.creation_request.is_none() && w.field_request.is_none();
    // A global layout can run while an earlier palette mode is still cached.
    let background_layout = !w.session.visible
        && matches!(action.pending, ActionPending::Layout(_) | ActionPending::Arrange(_))
        && action.record.as_ref().is_some_and(|r| r.source == "hotkey");
    let dismissed = action.dismissal != ui.latest_dismissal();
    let changes = [
        ("scope", !action.scope_live.load(Ordering::Acquire) || !(background_layout || (w.utility.mode.is_none() && !w.session.clipboard_mode && w.session.launcher_scope.is_none()))),
        ("superseded", action.superseded || !main_consent && (action.epoch != ui.latest_epoch() || (!dismissed && action.intent != ui.latest_intent()))),
        ("visibility", main_consent && !w.session.visible),
        ("dismissed", dismissed),
        ("configuration", !action.allow_revision && action.revision != state.configuration.revision),
        ("shutdown", ui.stop_requested()),
    ];
    let current = !changes.iter().any(|(_, changed)| *changed);
    let done = action.pending.poll();
    if !current || done.is_some() {
        let mut action = w.system.action.take().unwrap();
        if main_consent {w.stamp=None;}
        if let Some(record) = action.record.take() {
            let mut response = pending_action_response(done.as_ref(), current, &changes);
            learn(state, w, &record.id, response["ok"] == true);
            let _ = record_finish(
                state,
                record,
                &mut response,
                current,
            );
        }
        if let Some(key) = &action.hide_key {
            ui.finish_open_hide(key);
        }
        // An interaction suppresses only the completed refresh. It does not
        // cancel an entered permission request which may finish after closing it.
        if current && (!main_consent || interaction_clear) {
            if let Some(token)=action.input_token {if w.editing.token()==Some(token){w.editing.cancel(token);}}
            match done.unwrap() {
                Ok(()) => {
                    if action.consent.is_some() {
                        state.system.service.refresh();
                        w.system.refresh();
                        w.system.refreshing=w.system.scope==Scope::MainTabs && (action.epoch!=ui.latest_epoch()||action.consent_selection_revision!=ui.consent_selection_revision());
                    } else if let Some(title)=action.process_notice {
                        w.system.refresh();w.system.refreshing=true;w.notify(title,true);
                    } else if let Some((name, windows)) = action.captured {
                        let windows = std::mem::take(&mut *windows.lock().unwrap_or_else(|p| p.into_inner()));
                        let label = name.trim().to_owned();
                        let saved = start_configuration_edit(state, w, ui, Instant::now() + Duration::from_secs(10), move |store, _, _, _| {
                            crate::window_arrangement::save(store, &name, &windows).map(|warning| (warning, ConfigAfter::None))
                        });
                        match saved {
                            Ok(()) => w.notify(format!("Saving “{label}”"), true),
                            Err(error) => {
                                w.message = error;
                                w.stamp = None;
                                return;
                            }
                        }
                    } else if action.keep_palette {
                        w.notify("Configuration reloaded".into(),true);
                    } else {
                        if let Some(token) = action.input_token {
                            if w.editing.token() == Some(token) {
                                w.editing.cancel(token);
                            }
                        }
                        w.session.visible = false;
                    }
                    w.message.clear();
                }
                // A launcher-open check only enriches local results. Its failure
                // must leave both the palette and any existing notice alone.
                Err(_) if main_consent && action.consent == Some(ConsentOrigin::LauncherOpen) => {}
                Err(e) => {
                    if action.hidden.load(Ordering::Acquire) || !w.session.visible {
                        w.session.visible = false;
                        w.notify(e.clone(), false);
                    }
                    w.message = e;
                }
            };
            w.stamp = None;
        }
    }
}
pub(in crate::runtime) fn finish_shutdown(state: &mut SharedState, windows: &mut [&mut WindowRuntime]) -> Vec<mpsc::Receiver<bool>> {
    let changes = [("shutdown", true)];
    let mut deliveries = vec![];
    for window in windows {
        if let Some(mut action) = window.system.action.take() {
            action.scope_live.store(false, Ordering::Release);
            if let Some(record) = action.record.take() {
                let done = action.pending.poll();
                let mut response = pending_action_response(done.as_ref(), false, &changes);
                let _ = record_finish(state, record, &mut response, false);
            }
        }
    }
    for mut job in std::mem::take(&mut state.system.cli) {
        let done = match &job.pending {
            CliPending::Builtin(p, label) => p.poll().map(|r| r.map(|_| json!({"ok":true,"result":{"state":label}}))),
            CliPending::Action(p) => p.poll().map(|r| r.map(|_| json!({"ok":true,"result":{"state":"completed"}}))),
            CliPending::Layout(p) => p.poll().map(|r| r.map(|frame| json!({"ok":true,"result":frame}))),
            _ => None,
        };
        let mut response = shutdown_cli_response(done);
        if let Some(record) = job.record.take() {
            let _ = record_finish(state, record, &mut response, false);
        }
        deliveries.push(job.request.respond(response));
    }
    deliveries
}
