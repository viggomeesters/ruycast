//! Runtime side of the calculator row, fallback rows and template values.
use super::*;
use crate::templates::Sources;

/// The template with nested snippets in place, before it leaves the owner.
pub(super) fn expanded(state: &SharedState, command: &rustcast_core::Command) -> Result<rustcast_core::Command, String> {
    rustcast_core::placeholder::nested(command, &state.configuration.current().commands)
}
/// Saved commands and the built-in ones that are not saved.
pub(super) fn known(state: &SharedState) -> Vec<rustcast_core::Command> {
    crate::management_commands::catalog(&state.configuration.current().commands)
}
/// Builtin definitions that open without being part of the saved commands.
pub(super) fn service(command: &rustcast_core::Command) -> bool {
    service_file(command) || (crate::fallback::is_shipped(command) && command.enabled != Some(false))
}

/// Reads what one template needs besides the clipboard, on the worker.
pub(super) struct Reading {
    pub needs: crate::templates::Needs,
    history: Vec<String>,
    selection: crate::selection::Source,
}
impl Reading {
    pub fn new(state: &SharedState, command: &rustcast_core::Command) -> Self {
        let needs = if matches!(command.kind.as_str(), "url" | "snippet") {
            crate::templates::needs(&command.target)
        } else {
            Default::default()
        };
        let text = |c: &&rustcast_core::Clip| c.content_type.as_deref().is_none_or(|kind| kind == "text");
        let history = state.clipboard.as_ref().filter(|_| needs.history).map(|store| {
            store.items.iter().filter(text).map(|c| c.text.clone()).collect()
        });
        Self { needs, history: history.unwrap_or_default(), selection: state.system.selection(state) }
    }
    pub fn sources(self, clipboard: Option<String>, live: crate::execution::Live, deadline: Option<Instant>) -> Result<Sources, String> {
        let limit = Instant::now() + Duration::from_secs(3);
        let ticket = crate::system_search::Ticket { deadline: deadline.map_or(limit, |d| d.min(limit)), live };
        Ok(Sources {
            clipboard,
            history: self.history,
            selection: self.needs.selection.then(|| self.selection.read(&ticket)).transpose()?,
        })
    }
}

/// Reads the text that the arguments of a script ask for, on the worker.
pub(super) fn script(state: &SharedState, command: &rustcast_core::Command, deadline: Option<Instant>) -> Option<crate::execution::ScriptPrepare> {
    if !crate::script_arguments::reads(command) {
        return None;
    }
    let marker = usize::from(crate::execution::invocation_arguments(command).is_some());
    let reads = crate::script_arguments::Reads::new(command, marker, &state.configuration.current().commands);
    let reading = reads.as_ref().ok().map(|reads| Reading::new(state, &reads.template()));
    let services = state.services.clone();
    let (bind, may_start) = (state.configuration.binder(), outside::gate(state));
    Some(Box::new(move |prepared, live| {
        let (reads, reading) = (reads?, reading.ok_or("Nothing to read.")?);
        let clipboard = if reading.needs.clipboard {
            let services = services.ok_or("The clipboard is unavailable here.")?;
            // Held until the answer is here: letting go of it cancels the request.
            let permit = crate::main_services::Permit::default();
            services.clipboard(deadline, live.clone(), permit.live(), Default::default())?
        } else {
            None
        };
        let sources = reading.sources(clipboard, live.clone(), deadline)?;
        reads.fill(prepared, &sources)?;
        // What was read can name a file of the script folder like any argument.
        prepared.bound_files = bind(prepared);
        may_start(prepared)
    }))
}

/// The typed query and the chosen command, when the main search chose it.
pub(super) fn choice(window: &WindowRuntime, ui: &Connection) -> Option<(String, String)> {
    let session = &window.session;
    let id = &session.selected()?.id;
    (!ui.is_management
        && session.extras_allowed
        && session.library.is_none()
        && session.launcher_scope.is_none()
        && !session.clipboard_mode
        && !session.query.trim().is_empty()
        && session.catalog.position(id).is_some())
    .then(|| (session.query.clone(), id.clone()))
}
/// Return on the answer or on a fallback row. False for every other row.
pub(super) fn activate(state: &mut SharedState, window: &mut WindowRuntime, ui: &Arc<Connection>, dismissal: u64) -> Result<bool, String> {
    let selected = window.session.selected().ok_or("No command selected.")?;
    if crate::answers::is_answer(selected) {
        let answer = selected.clone();
        let text = answer.title.clone();
        start_native_copy_text(state, window, ui, dismissal, answer, text)?;
        return Ok(true);
    }
    let Some(id) = crate::fallback::command_id(selected) else { return Ok(false) };
    let commands = &state.configuration.current().commands;
    let command = crate::fallback::commands(state.configuration.current())
        .into_iter()
        .find(|c| c.id == id)
        .ok_or("Selection changed. Try again.")?;
    let query = window.session.query.trim().to_owned();
    match crate::fallback::input(&command, commands).ok_or("Selection changed. Try again.")? {
        crate::fallback::Input::Files => {
            window.system.enter(crate::system_search::Scope::Files);
            window.session.extras_allowed = false;
            window.session.set_query(&query);
            ui.adopt_query(&query, window.epoch);
            window.message.clear();
        }
        crate::fallback::Input::Field(key) => {
            crate::execution::budget(&command, Some(&query))?;
            let values = json!({key: query});
            let prepared = if command.kind == "script" {
                crate::execution::prepare(&command, &values)?
            } else {
                command.clone()
            };
            begin_native_job(state, window, ui, dismissal, command, prepared, &values, None, None)?;
        }
    }
    Ok(true)
}
