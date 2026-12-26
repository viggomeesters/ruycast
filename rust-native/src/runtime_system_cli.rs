//! Searches and actions of macOS for the command line.
use super::*;

pub(super) fn shutdown_cli_response(done: Option<Result<Value, String>>) -> Value {
    match done {
        Some(Ok(value)) => value,
        Some(Err(error)) if error == os::CANCELLED => json!({"ok":false,"code":"interrupted","cancellationReason":"unknown","error":"Action interrupted; its outcome may be unknown. Check before retrying."}),
        Some(Err(error)) => json!({"ok":false,"error":error}),
        None => pending_action_response(None, false, &[("shutdown", true)]),
    }
}
pub(super) struct Cli {
    pub(super) request: crate::control::Envelope,
    pub(super) pending: CliPending,
    pub(super) scope: Scope,
    pub(super) revision: u64,
    pub(super) record: Option<ActionRecord>,
}
pub(super) enum CliPending {
    Builtin(Pending<()>,&'static str),
    Search(Pending<Results>),
    Action(Pending<()>),
    Layout(Pending<rustcast_core::Frame>),
    Monitor(Pending<crate::resource_sampler::Snapshot>),
}
pub(in crate::runtime) fn cli_search(state: &mut SharedState, request: crate::control::Envelope) -> bool {
    let Some(scope) = request.value["mode"]
        .as_str()
        .or(request.value["scope"].as_str())
        .and_then(Scope::parse)
        .or_else(|| {
            request
                .value
                .get("mode")
                .is_none()
                .then_some(Scope::MainTabs)
        })
    else {
        return false;
    };
    if scope == Scope::MainTabs && !state.system.main_tabs_enabled {
        let limit = request.value["limit"].as_i64().unwrap_or(100).max(0) as usize;
        let rows = local(state, request.value["query"].as_str().unwrap_or(""), limit);
        let _ = request.respond(json!({"ok":true,"result":rows}));
        return true;
    }
    let revision = state.configuration.revision;
    let config = state.system.pin(revision);
    if state.system.cli.len() >= 8 {
        if scope==Scope::MainTabs && request.context.is_live() && config.load(Ordering::Acquire)==revision {
            let query=request.value["query"].as_str().unwrap_or("");
            let limit=request.value["limit"].as_i64().unwrap_or(100).max(0) as usize;
            let rows=local(state,query,limit);
            let _=request.respond(json!({"ok":true,"result":rows}));
        } else {
            let _=request.respond(json!({"ok":false,"error":"System search is busy. Refresh to retry."}));
        }
        return true;
    }
    if scope == Scope::Files {
        look_at_index(state);
    }
    let context = request.context.clone();
    let ticket = Ticket {
        deadline: (Instant::now() + scope.budget()).min(context.deadline()),
        live: Arc::new(move || context.is_live() && config.load(Ordering::Acquire) == revision),
    };
    match state.system.service.search_with_foreground(
        scope,
        request.value["query"].as_str().unwrap_or("").into(),
        state.system.previous(),
        state.services.as_ref().map(|s| s.system.clone()),
        ticket,
        wake(state),
    ) {
        Ok(pending) => state.system.cli.push(Cli {
            request,
            pending: CliPending::Search(pending),
            scope,
            revision,
            record: None,
        }),
        Err(_) if scope==Scope::MainTabs
            && request.context.is_live()
            && state.system.revision.load(Ordering::Acquire)==revision => {
            // Main tabs are optional: a busy provider must not block the
            // current CLI query's local results. Dedicated modes stay strict.
            let query=request.value["query"].as_str().unwrap_or("");
            let limit=request.value["limit"].as_i64().unwrap_or(100).max(0) as usize;
            let rows=local(state,query,limit);
            let _=request.respond(json!({"ok":true,"result":rows}));
        }
        Err(e) => {
            let _ = request.respond(json!({"ok":false,"error":e}));
        }
    }
    true
}
pub(in crate::runtime) fn cli_execute(
    state: &mut SharedState,
    request: crate::control::Envelope,
) -> Result<(), crate::control::Envelope> {
    let id = request.value["id"].as_str().unwrap_or("");
    let key = command_key(id);
    if state
        .configuration
        .current()
        .commands
        .iter()
        .any(|c| c.enabled == Some(false) && name_matches(c, &key))
    {
        let _ = request.respond(json!({"ok":false,"error":"Command is disabled."}));
        return Ok(());
    }
    let command = state
        .configuration
        .current()
        .commands
        .iter()
        .find(|c| name_matches(c, &key))
        .cloned()
        .or_else(|| state.system.command(&key))
        .or_else(||crate::management_commands::catalog(&state.configuration.current().commands).into_iter().find(|c|name_matches(c,&key)));
    let Some(command) = command.filter(|c| c.kind=="window" || ephemeral(c) || os::apple_shortcuts::recognizes(c))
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
    if let Err(error) = crate::management_commands::validate_input(&command, &values) {
        let _ = request.respond(json!({"ok":false,"error":error}));
        return Ok(());
    }
    let force = request.value["forceQuit"] == true;
    if force && (request.value["confirmed"] != true || !command.target.starts_with("system.kill:")) {
        let _ = request.respond(json!({"ok":false,"error":"Force Quit needs a listed process and --confirm."}));
        return Ok(());
    }
    let budget = match action_budget(&command) {
        Ok(budget) => budget,
        Err(error) => {
            let _ = request.respond(json!({"ok":false,"error":error}));
            return Ok(());
        }
    };
    if command.kind=="window" && !arrangement(&command) {
        if let Err(e)=crate::builtin_effects::validate(&command,&request.value["values"]){let _=request.respond(json!({"ok":false,"error":e}));return Ok(());}
        let revision=state.configuration.revision;let config=state.system.pin(revision);let context=request.context.clone();
        let ticket=Ticket{deadline:context.deadline().min(Instant::now()+Duration::from_secs(3)),live:Arc::new(move||context.is_live()&&config.load(Ordering::Acquire)==revision)};
        let result=if state.system.cli.len()>=8{Err("System action is busy. Try again.".into())}else{state.system.service.layout(command.target.clone(),1,state.system.previous(),state.services.as_ref().map(|s|s.system.clone()),ticket,wake(state))};
        match result{Ok(pending)=>{let record=record_start(state,&command,"cli",&values);state.system.cli.push(Cli{request,pending:CliPending::Layout(pending),scope:Scope::MainTabs,revision,record:Some(record)});},Err(e)=>{let _=request.respond(json!({"ok":false,"error":e}));}}
        return Ok(());
    }
    let revision = state.configuration.revision;
    let config = state.system.pin(revision);
    let context = request.context.clone();
    let shortcut = os::apple_shortcuts::recognizes(&command);
    if shortcut {
        if let Err(error) = context.bind_shortcut() {
            let _ = request.respond(json!({"ok":false,"error":error}));
            return Ok(());
        }
    }
    let ticket = Ticket {
        deadline: context.deadline().min(Instant::now() + budget),
        live: Arc::new(move || context.is_live() && config.load(Ordering::Acquire) == revision),
    };
    let result = if state.system.cli.len() >= 8 {
        Err("System search is busy. Refresh to retry.".into())
    } else if force {
        state.system.service.force_quit(command.target.clone(), ticket, wake(state))
    } else if shortcut {
        state
            .system
            .service
            .run_shortcut(command.arguments[1].clone(), ticket, wake(state))
    } else if arrangement(&command) {
        arrange(state, &command, ticket)
    } else {
        // The request must explicitly carry the original captured foreground
        // identity for menu effects. No caller PID or title grants authority.
        let previous = request
            .value
            .get("foreground")
            .cloned()
            .and_then(|v| serde_json::from_value::<os::Identity>(v).ok());
        match state.system.activate(
            state,
            command
                .target
                .starts_with("system.menu:")
                .then_some(previous)
                .flatten(),
        ) {
            Ok(activate) => state.system.service.execute(
                command.target.clone(),
                previous,
                ticket,
                activate,
                wake(state),
            ),
            Err(e) => Err(e),
        }
    };
    match result {
        Ok(pending) => {
            let record = record_start(state, &command, "cli", &values);
            state.system.cli.push(Cli {
                request,
                pending: CliPending::Action(pending),
                scope: Scope::MainTabs,
                revision,
                record: Some(record),
            });
        }
        Err(e) => {
            let _ = request.respond(json!({"ok":false,"error":e}));
        }
    }
    Ok(())
}
pub(in crate::runtime) fn poll_cli(state: &mut SharedState) {
    if let Some(result)=state.system.monitor_effect.as_ref().and_then(|(_,pending)|pending.poll()){let(token,_)=state.system.monitor_effect.take().unwrap();if let Err(error)=result{state.system.monitor.fail(token,error);}}
    let event=wake(state);state.system.monitor.tick(&state.system.service,state.system.sampler_source.clone(),event);
    state.system.pin(state.configuration.revision);
    state.system.service.reap();
    collect_index(state);
    let mut remaining = vec![];
    for mut job in std::mem::take(&mut state.system.cli) {
        let changes = [
            ("scope", !job.request.context.is_live()),
            ("configuration", job.revision != state.configuration.revision && !matches!(job.pending,CliPending::Builtin(_,"reloaded"))),
        ];
        if changes.iter().any(|(_, changed)| *changed) {
            let error = "Action interrupted; its outcome may be unknown. Check before retrying.";
            let mut response=json!({"ok":false,"code":"interrupted","cancellationReason":interruption_reason(&changes),"error":error});
            // Nobody stopped it when its time was up.
            if Instant::now() >= job.request.context.deadline() {
                response = json!({"ok":false,"code":"timeout","error":"Action timed out; its outcome may be unknown. Check before retrying."});
            }
            if let Some(record)=job.record.take(){let _=record_finish(state,record,&mut response,false);}
            let _ = job.request.respond(response);
            continue;
        }
        let response = match &job.pending {
            CliPending::Builtin(p,state)=>p.poll().map(|r|r.map(|_|json!({"ok":true,"result":{"state":state}}))),
            CliPending::Search(_) if job.scope == Scope::Files && state.system.index_is_near() => None,
            CliPending::Search(p) => p.poll().map(|r| {
                let r = if job.scope == Scope::MainTabs {
                    r.or_else(|_| Ok(Results::default()))
                } else {
                    r
                };
                r.map(|mut r| {
                    state.system.remember(&r);
                    let q = job.request.value["query"].as_str().unwrap_or("");
                    let limit = job.request.value["limit"].as_i64().unwrap_or(100).max(0) as usize;
                    r.commands = combine(state, job.scope, q, &r, 0, limit);
                    let mut value = json!({"ok":true,"result":r.json()});
                    if job.request.value["processDetails"]==true {value["result"]=Value::Array(r.commands.iter().filter_map(|c|match r.metadata.get(&c.id){Some(os::Metadata::Process{process})=>Some(json!({"command":c,"metrics":process})),_=>None}).collect());}
                    if job.scope == Scope::Files {
                        value["fileIndexWarning"] = json!(state.system.file_index().warning());
                    }
                    if let Some(a) = r.foreground {
                        value["foreground"] = json!(a.identity);
                    }
                    value
                })
            }),
            CliPending::Action(p) => p
                .poll()
                .map(|r| r.map(|_| json!({"ok":true,"result":{"state":"completed"}}))),
            CliPending::Layout(p)=>p.poll().map(|r|r.map(|frame|json!({"ok":true,"result":frame}))),
            CliPending::Monitor(p)=>p.poll().map(|r|r.map(|sample|json!({"ok":true,"result":sample}))),
        };
        if let Some(r) = response {
            let mut response=r.unwrap_or_else(|e|json!({"ok":false,"error":e}));
            if let Some(record) = job.record.take() {
                let _ = record_finish(state, record, &mut response, true);
            }
            let _ = job
                .request
                .respond(response);
        } else {
            remaining.push(job);
        }
    }
    state.system.cli = remaining;
}
pub(in crate::runtime) fn cli_monitor(state:&mut SharedState,request:crate::control::Envelope){
    if state.system.cli.len()>=8{let _=request.respond(json!({"ok":false,"error":"System Monitor is busy. Try again."}));return;}
    let revision=state.configuration.revision;let config=state.system.pin(revision);let context=request.context.clone();
    let ticket=Ticket{deadline:context.deadline().min(Instant::now()+Duration::from_secs(3)),live:Arc::new(move||context.is_live()&&config.load(Ordering::Acquire)==revision)};
    let sampler=state.system.monitor_cli.clone();let source=state.system.sampler_source.clone();
    match state.system.service.resource(ticket,wake(state),move|ticket|{ticket.check()?;let sample=sampler.lock().unwrap_or_else(|p|p.into_inner()).sample(&*source);ticket.check()?;Ok(sample)}){
        Ok(pending)=>state.system.cli.push(Cli{request,pending:CliPending::Monitor(pending),scope:Scope::MainTabs,revision,record:None}),Err(error)=>{let _=request.respond(json!({"ok":false,"error":error}));}
    }
}
pub(in crate::runtime) fn cli_open_builtin(state:&mut SharedState,window:&mut WindowRuntime,ui:Option<&Arc<Connection>>,request:crate::control::Envelope)->Result<(),crate::control::Envelope>{
    let outside=request.value["outside"]==true;let before=window.shown();
    let opened=builtins::cli(state,window,ui,request);
    if outside&&window.shown()!=before{window.arrive();}
    opened
}
