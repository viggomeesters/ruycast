//! Values that a command asks for: in the search row or in a form.
use super::*;

pub(super) struct FieldRequest {
    pub(super) source: &'static str,
    pub(super) generation: u64,
    pub(super) command: rustcast_core::Command,
    pub(super) file: std::path::PathBuf,
    pub(super) config_revision: u64,
    pub(super) epoch: u64,
    pub(super) intent: u64,
    pub(super) dismissal: u64,
    pub(super) alias: bool,
    /// See `TypedEditor::from_start`.
    pub(super) from_start: bool,
    pub(super) launch: bool,
    pub(super) open_in: Option<String>,
    pub(super) deadline: Instant,
}
/// An editor that typing a name and a space opened.
pub(super) struct TypedEditor {
    pub(super) token: u64,
    pub(super) command: String,
    /// All text for the first field was typed when that field was already
    /// there or on its way. Other text was typed as a search, for all to see.
    pub(super) from_start: bool,
}
#[derive(Default)]
pub(super) struct InlineCommandKeys {
    pub(super) revision: Option<u64>,
    pub(super) by_key: std::collections::HashMap<String, usize>,
    /// The most spaces in one name.
    spaces: usize,
}
impl InlineCommandKeys {
    pub(super) fn prepare(&mut self, revision: u64, commands: &[rustcast_core::Command]) {
        if self.revision == Some(revision) {
            return;
        }
        self.by_key.clear();
        self.spaces = 0;
        for (index, command) in commands.iter().enumerate() {
            for name in std::iter::once(&command.id).chain(&command.aliases) {
                // The original scan always returned the first saved match.
                self.by_key.entry(command_key(name)).or_insert(index);
                self.spaces = self.spaces.max(name.chars().filter(|c| c.is_whitespace()).count());
            }
        }
        self.revision = Some(revision);
    }

