//! Starting a command: from a window, a hotkey or the command line.
use super::*;

pub(super) struct ExecutionContext {
    pub(super) diagnostic_id: Option<String>,
    pub(super) capture_result: Option<Value>,
    pub(super) initial_result: Option<u64>,
    pub(super) analytics: Option<crate::analytics::Span>,
    pub(super) snippet_hide: Option<SnippetHideOrigin>,
    pub(super) destination: ExecutionDestination,
    pub(super) command: rustcast_core::Command,
    pub(super) file: std::path::PathBuf,
    pub(super) trace: String,
    pub(super) logged_id: String,
    pub(super) log_secrets: Vec<String>,
    pub(super) started: Instant,
    pub(super) origin: ExecutionOrigin,
    pub(super) requested_key: Option<String>,
    /// A link started this, so what it shows waits for the person.
    pub(super) outside: bool,
    /// What a script of this window was run with, for its next step. Private.
    pub(super) values: Value,
    pub(super) _services: crate::main_services::Permit,
}
#[derive(Clone)]
pub(super) enum ExecutionOrigin {
    Clipboard(u64),
    Saved,
    /// Copy Link / Copy Path / Copy Template: the saved command whose raw target is copied.
    Copy(Box<rustcast_core::Command>),
    Discovered(u64),
    Utility,
    Service(u64),
}
pub(super) enum ExecutionDestination {
    Cli(crate::control::Envelope),
    Native {
        source: &'static str,
        ui: std::sync::Weak<Connection>,
        epoch: u64,
        dismissal: u64,
        intent: u64,
        serial: u64,
        input_token: Option<u64>,
        result_origin: Option<Arc<crate::script_session::Origin>>,
    },
}
impl ExecutionDestination {
    pub(super) fn source(&self) -> &'static str {
        match self {
            Self::Cli(_) => "cli",
            Self::Native { source, .. } => source,
        }
    }
}
impl ExecutionContext {
    pub(super) fn source(&self) -> &'static str {
        self.destination.source()
    }
}
pub(super) fn uuid() -> String {
    objc2::rc::autoreleasepool(|_| objc2_foundation::NSUUID::new().UUIDString().to_string())
}
#[allow(clippy::too_many_arguments)]
fn start_execution(
    state: &mut SharedState,
    command: rustcast_core::Command,
    prepared: rustcast_core::Command,
    values: &Value,
    destination: ExecutionDestination,
    live: crate::execution::Live,
    deadline: Option<Instant>,
    initial_result: Option<u64>,
) -> Result<(), String> {
    // What runs is judged with its real arguments and the files of this moment.
    let prepared = state.configuration.bound_now(&prepared);
    if let Err(error) = outside::may_start(state, &prepared) {
        if let ExecutionDestination::Cli(request) = destination {
            let _ = request.respond(json!({"ok":false,"error":error}));
        }
        return Err(error);
    }
    let trace = uuid();
    let logged_id =
        crate::activity::Activity::log_id(&command.id, values, &state.configuration.paths.home);
    let source = destination.source();
    let invocation_id = crate::execution::invocation_id(&command, &prepared);
    let diagnostic_id = crate::failure_context::invocation(&command, &prepared, &state.configuration.paths.home);
    // Only the exact trusted task-status router gets the private admission
    // channel. The writer itself grants only after identifying a Work source.
    let eligible = diagnostic_id.is_some() && matches!(prepared.arguments.get(1).map(String::as_str), Some("todo" | "backlog" | "in-progress" | "waiting" | "done" | "cancelled"));
    let (live, admission) = if let (true, ExecutionDestination::Native { ui, result_origin: None, .. }) = (eligible, &destination) {
        let granted = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let admitted = granted.clone();
        let hard_stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let gate = Arc::new(std::sync::Mutex::new(()));
        let guard_gate = gate.clone();
        let stopped = hard_stop.clone();
        let seconds = prepared.timeout.filter(|value| value.is_finite() && (0.1..=300.).contains(value)).unwrap_or(30.);
        let time_limit = Instant::now() + Duration::from_secs_f64(seconds);
        let time_limit = deadline.map_or(time_limit, |end| end.min(time_limit));
        let soft_live = live.clone();
        let weak = ui.clone();
        let authorize = Arc::new(move |socket: &mut std::os::unix::net::UnixStream, flag: &std::sync::atomic::AtomicBool| {
            let _guard = guard_gate.lock().unwrap_or_else(|p| p.into_inner());
            if stopped.load(std::sync::atomic::Ordering::Acquire) || Instant::now() >= time_limit {
                return Err(std::io::ErrorKind::Interrupted.into());
            }
            let ui = weak.upgrade().ok_or(std::io::ErrorKind::Interrupted)?;
            ui.authorize_writer(&|| soft_live() && !stopped.load(std::sync::atomic::Ordering::Acquire) && Instant::now() < time_limit, socket, flag)
        });
        let watched = live.clone();
        let protected: crate::execution::Live = Arc::new(move || admitted.load(std::sync::atomic::Ordering::Acquire) || watched());
        (protected, Some(crate::supervision::Admission { granted, authorize, hard_stop, gate }))
    } else { (live, None) };
    let context = ExecutionContext {
        diagnostic_id: diagnostic_id.clone(),
        capture_result: None,
        initial_result,
        analytics: crate::analytics::Span::new(
            state.analytics.client(),
            analytics_id(&command),
            source,
        ),
        snippet_hide: None,
        _services: Default::default(),
        destination,
        command,
        file: state.configuration.file.clone(),
        trace: trace.clone(),
        logged_id: logged_id.clone(),
        log_secrets: log_secrets(values),
        started: Instant::now(),
        origin: ExecutionOrigin::Saved,
        requested_key: None,
        outside: state.outside.guest,
        values: if source == "cli" { Value::Null } else { values.clone() },
    };
    match state
        .execution
        .admit(
            crate::execution::ScriptRequest { prepare: answers::script(state, &context.command, deadline), command: prepared, invocation_id, diagnostic_id, admission },
            source == "cli",
            live,
            deadline,
            context,
        )
    {
        Ok(_) => {
            state.activity.record(&trace, &logged_id, source, None);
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
pub(super) fn admit_request(
    state: &mut SharedState,
    window: &mut WindowRuntime,
    ui: Option<&Arc<Connection>>,
    request: crate::control::Envelope,
) {
    // Management actions run on the serialized owner, never a script worker.
    if let Some(id)=request.value["id"].as_str() {
        if let Ok((command,_))=resolve_command(state,window,id) {
            if crate::management_commands::dashboard(&command) {
                let command=command.clone();
                let values=request.value.get("values").cloned().unwrap_or_else(||json!({}));
                let validation=if !request.context.is_live(){Err("Request expired or was cancelled.".into())}else{crate::management_commands::validate_input(&command,&values)};
                let run=validation.is_ok().then(||ManagementRun::begin(state,&command,"cli",&values));
                let result=validation.and_then(|()|if let Some(target)=ui.and_then(|u|u.peer()) {target.action(crate::connected::Action::OpenDashboard);Ok(())}else{Err("Settings window is unavailable.".into())});
                let value=if let Some(run)=run{run.finish(state,&command,"cli",&result)}else{match result {Ok(())=>json!({"ok":true}),Err(error)=>json!({"ok":false,"error":error})}};
                let _=request.respond(value);return;
            }
        }
    }
    if let Some(command)=request.value["id"].as_str().and_then(|id|resolve_command(state,window,id).ok()).map(|(c,origin)|(c.clone(),origin)).filter(|(c,_)|utilities::recognizes(c)) {
        let (command,origin)=command;
        let values=request.value.get("values").cloned().unwrap_or_else(||json!({}));
        if let Err(error)=crate::management_commands::validate_input(&command,&values){let _=request.respond(json!({"ok":false,"error":error}));return;}
        if utilities::kind(&command.target).is_some(){
            window.native_source="cli";
            if let Some(ui)=ui {
                let (_,account)=utilities::open_command(state,window,ui,&command,request.context.received_at(),&values);
                window.after_publish(move |state,_| {
                    let _=request.respond(match account(state){(Ok(()),_)=>json!({"ok":true,"result":{"state":"opened"}}),(Err(error),trace)=>json!({"ok":false,"error":error,"diagnosticID":trace})});
                });
                return;
            }
            let value={let run=ManagementRun::begin(state,&command,"cli",&values);run.finish(state,&command,"cli",&Err("The palette is unavailable in headless mode.".into()))};
            let _=request.respond(value);return;
        }
        let context=request.context.clone();let deadline=Some(context.deadline());let requested_key=request.value["id"].as_str().map(command_key);
        let hide=ui.map(|ui|SnippetHideOrigin::capture(ui,None));let check=hide.clone();
        let revoked=window.utility.revoked.clone();let bound=ui.is_some();
        let live=Arc::new(move||context.is_live()&&(!bound||!revoked.load(std::sync::atomic::Ordering::Acquire))&&check.as_ref().is_none_or(SnippetHideOrigin::live));
        let _=utilities::start(state,command,values,ExecutionDestination::Cli(request),origin,requested_key,live,deadline,hide);return;
    }
    let prepare = || -> Result<_, String> {
        let id = request.value["id"].as_str().ok_or("Missing command id.")?;
        let (command, origin) = resolve_command(state, window, id)?;
        let values = request
            .value
            .get("values")
            .cloned()
            .unwrap_or_else(|| json!({}));
        if values
            .as_object()
            .is_none_or(|m| m.values().any(|v| !v.is_string()))
        {
            return Err("Input values must be strings.".into());
        }
        if ["app", "url", "path", "snippet"].contains(&command.kind.as_str()) {
            crate::execution::budget(&command, None)?;
            Ok((command.clone(), None, values, origin))
        } else {
            let prepared = crate::execution::prepare(&command, &values)?;
            Ok((command.clone(), Some(prepared), values, origin))
        }
    };
    match prepare() {
        Ok((command, None, values, origin)) => {
            if command.kind == "snippet" {
                let context = request.context.clone();
                let deadline = Some(context.deadline());
                let requested_key = request.value["id"].as_str().map(command_key);
                let hide = ui.map(|ui| SnippetHideOrigin::capture(ui, None));
                let check = hide.clone();
                let live: crate::execution::Live = Arc::new(move || {
                    context.is_live() && check.as_ref().is_none_or(SnippetHideOrigin::live)
                });
                let _ = start_snippet(
                    state,
                    command,
                    values,
                    ExecutionDestination::Cli(request),
                    origin,
                    requested_key,
                    live,
                    deadline,
                    hide,
                );
            } else {
                start_cli_open(state, command, origin, values, request);
            }
        }
        Ok((command, Some(prepared), values, _)) => {
            let context = request.context.clone();
            let deadline = context.deadline();
            let _ = start_execution(
                state,
                command,
                prepared,
                &values,
                ExecutionDestination::Cli(request),
                Arc::new(move || context.is_live()),
                Some(deadline),
                None,
            );
        }
        Err(error) => {
            let _ = request.respond(json!({"ok":false,"error":error}));
        }
    }
}
pub(super) fn admit_native(
    state: &mut SharedState,
    window: &mut WindowRuntime,
    ui: &Arc<Connection>,
    dismissal: u64,
) -> Result<(), String> {
    admit_chosen(state, window, ui, dismissal)
}
pub(super) fn admit_chosen(
    state: &mut SharedState,
    window: &mut WindowRuntime,
    ui: &Arc<Connection>,
    dismissal: u64,
) -> Result<(), String> {
    if ui.latest_dismissal() != dismissal || ui.stop_requested() {
        return Err("Request expired or was cancelled.".into());
    }
    let weak = Arc::downgrade(ui);
    if state
        .execution
        .any(|c| matches!(&c.destination,ExecutionDestination::Native{ui,..} if ui.ptr_eq(&weak)))
    {
        return Err("A command is already running in this window.".into());
    }
    window.native_source = "launcher";
    window.choice = None;
    if answers::activate(state, window, ui, dismissal)? {
        return Ok(());
    }
    window.choice = answers::choice(window, ui);
    let admitted = admit_selected(state, window, ui, dismissal);
    if admitted.is_err() {
        window.choice = None;
    }
    admitted
}
fn admit_selected(
    state: &mut SharedState,
    window: &mut WindowRuntime,
    ui: &Arc<Connection>,
    dismissal: u64,
) -> Result<(), String> {
    let selected = window.session.selected().ok_or("No command selected.")?;
    if utilities::recognizes(selected){let command=selected.clone();return admit_native_command(state,window,ui,dismissal,command);}
    if selected.input_prompt.is_none()&&system::builtins::known(selected){let command=selected.clone();return system::builtins::native(state,window,ui,&command,&json!({}),None);}
    if service_file(selected) && state.system.command(&selected.id).is_some_and(|c|execution_identity(selected,&c)){let command=selected.clone();return start_native_open(state,window,ui,dismissal,command,json!({}),None);}
    if (selected.kind=="window" && selected.input_prompt.is_none()) || system::ephemeral(selected) || crate::system_search::apple_shortcuts::recognizes(selected) {
        let command=selected.clone();return system::start_native(state,window,ui,&command);
    }
    let command = crate::management_commands::catalog(&state.configuration.current().commands).into_iter().chain(state.applications.iter().cloned()).find(|c|execution_identity(selected,c)).ok_or("Selection changed. Try again.")?;
    admit_native_command(state, window, ui, dismissal, command)
}
pub(super) fn admit_native_command(
    state: &mut SharedState,
    window: &mut WindowRuntime,
    ui: &Arc<Connection>,
    dismissal: u64,
    command: rustcast_core::Command,
) -> Result<(), String> {
    window.failure_report = None;
    if command.enabled == Some(false) {
        return Err("Command is disabled.".into());
    }
    if utilities::recognizes(&command)&&utilities::kind(&command.target).is_some()&&command.input_prompt.is_none(){
        crate::management_commands::validate_input(&command,&json!({}))?;
        return utilities::show_command(state,window,ui,&command,Instant::now(),&json!({}));
    }
    if crate::management_commands::dashboard(&command) && command.input_prompt.is_none() {
        crate::management_commands::validate_input(&command,&json!({}))?;
        let run=ManagementRun::begin(state,&command,window.native_source,&json!({}));
        let target=if ui.is_management {Some(ui.clone())} else {ui.peer()};
        let result=target.ok_or_else(||"Settings window is unavailable.".to_string()).map(|target| {
            target.action(crate::connected::Action::OpenDashboard);
            if !ui.is_management {window.session.visible=false;window.session.actions_open=false;}
        });
        run.finish(state,&command,window.native_source,&result);
        learn(state,window,&command.id,result.is_ok());
        return result;
    }
    if command.input_prompt.is_none()&&system::builtins::known(&command){return system::builtins::native(state,window,ui,&command,&json!({}),None);}
    if crate::system_search::apple_shortcuts::recognizes(&command) || system::ephemeral(&command) { return system::start_native(state,window,ui,&command); }
    let workspace = matches!(command.kind.as_str(), "app" | "url" | "path" | "snippet" | "window") || system::builtins::known(&command);
    if !workspace && !crate::management_commands::dashboard(&command) && !utilities::recognizes(&command) {
        crate::execution::eligible(&command)?;
    }
    crate::execution::budget(&command, None)?;
    if matches!(command.kind.as_str(), "url" | "snippet") {
        let command = command.clone();
        return request_fields(state, window, ui, &command, false);
    }
    let form = crate::outside::form(&command);
    if command.input_prompt.is_some() || form.is_some() {
        if window.native_source == "hotkey" && !window.session.visible {
            window.show(Some(""), Instant::now(), ui)?;
            window.native_source = "hotkey";
        }
        if let Some(fields) = form {
            let fields = recalled(state, &command, fields);
            window.editing.open_template(&state.configuration, &command, fields);
        } else {
            window.editing.open(&state.configuration, &command, crate::actions::Mode::Input);
            window.editing.set_run_inline(window.editing.token().expect("input opened"), true);
        }
        window.editing.capture_input(window.editing.token().expect("input opened"));
        window.editing.set_open_in(menu::chosen_app(window, &command));
        window.session.actions_open = false;
        window.message.clear();
        return Ok(());
    }
    let values = json!({});
    let prepared = if workspace || utilities::recognizes(&command) {
        command.clone()
    } else {
        crate::execution::prepare(&command, &values)?
    };
    let command = command.clone();
    begin_native_job(
        state, window, ui, dismissal, command, prepared, &values, None, None,
    )
}
/// Starts a command in a window. What a link began stays from outside, also
/// after its form or its list of choices.
#[allow(clippy::too_many_arguments)]
pub(super) fn begin_native_job(
    state: &mut SharedState,
    window: &mut WindowRuntime,
    ui: &Arc<Connection>,
    dismissal: u64,
    command: rustcast_core::Command,
    prepared: rustcast_core::Command,
    values: &Value,
    input_token: Option<u64>,
    result_origin: Option<crate::script_session::Origin>,
) -> Result<(), String> {
    let before = state.outside.guest;
    state.outside.guest |= input_token.is_some_and(|token| window.editing.is_from_link(token))
        || result_origin.as_ref().is_some_and(crate::script_session::Origin::outside);
    let started = start_native_job(state, window, ui, dismissal, command, prepared, values, input_token, result_origin);
    state.outside.guest = before;
    started
}
#[allow(clippy::too_many_arguments)]
fn start_native_job(
    state: &mut SharedState,
    window: &mut WindowRuntime,
    ui: &Arc<Connection>,
    dismissal: u64,
    command: rustcast_core::Command,
    prepared: rustcast_core::Command,
    values: &Value,
    input_token: Option<u64>,
    result_origin: Option<crate::script_session::Origin>,
) -> Result<(), String> {
    if ui.latest_dismissal() != dismissal
        || ui.stop_requested()
        || input_token.is_some_and(|t| ui.editor_cancelled(t))
    {
        return Err("Request expired or was cancelled.".into());
    }
    if !outside::admit_native(state, window, &command, values, input_token, result_origin.is_some())? {
        return Ok(());
    }
    if let Some(app) = input_token.and_then(|token| window.editing.open_in(token)) {
        window.open_in = Some((command.id.clone(), app));
        let result = start_native_open(state, window, ui, dismissal, command, values.clone(), input_token);
        window.open_in = None;
        return result;
    }
    if crate::management_commands::dashboard(&command) {
        crate::management_commands::validate_input(&command,values)?;
        let run=ManagementRun::begin(state,&command,window.native_source,values);
        let target=if ui.is_management{Some(ui.clone())}else{ui.peer()};
        let result=target.ok_or_else(||"Settings window is unavailable.".to_string()).map(|target|{
            target.action(crate::connected::Action::OpenDashboard);
            if let Some(token)=input_token{window.editing.cancel(token);}
            if !ui.is_management{window.session.visible=false;window.session.actions_open=false;}
        });
        run.finish(state,&command,window.native_source,&result);
        learn(state,window,&command.id,result.is_ok());
        return result;
    }
    if crate::system_search::apple_shortcuts::recognizes(&command) || system::ephemeral(&command) {
        return system::start_native_values(state,window,ui,&command,values,input_token);
    }
    if utilities::recognizes(&command){return utilities::start_native(state,window,ui,dismissal,command,values.clone(),input_token);}
    if system::builtins::known(&command){return system::builtins::native(state,window,ui,&command,values,input_token);}
    if command.kind=="window" {crate::builtin_effects::validate(&command,values)?;return system::start_native_values(state,window,ui,&command,values,input_token);}
    if command.kind == "snippet" {
        return start_native_snippet(
            state,
            window,
            ui,
            dismissal,
            command,
            values.clone(),
            input_token,
        );
    }
    if matches!(command.kind.as_str(), "app" | "url" | "path") {
        return start_native_open(
            state,
            window,
            ui,
            dismissal,
            command,
            values.clone(),
            input_token,
        );
    }
    let result_origin = result_origin.map(Arc::new);
    let weak = Arc::downgrade(ui);
    if state
        .execution
        .any(|c| matches!(&c.destination, ExecutionDestination::Native{ui,..} if ui.ptr_eq(&weak)))
    {
        return Err("A command is already running in this window.".into());
    }
    let serial = window.execution_serial.wrapping_add(1);
    let destination = ExecutionDestination::Native {
        source: window.native_source,
        ui: weak.clone(),
        epoch: window.epoch,
        dismissal,
        intent: window.input_intent,
        serial,
        input_token,
        result_origin: result_origin.clone(),
    };
    let initial_result = window.results.token().filter(|t| {
        window.results.command_id(*t) == Some(command.id.as_str())
    });
    start_execution(
        state,
        command,
        prepared,
        values,
        destination,
        Arc::new(move || {
            weak.upgrade().is_some_and(|ui| {
                !ui.stop_requested()
                    && ui.latest_dismissal() == dismissal
                    && input_token.is_none_or(|t| !ui.editor_cancelled(t))
                    && result_origin
                        .as_ref()
                        .is_none_or(|o| !ui.result_cancelled(o.token()))
            })
        }),
        None,
        initial_result,
    )?;
    window.execution_serial = serial;
    window.execution_effect = None;
    if window.native_source != "hotkey" {
        window.session.visible = true;
    }
    window.session.actions_open = false;
    window.message.clear();
    Ok(())
}
