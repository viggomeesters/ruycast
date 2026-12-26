//! What happens when a run has ended: what is kept of it, who gets the answer
//! and what the window shows.
use super::*;

pub(super) fn finish_executions(
    state: &mut SharedState,
    palette: &mut WindowRuntime,
    management: &mut WindowRuntime,
    completed: Vec<crate::execution::Finished<ExecutionContext>>,
) -> Vec<mpsc::Receiver<bool>> {
    let mut deliveries = vec![];
    if completed.is_empty() {
        return deliveries;
    }
    for item in &completed {
        if let Some(run) = item.run { crate::performance_trace::shared().mark_run(run, crate::performance_trace::RunPoint::FinalizeStart); }
    }
    // Filesystem observation is only a hint. Reconcile actual current storage
    // before attributing completed effects, including an event still queued.
    let current_configuration = state.reload_watched().is_ok();
    palette.sync(state);
    if management.session.library.is_some() {
        management.sync(state);
    }
    for finished in completed {
        let mut context = finished.context;
        let utility=utilities::recognizes(&context.command);
        let snippet = context.command.kind == "snippet" || utility;
        let snippet_live = context
            .snippet_hide
            .as_ref()
            .is_some_and(SnippetHideOrigin::live);
        if let Some(origin) = &context.snippet_hide {
            if let Some(token) = origin.slot.lock().unwrap_or_else(|p| p.into_inner()).take() {
                if let Some(ui) = origin.ui.upgrade() {
                    ui.finish_open_hide(&token.key);
                }
                if origin.native_serial.is_none()
                    && palette.epoch == origin.epoch
                    && palette.execution_serial == token.key.serial
                {
                    palette.execution_effect = None;
                }
            }
        }
        let (mut response, capture, mut script) = match finished.result {
            Ok(crate::execution::Outcome::Script(result)) => {
                (result.response, result.capture, true)
            }
            Ok(crate::execution::Outcome::Workspace(result)) => (result.response, None, false),
            Ok(crate::execution::Outcome::Snippet(result)) => (result.response, None, false),
            Err(error) => (json!({"ok":false,"error":error}), None, true),
        };
        let work_context = context.diagnostic_id.as_deref().and_then(|id| crate::failure_context::take(&mut response, capture.as_ref(), id));
        let saved_capture = context.capture_result.take();
        if let Some(saved) = saved_capture.as_ref() {
            response = crate::script_result::capture_open_finished(saved.clone(), &response);
            script = true;
            if let ExecutionDestination::Native {
                ui, epoch, dismissal, intent, serial, ..
            } = &context.destination {
                if let Some(ui) = ui.upgrade() {
                    ui.finish_open_hide(&crate::connected::HideKey {
                        trace: context.trace.clone(), epoch: *epoch,
                        dismissal: *dismissal, intent: *intent, serial: *serial,
                    });
                }
            }
        }
        if matches!(context.origin,ExecutionOrigin::Clipboard(_)|ExecutionOrigin::Copy(_))&&response["ok"]==true {response["result"]["state"]=json!("copied");}
        if matches!(context.origin,ExecutionOrigin::Copy(_))&&response["ok"]==true {response["utilityNotice"]=json!("Copied");}
        let audience = if matches!(&context.destination, ExecutionDestination::Cli(_)) {
            crate::script_result::Audience::Cli
        } else {
            crate::script_result::Audience::Native
        };
        let required = matches!(
            &context.destination,
            ExecutionDestination::Native {
                result_origin: Some(_),
                ..
            }
        );
        let mut interpreted = if script && saved_capture.is_none() {
            crate::script_result::interpret_command(
                &context.command, response, required, audience, capture.as_ref(),
            )
        } else {
            crate::script_result::Interpreted {
                response,
                choices: None,
                detail: None,
                envelope: false,
            }
        };
        if saved_capture.is_none()
            && !interpreted.envelope
            && matches!(context.destination, ExecutionDestination::Native { .. })
        {
            match crate::script_result::capture_open_request(&context.command, &interpreted.response) {
                Ok(Some(request)) => {
                    let window = if matches!(&context.destination, ExecutionDestination::Native { ui, .. } if ui.upgrade().is_some_and(|u| u.is_management)) {
                        &*management
                    } else {
                        &*palette
                    };
                    let saved = interpreted.response.clone();
                    match private::start_capture_open(state, window, context, saved.clone(), request) {
                        Ok(()) => {
                            if let Some(run) = finished.run { crate::performance_trace::shared().finish_run(run, crate::performance_trace::RunOutcome::Handoff); }
                            continue;
                        },
                        Err(returned) => {
                            context = *returned;
                            context.capture_result = None;
                            interpreted.response = crate::script_result::capture_open_finished(
                                saved, &json!({"ok":false}),
                            );
                        }
                    }
                }
                Err(_) => {
                    interpreted.response = crate::script_result::capture_open_finished(
                        interpreted.response, &json!({"ok":false}),
                    );
                }
                Ok(None) => {}
            }
        }
        let mut response = interpreted.response.clone();
        if let Some(changed)=state.utility.changes.remove(&context.trace){
            let phase = crate::utility_storage::retire_publication(&changed);
            match &context.destination {
                ExecutionDestination::Cli(_) => crate::utility_storage::answer_publication(&mut response, phase),
                ExecutionDestination::Native { .. } => crate::utility_storage::decorate_publication(&mut response, phase),
            }
        }
        let success = response["ok"] == true;
        // Who asked gets the text as it is; the log can tell the two apart.
        let logged = (!success && finished.late && response["error"].as_str().is_some_and(crate::activity::cut_short)).then(|| {
            let mut logged = response.clone();
            logged["code"] = json!("timeout");
            logged
        });
        remembered(state, &context, success);
        if matches!(&context.destination, ExecutionDestination::Native { ui, .. } if ui.upgrade().is_some_and(|ui| !ui.is_management)) {
            learn(state, palette, &context.command.id, success);
        }
        if let Some(span) = context.analytics.take() {
            span.finish_with_exit(
                success,
                crate::analytics::failure_code(response["error"].as_str().unwrap_or("")),
                response["exitCode"].as_i64(),
            );
        }
        let history_operation=matches!(context.origin,ExecutionOrigin::Clipboard(_)|ExecutionOrigin::Copy(_));
        if !history_operation {state.activity.record_response_context(
            &context.trace,
            &context.logged_id,
            context.source(),
            context.started.elapsed().as_secs_f64() * 1000.,
            logged.as_ref().unwrap_or(&response),
            crate::activity::ResponseLog {
                redaction: (&context.log_secrets, &state.configuration.paths.home),
                context: work_context.as_ref().map_or(
                    crate::activity::ResponseContext::Ordinary,
                    |path| crate::activity::ResponseContext::Work(path.as_deref()),
                ),
            },
        );}
        if success && !history_operation && !matches!(context.origin, ExecutionOrigin::Service(_)) {
            if current_configuration && origin_valid(state, &context) {
                if context.source() == "launcher" {
                    if let Err(error) = state
                        .ranking
                        .record_success(&context.command.id, crate::activity::now())
                    {
                        response["rankingWarning"] = json!(error);
                    }
                }
                if let Err(error) = state.activity.success(&context.command.id) {
                    response["ok"] = json!(false);
                    response["error"] = json!(format!(
                        "Action completed, but usage could not be saved: {error}"
                    ));
                    response["actionCompleted"] = json!(true);
                }
            } else {
                response["usageWarning"] = json!(
                    "Command changed or its configuration is unavailable; usage was not attributed to a replacement."
                );
            }
        }
        if response["ok"] != true && !success {
            response["diagnosticID"] = json!(context.trace);
        }
        let current_origin = current_configuration && origin_valid(state, &context);
        if let Some(run) = finished.run { crate::performance_trace::shared().finish_run(run, crate::performance_trace::RunOutcome::OwnerProcessed); }
        match context.destination {
            ExecutionDestination::Cli(request) => {
                deliveries.push(request.respond(response));
            }
            ExecutionDestination::Native { .. } => {
                let done = Done { context, response, interpreted, capture, success, script, snippet, snippet_live, current_configuration, current_origin };
                show_outcome(state, palette, management, done);
            }
        }
    }
    deliveries
}
/// A run that ended, for the window that started it.
struct Done {
    context: ExecutionContext,
    response: Value,
    interpreted: crate::script_result::Interpreted,
    capture: Option<rustcast_core::script::Capture>,
    success: bool,
    script: bool,
    snippet: bool,
    snippet_live: bool,
    current_configuration: bool,
    current_origin: bool,
}
fn show_outcome(state: &SharedState, palette: &mut WindowRuntime, management: &mut WindowRuntime, done: Done) {
    let outside = done.context.outside;
    let before = palette.shown();
    present_outcome(state, palette, management, done);
    if outside && palette.shown() != before {
        palette.arrive();
    }
}
/// Shows the outcome, as far as the window still is where the run began.
fn present_outcome(state: &SharedState, palette: &mut WindowRuntime, management: &mut WindowRuntime, done: Done) {
    let Done { context, mut response, mut interpreted, capture, success, script, snippet, snippet_live, current_configuration, current_origin } = done;
    let ExecutionDestination::Native {
        source,
        ui,
        epoch,
        dismissal,
        intent,
        serial,
        input_token,
        result_origin,
    } = context.destination else { return };
    let Some(ui) = ui.upgrade() else {
        return;
    };
    // Logged above with the plain status; only the launcher shows why.
    if let Some(explained) =
        crate::script_result::explained_failure(&response, capture.as_ref())
    {
        // Result panels read the interpreted copy of the same failure.
        if interpreted.response["error"] == response["error"] {
            interpreted.response["error"] = json!(explained.clone());
        }
        response["error"] = json!(explained);
    }
    let window = if ui.is_management {
        management
    } else {
        palette
    };
    let warning_parts = [
        (success && response["ok"] != true)
            .then(|| response["error"].as_str())
            .flatten(),
        response["usageWarning"].as_str(),
        response["rankingWarning"].as_str(),
        response["durabilityWarning"].as_str(),
    ];
    let warning_text = warning_parts
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(
            "
",
        );
    let warning = (!warning_text.is_empty()).then_some(warning_text);
    if let Some(origin) = result_origin {
        if !ui.stop_requested()
            && ui.latest_dismissal() == dismissal
            && window.execution_serial == serial
            && !ui.result_cancelled(origin.token())
        {
            match window
                .results
                .complete(&origin, interpreted, warning.as_deref())
            {
                Ok(crate::script_session::Completion::Closed { notice }) => {
                    window.message = notice;
                    window.session.visible = !window.message.is_empty();
                }
                Ok(crate::script_session::Completion::Stale) => {}
                Ok(_) => {
                    window.session.visible = true;
                }
                Err(error) => window.message = error,
            }
            if window.results.token() != Some(origin.token()) {
                // Retire ingress authority before the fresh view is
                // published, not after the main thread applies it.
                ui.cancel_result(origin.token());
            }
        }
        return;
    }
    let known_completed = response["ok"] == true || response["actionCompleted"] == true;
    let bound_input = input_token.filter(|token| {
        window.editing.token() == Some(*token)
            && (snippet || window.execution_serial == serial)
            && !ui.editor_cancelled(*token)
    });
    // Finalize the owned draft independently of optional palette effects.
    // A newer query/intent may prevent hiding, never offer this effect again.
    if let Some(token) = bound_input {
        if known_completed {
            window.editing.cancel(token);
        } else {
            window.editing.fail(
                response["error"]
                    .as_str()
                    .unwrap_or("Script failed.")
                    .into(),
            );
        }
    }
    let hide_key = crate::connected::HideKey {
        trace: context.trace.clone(),
        epoch,
        dismissal,
        intent,
        serial,
    };
    if (!script
        && if snippet {
            !snippet_live
        } else {
            !ui.open_hide_live(&hide_key)
        })
        || ui.stop_requested()
        || ui.latest_dismissal() != dismissal
        || ui.latest_epoch() != epoch
        || ui.latest_intent() != intent
        || window.execution_serial != serial
        || window.session.actions_open
        || window.epoch != epoch
        || (if input_token.is_some() {
            bound_input.is_none()
        } else {
            window.editing.token().is_some()
        })
        || input_token.is_some_and(|t| ui.editor_cancelled(t))
        || (script
            && source != "hotkey"
            && input_token.is_none()
            && (!current_origin
                || window
                    .session
                    .selected()
                    .is_none_or(|c| crate::fallback::command_id(c).unwrap_or(&c.id) != context.command.id)))
    {
        return;
    }
    if snippet && known_completed {
        let ok = response["ok"] == true && warning.is_none();
        let text = if ok {
            response["utilityNotice"].as_str().unwrap_or("Done").to_string()
        } else {
            response["error"].as_str().map(str::to_owned).or(warning).unwrap_or_else(||"The snippet may have changed the clipboard or posted input. Check its outcome before trying again.".into())
        };
        window.notify(text, ok);
        window.message.clear();
        // Preserve current visibility. A hidden palette must never
        // reactivate over the user's now-active target application.
        window
            .execution_effect
            .get_or_insert((intent, window.session.visible));
        return;
    }
    if response["ok"] == true && interpreted.envelope
        && interpreted.choices.is_none() && interpreted.detail.is_none()
    {
        if let Some(token) = context.initial_result {
            if window.results.back(token) {
                ui.cancel_result(token);
            }
        }
    }
    if interpreted.choices.is_some() || interpreted.detail.is_some() {
        match window.results.present(
            &context.command,
            &context.file,
            interpreted,
            warning.as_deref(),
        ) {
            Ok(true) => {
                window.results.keep(context.values, context.outside);
                window.session.visible = true;
                window.message.clear();
                window.execution_effect = None;
                return;
            }
            Ok(false) => {}
            Err(error) => {
                window.message = error;
                return;
            }
        }
    }
    if !script {
        ui.finish_open_hide(&hide_key);
        window
            .execution_effect
            .get_or_insert((intent, window.session.visible));
        if known_completed {
            if let Some(token) = bound_input {
                window.editing.cancel(token);
            }
        }
        if response["ok"] == true && warning.is_none() {
            window.session.visible = snippet && ui.is_management;
            window.message.clear();
        } else {
            window.session.visible = true;
            let notice = if response["ok"] == true {
                response["rankingWarning"]
                    .as_str()
                    .map(|error| {
                        format!(
                            "{}, but recent choices could not be saved: {error}",
                            if snippet { "Pasted" } else { "Opened" }
                        )
                    })
                    .or_else(|| {
                        warning.map(|text| {
                            format!(
                                "{}. {text}",
                                if snippet { "Pasted" } else { "Opened" }
                            )
                        })
                    })
            } else {
                warning
            };
            window.message = notice.unwrap_or_else(|| {
                response["error"]
                    .as_str()
                    .unwrap_or(if snippet {
                        "Snippet failed."
                    } else {
                        "Opening failed."
                    })
                    .into()
            });
        }
        return;
    }
    window
        .execution_effect
        .get_or_insert((intent, window.session.visible));
    if let Some(token) = bound_input.filter(|_| known_completed) {
        // Exact draft ownership survives unrelated catalog/usage refresh.
        // Never leave a known completed effect offered as an unfinished Run.
        window.editing.cancel(token);
        let unchanged = current_configuration
            && state
                .configuration
                .current()
                .commands
                .iter()
                .any(|c| execution_identity(&context.command, c));
        if response["ok"] == true && unchanged {
            window.session.visible = false;
            window.message.clear();
            if let Some(notice) = response["notice"].as_str() { window.notify(notice.into(), true); }
        } else {
            window.session.visible = true;
            window.message = response["error"].as_str().unwrap_or("Action completed, but its configuration changed or is unavailable. Check its outcome before running again.").into();
        }
    } else if response["ok"] == true {
        window.session.visible = false;
        window.message.clear();
        if let Some(notice) = response["notice"].as_str() {
            window.notify(notice.into(), true);
        } else if source == "hotkey" {
            window.notify("Done".into(), true);
        }
    } else {
        window.message = response["error"]
            .as_str()
            .unwrap_or("Script failed.")
            .into();
        window.failure_report = Some((
            context.command.id.clone(),
            window.session.query.clone(),
            window.epoch,
            crate::script_result::failure_report(
                &context.command,
                &response,
                capture.as_ref(),
                &crate::script_result::local_time_label(),
            ),
        ));
        if source == "hotkey" {
            window.notify(window.message.clone(), false);
        }
    }
}
