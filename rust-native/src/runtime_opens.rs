//! Opening apps, links and files. macOS gets the request on the main thread,
//! which asks here right before whether it still counts.
use super::*;

fn prepare_cli_open(
    command: rustcast_core::Command,
    values: Value,
    sources: &crate::templates::Sources,
) -> Result<crate::workspace::OpenRequest, String> {
    objc2::rc::autoreleasepool(|_| {
        if let Some(prompt) = &command.input_prompt {
            use objc2_foundation::{NSCharacterSet, NSString};
            if NSString::from_str(values["input"].as_str().unwrap_or("")).stringByTrimmingCharactersInSet(&NSCharacterSet::whitespaceAndNewlineCharacterSet()).is_empty() {return Err(format!("Enter {prompt}."));}
        }
        let kind = match command.kind.as_str() {
            "app" => crate::workspace::Kind::App,
            "url" => crate::workspace::Kind::Url,
            "path" => crate::workspace::Kind::Path,
            _ => return Err("Command kind is not available.".into()),
        };
        let target = if matches!(command.kind.as_str(), "url" | "snippet") {
            let plan =
                crate::templates::Plan::parse(&command, crate::templates::Limits::application())?;
            let data = values
                .as_object()
                .ok_or("Input values must be strings.")?
                .iter()
                .map(|(k, v)| (k.clone(), v.as_str().unwrap_or("").to_string()))
                .collect::<Vec<_>>();
            plan.render(&data, &crate::templates::Context::with(sources))?
                .0
        } else {
            command.target
        };
        Ok(crate::workspace::OpenRequest {
            kind,
            command_id: command.id,
            title: command.title,
            target,
            application_id: command.application_id,
        })
    })
}
pub(super) fn owner_grant(
    events: mpsc::SyncSender<HostEvent>,
    token: String,
    live: crate::execution::Live,
    deadline: impl Into<Option<Instant>>,
    hide: bool,
) -> Arc<dyn Fn() -> Result<(), String> + Send + Sync> {
    owner_native_grant(events, token, live, deadline, if hide { 1 } else { 0 })
}
pub(super) fn owner_native_grant(
    events: mpsc::SyncSender<HostEvent>,
    token: String,
    hook_live: crate::execution::Live,
    deadline: impl Into<Option<Instant>>,
    mode: u8,
) -> Arc<dyn Fn() -> Result<(), String> + Send + Sync> {
    let deadline = deadline.into();
    Arc::new(move || {
        let (reply, receive) = mpsc::sync_channel(1);
        events
            .try_send({
                let commit = crate::execution::CommitRequest {
                    token: token.clone(),
                    reply,
                };
                match mode {
                    0 => HostEvent::OpenCommit(commit),
                    1 => HostEvent::OpenHide(commit),
                    2 => HostEvent::PasteRead(commit),
                    3 => HostEvent::PasteCommit(commit),
                    _ => HostEvent::PasteHide(commit),
                }
            })
            .map_err(|_| "Execution owner is busy or stopped.".to_string())?;
        loop {
            if !hook_live() || crate::deadline::expired(deadline) {
                return Err("Request expired or was cancelled.".into());
            }
            match receive.recv_timeout(crate::deadline::poll(deadline)) {
                Ok(value) => return value,
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(_) => {
                    return Err(if mode < 2 {
                        "Execution owner stopped before opening."
                    } else {
                        "Execution owner stopped before snippet paste."
                    }
                    .into())
                }
            }
        }
    })
}
pub(super) fn handle_open_grant(
    state: &mut SharedState,
    palette: &mut WindowRuntime,
    management: &mut WindowRuntime,
    commit: crate::execution::CommitRequest,
    hide: bool,
) {
    let current = state.reload_watched().is_ok();
    let context = current
        .then(|| {
            state
                .execution
                .find_open(|c| c.trace == commit.token && origin_valid(state, c))
        })
        .flatten();
    let valid = context.is_some_and(|context| {
        if let ExecutionDestination::Native {
            ui,
            epoch,
            dismissal,
            intent,
            serial,
            ..
        } = &context.destination
        {
            let Some(ui) = ui.upgrade() else { return false };
            let key = crate::connected::HideKey {
                trace: context.trace.clone(),
                epoch: *epoch,
                dismissal: *dismissal,
                intent: *intent,
                serial: *serial,
            };
            if !ui.open_hide_live(&key) {
                return false;
            }
            let window = if ui.is_management {
                &mut *management
            } else {
                &mut *palette
            };
            if window.execution_serial != *serial || window.epoch != *epoch {
                return false;
            }
            if hide {
                window
                    .execution_effect
                    .get_or_insert((*intent, window.session.visible));
                window.session.visible = false;
                window.dashboard.retire();
                window.session.actions_open = false;
            }
            true
        } else {
            !hide
        }
    });
    let _ = commit.reply.try_send(if valid {
        Ok(())
    } else {
        Err("Command changed or the request expired before opening.".into())
    });
}
pub(super) fn start_cli_open(
    state: &mut SharedState,
    command: rustcast_core::Command,
    origin: ExecutionOrigin,
    values: Value,
    request: crate::control::Envelope,
) {
    let trace = uuid();
    let token = trace.clone();
    let events = state.events.clone();
    let request_context = request.context.clone();
    // Leave time to publish an honest native timeout before transport expiry.
    let deadline = request_context
        .deadline()
        .checked_sub(Duration::from_millis(100))
        .unwrap_or(request_context.deadline());
    let dispatch = request_context.workspace_dispatch();
    let live_context = request_context.clone();
    let live: crate::execution::Live = Arc::new(move || live_context.is_live());
    let hook_live = live.clone();
    let logged_id =
        crate::activity::Activity::log_id(analytics_id(&command), &values, &state.configuration.paths.home);
    let prepared = answers::expanded(state, &command).map(|mut prepared| {
        if let Some(app) = request.value["applicationID"].as_str() {
            prepared.application_id = Some(app.into());
        }
        prepared
    });
    let reading = answers::Reading::new(state, prepared.as_ref().unwrap_or(&command));
    let requested_key = request.value["id"].as_str().map(command_key);
    let services_permit = crate::main_services::Permit::default();
    let revoked = services_permit.live();
    let services = state.services.clone();
    let context = ExecutionContext {
        outside: state.outside.guest,
        values: Value::Null,
        diagnostic_id: None,
        capture_result: None,
        initial_result: None,
        analytics: crate::analytics::Span::new(
            state.analytics.client(),
            analytics_id(&command),
            "cli",
        ),
        snippet_hide: None,
        _services: services_permit,
        destination: ExecutionDestination::Cli(request),
        command,
        file: state.configuration.file.clone(),
        trace: trace.clone(),
        logged_id: logged_id.clone(),
        log_secrets: log_secrets(&values),
        started: Instant::now(),
        origin,
        requested_key,
    };
    let mode = if state.fixture {
        #[cfg(feature = "test-tools")]
        {
            crate::execution::WorkspaceMode::Fixture(state.configuration.paths.home.clone())
        }
        #[cfg(not(feature = "test-tools"))]
        {
            unreachable!("Fixture runtime requires test tools")
        }
    } else {
        crate::execution::WorkspaceMode::Production
    };
    let grant = owner_grant(events, token, hook_live, deadline, false);
    let capture_grant = grant.clone();
    let capture_live = live.clone();
    let capture_dispatch = dispatch.clone();
    match state.execution.admit_open_prepared_tracked(
        Box::new(move || {
            let prepared = prepared?;
            let selection_live = capture_live.clone();
            let clipboard = if reading.needs.clipboard {
                capture_grant()?;
                Some(
                    services
                        .as_ref()
                        .ok_or("Main-thread clipboard service is unavailable.")?
                        .clipboard(deadline, capture_live, revoked, capture_dispatch)?,
                )
            } else {
                None
            };
            let sources = reading.sources(clipboard.flatten(), selection_live, Some(deadline))?;
            prepare_cli_open(prepared, values, &sources)
        }),
        mode,
        true,
        live,
        deadline,
        Box::new(move || grant()),
        dispatch,
        context,
    ) {
        Ok(_) => {
            state.open_validation_stamp = None;
            state.activity.record(&trace, &logged_id, "cli", None)
        }
        Err((error, mut context)) => {
            if let Some(span) = context.analytics.take() {
                span.finish(false, crate::analytics::failure_code(&error));
            }
            if let ExecutionDestination::Cli(request) = context.destination {
                let _ = request.respond(json!({"ok":false,"error":error}));
            }
        }
    }
}
#[allow(clippy::too_many_arguments)]
pub(super) fn start_native_open(
    state: &mut SharedState,
    window: &mut WindowRuntime,
    ui: &Arc<Connection>,
    dismissal: u64,
    command: rustcast_core::Command,
    values: Value,
    input_token: Option<u64>,
) -> Result<(), String> {
    if state.execution.any(|c|matches!(&c.destination,ExecutionDestination::Native{ui:owner,..} if owner.ptr_eq(&Arc::downgrade(ui)))) {return Err("A command is already running in this window.".into());}
    let origin = if state
        .configuration
        .current()
        .commands
        .iter()
        .any(|c| execution_identity(&command, c))
    {
        ExecutionOrigin::Saved
    } else if state
        .applications
        .iter()
        .any(|c| execution_identity(&command, c))
        && crate::applications::available(&state.configuration.current().commands, &command)
    {
        ExecutionOrigin::Discovered(state.applications_revision)
    } else if crate::fallback::is_shipped(&command)
        || (service_file(&command) && state.system.command(&command.id).is_some_and(|c|execution_identity(&command,&c))) {
        ExecutionOrigin::Service(state.configuration.revision)
    } else {
        return Err("Selection changed. Try again.".into());
    };
    if command.kind == "app"
        && crate::applications::disabled_target(
            &state.configuration.current().commands,
            &command.target,
        )
    {
        return Err("Command is disabled.".into());
    }
    let services = state
        .services
        .clone()
        .ok_or("Main-thread service is unavailable.")?;
    let trace = uuid();
    let serial = window
        .execution_serial
        .checked_add(1)
        .ok_or("Execution sequence exhausted.")?;
    let key = crate::connected::HideKey {
        trace: trace.clone(),
        epoch: window.epoch,
        dismissal,
        intent: window.input_intent,
        serial,
    };
    let token = ui.arm_open_hide(key.clone())?;
    let weak = Arc::downgrade(ui);
    let check = key.clone();
    let live: crate::execution::Live = Arc::new(move || {
        weak.upgrade().is_some_and(|ui| {
            ui.open_hide_live(&check) && input_token.is_none_or(|t| !ui.editor_cancelled(t))
        })
    });
    // Like the shipped GUI, workspace opening has no script-derived wall timer.
    // Cancellation/identity/stop gates and finite capacities still apply.
    let deadline: Option<Instant> = native_open_deadline(state);
    let dispatch = Arc::new(crate::workspace::Dispatch::default());
    let permit = crate::main_services::Permit::default();
    let revoked = permit.live();
    let logged_id =
        crate::activity::Activity::log_id(analytics_id(&command), &values, &state.configuration.paths.home);
    let context = ExecutionContext {
        outside: state.outside.guest,
        values: Value::Null,
        diagnostic_id: None,
        capture_result: None,
        initial_result: None,
        analytics: crate::analytics::Span::new(
            state.analytics.client(),
            analytics_id(&command),
            window.native_source,
        ),
        snippet_hide: None,
        destination: ExecutionDestination::Native {
            source: window.native_source,
            ui: Arc::downgrade(ui),
            epoch: window.epoch,
            dismissal,
            intent: window.input_intent,
            serial,
            input_token,
            result_origin: None,
        },
        command: command.clone(),
        file: state.configuration.file.clone(),
        trace: trace.clone(),
        logged_id: logged_id.clone(),
        log_secrets: log_secrets(&values),
        started: Instant::now(),
        origin,
        requested_key: None,
        _services: permit,
    };
    let grant = owner_grant(
        state.events.clone(),
        trace.clone(),
        live.clone(),
        deadline,
        false,
    );
    let hide_grant = owner_grant(
        state.events.clone(),
        trace.clone(),
        live.clone(),
        deadline,
        true,
    );
    let capture_grant = grant.clone();
    let capture_live = live.clone();
    let capture_services = services.clone();
    let capture_dispatch = dispatch.clone();
    let capture_revoked = revoked.clone();
    let mut template = answers::expanded(state, &command)?;
    if let Some(app) = menu::chosen_app(window, &command) {
        template.application_id = Some(app);
    }
    let reading = answers::Reading::new(state, &template);
    let prepare = Box::new(move || {
        let selection_live = capture_live.clone();
        let clipboard = if reading.needs.clipboard {
            capture_grant()?;
            capture_services.clipboard(deadline, capture_live, capture_revoked, capture_dispatch)?
        } else {
            None
        };
        let sources = reading.sources(clipboard, selection_live, deadline)?;
        prepare_cli_open(template, values, &sources)
    });
    let hide_live = live.clone();
    let hide_dispatch = dispatch.clone();
    let before = Box::new(move || {
        hide_grant()?;
        services.hide(token, deadline, hide_live, revoked, hide_dispatch)?;
        grant()
    });
    let mode = if state.fixture {
        #[cfg(feature = "test-tools")]
        {
            crate::execution::WorkspaceMode::Fixture(state.configuration.paths.home.clone())
        }
        #[cfg(not(feature = "test-tools"))]
        {
            unreachable!("Fixture requires test tools")
        }
    } else {
        crate::execution::WorkspaceMode::Production
    };
    match state.execution.admit_open_prepared_tracked(
        prepare, mode, false, live, deadline, before, dispatch, context,
    ) {
        Ok(_) => {
            window.execution_serial = serial;
            window.execution_effect = None;
            window.message.clear();
            window.session.actions_open = false;
            state.open_validation_stamp = None;
            state.activity.record(&trace, &logged_id, window.native_source, None);
            Ok(())
        }
        Err((error, mut context)) => {
            if let Some(span) = context.analytics.take() {
                span.finish(false, crate::analytics::failure_code(&error));
            }
            ui.cancel_open_hide();
            Err(error)
        }
    }
}
pub(super) fn native_open_deadline(state: &SharedState) -> Option<Instant> {
    #[cfg(feature = "test-tools")]
    if state.fixture {
        return std::env::var("RUYCAST_NATIVE_TEST_OPEN_DEADLINE_MS")
            .ok()
            .and_then(|v| v.parse::<u64>().ok())
            .filter(|v| *v > 0 && *v <= 5000)
            .map(|ms| Instant::now() + Duration::from_millis(ms));
    }
    let _ = state;
    None
}
