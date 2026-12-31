//! Requests from outside, and every question that must be answered first.
//! One question at a time; what it was about is looked up again afterwards.
use super::*;
use crate::outside::{self, Caller, Question, Reason};
use rustcast_core::{link::{self, Link}, script_folder::Bound, trust::{self, Trust}, Command};

/// An answer after this long no longer belongs to what was asked.
const PATIENCE: Duration = Duration::from_secs(120);
/// After Cancel, a page cannot simply ask again.
const REST: Duration = Duration::from_secs(30);
const LATE: &str = "The question was open too long, so nothing ran. Run the command again.";
const LONG: &str = "These arguments are too long to show in a question, so nothing ran.";
const LEFT: &str = "The caller stopped waiting for your answer, so nothing ran.";
const DRAFT: &str = "Finish or close what you are editing first; the link was ignored.";
const UNAPPROVED: &str = "This script is new or was changed. Run it once from the launcher to approve it, or use ruycast scripts approve FILE.";

enum Origin {
    /// Started in this app, by a link or by hand; it continues there.
    Native,
    /// A caller that waits for the result.
    Request(Box<crate::control::Envelope>),
}
struct Pending {
    question: u64,
    command: Command,
    values: Value,
    reason: Reason,
    origin: Origin,
    /// A link is behind this, also when its form was filled in here.
    outside: bool,
    asked: Instant,
    /// Takes the dialog off the screen when the question is over.
    _dialog: Option<outside::Asking>,
}
#[derive(Default)]
pub(super) struct State {
    serial: u64,
    pending: Option<Pending>,
    rate: link::Rate,
    rest_until: Option<Instant>,
    /// Requests with a yes, for the next turn of the runtime.
    ready: std::collections::VecDeque<crate::control::Envelope>,
    /// The answer that lets exactly the next native run start.
    answered: bool,
    /// What starts now comes from a link, also after a question or a form.
    pub guest: bool,
    /// When a link or an assistant asked for a page in the Settings window,
    /// which opens there a moment later.
    page: Option<Instant>,
    /// Something about the saved permissions that the user must know.
    notice: Option<String>,
    /// What a hidden fixture would have asked on screen.
    #[cfg(any(test, feature = "test-tools"))]
    pub asked: Option<Question>,
}