    pub(super) fn find(&self, key: &str) -> Option<usize> {
        self.by_key.get(key).copied()
    }
    /// The longest name that the text starts with and that has a space behind
    /// it: its command and the place of that space. Nothing while a longer name
    /// is there or can still follow, such as "sign in" after "sign ".
    pub(super) fn typed(&self, query: &str) -> Option<(usize, usize)> {
        let spaces = query.char_indices().filter(|(_, c)| c.is_whitespace()).map(|(at, _)| at);
        let ends: Vec<_> = spaces.take(self.spaces + 1).collect();
        let found = ends.into_iter().rev().find_map(|at| Some((self.find(&command_key(&query[..at]))?, at)))?;
        let more = self.spaces > 0 && {
            let key = command_key(query);
            self.by_key.keys().any(|name| name.starts_with(&key))
        };
        (!more).then_some(found)
    }
}
/// Where the name of this command ends in the text, when a space follows it.
pub(super) fn name_end(command: &rustcast_core::Command, query: &str) -> Option<usize> {
    let names = std::iter::once(&command.id).chain(&command.aliases);
    let longest = names.clone().map(|name| name.chars().filter(|c| c.is_whitespace()).count()).max()?;
    let ends: Vec<_> = query.char_indices().filter(|(_, c)| c.is_whitespace()).map(|(at, _)| at).take(longest + 1).collect();
    ends.into_iter().rev().find(|at| name_matches(command, &command_key(&query[..*at])))
}
/// Opens the fields of a command whose name was typed with a space behind it.
/// Typed text goes on in the first one; a list has to be chosen from. Text that
/// was typed as a search does not become a password; it is dropped, so that it
/// is neither run nor searched for. See `TypedEditor::from_start`.
pub(super) fn open_typed(state: &SharedState, window: &mut WindowRuntime, command: &rustcast_core::Command, fields: crate::template_form::Fields, tail: &str, from_start: bool) -> Option<u64> {
    let first = fields.0.first()?;
    if !fields.inline() || !first.options.is_empty() && !tail.trim().is_empty() {
        return None;
    }
    let tail = if first.secret && !from_start { "" } else { tail };
    let mut fields = fields;
    if !tail.is_empty() {
        let mut typed = fields.0.to_vec();
        typed[0].default_value = tail.into();
        fields = crate::template_form::Fields::new(typed);
    }
    window.editing.open_template(&state.configuration, command, fields);
    let token = window.editing.token()?;
    // A long text started in the search row stays there.
    window.editing.set_run_inline(token, true);
    window.typed_editor = Some(TypedEditor { token, command: command.id.clone(), from_start });
    Some(token)
}
/// Return came before the fields that typing opened were on screen: runs with
/// what was typed, or leaves the row open for what is still missing.
pub(super) fn launch_typed(state: &mut SharedState, window: &mut WindowRuntime, ui: &Arc<Connection>, token: u64, dismissal: u64) {
    let fields = window.editing.view().and_then(|editor| editor.template_fields);
    let result = match fields {
        Some(fields) => {
            let values: Vec<_> = fields.0.iter().map(|field| (field.id.clone(), field.default_value.clone())).collect();
            match fields.missing(values.iter().map(|(_, value)| value.as_str())) {
                Some(index) => Err(format!("Enter {}.", fields.0[index].label)),
                None => submit_template(state, window, ui, token, dismissal, &values),
            }
        }
        None => submit_native_input(state, window, ui, token, dismissal),
    };
    if let Err(error) = result {
        window.editing.fail(error.clone());
        window.message = error;
    }
}
pub(super) fn capture_inline_query(state: &SharedState, window: &mut WindowRuntime, ui: &Connection, before: Option<(String, bool)>) {
    if ui.is_management || !window.session.visible || window.editing.token().is_some() || state.execution.any(|c|matches!(&c.destination,ExecutionDestination::Native{ui:owner,..} if std::ptr::eq(owner.as_ptr(),ui))) { return; }
    let query = &window.session.query;
    let Some(first) = query.find(char::is_whitespace) else { return };
    let commands = &state.configuration.current().commands;
    #[cfg(feature = "test-tools")]
    let linear_lookup = state.fixture && std::env::var_os("RUYCAST_INLINE_TIMING_LINEAR").is_some();
    #[cfg(not(feature = "test-tools"))]
    let linear_lookup = false;
    let found = if linear_lookup {
        let alias = command_key(&query[..first]);
        commands.iter().find(|command| name_matches(command, &alias)).map(|command| (command, first))
    } else {
        window.inline_command_keys.prepare(state.configuration.revision, commands);
        window.inline_command_keys.typed(query).and_then(|(command, index)| Some((commands.get(command)?, index)))
    };
    let Some((command, index)) = found else { return };
    let value = query[index..].strip_prefix(char::is_whitespace).unwrap_or_default();
    let from_start = value.is_empty() || before.is_some_and(|(id, from_start)| from_start && id == command.id);
    if matches!(command.kind.as_str(), "url" | "snippet") {
        let command = command.clone();
        if request_fields(state, window, ui, &command, true).is_ok() {
            if let Some(request) = &mut window.field_request {
                request.from_start = from_start;
            }
        }
        return;
    }
    if command.enabled != Some(false) && (command.input_prompt.is_none() || crate::script_arguments::asks(command)) {
        let Some(fields) = crate::outside::form(command) else { return };
        let (command, name, tail) = (command.clone(), query[..index].to_owned(), value.to_owned());
        let fields = recalled(state, &command, fields);
        if open_typed(state, window, &command, fields, &tail, from_start).is_some() {
            window.native_source = "launcher";
            window.session.set_query(&name);
            ui.adopt_query(&name, window.epoch);
        }
        return;
    }
    if command.enabled == Some(false) || command.input_prompt.is_none()
        || (!utilities::recognizes(command) && !crate::system_search::apple_shortcuts::recognizes(command) && crate::execution::eligible(command).is_err())
        || crate::execution::budget(command, None).is_err()
    {
        return;
    }
    window.native_source = "launcher";
    window
        .editing
        .open(&state.configuration, command, crate::actions::Mode::Input);
    let token = window.editing.token().expect("opened input");
    window
        .editing
        .update_input(token, 0, value)
        .expect("bounded input");
    window.editing.set_run_inline(token, true);
    window.editing.capture_input(token);
    window.typed_editor = Some(TypedEditor { token, command: command.id.clone(), from_start });
    let alias = command_key(&query[..index]);
    window.session.set_query(&alias);
    ui.adopt_query(&alias, window.epoch);
}
pub(super) fn input_operation(
    state: &mut SharedState,
    window: &mut WindowRuntime,
    ui: &Arc<Connection>,
    token: u64,
    operation: crate::connected::InputOperation,
    dismissal: u64,
    attempt: u64,
) -> Result<(), String> {
    if state.execution.any(|c|matches!(&c.destination,ExecutionDestination::Native{ui:owner,..} if std::ptr::eq(owner.as_ptr(),Arc::as_ptr(ui)))) {return Err("A command is already running in this window.".into());}
    match operation {
        crate::connected::InputOperation::Run => {
            window.session.actions_open = false;
            if window.editing.view().is_some_and(|editor| editor.template_fields.is_some()) {
                let values = window.editing.kept_values(token);
                return submit_template(state, window, ui, token, dismissal, &values);
            }
            submit_native_input(state, window, ui, token, dismissal)
        }
        crate::connected::InputOperation::Expand => {
            window.editing.set_run_inline(token, false);
            window.session.actions_open = false;
            Ok(())
        }
        crate::connected::InputOperation::Menu => {
            if !window.editing.run_inline() {
                return Err("This input is no longer inline.".into());
            }
            if ui.input_control_cancelled(attempt) {
                return Ok(());
            }
            window.editing.begin_input_menu(attempt);
            window.session.actions_open = true;
            Ok(())
        }
    }
}
pub(super) fn expire_fields(window: &mut WindowRuntime, ui: &Connection) {
    if window
        .field_request
        .as_ref()
        .is_some_and(|r| Instant::now() >= r.deadline)
    {
        let request = window.field_request.take().expect("expired fields");
        window.field_preparation.cancel();
        if ui.latest_intent() == request.intent
            && ui.latest_epoch() == request.epoch
            && ui.latest_dismissal() == request.dismissal
            && window.session.visible
        {
            window.message = "Template preparation timed out. Try again.".into();
        }
    }
}
pub(super) fn request_fields(
    state: &SharedState,
    window: &mut WindowRuntime,
    ui: &Connection,
    command: &rustcast_core::Command,
    alias: bool,
) -> Result<(), String> {
    if alias {
        window.native_source = "launcher";
    }
    let open_in = menu::chosen_app(window, command);
    if let Some(request) = window.field_request.as_mut().filter(|r| {
        r.command.id == command.id
            && r.config_revision == state.configuration.revision
            && r.alias == alias
    }) {
        request.source = window.native_source;
        request.epoch = window.epoch;
        request.intent = window.input_intent;
        request.dismissal = ui.latest_dismissal();
        request.launch = false;
        request.open_in = open_in;
        request.deadline = Instant::now() + Duration::from_secs(5);
        return Ok(());
    }
    let generation = window.field_preparation.request(answers::expanded(state, command)?)?;
    if alias {
        window.native_source = "launcher";
    }
    window.field_request = Some(FieldRequest {
        source: window.native_source,
        generation,
        command: command.clone(),
        file: state.configuration.file.clone(),
        config_revision: state.configuration.revision,
        epoch: window.epoch,
        intent: window.input_intent,
        dismissal: ui.latest_dismissal(),
        alias,
        from_start: false,
        launch: false,
        open_in,
        deadline: Instant::now() + Duration::from_secs(5),
    });
    if !alias {
        window.message = "Loading…".into();
    }
    Ok(())
}
/// The command as it was found on this Mac, such as a System Settings page,
/// unless a saved command took its place.
fn discovered<'a>(state: &'a SharedState, command: &rustcast_core::Command) -> Option<&'a rustcast_core::Command> {
    let found = state.applications.iter().find(|c| execution_identity(command, c))?;
    crate::applications::available(&state.configuration.current().commands, found).then_some(found)
}
/// Says why a chosen command did not open, also after a hotkey while the
/// launcher is closed.
fn fail_choice(window: &mut WindowRuntime, source: &str, error: String) {
    if source == "hotkey" {
        let text = if error.is_empty() { "Did not open. Ruycast shows what is wrong with the configuration." } else { &error };
        window.notify(text.to_owned(), false);
    }
    window.message = error;
}
pub(super) fn finish_fields(state: &mut SharedState, window: &mut WindowRuntime, ui: &Arc<Connection>) {
    let Some((generation, result)) = window.field_preparation.take() else {
        return;
    };
    if window
        .field_request
        .as_ref()
        .is_none_or(|r| r.generation != generation)
    {
        return;
    }
    let request = window.field_request.take().expect("current field request");
    if window.message == "Loading…" {
        window.message.clear();
    }
    if Instant::now() >= request.deadline
        || ui.latest_epoch() != request.epoch
        || ui.latest_intent() != request.intent
        || window.epoch != request.epoch
        || ui.stop_requested()
        || ui.latest_dismissal() != request.dismissal
        || (!window.session.visible && request.source != "hotkey")
        || window.editing.token().is_some()
        || window.session.actions_open
    {
        return;
    }
    let refused = match state.reload_watched() {
        // A broken file has a line of its own, which says what is wrong.
        Err(error) => Some(state.configuration.last_error.as_ref().map_or(error, |_| String::new())),
        Ok(_) => (request.file != state.configuration.file
            || !answers::known(state)
                .iter()
                .chain(discovered(state, &request.command))
                .any(|c| execution_identity(&request.command, c)))
        .then(|| "Selection changed. Try again.".to_owned()),
    };
    if let Some(error) = refused {
        // Someone who only typed a name chose nothing yet.
        if !request.alias || request.launch {
            fail_choice(window, request.source, error);
        }
        return;
    }
    window.input_intent = request.intent;
    let tail = if request.alias {
        let Some(at) = name_end(&request.command, &window.session.query) else { return };
        let alias = &window.session.query[..at];
        let key = command_key(alias);
        let current = state
            .configuration
            .current()
            .commands
            .iter()
            .find(|c| name_matches(c, &key));
        if current.is_none_or(|c| !execution_identity(&request.command, c))
            || ui.latest_epoch() != window.epoch
        {
            return;
        }
        Some((
            alias.to_string(),
            window.session.query[at..].strip_prefix(char::is_whitespace).unwrap_or_default().to_string(),
        ))
    } else {
        if ui.latest_epoch() != request.epoch
            || ui.latest_intent() != request.intent
            || window.epoch != request.epoch
        {
            return;
        }
        None
    };
    let fields = match result {
        Ok(fields) => recalled(state, &request.command, fields),
        Err(error) => {
            if !request.alias {
                window.message = error;
            }
            return;
        }
    };
    if let Some((alias, tail)) = tail {
        let opened = open_typed(state, window, &request.command, fields.clone(), &tail, request.from_start);
        if opened.is_none() && !request.launch {
            return;
        }
        window.session.set_query(&alias);
        ui.adopt_query(&alias, window.epoch);
        match opened {
            Some(token) if request.launch => launch_typed(state, window, ui, token, request.dismissal),
            Some(_) => {}
            // More than the row has room for: the form, with what was typed.
            None if !fields.0.is_empty() => {
                let mut typed = fields.0.to_vec();
                // What was meant as a password does not go anywhere else.
                let carried = !tail.trim().is_empty() && !typed[0].secret;
                if let Some(field) = typed.iter_mut().find(|field| field.options.is_empty() && !field.secret).filter(|_| carried) {
                    field.default_value = tail;
                }
                window.editing.open_template(&state.configuration, &request.command, crate::template_form::Fields::new(typed));
            }
            None => {
                if let Err(error) = admit_native(state, window, ui, request.dismissal) {
                    window.message = error;
                }
            }
        }
    } else if fields.0.is_empty() {
        let command = request.command;
        window.open_in = request.open_in.map(|app| (command.id.clone(), app));
        let result = if command.kind == "snippet" {
            start_native_snippet(
                state,
                window,
                ui,
                request.dismissal,
                command,
                json!({}),
                None,
            )
        } else {
            start_native_open(
                state,
                window,
                ui,
                request.dismissal,
                command,
                json!({}),
                None,
            )
        };
        window.open_in = None;
        if let Err(error) = result {
            fail_choice(window, request.source, error);
        }
    } else {
        if request.source == "hotkey" && !window.session.visible {
            if window.show(Some(""), Instant::now(), ui).is_err() {
                return;
            }
            window.native_source = "hotkey";
        }
        let defaults: Vec<_> = fields
            .0
            .iter()
            .map(|f| (f.id.clone(), f.default_value.clone()))
            .collect();
        window
            .editing
            .open_template(&state.configuration, &request.command, fields);
        window.editing.set_open_in(request.open_in);
        if request.launch {
            let token = window.editing.token().expect("template opened");
            if let Err(error) =
                submit_template(state, window, ui, token, request.dismissal, &defaults)
            {
                window.editing.fail(error.clone());
                window.message = error;
            }
        }
    }
}
fn submit_native_input(
    state: &mut SharedState,
    window: &mut WindowRuntime,
    ui: &Arc<Connection>,
    token: u64,
    dismissal: u64,
) -> Result<(), String> {
    state.reload_watched()?;
    window.sync(state);
    let (base, input, file) = window
        .editing
        .input(token)
        .ok_or("This input is no longer open.")?;
    if file != state.configuration.file {
        return Err("Configuration folder changed. Reopen the command before running.".into());
    }
    let current = &answers::known(state)
        .into_iter()
        .find(|c| execution_identity(base, c))
        .ok_or("Command changed. Reopen it before running.")?;
    crate::execution::budget(current, Some(input))?;
    let input = window.editing.input_execution_value(token)?;
    crate::execution::budget(current, Some(&input))?;
    let key = window
        .editing
        .view()
        .and_then(|e| e.command["inputKey"].as_str().map(str::to_string))
        .unwrap_or_else(|| "input".into());
    let given = vec![(key.clone(), input.clone())];
    let values = json!({key:input});
    let prepared = if crate::management_commands::dashboard(current) || matches!(current.kind.as_str(), "app" | "url" | "path" | "snippet" | "window") || system::builtins::known(current) || crate::system_search::apple_shortcuts::recognizes(current) || utilities::recognizes(current) {
        current.clone()
    } else {
        crate::execution::prepare(current, &values)?
    };
    let command = current.clone();
    remember(state, &command, given);
    begin_native_job(state, window, ui, dismissal, command.clone(), prepared, &values, Some(token), None).inspect_err(|_| drop(state.remembering.remove(&command.id)))
}
pub(super) fn submit_template(
    state: &mut SharedState,
    window: &mut WindowRuntime,
    ui: &Arc<Connection>,
    token: u64,
    dismissal: u64,
    supplied: &[(String, String)],
) -> Result<(), String> {
    state.reload_watched()?;
    window.sync(state);
    let view = window
        .editing
        .view()
        .filter(|e| e.token == token)
        .ok_or("This input is no longer open.")?;
    let fields = view
        .template_fields
        .as_ref()
        .ok_or("Template fields changed. Reopen the command.")?;
    let values = crate::template_form::values(fields, supplied)?;
    let (base, _, file) = window
        .editing
        .input(token)
        .ok_or("This input is no longer open.")?;
    if file != state.configuration.file {
        return Err("Configuration folder changed. Reopen the command before running.".into());
    }
    let command = answers::known(state)
        .into_iter()
        .find(|c| execution_identity(base, c))
        .ok_or("Command changed. Reopen it before running.")?;
    let prepared = if command.kind == "script" { crate::execution::prepare(&command, &values)? } else { command.clone() };
    remember(state, &command, supplied.to_vec());
    begin_native_job(state, window, ui, dismissal, command.clone(), prepared, &values, Some(token), None).inspect_err(|_| drop(state.remembering.remove(&command.id)))
}
#[cfg(test)]
mod tests {
    use super::inline_tests::*;
    use super::*;
    #[test]
    fn a_found_page_counts_until_it_goes_or_a_saved_command_takes_its_place() {
        let (_temp, mut state, _window, _ui, _target) = setup();
        let page: rustcast_core::Command = serde_json::from_value(json!({"id":"settings.dev.fixture.pane","title":"Pane","kind":"url","target":"x-apple.systempreferences:dev.fixture.pane"})).unwrap();
        assert!(discovered(&state, &page).is_none());
        state.applications = vec![page.clone()];
        assert_eq!(discovered(&state, &page).unwrap().id, page.id);
        assert!(discovered(&state, &rustcast_core::Command { target: "x-apple.systempreferences:other".into(), ..page.clone() }).is_none());
        let mut config = serde_json::to_value(state.configuration.current()).unwrap();
        config["commands"] = json!([{"id":page.id,"title":"Own","kind":"url","target":"https://example.invalid/"}]);
        state.configuration.save(&config).unwrap();
        assert!(discovered(&state, &page).is_none());
    }
    #[test]
    fn a_name_never_opens_while_a_longer_one_is_there_or_can_follow() {
        let (_temp, mut state, _window, _ui, _target) = setup();
        let mut config = serde_json::to_value(state.configuration.current()).unwrap();
        config["commands"] = json!([
            {"id":"own.sign","aliases":["sign"],"title":"Sign","kind":"url","target":"https://example.invalid/{a}"},
            {"id":"own.key","aliases":["sign in"],"title":"Key","kind":"url","target":"https://example.invalid/{argument name=\"Token\" type=\"password\"}"},
            {"id":"own.g","aliases":["g"],"title":"G","kind":"url","target":"https://example.invalid/{a}"},
            {"id":"own.drive","aliases":["g drive"],"title":"Drive","kind":"url","target":"https://example.invalid/{a}"}
        ]);
        state.configuration.save(&config).unwrap();
        let commands = &state.configuration.current().commands;
        let mut keys = InlineCommandKeys::default();
        keys.prepare(state.configuration.revision, commands);
        let opens = |text: &str| keys.typed(text).map(|(command, end)| (commands[command].id.as_str(), end));
        for (text, name, id) in [("sign in secret", "sign in ", "own.key"), ("g drive report", "g drive ", "own.drive"), ("Sign In secret", "Sign In ", "own.key")] {
            for end in 1..=text.len() {
                let expected = (end >= name.len()).then_some((id, name.len() - 1));
                assert_eq!(opens(&text[..end]), expected, "{:?}", &text[..end]);
            }
        }
        assert_eq!(opens("sign i"), None);
        assert_eq!(opens("sign it"), Some(("own.sign", 4)));
        assert_eq!(opens("sign inside"), Some(("own.sign", 4)));
        assert_eq!(opens("g x"), Some(("own.g", 1)));
    }
    #[test]
    fn inline_command_keys_match_config_order_unicode_and_reload() {
        let (_temp, mut state, _window, _ui, _target) = setup();
        let mut config = serde_json::to_value(state.configuration.current()).unwrap();
        config["commands"] = json!([
            {"id":"first","aliases":["Café"],"title":"First","kind":"snippet","target":"First","enabled":false},
            {"id":"Cafe\u{0301}","aliases":["work"],"title":"Second","kind":"snippet","target":"Second"},
            {"id":"third","title":"Third","kind":"snippet","target":"Third"}
        ]);
        state.configuration.save(&config).unwrap();

        let mut keys = InlineCommandKeys::default();
        for iteration in 0..2 {
            let commands = &state.configuration.current().commands;
            keys.prepare(state.configuration.revision, commands);
            for name in ["CAFÉ", "Cafe\u{0301}", "first", "work", "missing"] {
                let key = command_key(name);
                assert_eq!(keys.find(&key), commands.iter().position(|command| name_matches(command, &key)));
            }
            let composed = command_key("CAFÉ");
            assert_eq!(commands[keys.find(&composed).unwrap()].id,
                if iteration == 0 { "first" } else { "Cafe\u{0301}" });
            if iteration == 0 {
                config["commands"].as_array_mut().unwrap().remove(0);
                let prior_revision = state.configuration.revision;
                state.configuration.actor_copy().save(&config).unwrap();
                assert!(state.configuration.reload().unwrap());
                assert_ne!(state.configuration.revision, prior_revision);
            }
        }
    }
}
