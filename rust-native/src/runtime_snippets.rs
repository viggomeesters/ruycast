//! Snippets and copies: rendering, the clipboard and the paste.
use super::*;

#[derive(Clone)]
pub(super) struct SnippetHideOrigin {
    pub(super) ui: std::sync::Weak<Connection>,
    pub(super) epoch: u64,
    pub(super) dismissal: u64,
    pub(super) intent: u64,
    pub(super) native_serial: Option<u64>,
    pub(super) slot: crate::paste::HideSlot,
}
impl SnippetHideOrigin {
    pub(super) fn live(&self) -> bool {
        self.ui.upgrade().is_some_and(|ui| {
            !ui.stop_requested()
                && ui.latest_epoch() == self.epoch
                && ui.latest_dismissal() == self.dismissal
                && ui.latest_intent() == self.intent
                && self
                    .slot
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .as_ref()
                    .is_none_or(|token| ui.open_hide_live(&token.key))
        })
    }
    pub(super) fn capture(ui: &Arc<Connection>, native_serial: Option<u64>) -> Self {
        Self {
            ui: Arc::downgrade(ui),
            epoch: ui.latest_epoch(),
            dismissal: ui.latest_dismissal(),
            intent: ui.latest_intent(),
            native_serial,
            slot: Default::default(),
        }
    }
}
pub(super) fn handle_paste_grant(
    state: &mut SharedState,
    palette: &mut WindowRuntime,
    commit: crate::execution::CommitRequest,
    phase: u8,
) {
    let valid = (|| -> Result<(), String> {
        state.reload_watched()?;
        let context = state
            .execution
            .find_open(|c| {
                c.trace == commit.token && (c.command.kind == "snippet"||utilities::recognizes(&c.command)) && origin_valid(state, c)
            })
            .ok_or("Command changed before snippet paste.")?;
        if matches!(context.origin,ExecutionOrigin::Clipboard(_)) && context.command.target=="copy-only" {return Ok(())}
        if matches!(context.origin,ExecutionOrigin::Copy(_)) {return Ok(())}
        let Some(origin) = &context.snippet_hide else {
            return if phase == 0 {
                Ok(())
            } else {
                Err("Snippet window is unavailable.".into())
            };
        };
        if !origin.live() {
            return Err("Snippet target intent changed.".into());
        }
        let ui = origin.ui.upgrade().ok_or("Snippet window stopped.")?;
        if ui.is_management || palette.epoch != origin.epoch {
            return Err("Snippet window changed.".into());
        }
        if phase == 0 {
            return Ok(());
        }
        let mut slot = origin.slot.lock().unwrap_or_else(|p| p.into_inner());
        if slot.is_none() {
            if phase == 2 {
                return Err("Snippet hide was not authorized.".into());
            }
            let serial = if let Some(serial) = origin.native_serial {
                if palette.execution_serial != serial {
                    return Err("Snippet execution changed.".into());
                }
                serial
            } else {
                palette
                    .execution_serial
                    .checked_add(1)
                    .ok_or("Execution sequence exhausted.")?
            };
            let key = crate::connected::HideKey {
                trace: context.trace.clone(),
                epoch: origin.epoch,
                dismissal: origin.dismissal,
                intent: origin.intent,
                serial,
            };
            *slot = Some(ui.arm_open_hide(key)?);
            palette.execution_serial = serial;
        }
        let token = slot.as_ref().expect("authorized hide");
        if !ui.open_hide_live(&token.key) || palette.execution_serial != token.key.serial {
            return Err("Snippet window changed before copying.".into());
        }
        if phase == 2 {
            palette
                .execution_effect
                .get_or_insert((origin.intent, palette.session.visible));
            palette.session.visible = false;
            palette.session.actions_open = false;
        }
        Ok(())
    })();
    let _ = commit.reply.try_send(valid);
}
#[allow(clippy::too_many_arguments)]
pub(super) fn start_snippet(
    state: &mut SharedState,
    command: rustcast_core::Command,
    values: Value,
    destination: ExecutionDestination,
    origin: ExecutionOrigin,
    requested_key: Option<String>,
    live: crate::execution::Live,
    deadline: Option<Instant>,
    hide_origin: Option<SnippetHideOrigin>,
) -> Result<(), String> {
    let Some(services) = state.services.clone() else {
        let error = "Main-thread service is unavailable.";
        if let ExecutionDestination::Cli(request) = destination {
            let _ = request.respond(json!({"ok":false,"error":error}));
        }
        return Err(error.into());
    };
    let clipboard_prepared=if matches!(origin,ExecutionOrigin::Clipboard(_)) {
        match state.clipboard.as_ref().ok_or_else(||String::from("Clipboard history unavailable.")).and_then(|s|s.chosen(command.id.strip_prefix("clipboard:").unwrap_or(""),&values)) {
            Ok(payload)=>Some(crate::paste::Prepared::clipboard(payload,values["_copyOnly"]==true)),
            Err(error)=>{if let ExecutionDestination::Cli(request)=destination {let _=request.respond(json!({"ok":false,"error":error}));}return Err(error)}
        }
    }else if matches!(origin,ExecutionOrigin::Copy(_)) {
        // The raw target, placeholders included: nothing is rendered or pasted.
        Some(if values["_file"]==true {crate::paste::Prepared::clipboard(crate::clipboard_history::Payload::Files(vec![command.target.clone()]),true)} else {crate::paste::Prepared::utility(command.target.clone(),false,true)})
    }else{None};
    let trace = uuid();
    let logged_id =
        crate::activity::Activity::log_id(analytics_id(&command), &values, &state.configuration.paths.home);
    let permit = crate::main_services::Permit::default();
    let revoked = permit.live();
    let hide = hide_origin
        .as_ref()
        .map(|o| o.slot.clone())
        .unwrap_or_default();
    let dispatch = match &destination {
        ExecutionDestination::Cli(request) => request.context.paste_dispatch(),
        _ => Arc::new(crate::paste::Dispatch::default()),
    };
    let deadline_copy = deadline;
    let events = state.events.clone();
    let request_trace = trace.clone();
    let source = destination.source();
    let history_operation=matches!(origin,ExecutionOrigin::Clipboard(_)|ExecutionOrigin::Copy(_));
    let context = ExecutionContext {
        outside: state.outside.guest,
        values: Value::Null,
        diagnostic_id: None,
        capture_result: None,
        initial_result: None,
        analytics: if history_operation {None}else{crate::analytics::Span::new(
            state.analytics.client(),
            analytics_id(&command),
            source,
        )},
        snippet_hide: hide_origin,
        destination,
        command: command.clone(),
        file: state.configuration.file.clone(),
        trace: trace.clone(),
        logged_id: logged_id.clone(),
        log_secrets: log_secrets(&values),
        started: Instant::now(),
        origin,
        requested_key,
        _services: permit,
    };
    let copy_dispatch = dispatch.clone();
    let cli = source == "cli";
    let template = if clipboard_prepared.is_some() { Ok(command.clone()) } else { answers::expanded(state, &command) };
    let reading = answers::Reading::new(state, template.as_ref().unwrap_or(&command));
    match state
        .execution
        .admit_snippet(cli, live, deadline, dispatch, context, move |live| {
            let prepare = (|| -> Result<_, String> {
                if let Some(prepared)=clipboard_prepared {return Ok(prepared)}
                let command = template?;
                let clipboard = if reading.needs.clipboard {
                    owner_native_grant(
                        events.clone(),
                        request_trace.clone(),
                        live.clone(),
                        deadline_copy,
                        2,
                    )()?;
                    services.clipboard_for_snippet(
                        deadline_copy,
                        live.clone(),
                        revoked.clone(),
                        copy_dispatch.clone(),
                    )?
                } else {
                    None
                };
                let sources = reading.sources(clipboard, live.clone(), deadline_copy)?;
                crate::paste::Prepared::render(&command, &values, &sources)
            })();
            let prepared = match prepare {
                Ok(p) => p,
                Err(e) => return crate::paste::Outcome::failure(e, false),
            };
            let grant_events = events.clone();
            let grant_trace = request_trace.clone();
            let grant_live = live.clone();
            services.paste().execute(
                prepared,
                hide,
                live,
                deadline_copy,
                revoked,
                copy_dispatch,
                move |hide| {
                    owner_native_grant(
                        grant_events.clone(),
                        grant_trace.clone(),
                        grant_live.clone(),
                        deadline_copy,
                        if hide { 4 } else { 3 },
                    )()
                },
            )
        }) {
        Ok(_) => {
            state.open_validation_stamp = None;
            if !history_operation {state.activity.record(&trace, &logged_id, source, None);}
            Ok(())
        }
        Err((error, mut context)) => {
            if let Some(span) = context.analytics.take() {
                span.finish(false, crate::analytics::failure_code(&error));
            }
            if let ExecutionDestination::Cli(request) = context.destination {
                let _ = request.respond(json!({"ok":false,"error":error}));
            }
            Err(error)
        }
    }
}
/// Copies the selected quicklink, path or snippet target through the same
/// clipboard pipeline as clipboard history, without running the command.
/// Return on a row whose script just failed copies the failure report
/// instead of running the script again. False when there is none to copy.
pub(super) fn copy_failure_report(
    state: &mut SharedState,
    window: &mut WindowRuntime,
    ui: &Arc<Connection>,
    dismissal: u64,
) -> bool {
    let Some((_, text)) = window.copyable_failure() else {
        return false;
    };
    let text = text.to_owned();
    let command = window.session.selected().cloned();
    window.failure_report = None;
    window.stamp = None;
    if let Some(command) = command {
        if let Err(error) = start_native_copy_text(state, window, ui, dismissal, command, text) {
            window.message = error;
        }
    }
    true
}
pub(super) fn start_native_copy(
    state: &mut SharedState,
    window: &mut WindowRuntime,
    ui: &Arc<Connection>,
    dismissal: u64,
    original: rustcast_core::Command,
) -> Result<(), String> {
    let target = original.target.clone();
    start_native_copy_text(state, window, ui, dismissal, original, target)
}
/// Copy `text` as is, on behalf of `original`: nothing is rendered or run.
pub(super) fn start_native_copy_text(
    state: &mut SharedState,
    window: &mut WindowRuntime,
    ui: &Arc<Connection>,
    dismissal: u64,
    original: rustcast_core::Command,
    text: String,
) -> Result<(), String> {
    let copy = rustcast_core::Command {
        id: original.id.clone(),
        title: original.title.clone(),
        kind: "snippet".into(),
        target: text,
        aliases: vec![],
        arguments: vec![],
        hotkey: None,
        imported_hotkey: None,
        timeout: None,
        input_prompt: None,
        keyword: None,
        application_id: None,
        enabled: None,
        snippet_output: None,
        windows: vec![],
        ..Default::default()
    };
    start_native_snippet_from(state, window, ui, dismissal, copy, json!({}), None, Some(original))
}
pub(super) fn start_native_snippet(
    state: &mut SharedState,
    window: &mut WindowRuntime,
    ui: &Arc<Connection>,
    dismissal: u64,
    command: rustcast_core::Command,
    values: Value,
    input_token: Option<u64>,
) -> Result<(), String> {
    start_native_snippet_from(state, window, ui, dismissal, command, values, input_token, None)
}
#[allow(clippy::too_many_arguments)]
pub(super) fn start_native_snippet_from(
    state: &mut SharedState,
    window: &mut WindowRuntime,
    ui: &Arc<Connection>,
    dismissal: u64,
    command: rustcast_core::Command,
    values: Value,
    input_token: Option<u64>,
    copy_of: Option<rustcast_core::Command>,
) -> Result<(), String> {
    let serial = window
        .execution_serial
        .checked_add(1)
        .ok_or("Execution sequence exhausted.")?;
    let hide_ui = if ui.is_management {
        ui.peer().ok_or("Palette window is unavailable.")?
    } else {
        ui.clone()
    };
    let hide = SnippetHideOrigin::capture(&hide_ui, (!ui.is_management).then_some(serial));
    let check = hide.clone();
    let weak = Arc::downgrade(ui);
    let epoch = window.epoch;
    let intent = window.input_intent;
    let live: crate::execution::Live = Arc::new(move || {
        check.live()
            && weak.upgrade().is_some_and(|ui| {
                !ui.stop_requested()
                    && ui.latest_epoch() == epoch
                    && ui.latest_intent() == intent
                    && ui.latest_dismissal() == dismissal
                    && input_token.is_none_or(|t| !ui.editor_cancelled(t))
            })
    });
    let destination = ExecutionDestination::Native {
        source: window.native_source,
        ui: Arc::downgrade(ui),
        epoch,
        dismissal,
        intent,
        serial,
        input_token,
        result_origin: None,
    };
    let origin=if let Some(original)=copy_of {ExecutionOrigin::Copy(Box::new(original))}else if command.id.starts_with("clipboard:"){ExecutionOrigin::Clipboard(state.clipboard.as_ref().map_or(0,|s|s.revision))}else{ExecutionOrigin::Saved};
    start_snippet(
        state,
        command,
        values,
        destination,
        origin,
        None,
        live,
        native_open_deadline(state),
        Some(hide),
    )?;
    window.execution_serial = serial;
    window.execution_effect = None;
    window.message.clear();
    window.session.actions_open = false;
    Ok(())
}