impl State {
    pub fn next(&mut self) -> Option<HostEvent> {
        self.ready.pop_front().map(HostEvent::Admitted)
    }
    pub fn asks(&self) -> bool {
        self.pending.is_some()
    }
    /// Whether a question about a command that was started here is open.
    pub fn asks_about(&self, id: &str) -> bool {
        self.pending.as_ref().is_some_and(|pending| matches!(pending.origin, Origin::Native) && pending.command.id == id)
    }
    /// A question ends by itself; one with a caller ends with the caller.
    pub fn wake(&self) -> Option<Instant> {
        let pending = self.pending.as_ref()?;
        let end = pending.asked + PATIENCE;
        Some(if matches!(pending.origin, Origin::Request(_)) { end.min(Instant::now() + Duration::from_millis(250)) } else { end })
    }
}
/// Ends a question that nobody waits for any more.
pub(super) fn tick(state: &mut SharedState, window: &mut WindowRuntime, ui: Option<&Arc<Connection>>) {
    let over = |pending: &mut Pending| pending.asked.elapsed() >= PATIENCE || matches!(&pending.origin, Origin::Request(request) if !request.context.is_live());
    let Some(pending) = state.outside.pending.take_if(over) else { return };
    state.remembering.remove(&pending.command.id);
    let notice = if pending.asked.elapsed() >= PATIENCE { LATE } else { LEFT };
    if pending.reason == Reason::Link {
        state.outside.rest_until = Some(Instant::now() + REST);
    }
    if let Some(ui) = ui {
        attend(window, ui);
        window.notify(notice.into(), false);
    }
    if let Origin::Request(request) = pending.origin {
        refuse(*request, notice);
    }
}
fn trust_file(state: &SharedState) -> std::path::PathBuf {
    let paths = &state.configuration.paths;
    trust::file(&paths.home, &paths.root)
}
/// The files that must be approved before this command may run.
fn unapproved(state: &SharedState, command: &Command) -> Vec<Bound> {
    missing(&trust_file(state), command)
}
fn missing(trust: &std::path::Path, command: &Command) -> Vec<Bound> {
    if command.bound_files.is_empty() || command.kind != "script" {
        return vec![];
    }
    let trust = Trust::load(trust);
    let mut files: Vec<_> = command.bound_files.iter().filter(|file| !trust.approved(file)).cloned().collect();
    files.sort_by_key(|file| file.problem.is_none());
    files
}
/// The last gate, where a script process is started.
pub(super) fn may_start(state: &SharedState, command: &Command) -> Result<(), String> {
    gate(state)(command)
}
/// The same gate for a worker, which knows the last arguments.
pub(super) fn gate(state: &SharedState) -> impl Fn(&Command) -> Result<(), String> + Send + 'static {
    let trust = trust_file(state);
    move |command| match missing(&trust, command).first() {
        None => Ok(()),
        Some(file) => Err(file.problem.as_ref().map_or_else(|| UNAPPROVED.into(), |problem| format!("This script cannot be checked, so it cannot run. {problem}"))),
    }
}
/// The command with the files it uses now, also those that a snippet names.
fn bound(state: &SharedState, command: &Command) -> Command {
    let seen = crate::script_arguments::with_snippets(command, &state.configuration.current().commands);
    Command { bound_files: state.configuration.bound_now(&seen).bound_files, ..command.clone() }
}
/// What must be asked first. `Err` when no answer could make it run.
fn reason(state: &SharedState, command: &Command) -> Result<Option<Reason>, String> {
    let files = unapproved(state, command);
    if files.iter().any(|file| file.problem.is_some()) {
        return may_start(state, command).and(Ok(None));
    }
    Ok(if !files.is_empty() {
        Some(Reason::Approve)
    } else {
        (command.confirm == Some(true)).then_some(Reason::Confirm)
    })
}
fn ask(state: &mut SharedState, command: Command, values: Value, reason: Reason, origin: Origin) -> Result<(), (String, Origin)> {
    if state.outside.pending.as_ref().is_some_and(|pending| pending.asked.elapsed() < PATIENCE) {
        return Err(("Ruycast is already asking something. Answer that first.".into(), origin));
    }
    let whole = expanded(state, &command).unwrap_or_else(|_| command.clone());
    let Some(mut question) = outside::question(&whole, &values, reason) else { return Err((LONG.into(), origin)) };
    if crate::script_arguments::reads_copied(&command, &state.configuration.current().commands) {
        question.detail += &format!("\n\n{}", outside::READS_COPIED);
    }
    state.outside.serial += 1;
    let number = state.outside.serial;
    let dialog = show(state, question, number);
    let outside = reason == Reason::Link || state.outside.guest;
    state.outside.pending = Some(Pending { question: number, command, values, reason, origin, outside, asked: Instant::now(), _dialog: dialog });
    Ok(())
}
/// A question that stays open.
#[cfg(test)]
pub(super) fn ask_something(state: &mut SharedState) {
    let command = state.configuration.current().commands[0].clone();
    assert!(ask(state, command, json!({}), Reason::Confirm, Origin::Native).is_ok());
}
fn show(state: &mut SharedState, question: Question, number: u64) -> Option<outside::Asking> {
    #[cfg(any(test, feature = "test-tools"))]
    if state.fixture || cfg!(test) {
        state.outside.asked = Some(question);
        return None;
    }
    let events = state.events.clone();
    Some(outside::present(question, move |allowed| {
        // The main thread must not wait for the runtime, and no answer is lost.
        if let Err(mpsc::TrySendError::Full(event)) = events.try_send(HostEvent::Answer { question: number, allowed }) {
            let events = events.clone();
            std::thread::spawn(move || events.send(event));
        }
    }))
}
/// Before a run in the app itself. False when a question is on screen instead;
/// the run then starts from its answer.
pub(super) fn admit_native(state: &mut SharedState, window: &mut WindowRuntime, command: &Command, values: &Value, input: Option<u64>, continues: bool) -> Result<bool, String> {
    let answered = std::mem::take(&mut state.outside.answered);
    let command = &bound(state, command);
    // What a link filled in still needs the answer that the link itself needs.
    let linked = !answered && input.is_some_and(|token| window.editing.is_from_link(token))
        && !starts_unasked(command, Trust::load(&trust_file(state)).allows(Caller::Link, command, &state.configuration.current().commands));
    let reason = match reason(state, command)? {
        // A choice from a script's own list was confirmed with the first run.
        Some(Reason::Confirm) if continues || answered => None,
        Some(Reason::Approve) if continues => return Err(UNAPPROVED.into()),
        None | Some(Reason::Confirm) if linked => Some(Reason::Link),
        reason => reason,
    };
    let Some(reason) = reason else { return Ok(true) };
    ask(state, command.clone(), values.clone(), reason, Origin::Native).map_err(|(error, _)| error)?;
    if let Some(token) = input {
        window.editing.cancel(token);
    }
    window.session.actions_open = false;
    window.session.visible = false;
    window.message.clear();
    Ok(false)
}
fn refuse(request: crate::control::Envelope, error: &str) -> Option<crate::control::Envelope> {
    let _ = request.respond(json!({"ok":false,"error":error}));
    None
}
/// Handles the operations of `ruycast mcp` and holds back a CLI run that needs
/// an answer. What comes back goes its ordinary way.
pub(super) fn request(state: &mut SharedState, window: &WindowRuntime, ui: Option<&Arc<Connection>>, request: crate::control::Envelope) -> Option<crate::control::Envelope> {
    match request.value["op"].as_str() {
        Some("mcp.tools") => {
            let response = tools(state);
            let _ = request.respond(json!({"ok":true,"result":response}));
            None
        }
        Some("mcp.search" | "mcp.status") => {
            let response = read(state, &request.value);
            let _ = request.respond(response.map_or_else(|error| json!({"ok":false,"error":error}), |result| json!({"ok":true,"result":result})));
            None
        }
        Some("mcp.call") => call(state, ui, request),
        Some("arguments.asked") => {
            let asked = request.value["id"].as_str().ok_or("Missing command id.".to_owned())
                .and_then(|id| resolve_command(state, window, id))
                .and_then(|(command, _)| outside::inputs(&expanded(state, &command)?));
            let _ = request.respond(asked.map_or_else(|error| json!({"ok":false,"error":error}), |inputs| json!({"ok":true,"result":inputs})));
            None
        }
        Some("execute") if request.value["dryRun"] == true => match unread_password(state, window, &request.value) {
            Err(error) => refuse(request, &error),
            Ok(_) => Some(request),
        },
        Some("execute") => {
            let mut request = request;
            if let Err(error) = take_secrets(state, window, &mut request.value) {
                return refuse(request, &error);
            }
            let resolved = request.value["id"].as_str().and_then(|id| resolve_command(state, window, id).ok());
            let Some((command, _)) = resolved else { return Some(request) };
            let values = request.value["values"].clone();
            if command.kind == "script" && (!command.bound_files.is_empty() || command.confirm == Some(true)) {
                // Name a wrong argument before asking anything.
                if let Err(error) = crate::execution::prepare(&command, &values) {
                    return refuse(request, &error);
                }
            }
            if state.utility.is_password(&command) {
                // Nothing a caller says about itself can stand for the user.
                return hold(state, ui, request, command, values, Reason::Password);
            }
            let command = bound(state, &command);
            match reason(state, &command) {
                Err(error) => refuse(request, &error),
                Ok(Some(Reason::Confirm)) if request.value["confirmed"] == true => Some(request),
                Ok(None) => Some(request),
                Ok(Some(reason)) => hold(state, ui, request, command, values, reason),
            }
        }
        #[cfg(feature = "test-tools")]
        Some("outside.fixture") if state.fixture => {
            let response = fixture(state, &request.value);
            let _ = request.respond(response);
            None
        }
        _ => Some(request),
    }
}
/// The arguments of the command, when no password is among the open values.
fn unread_password(state: &SharedState, window: &WindowRuntime, request: &Value) -> Result<Vec<rustcast_core::script_folder::Input>, String> {
    let Some((command, _)) = request["id"].as_str().and_then(|id| resolve_command(state, window, id).ok()) else { return Ok(vec![]) };
    let inputs = expanded(state, &command).and_then(|whole| outside::inputs(&whole)).unwrap_or_default();
    match outside::given_secret(&inputs, &request["values"]) {
        Some(name) => Err(format!("{name} is a password, and everything on the command line can be read by others. Use --secrets: it asks for it, or reads it from standard input.")),
        None => Ok(inputs),
    }
}
/// Passwords come beside the other values, so that the command line can refuse
/// one that other processes and the shell history have already seen.
fn take_secrets(state: &SharedState, window: &WindowRuntime, request: &mut Value) -> Result<(), String> {
    let secrets = request.as_object_mut().and_then(|request| request.remove("secrets"));
    let inputs = unread_password(state, window, request)?;
    let secrets = secrets.as_ref().and_then(Value::as_object);
    for input in inputs.iter().filter(|input| input.secret) {
        match secrets.and_then(|secrets| secrets.get(&input.name)) {
            Some(value) => {
                if !request["values"].is_object() {
                    request["values"] = json!({});
                }
                request["values"][&input.name] = value.clone();
            }
            None if input.required() => return Err(format!("{} is a password. Use --secrets: it asks for it, or reads it from standard input.", input.name)),
            None => {}
        }
    }
    Ok(())
}
fn hold(state: &mut SharedState, ui: Option<&Arc<Connection>>, request: crate::control::Envelope, command: Command, values: Value, reason: Reason) -> Option<crate::control::Envelope> {
    if ui.is_none() {
        return refuse(request, if reason == Reason::Approve { UNAPPROVED } else { "This command asks before it runs, and Ruycast has no screen here." });
    }
    match ask(state, command, values, reason, Origin::Request(Box::new(request))) {
        Err((error, Origin::Request(request))) => refuse(*request, &error),
        _ => None,
    }
}
fn expanded(state: &SharedState, command: &Command) -> Result<Command, String> {
    if matches!(command.kind.as_str(), "url" | "snippet") { answers::expanded(state, command) } else { Ok(command.clone()) }
}
fn known(state: &SharedState) -> impl Iterator<Item = Command> + '_ {
    answers::known(state).into_iter().chain(state.applications.iter().cloned())
}
fn tools(state: &SharedState) -> Value {
    let trust = Trust::load(&trust_file(state));
    let commands = &state.configuration.current().commands;
    let tools: Vec<_> = known(state)
        .filter(|command| command.enabled != Some(false) && trust.allows(Caller::Mcp, command, commands))
        // The words of a changed script are as new as its code.
        .filter(|command| may_start(state, command).is_ok())
        .filter_map(|command| {
            let whole = expanded(state, &command).ok().filter(|whole| outside::refused(whole, Caller::Mcp).is_none())?;
            let inputs = outside::inputs(&whole).ok()?;
            (!outside::needs_password(&inputs)).then(|| outside::tool(&command, &inputs))
        })
        .collect();
    json!({"readTools":trust.read_tools(),"tools":tools})
}
fn read(state: &SharedState, request: &Value) -> Result<Value, String> {
    if !Trust::load(&trust_file(state)).read_tools() {
        return Err("Searching from an assistant is off. Turn it on with: ruycast mcp allow read-tools".into());
    }
    if request["op"] == "mcp.status" {
        return Ok(json!({"name":"Ruycast","version":rustcast_core::product_version::CURRENT,"commands":state.configuration.current().commands.len(),
            "health":if state.healthy(true, None) { "healthy" } else { "needs-attention" }}));
    }
    let query = request["query"].as_str().filter(|query| query.len() <= 500).ok_or("Give a query of at most 500 bytes.")?;
    // Names only: targets, snippet texts and arguments stay here.
    Ok(system::local(state, query, 50).iter().map(|command| json!({"id":command.id,"title":rustcast_core::clean_title(&command.title),"kind":command.kind})).collect())
}
/// A command by its exact ID or alias, checked for this caller. The last value
/// says whether it is allowed without a question.
fn outside_command(state: &SharedState, id: &str, caller: Caller) -> Result<(Command, Command, bool), String> {
    let key = command_key(id);
    let command = known(state).find(|command| name_matches(command, &key)).ok_or("Unknown command.")?;
    let command = state.configuration.bound_now(&command);
    let trust = Trust::load(&trust_file(state));
    let commands = &state.configuration.current().commands;
    let allowed = trust.allows(caller, &command, commands);
    if caller == Caller::Mcp && !allowed {
        return Err(if trust.outdated(caller, &command, commands) {
            "This command changed after it was allowed for assistants. Look at it and allow it again with: ruycast mcp allow ID"
        } else {
            "This command is not allowed for assistants. Allow it with: ruycast mcp allow ID"
        }.into());
    }
    if command.enabled == Some(false) {
        return Err("Command is disabled.".into());
    }
    let whole = expanded(state, &command)?;
    if let Some(why) = outside::refused(&whole, caller) {
        return Err(why.into());
    }
    // Only a person at the launcher or a terminal can approve a script.
    may_start(state, &command)?;
    Ok((command, whole, allowed))
}
fn call(state: &mut SharedState, ui: Option<&Arc<Connection>>, mut request: crate::control::Envelope) -> Option<crate::control::Envelope> {
    let checked = (|| {
        let (command, whole, _) = outside_command(state, request.value["id"].as_str().unwrap_or_default(), Caller::Mcp)?;
        let values = outside::values(&command, &outside::inputs(&whole)?, &request.value["values"])?;
        Ok::<_, String>((command, whole, values))
    })();
    let (command, whole, values) = match checked {
        Ok(checked) => checked,
        Err(error) => return refuse(request, &error),
    };
    if command.kind == "snippet" {
        // An assistant gets the text; nothing is typed into another app.
        let run = ManagementRun::begin(state, &command, "cli", &values);
        let text = outside::snippet_text(&whole, &values);
        let mut response = run.finish(state, &command, "cli", &text.as_ref().map(|_| ()).map_err(Clone::clone));
        if let Ok(text) = text {
            response["result"] = json!({"stdout":text});
        }
        let _ = request.respond(response);
        return None;
    }
    request.value = json!({"op":"execute","id":command.id,"values":values,"outside":true});
    if outside::asks(&command) {
        return hold(state, ui, request, command, values, Reason::Mcp);
    }
    Some(request)
}
/// Starts a command in the app while its window stays hidden, as a shortcut does.
fn resume(state: &mut SharedState, window: &mut WindowRuntime, ui: &Arc<Connection>, command: Command, values: &Value, answered: bool, outside: bool) -> Result<(), String> {
    if state.execution.any(|c| matches!(&c.destination, ExecutionDestination::Native { ui: owner, .. } if owner.ptr_eq(&Arc::downgrade(ui)))) || window.system.action_running() {
        return Err("A command is already running in this window.".into());
    }
    if window.editing.token().is_some() {
        return Err(DRAFT.into());
    }
    let before = window.shown();
    window.field_preparation.cancel();
    window.field_request = None;
    if let Some(token) = window.results.token() {
        ui.cancel_result(token);
    }
    window.results.clear();
    window.session.actions_open = false;
    window.native_source = "hotkey";
    let prepared = if command.kind == "script" && !crate::system_search::apple_shortcuts::recognizes(&command) {
        crate::execution::prepare(&command, values)?
    } else {
        command.clone()
    };
    if outside {
        opens_page(state, &command);
    } else {
        window.session.go_on();
    }
    (state.outside.answered, state.outside.guest) = (answered, outside);
    let started = begin_native_job(state, window, ui, ui.latest_dismissal(), command, prepared, values, None, None);
    (state.outside.answered, state.outside.guest) = (false, false);
    if outside && window.shown() != before {
        // A view that is open at once, or what is left behind a closed one.
        window.arrive();
    }
    started
}
/// What starts now comes from outside; the Settings window waits as well when
/// this opens it.
pub(super) fn opens_page(state: &mut SharedState, command: &Command) {
    use rustcast_core::builtins::{of, Run};
    let opens = of(command).is_some_and(|builtin| matches!(builtin.run, Run::Settings | Run::Dashboard | Run::Welcome));
    state.outside.page = opens.then(Instant::now);
}
pub(super) fn take_page(state: &mut SharedState) -> bool {
    state.outside.page.take().is_some_and(|asked| asked.elapsed() < Duration::from_secs(5))
}
/// Makes the runtime's next message belong to this moment, not to an older view.
fn attend(window: &mut WindowRuntime, ui: &Connection) {
    window.input_intent = ui.global_action();
    window.dismissal = ui.latest_dismissal();
}
pub(super) fn answer(state: &mut SharedState, window: &mut WindowRuntime, ui: Option<&Arc<Connection>>, question: u64, allowed: bool) {
    let Some(pending) = state.outside.pending.take_if(|pending| pending.question == question) else {
        if let Some(ui) = ui.filter(|_| allowed) {
            attend(window, ui);
            window.notify(LATE.into(), false);
        }
        return;
    };
    if !allowed && pending.reason == Reason::Link {
        state.outside.rest_until = Some(Instant::now() + REST);
    }
    let result = if !allowed {
        Err("Cancelled on screen.".to_owned())
    } else if pending.asked.elapsed() >= PATIENCE {
        Err(LATE.into())
    } else {
        settle(state, &pending)
    };
    if let (Some(ui), Some(notice)) = (ui, state.outside.notice.take()) {
        attend(window, ui);
        window.notify(notice, false);
    }
    let id = pending.command.id.clone();
    if result.is_err() {
        state.remembering.remove(&id);
    }
    match (pending.origin, result) {
        (Origin::Request(request), Ok(())) => state.outside.ready.push_back(*request),
        (Origin::Request(request), Err(error)) => {
            refuse(*request, &error);
        }
        (Origin::Native, result) => {
            let Some(ui) = ui else { return };
            attend(window, ui);
            let result = result.and_then(|()| resume(state, window, ui, pending.command, &pending.values, true, pending.outside));
            // The person who cancelled knows; anything else is news.
            if let Err(error) = result {
                state.remembering.remove(&id);
                if allowed {
                    window.notify(error, false);
                }
            }
        }
    }
}
/// After a yes: the command and its file must still be what was on screen.
fn settle(state: &mut SharedState, pending: &Pending) -> Result<(), String> {
    if pending.reason == Reason::Password {
        // The number of a row is of one password and is never used again.
        return state.utility.is_password(&pending.command).then_some(()).ok_or_else(|| crate::utilities::EXPIRED.into());
    }
    let commands = &state.configuration.current().commands;
    let same = known(state).filter(|command| command.id == pending.command.id && command.enabled != Some(false))
        .any(|command| trust::identity(&bound(state, &command), commands) == trust::identity(&pending.command, commands));
    if !same {
        return Err("The command changed while it was being asked. Run it again.".into());
    }
    let files = unapproved(state, &pending.command);
    match pending.reason {
        _ if files.is_empty() => Ok(()),
        Reason::Approve => {
            let file = trust_file(state);
            crate::private_storage::secure_directory(file.parent().ok_or("Missing folder for permissions.")?)?;
            let notice = trust::approve(&file, &files, |path, bytes| crate::private_storage::write(path, bytes, true))?;
            state.outside.notice = notice;
            Ok(())
        }
        _ => Err(UNAPPROVED.into()),
    }
}
/// A ruycast:// address. Nothing in it is trusted, and a refusal is only shown.
pub(super) fn link(state: &mut SharedState, window: &mut WindowRuntime, ui: &Arc<Connection>, text: &str) {
    if !state.outside.rate.allow(Instant::now()) || ui.stop_requested() {
        return;
    }
    attend(window, ui);
    if let Err(error) = follow(state, window, ui, text) {
        window.notify(error, false);
    }
}
fn follow(state: &mut SharedState, window: &mut WindowRuntime, ui: &Arc<Connection>, text: &str) -> Result<(), String> {
    let now = Instant::now();
    if state.outside.rest_until.is_some_and(|until| now < until) {
        return Err("Links are ignored for half a minute after an unanswered or cancelled one.".into());
    }
    let link = link::parse(text)?;
    if window.editing.token().is_some() {
        return Err(DRAFT.into());
    }
    match link {
        Link::Open { scope, query } => match scope.as_str() {
            "snippets" | "quicklinks" => {
                show_launcher_scope(window, ui, &scope, Some(""), now)?;
                window.receive(query.as_deref().unwrap_or(""), now, ui);
                Ok(())
            }
            scope => {
                window.show(Some(""), now, ui)?;
                window.system.enter(crate::system_search::Scope::parse(scope).unwrap_or(crate::system_search::Scope::MainTabs));
                window.receive(query.as_deref().unwrap_or(""), now, ui);
                Ok(())
            }
        },
        Link::Run { id, values } => {
            let (command, whole, allowed) = outside_command(state, &id, Caller::Link)?;
            let given = Value::Object(values.into_iter().map(|(name, value)| (name, Value::from(value))).collect());
            let inputs = outside::inputs(&whole)?;
            if outside::needs_password(&inputs) {
                return fill_in(state, window, ui, &command, &whole, &inputs, &given, now);
            }
            let values = outside::values(&command, &inputs, &given)?;
            if starts_unasked(&command, allowed) {
                return resume(state, window, ui, command, &values, false, true);
            }
            ask(state, command, values, Reason::Link, Origin::Native).map_err(|(error, _)| error)
        }
    }
}
/// Whether a link may start this without a question. A command that is marked
/// to ask still does, and says who wants it.
fn starts_unasked(command: &Command, allowed: bool) -> bool {
    allowed && command.confirm != Some(true)
}
/// A link cannot give a password, so the launcher opens with the rest filled in.
#[allow(clippy::too_many_arguments)]
fn fill_in(state: &mut SharedState, window: &mut WindowRuntime, ui: &Arc<Connection>, command: &Command, whole: &Command, inputs: &[rustcast_core::script_folder::Input], given: &Value, now: Instant) -> Result<(), String> {
    if outside::given_secret(inputs, given).is_some() {
        outside::values(command, inputs, given)?;
    }
    let plain: Vec<_> = inputs.iter().filter(|input| !input.secret).cloned().collect();
    let values = outside::values(command, &plain, given)?;
    let mut fields = asked(&state.configuration.current().commands, whole)?;
    for field in &mut fields {
        if let Some(value) = values[&field.id].as_str() {
            field.default_value = value.into();
        }
    }
    window.show(Some(""), now, ui)?;
    window.native_source = "launcher";
    window.editing.open_template(&state.configuration, command, crate::template_form::Fields::new(fields));
    window.editing.from_link();
    // Letters on their way to the other app are no password.
    window.arrive();
    Ok(())
}
#[cfg(feature = "test-tools")]
fn fixture(state: &mut SharedState, request: &Value) -> Value {
    let event = match (request["link"].as_str(), request["allowed"].as_bool()) {
        (Some(link), None) => Some(HostEvent::Link(link.into())),
        (None, Some(allowed)) => Some(HostEvent::Answer { question: state.outside.serial, allowed }),
        _ => None,
    };
    if event.is_some_and(|event| state.events.try_send(event).is_err()) {
        return json!({"ok":false,"error":"Fixture queue is full."});
    }
    let asked = state.outside.asked.as_ref().filter(|_| state.outside.pending.is_some());
    json!({"ok":true,"result":asked.map(|asked| json!({"title":asked.title,"detail":asked.detail,"button":asked.button}))})
}
