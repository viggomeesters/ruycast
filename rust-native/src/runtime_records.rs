//! What is kept of a run: ranking, usage, logs and remembered values.
use super::*;

/// A completed keyword expansion counts as use: usage count and recency.
pub(super) fn record_snippet_expansion(state: &mut SharedState, id: &str) {
    let known = state
        .configuration
        .current()
        .commands
        .iter()
        .any(|command| command.id == id && command.kind == "snippet");
    if !known {
        return;
    }
    // The expansion itself already happened; storage problems stay visible
    // through the usage storage error like other usage writers.
    let _ = state.ranking.record_success(id, crate::activity::now());
    if let Err(error) = state.activity.success(id) {
        state.activity.storage_error = Some(error);
    }
}
pub(super) fn snippet_snapshot(state: &SharedState) -> (std::path::PathBuf, Vec<rustcast_core::Command>) {
    let current = state.configuration.current();
    let snippets = current.commands.iter().filter(|c| c.kind == "snippet").cloned().collect();
    (state.configuration.file.clone(), snippets)
}
/// New or edited snippets (any writer, also outside Ruycast) count as recent.
/// Switching to another configuration file is not an edit.
pub(super) fn record_snippet_edits(state: &mut SharedState, (file, before): &(std::path::PathBuf, Vec<rustcast_core::Command>)) {
    if *file != state.configuration.file {
        return;
    }
    let edited = crate::ranking::edited_snippets(before, &state.configuration.current().commands);
    if !edited.is_empty() {
        let _ = state.ranking.record_many(&edited, crate::activity::now());
    }
}
pub(super) fn ranking(state: &SharedState) -> Value {
    use crate::query_ranking::{LIMIT, RETENTION_DAYS};
    let queries = json!({"entries":state.ranking.queries.entries(),"limit":LIMIT,"retentionDays":RETENTION_DAYS});
    json!({"entries":state.ranking.entries().len(),"limit":512,"retentionDays":90,"queries":queries})
}
impl WindowRuntime {
    /// Whether the chosen command still asks for something or is still busy.
    pub(super) fn runs_choice(&self, state: &SharedState, ui: &Arc<Connection>) -> bool {
        let Some((_, id)) = &self.choice else { return false };
        let weak = Arc::downgrade(ui);
        self.editing.view().is_some_and(|editor| editor.id == *id)
            || self.field_request.as_ref().is_some_and(|request| request.command.id == *id)
            || self.system.runs(id)
            || state.outside.asks_about(id)
            || state.execution.any(|c| c.command.id == *id && matches!(&c.destination, ExecutionDestination::Native { ui, .. } if ui.ptr_eq(&weak)))
    }
}
/// A choice teaches the search once the command has run or opened. Whoever
/// opens a view or finishes a run says so here.
pub(super) fn learn(state: &mut SharedState, window: &mut WindowRuntime, id: &str, success: bool) {
    if let Some((query, id)) = window.choice.take_if(|(_, chosen)| chosen == id).filter(|_| success) {
        state.ranking.queries.record(&query, &id, crate::activity::now());
    }
}
/// The fields with their last values.
pub(super) fn recalled(state: &SharedState, command: &rustcast_core::Command, fields: crate::template_form::Fields) -> crate::template_form::Fields {
    if !fields.0.iter().any(|field| field.remember) {
        return fields;
    }
    let mut filled = fields.0.to_vec();
    state.arguments.fill(&command.id, &mut filled);
    crate::template_form::Fields::new(filled)
}
/// Holds the values that the command wants to see again until it has run.
pub(super) fn remember(state: &mut SharedState, command: &rustcast_core::Command, mut values: Vec<(String, String)>) {
    let fields = asked(&state.configuration.current().commands, command).unwrap_or_default();
    values.retain(|(name, _)| fields.iter().any(|field| field.remember && !field.secret && field.id == *name));
    if values.is_empty() {
        state.remembering.remove(&command.id);
    } else {
        state.remembering.insert(command.id.clone(), values);
    }
}
/// After a run. Losing a value only means typing it again, so a failed write
/// is no reason to report anything.
pub(super) fn remembered(state: &mut SharedState, context: &ExecutionContext, success: bool) {
    if !matches!(context.destination, ExecutionDestination::Native { .. }) {
        return;
    }
    let Some(values) = state.remembering.remove(&context.command.id).filter(|_| success) else { return };
    let fields = asked(&state.configuration.current().commands, &context.command).unwrap_or_default();
    let _ = state.arguments.record(&context.command.id, &fields, &values);
}
/// The fields that a command asks for, in its own order.
pub(super) fn asked(commands: &[rustcast_core::Command], command: &rustcast_core::Command) -> Result<Vec<crate::templates::Field>, String> {
    if let Some(fields) = crate::outside::form(command) {
        return Ok(fields.0.to_vec());
    }
    if !matches!(command.kind.as_str(), "url" | "snippet") {
        return Ok(vec![]);
    }
    let whole = rustcast_core::placeholder::nested(command, commands)?;
    crate::templates::Plan::parse(&whole, crate::templates::Limits::application()).map(|plan| plan.fields().to_vec())
}
/// The names of commands that ask for a password. What is typed behind one is
/// no text for a web search.
pub(super) fn password_names(config: &rustcast_core::Config) -> std::collections::HashSet<String> {
    let nested = rustcast_core::placeholder::Nested::new(&config.commands);
    let asks = |command: &&rustcast_core::Command| match &command.folder_script {
        Some(script) => script.inputs.iter().any(|input| input.secret),
        // One that cannot run as it is may still mean a password.
        None if command.kind == "script" => crate::script_arguments::fields(command).map_or(true, |fields| fields.is_some_and(|fields| fields.iter().any(|field| field.secret))),
        None => matches!(command.kind.as_str(), "url" | "snippet") && command.enabled != Some(false)
            && ["type=", "{snippet"].iter().any(|part| command.target.contains(part))
            && nested.expand(command).is_ok_and(|whole| crate::templates::Plan::parse(&whole, crate::templates::Limits::application()).is_ok_and(|plan| plan.has_secret())),
    };
    config.commands.iter().filter(asks).flat_map(|command| std::iter::once(&command.id).chain(&command.aliases)).map(|name| command_key(name)).collect()
}
/// Which stored values of a command its definition still asks to remember.
pub(super) fn kept_arguments(store: &crate::profile::ConfigStore, id: &str) -> crate::argument_values::Kept {
    use crate::argument_values::Kept;
    let commands = &store.current().commands;
    let Some(command) = commands.iter().find(|command| command.id == id) else {
        return if store.script_in_doubt(id) { Kept::Unknown } else { Kept::Names(Default::default()) };
    };
    asked(commands, command).map_or(Kept::Unknown, |fields| Kept::Names(fields.into_iter().filter(|field| field.remember && !field.secret).map(|field| field.id).collect()))
}
pub(super) fn log_secrets(values: &Value) -> Vec<String> {
    values.as_object().into_iter().flat_map(|v| v.values()).filter_map(Value::as_str).map(str::to_owned).collect()
}
pub(super) struct ManagementRun {
    pub(super) trace: String,
    pub(super) logged_id: String,
    pub(super) secrets: Vec<String>,
    pub(super) span: Option<crate::analytics::Span>,
    pub(super) started: Instant,
}
impl ManagementRun {
    pub(super) fn begin(state:&mut SharedState,command:&rustcast_core::Command,source:&str,values:&Value)->Self {
        let started=Instant::now();
        let trace=uuid();
        let span=crate::analytics::Span::new(state.analytics.client(),&command.id,source);
        let logged_id=crate::activity::Activity::log_id(&command.id,values,&state.configuration.paths.home);
        state.activity.record(&trace,&logged_id,source,None);
        Self {trace,logged_id,secrets:log_secrets(values),span,started}
    }
    pub(super) fn finish(self,state:&mut SharedState,command:&rustcast_core::Command,source:&str,result:&Result<(),String>)->Value {
        if let Some(span)=self.span {span.finish(result.is_ok(),result.as_ref().err().map(|e|crate::analytics::failure_code(e)).unwrap_or(""));}
        let response=match result {Ok(())=>json!({"ok":true}),Err(error)=>json!({"ok":false,"error":error,"diagnosticID":self.trace})};
        state.activity.record_response(&self.trace,&self.logged_id,source,self.started.elapsed().as_secs_f64()*1000.,&response,(&self.secrets,&state.configuration.paths.home));
        if result.is_ok(){if let Err(error)=state.activity.success(&command.id){state.activity.storage_error=Some(error);}}
        response
    }
}
pub(super) fn analytics_id(command: &rustcast_core::Command) -> &str {
    if service_file(command) {"system.file"} else if command.target.starts_with("system.tab:") {
        "system.tab"
    } else if command.target.starts_with("system.menu:") {
        "system.menu"
    } else if command.target.starts_with("system.window:") {
        "system.window"
    } else {
        &command.id
    }
}
