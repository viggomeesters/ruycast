//! Requests of the command line and of `ruycast mcp`, one by one.
use super::*;

/// Answers a request, or starts what will answer it. False when nothing else
/// has to follow in this pass of the loop.
pub(super) fn handle(state: &mut SharedState, windows: Windows, observer: &ConfigurationObserver, replies: &mut Replies, request: crate::control::Envelope, admitted: bool) -> bool {
    let Windows { palette, management, ui, management_ui } = windows;
    if !request.context.is_live() {
        let _ = request
            .respond(json!({"ok":false,"error":"Request expired or was cancelled."}));
        return false;
    }
    let mut request=match utilities::request(state,request){Ok(())=>return false,Err(request)=>request};
    if request.value["op"]=="monitor" {system::cli_monitor(state,request);return false;}
    if request.value["op"]=="show" && request.value["mode"]=="monitor" {
        let result=if ui.is_some(){state.system.monitor.open()}else{Err("The monitor window is unavailable in headless mode. Use ruycast monitor for data.".into())};
        if result.is_ok(){palette.session.visible=false;}
        let _=request.respond(result.map(|_|json!({"ok":true,"result":{"state":"opened"}})).unwrap_or_else(|e|json!({"ok":false,"error":e})));return false;
    }
    if request.value["op"] == "reload" {
        state.admit_cli_reload(request);
        return false;
    }
    if request.value["op"] == "config.directory" {
        let Some(directory) = request.value["directory"].as_str().map(str::to_owned)
        else {
            let _ = request
                .respond(json!({"ok":false,"error":"Missing configuration folder."}));
            return false;
        };
        let check = request.context.clone();
        let publication = request.context.configuration_publication();
        let result=state.writer.as_mut().expect("runtime writer").start(&state.configuration,Arc::new(move||check.is_live()),false,move |store|{store.bind_publication(publication); let receipt=store.relocate(&directory)?;Ok(ConfigPayload::response(json!({"ok":true,"result":{"directory":store.file.parent(),"path":store.file,"originalRetained":true},"durabilityWarning":receipt.warning})))});
        if let Err(error) = result {
            let _ = request.respond(json!({"ok":false,"error":error}));
        } else {
            state.config_context = Some(ConfigContext::Cli(request));
        }
        return false;
    }
    #[cfg(feature = "test-tools")]
    if state.fixture && request.value["op"] == "workspace.fixture.delay" {
        if !crate::workspace::fixture_installed(&state.configuration.paths.home) {
            let _ = request
                .respond(json!({"ok":false,"error":"Fixture boundary missing."}));
            return false;
        }
        let _ = std::fs::write(
            state
                .configuration
                .paths
                .home
                .join("owner-open-delay-started"),
            b"entered",
        );
        std::thread::sleep(Duration::from_millis(500));
        let _ = request.respond(json!({"ok":true,"result":{"ownDelayCompleted":true}}));
        return false;
    }
    if request.value["op"] == "native.test"
        && cfg!(feature = "test-tools")
        && ui.is_some_and(|ui| ui.hidden_tests)
    {
        probe(state, palette, management, ui, management_ui, request);
        return false;
    }
    if request.value["op"] == "native.delay"
        && cfg!(feature = "test-tools")
        && ui.is_some_and(|ui| ui.hidden_tests)
    {
        delay(state, ui, request);
        return false;
    }
    if request.value["op"].as_str().is_some_and(|op|op.starts_with("clipboard.")) {
        clipboard_request(state,palette,ui,request);
        return false;
    }
    #[cfg(feature="test-tools")]
    if state.fixture && request.value["op"]=="system.fixture" {let response=system::fixture(state,&request.value);let _=request.respond(response);return false;}
    if request.value["op"]=="processes" {request.value["op"]=json!("search");request.value["mode"]=json!("processes");request.value["processDetails"]=json!(true);system::cli_search(state,request);return false;}
    #[cfg(feature="test-tools")]
    if state.fixture&&request.value["op"]=="permissions.fixture" {
        let reply=match(request.value["accessibility"].as_bool(),request.value["inputMonitoring"].as_bool(),request.value["raycastRunning"].as_bool()){
            (Some(accessibility),Some(input_monitoring),Some(raycast_running))=>json!({"ok":state.permissions.set_fixture(crate::permissions::Snapshot{accessibility,input_monitoring,raycast_running})}),
            _=>json!({"ok":false,"error":"Owned permission values must be booleans."}),
        };let _=request.respond(reply);return false;
    }
    #[cfg(feature="test-tools")]
    if state.fixture&&request.value["op"]=="welcome.fixture" {
        let set=state.welcome.set_fixture(request.value["symbolicHotkeys"].clone(),request.value["inputSources"].as_u64().unwrap_or(1) as usize);management.stamp=None;
        let _=request.respond(json!({"ok":set}));return false;
    }
    if request.value["op"] == "search" && (request.value["mode"].as_str().or(request.value["scope"].as_str()).is_none_or(|s|crate::system_search::Scope::parse(s).is_some())) {
        system::cli_search(state,request);
        return false;
    }
    if let Some(error) = menu::refused_app(state, palette, &request.value) {
        let _ = request.respond(json!({"ok":false,"error":error}));
        return false;
    }
    let request = if admitted { request } else { match outside::request(state, palette, ui, request) { Some(request) => request, None => return false } };
    if request.value["outside"] == true {
        if let Some((command, _)) = request.value["id"].as_str().and_then(|id| resolve_command(state, palette, id).ok()).map(|(command, origin)| (command.clone(), origin)) {
            outside::opens_page(state, &command);
        }
    }
    let request = if request.value["op"] == "execute" {match system::cli_open_builtin(state,palette,ui,request){Ok(())=>return false,Err(r)=>r}}else{request};
    let request = if request.value["op"] == "execute" { match system::cli_execute(state,request) {Ok(())=>return false,Err(r)=>r} }else{request};
    if request.value["op"] == "execute" && request.value["dryRun"] != true {
        admit_request(state, palette, ui, request);
        return false;
    }
    let mut value = if let (Some("show"), Some(main_ui)) =
        (request.value["op"].as_str(), ui)
    {
        show(state, palette, management, main_ui, management_ui, &request)
    } else {
        dispatch(
            state,
            palette,
            &request.value,
            observer,
            ui.is_none(),
        )
    };
    if let Some(ui) = ui {
        palette.publish(state, ui);
    }
    if let Some(ui) = management_ui {
        management.publish(state, ui);
    }
    if request.value["op"] == "status" {
        if let Some(ui) = ui {
            value["result"]["nativeUI"] = palette.status(ui);
        }
        if let Some(ui) = management_ui {
            value["result"]["managementUI"] = management.status(ui);
        }
    }
    if value["ok"] == true
        && matches!(
            request.value["op"].as_str(),
            Some("analytics.settings" | "analytics.reset")
        )
    {
        match state.analytics.client().flush_async() {
            Ok(done) => {
                let reset = request.value["op"] == "analytics.reset";
                replies.analytics.push((request, done, reset));
                return false;
            }
            Err(error) => {
                value = analytics_unconfirmed();
                value["reason"] = json!(error);
            }
        }
    }
    replies.quit = request.value["op"] == "quit";
    if replies.quit {
        if let Some(worker) = &mut state.clipboard_queries { worker.stop(); }
        state.execution.cancel_all();
        palette.retire_creation();
        management.retire_creation();
        if let Some(writer) = &state.writer {
            writer.stop();
        }
        state.cancel_configuration_reply(&mut replies.deliveries);
    }
    let delivered = request.respond(value);
    if replies.quit {
        let _ = delivered.recv_timeout(Duration::from_secs(3));
    }
    true
}
/// Opens one of the views that `ruycast show` can name.
pub(super) fn show(state: &mut SharedState, palette: &mut WindowRuntime, management: &mut WindowRuntime, main_ui: &Arc<Connection>, management_ui: Option<&Arc<Connection>>, request: &crate::control::Envelope) -> Value {
    if request.value["mode"] == "clipboard" {
        match show_clipboard(state,palette,main_ui,request.context.received_at()){Ok(())=>json!({"ok":true,"result":{"state":"opened"}}),Err(error)=>json!({"ok":false,"error":error})}
    } else if request.value["mode"].as_str().and_then(crate::session::LauncherScope::parse).is_some() {
        match show_launcher_scope(palette, main_ui, request.value["mode"].as_str().unwrap(), request.value["query"].as_str(), request.context.received_at()) {
            Ok(()) => json!({"ok":true,"result":{"state":"opened"}}),
            Err(error) => json!({"ok":false,"error":error}),
        }
    } else if request.value["mode"] == "analytics" {
        if let Some(target)=&management_ui {
            target.action(Action::OpenDashboard);
            main_ui.action(Action::Key("cancelOperation:".into()));
            palette.session.visible=false;
            json!({"ok":true,"result":{"state":"opened"}})
        } else { json!({"ok":false,"error":"Settings window is unavailable."}) }
    } else if request.value["mode"] == "welcome" {
        match management_ui.ok_or_else(||"Settings window is unavailable.".to_owned()).and_then(|ui|welcome::open_page(state,management,"welcome",request.context.received_at(),ui)) {
            Ok(()) => json!({"ok":true,"result":{"state":"opened"}}),
            Err(error) => json!({"ok":false,"error":error}),
        }
    } else if request.value["mode"] == "settings" {
        if let Some(ui) = management_ui {
            match management.show(
                request.value["query"].as_str(),
                request.context.received_at(),
                ui,
            ) {
                Ok(()) => json!({"ok":true,"result":{"state":"opened"}}),
                Err(error) => json!({"ok":false,"error":error}),
            }
        } else {
            json!({"ok":false,"error":"Settings window is unavailable."})
        }
    } else if request.value["mode"].as_str().is_some_and(|mode|utilities::kind(mode).is_some()) {
        match utilities::show(state,palette,main_ui,request.value["mode"].as_str().unwrap(),request.value["query"].as_str(),request.context.received_at()){Ok(())=>json!({"ok":true,"result":{"state":"opened"}}),Err(error)=>json!({"ok":false,"error":error})}
    } else if request.value["mode"]
        .as_str()
        .is_none_or(|m| crate::system_search::Scope::parse(m).is_some())
    {
        match palette.show(
            request.value["query"].as_str(),
            request.context.received_at(),
            main_ui,
        ) {
            Ok(()) => {
                palette.system.enter(request.value["mode"].as_str().and_then(crate::system_search::Scope::parse).unwrap_or(crate::system_search::Scope::MainTabs));
                palette.session.allow_extras(palette.system.scope == crate::system_search::Scope::MainTabs);
                capture_inline_query(state, palette, main_ui, None);
                json!({"ok":true,"result":{"state":"opened"}})
            }
            Err(error) => json!({"ok":false,"error":error}),
        }
    } else {
        json!({"ok":false,"error":"This launcher mode is not available."})
    }
}
/// Hands a test of the hidden windows to the thread that has them.
fn probe(state: &SharedState, palette: &mut WindowRuntime, management: &mut WindowRuntime, ui: Option<&Arc<Connection>>, management_ui: Option<&Arc<Connection>>, request: crate::control::Envelope) {
    #[cfg(feature = "test-tools")]
    if request.value["action"] == "date-reference" {
        let result = (|| {
            let owner = ui.ok_or("Hidden native owner required.")?;
            if !state.fixture || request.value["surface"] == "settings"
                || !palette.session.visible || palette.editing.cancelled(owner)
                || palette.editing.is_saving() || state.config_busy() || state.config_dirty || state.config_context.is_some()
                || owner.stop_requested() || !request.context.is_live()
                || state.execution.any(|_| true)
            { return Err("An idle owned date-input fixture is required.".to_owned()); }
            let token = request.value["token"].as_u64().ok_or("Date input token required.")?;
            let now = request.value["now"].as_f64().filter(|n|n.is_finite()).ok_or("Finite date reference required.")?;
            let (command, value, _) = palette.editing.input(token).ok_or("Date input is no longer open.")?;
            if !crate::task_date::supports(command) { return Err("Date input required.".to_owned()); }
            let command = command.clone();
            let value = value.to_owned();
            let inline = palette.editing.run_inline();
            palette.editing.open_at(&state.configuration, &command, crate::actions::Mode::Input, now)?;
            let token = palette.editing.token().expect("date input opened");
            palette.editing.set_run_inline(token, inline);
            palette.editing.update_input_at(token, 0, &value, now)?;
            palette.stamp = None;
            palette.publish(state, owner);
            let date = palette.editing.view().and_then(|e|e.task_date).expect("date preview");
            Ok(json!({"token":token,"input":date.input,"value":date.value,"label":date.label}))
        })();
        let _ = request.respond(match result { Ok(value)=>json!({"ok":true,"result":value}),Err(error)=>json!({"ok":false,"error":error}) });
        return;
    }
    if let Some(ui) = ui {
        palette.publish(state, ui);
    }
    if let Some(ui) = management_ui {
        management.publish(state, ui);
    }
    let selected = if request.value["surface"] == "settings" {
        management_ui
    } else {
        ui
    };
    if let Some(selected) = selected {
        selected.forward_probe(request);
    } else {
        let _ = request
            .respond(json!({"ok":false,"error":"Settings window is unavailable."}));
    }
}
/// Holds this thread for a moment, to test what happens meanwhile.
fn delay(state: &SharedState, ui: Option<&Arc<Connection>>, request: crate::control::Envelope) {
    let start = Instant::now();
    let before = ui.map(|ui| ui.latest_intent());
    let before_stop = ui.is_some_and(|ui| ui.stop_requested());
    #[cfg(feature = "test-tools")]
    if request.value["executionBarrier"] == true {
        // Independent client threads do not imply request order.
        // Fixtures must observe actual owner entry before they
        // release a script or enqueue quit on another socket.
        if let Err(error) = std::fs::write(
            state.configuration.paths.root.join("owner-delay-started"),
            b"started",
        ) {
            let _ = request.respond(json!({"ok":false,"error":format!("Delay barrier failed: {error}")}));
            return;
        }
    }
    #[cfg(feature = "test-tools")]
    if request.value["holdOwner"] == true
        && request.value["executionBarrier"] == true
    {
        let limit = Instant::now() + Duration::from_secs(5);
        while !state
            .configuration
            .paths
            .root
            .join("owner-delay-release")
            .exists()
            && Instant::now() < limit
        {
            std::thread::sleep(Duration::from_millis(5));
        }
    } else {
        std::thread::sleep(Duration::from_millis(500));
    }
    #[cfg(not(feature = "test-tools"))]
    std::thread::sleep(Duration::from_millis(500));
    #[cfg(feature = "test-tools")]
    if request.value["executionBarrier"] == true {
        let _ = std::fs::write(
            state.configuration.paths.root.join("owner-delay-finished"),
            b"finished",
        );
    }
    let closed = ui
        .as_ref()
        .is_some_and(|ui| ui.hidden_during(start, Instant::now()));
    let _ = request
        .respond(json!({"ok":true,"result":{"localCloseDuringDelay":closed,"executionReady":state.execution.ready_count(),"newIntentDuringDelay":before!=ui.map(|ui|ui.latest_intent()),"nativeStopDuringDelay":!before_stop && ui.is_some_and(|ui|ui.stop_requested())}}));
}
pub(super) fn analytics_response(client: &crate::analytics::Client, reset: bool) -> Value {
    let mut response = json!({"ok":client.storage_error().is_none(),"result":client.snapshot()});
    if !reset {
        response["storageError"] = json!(client.storage_error());
    }
    response
}
pub(super) fn analytics_unconfirmed() -> Value {
    json!({"ok":false,"error":"Analytics settings were applied in memory; storage completion is unconfirmed.","applied":true,"persistence":"unknown"})
}
/// What needs no window and is answered at once.
pub(super) fn dispatch(
    state: &mut SharedState,
    window: &mut WindowRuntime,
    request: &Value,
    observer: &ConfigurationObserver,
    headless: bool,
) -> Value {
    let result = (|| -> Result<Value, String> {
        match request["op"].as_str() {
            Some("performance") => Ok(json!({"ok":true,"result":crate::performance_trace::shared().snapshot()})),
            Some("performance.check") => Ok(crate::performance_trace::shared().check_budgets()),
            Some("performance.reset") => {
                crate::performance_trace::shared().reset();
                Ok(json!({"ok":true,"result":crate::performance_trace::shared().snapshot()}))
            }
            Some("status") => Ok(status(state, window, observer, headless)),
            Some("recovery.dismiss") => {
                let root = state.configuration.paths.root.clone();
                let names = crate::storage_recovery::reported(&root);
                crate::storage_recovery::dismiss(&root, &names)?;
                if let Some(store) = &mut state.clipboard { store.refresh_recovery(); }
                window.stamp = None;
                Ok(json!({"ok":true,"result":{"dismissed":names,"filesKept":true}}))
            }
            Some("services.restart") => Ok(json!({"ok":true,"result":{"restarting":state.services.as_ref().map(|s| s.background.restart()).unwrap_or_default()}})),
            #[cfg(feature = "test-tools")]
            Some("services.auto-quit") if state.fixture => {
                let board = &state.services.as_ref().ok_or("Owned services unavailable.")?.background;
                Ok(json!({"ok":true,"result":{"on":board.auto_quit_wanted().is_some(),"ageMS":board.auto_quit_age().map(|age| age.as_millis() as u64)}}))
            }
            #[cfg(feature = "test-tools")]
            Some("services.fixture") if state.fixture => {
                state.services.as_ref().ok_or("Owned services unavailable.")?.background.fail_next(crate::background::Service::ClipboardCapture);
                Ok(json!({"ok":true}))
            }
            Some("usage") => Ok(json!({"ok":true,"result":state.activity.counts})),
            Some("analytics") => Ok(
                {
                    let document = state.analytics.client().snapshot();
                    let (commands, saved) = known_commands(state);
                    let (insights, _) = crate::analytics_dashboard::insights(&document, &crate::analytics::Calendar::default(), &commands[..saved], &commands, crate::activity::now());
                    json!({"ok":true,"result":document,"insights":insights,"storageError":state.analytics.client().storage_error()})
                },
            ),
            Some("analytics.export") => Ok(
                json!({"ok":true,"result":state.analytics.client().snapshot().export(rustcast_core::product_version::CURRENT)}),
            ),
            Some("analytics.settings") => {
                state.analytics.client().configure(
                    crate::analytics::request_bool(&request["enabled"]),
                    crate::analytics::request_int(&request["retentionDays"]),
                )?;
                Ok(json!({"ok":true}))
            }
            Some("analytics.reset") => {
                if state.diagnostics.busy() { return Err("Diagnostics export is still in progress. Try resetting analytics afterward.".into()); }
                if crate::analytics::request_bool(&request["confirmed"]) != Some(true) {
                    return Err("Confirm resetting analytics.".into());
                }
                state.analytics.client().reset();
                Ok(json!({"ok":true}))
            }
            Some("logs") => Ok(
                json!({"ok":true,"result":state.activity.entries(request),"path":state.activity.path(),"storageError":state.activity.storage_error}),
            ),
            Some("logs.path") => Ok(json!({"ok":true,"result":{"path":state.activity.path()}})),
            Some("logs.summary") => {
                let days = request["sinceDays"].as_i64().unwrap_or(7);
                if !(1..=90).contains(&days) {
                    return Err("Use a period of 1–90 days.".into());
                }
                Ok(json!({"ok":true,"result":state.activity.summary(days),"storageError":state.activity.storage_error}))
            }
            Some("logs.retention") => match request["failureDays"].as_i64() {
                None if request["failureDays"].is_null() => {
                    Ok(json!({"ok":true,"result":{"failureDays":state.activity.failure_days()}}))
                }
                Some(days) => {
                    state.activity.set_failure_days(days)?;
                    Ok(json!({"ok":true,"result":{"failureDays":state.activity.failure_days()}}))
                }
                None => Err("Keep failures for 30–90 days.".into()),
            },
            Some("logs.clear") => {
                if request["confirmed"] != true {
                    return Err("Confirm clearing command logs.".into());
                }
                state.activity.clear();
                Ok(
                    json!({"ok":state.activity.storage_error.is_none(),"storageError":state.activity.storage_error}),
                )
            }
            Some("commands") => {
                Ok(json!({"ok":true,"result":system::cli_commands(state, request["all"] == true)}))
            }
            Some("search") => {
                let mode = request["mode"].as_str().unwrap_or("commands");
                if !["commands", "snippets", "quicklinks"].contains(&mode) {
                    return Err(
                        "Search mode must be commands, snippets or quicklinks here; use clipboard list for clipboard history.".into(),
                    );
                }
                let commands = system::cli_local_search(state, request);
                Ok(json!({"ok":true,"result":commands}))
            }
            Some("execute") => {
                let id = request["id"].as_str().ok_or("Missing command id.")?;
                let (mut command, _) = resolve_command(state, window, id)?;
                if command.enabled == Some(false) {
                    return Err("Command is disabled.".into());
                }
                if let Some(app) = request["applicationID"].as_str() {
                    command.application_id = Some(app.into());
                }
                if request["dryRun"] == true {
                    Ok(json!({"ok":true,"result":command,"dryRun":true}))
                } else {
                    Err("Run commands with the app running, or pass --dry-run.".into())
                }
            }
            Some("reload" | "config.directory") => {
                Err("Configuration mutations must use the background writer.".into())
            }
            Some("search-ranking") => Ok(json!({"ok":true,"result":ranking(state)})),
            Some("arguments") => Ok(json!({"ok":true,"result":state.arguments.names().map(|(id, names)| json!({"id":id,"arguments":names})).collect::<Vec<_>>()})),
            Some("arguments.clear") => {
                let id = request["id"].as_str().map(|id| resolve_command(state, window, id).map_or_else(|_| id.to_owned(), |(command, _)| command.id));
                let cleared = state.arguments.clear(id.as_deref())?;
                Ok(json!({"ok":true,"result":{"cleared":cleared}}))
            }
            Some("search-ranking.reset") => {
                if request["confirmed"] != true {
                    return Err("Confirm search ranking reset.".into());
                }
                let receipt = state.ranking.reset()?;
                window.sync(state);
                Ok(json!({"ok":true,"result":ranking(state),"durabilityWarning":receipt.warning}))
            }
            Some("show") => Err("The palette is unavailable in headless mode.".into()),
            Some("quit") => Ok(json!({"ok":true,"result":{"state":"stopping"}})),
            _ => Err("Unknown operation.".into()),
        }
    })();
    result.unwrap_or_else(|error| json!({"ok":false,"error":error}))
}
pub(super) fn status(state: &SharedState, window: &WindowRuntime, observer: &ConfigurationObserver, headless: bool) -> Value {
    #[cfg(not(feature = "test-tools"))]
    let _ = window;
    let config = state.configuration.current();
    let permissions=state.permissions.read(!headless&&crate::runtime_health::Requirements::from_config(config).input());
    let hooks = state
        .keyboard
        .as_ref()
        .map(|k| k.hook_health())
        .unwrap_or_default();
    let mut response = json!({"ok":true,"result":{"name":"Ruycast","version":rustcast_core::product_version::CURRENT,"implementation":"rust","productionReady":false,
        "pid":std::process::id(),"profile":state.configuration.paths.root,"configPath":state.configuration.file,
        "configDirectory":state.configuration.file.parent(),"headless":headless,"commands":config.commands.len(),"discoveredApps":state.applications.len(),"appDiscoveryPending":state.discovery_pending,"appDiscoveryError":state.discovery_error,
        "configError":state.configuration.problem(),"health":if state.healthy(headless,Some(&permissions)) {"healthy"}else{"needs-attention"},"accessibility":permissions.accessibility,"inputMonitoring":permissions.input_monitoring,
        "scriptsRunning":state.execution.script_count(),"openRequestsRunning":state.execution.count()-state.execution.script_count()-state.execution.snippet_count(),"snippetRequestsRunning":state.execution.snippet_count(),"snippetTransactionsPending":crate::paste::pending_tickets(),"liveExecutionWorkers":state.execution.live_workers(),"scriptCapacity":crate::execution::LIMIT,"cliScriptCapacity":crate::execution::CLI_LIMIT,"commandLogError":state.activity.storage_error,"configurationObserver":observer.is_running(),"configurationRevision":state.configuration.revision,"configurationUpdating":state.config_busy() || state.config_dirty,
        "hotkeyWarnings":state.configuration.last_error.iter().filter(|_| state.configuration.needs_effects()).cloned().chain(state.lost_hotkeys()).collect::<Vec<_>>(),"keyboardActivationPending":state.configuration.needs_effects(),"keyboard":if state.keyboard.is_some(){"Carbon"}else{"Off"},"hyper":hooks.hyper,"modifierTaps":hooks.modifier_taps,"snippetExpansion":state.keyboard.as_ref().map(|k|k.keyword_status()).unwrap_or_else(||"Off".into()),"snippetExpansionComplete":false,
        "theme":config.theme.as_deref().unwrap_or("system"),"menuBarVisible":config.menu_bar_visible.unwrap_or(true),
        "separateCommandKeys":config.separate_command_keys.unwrap_or(true),"clipboardCaptureActive":!headless && config.clipboard.enabled && state.clipboard.as_ref().is_some_and(|s|!s.paused)}});
    response["result"]["storageAndKeyboardHealthy"] = json!(state.healthy(true, None));
    response["result"]["fileIndex"] = json!(state.system.file_index().name());
    response["result"]["fileIndexWarning"] = json!(state.system.file_index().warning());
    response["result"]["clipboardEnabled"]=json!(config.clipboard.enabled);
    response["result"]["weeklyNoticeError"] = json!(state.weekly.error);
    #[cfg(feature = "test-tools")]
    { response["result"]["lastNamedRefusal"] = json!(window.last_named_refusal.as_ref()); }
    response["result"]["clipboardPaused"]=json!(state.clipboard.as_ref().is_some_and(|s|s.paused));
    response["result"]["clipboardCount"]=json!(state.clipboard.as_ref().map_or(0,|s|s.items.len()));
    response["result"]["clipboardCleanupError"]=json!(state.clipboard.as_ref().and_then(|s|s.cleanup_error.clone()));
    response["result"]["clipboardRecovery"]=json!(state.clipboard.as_ref().and_then(|s|s.recovery.clone()));
    response["result"]["recoveredFiles"]=json!(crate::storage_recovery::reported(&state.configuration.paths.root).into_iter().chain(state.recovered_files.iter().filter(|m| m.contains("untouched")).cloned()).collect::<Vec<_>>());
    response["result"]["configFallback"]=json!(state.configuration.recovery().map(|r|if r.last_good {"last-good"} else {"defaults"}));
    response["result"]["stoppedServices"]=json!(state.background_failures());
    response["result"]["stability"]=crate::crash_record::status(&state.configuration.paths.root);
    response["result"]["clipboardPauseError"]=json!(state.clipboard.as_ref().and_then(|s|s.pause_error.clone()));
    response["result"]["sidedShortcuts"] = json!(hooks.sided);
    response["result"]["hidStatus"] = json!(hooks.status);
    response["result"]["secureInputHolder"] = json!(paused::holder(state));
    #[cfg(feature = "test-tools")]
    {
        response["result"]["keyboardLooks"] = json!(state.keyboard.as_ref().map(|k| k.looks()));
        response["result"]["pauseWakes"] = json!(state.keyboard.as_ref().map(|k| k.pause_wakes()));
    }
    response["result"]["hidGeneration"] = json!(hooks.generation);
    response["result"]["hidRecoveryPending"] = json!(hooks.recovering);
    response["result"]["keywordGeneration"] = json!(state
        .keyboard
        .as_ref()
        .map(|k| k.keyword_generation())
        .unwrap_or(0));
    response["result"]["keyboardGeneration"] =
        json!(state.configuration.keyboard_generation());
    response["result"]["nativeKeyboardService"] = json!(state.keyboard.is_some());
    response["result"]["hotkeyEventsDropped"] =
        json!(state.keyboard.as_ref().map(|k| k.dropped()).unwrap_or(0));
    response["result"]["keyboardError"] =
        json!(state.lost_hotkeys().or_else(|| state.keyboard.as_ref().and_then(|k| k.error())));
    response["result"]["recordingShortcut"] =
        json!(state.keyboard.as_ref().is_some_and(|k| k.recording()));
    response
}
