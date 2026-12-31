//! Utilities composition. All profile/Keychain I/O runs in bounded workers.
//! A generated password is copied first; keeping it can wait for macOS.
//! actual clipboard/desktop effects reuse the existing main-owned paste tickets.
use super::*;
use crate::{
    password_history::{PasswordHistory, Reading},
    undo::{Claim, Removed},
    utilities::{Caller, Changed, Effect, Note, RemovedText, TextChange},
    utility_jobs::{Jobs, Listed, Operation, Output, Store},
    utility_storage::{Authority, NativeStorage},
};
use rustcast_core::builtins::{History, Run, Utility};
use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicBool, AtomicU8, Ordering},
        Mutex,
    },
};

/// How long `ruycast run` waits for the Keychain before it says that a value
/// was copied and is still being kept.
const KEEP_WAIT: Duration = Duration::from_secs(30);
/// A list that takes this long may be waiting for a question of macOS.
const ASKED_AFTER: Duration = Duration::from_secs(2);
/// How often a loss that has to be told looks whether the screen is unlocked.
const LOCKED_AGAIN: Duration = Duration::from_secs(5);
/// For an access that is under way when the app ends.
const END_GRACE: Duration = Duration::from_millis(500);

enum QueryContext {
    Cli {
        request: crate::control::Envelope,
        mode: Option<String>,
    },
    Native {
        revoked: Arc<AtomicBool>,
        mode: String,
        epoch: u64,
        intent: u64,
        dismissal: u64,
        revision: u64,
        /// How many changes the launcher had been told when this began.
        changes: u64,
    },
    /// One text changes. This ends well also when the launcher closes.
    Change {
        /// The query of the list that comes along.
        query: Option<String>,
        /// The form that waits for it.
        form: Option<u64>,
        /// The removal that comes back.
        claim: Option<Claim>,
    },
}
/// The rows that one caller was given last, without the values behind them.
#[derive(Default)]
struct Known {
    commands: HashMap<String, rustcast_core::Command>,
    kinds: HashMap<String, String>,
}
pub(super) struct State {
    pub store: Store,
    jobs: Jobs<QueryContext>,
    known: [Known; 2],
    /// The rows of what left the file since the last look.
    gone: crate::utilities::Gone,
    pub changes: HashMap<String, Arc<AtomicU8>>,
    passwords: Arc<PasswordHistory>,
    /// What could not be kept and is on its way to the screen: its number and
    /// that of the notice.
    offered: Option<(u64, u64)>,
    /// When to look again whether it can be told.
    again: Option<Instant>,
    logged: u64,
    /// A change of a text is being saved, for either window.
    changing: bool,
    /// The changes that the launcher was told.
    told: u64,
    /// A test has a file for this and does not depend on the screen of its Mac.
    locked: Option<std::path::PathBuf>,
}
impl State {
    pub fn new(
        paths: &ProfilePaths,
        fixture: bool,
        lease: Option<crate::control::ProfileLease>,
        wake: mpsc::SyncSender<HostEvent>,
    ) -> Result<Self, String> {
        let mut storage = if fixture {
            NativeStorage::fixture(paths.root.clone())?
        } else {
            NativeStorage::production(paths.root.clone())?
        };
        let passwords = Arc::new(PasswordHistory::new(Box::new(storage.keychain()), &paths.root, lease.clone(), wake.clone()));
        if let Some(lease) = lease {
            storage.retain_profile(lease);
        }
        let utilities = crate::utilities::Utilities::new(storage);
        let gone = utilities.gone();
        let store = Arc::new(Mutex::new(utilities));
        Ok(Self {
            gone,
            jobs: Jobs::new(store.clone(), passwords.clone(), wake),
            store,
            known: Default::default(),
            changes: Default::default(),
            passwords,
            offered: None,
            again: None,
            logged: 0,
            changing: false,
            told: 0,
            locked: fixture.then(|| paths.root.join("test-screen-locked")),
        })
    }
    pub fn finish(&self) {
        self.passwords.finish(END_GRACE);
    }
    pub fn command(&self, id: &str) -> Option<&rustcast_core::Command> {
        self.known.iter().flat_map(|known| known.commands.values()).find(|c| command_key(&c.id) == id)
    }
    /// Whether this copies an earlier password. Its target decides: a command
    /// in the configuration could name a row too.
    pub fn is_password(&self, command: &rustcast_core::Command) -> bool {
        command.target.strip_prefix("utility.history:").is_some_and(|token| {
            let row = format!("{}{token}", crate::utilities::ROW);
            self.known.iter().any(|known| known.kinds.get(&row).is_some_and(|kind| kind == "password"))
        })
    }
    pub fn busy(&self) -> bool {
        self.jobs.busy()
    }
    pub fn next_wake(&self) -> Option<Instant> {
        self.jobs.next_wake().into_iter().chain(self.again).min()
    }
    pub fn locked(&self) -> bool {
        self.locked.as_ref().map_or_else(crate::clipboard_pace::locked, |file| file.exists())
    }
    /// The run copied a password and waits for what becomes of the history.
    pub fn keeps(&self, context: &ExecutionContext) -> bool {
        crate::utilities::makes_password(&context.command.target)
            && self.changes.get(&context.trace).is_some_and(|phase| phase.load(Ordering::Acquire) == 1)
    }
    fn remember(&mut self, caller: Caller, mode: &str, rows: &[rustcast_core::Command]) {
        let kind = kind(mode).unwrap_or("");
        // The domain owns the exact expiring token map. Keep only bounded
        // metadata here, never the text/password values behind a token.
        let Known { commands, kinds } = &mut self.known[caller as usize];
        commands.retain(|id, _| kinds.get(id).is_none_or(|old| old != kind));
        kinds.retain(|_, old| old != kind);
        if commands.len() + rows.len() > 250 {
            commands.clear();
            kinds.clear();
        }
        for c in rows {
            kinds.insert(c.id.clone(), kind.into());
            commands.insert(c.id.clone(), c.clone());
        }
    }
    /// The title of a text can be the text itself.
    fn forget(&mut self) {
        for row in std::mem::take(&mut *self.gone.lock().unwrap_or_else(|poisoned| poisoned.into_inner())) {
            for known in &mut self.known {
                known.commands.remove(&row);
                known.kinds.remove(&row);
            }
        }
    }
    /// Nobody keeps the title that this row had before.
    fn retitle(&mut self, row: &str, rows: &[rustcast_core::Command]) {
        for known in &mut self.known {
            if known.commands.contains_key(row) {
                match rows.iter().find(|command| command.id == row) {
                    Some(command) => drop(known.commands.insert(row.into(), command.clone())),
                    None => drop(known.commands.remove(row)),
                }
            }
        }
    }
}
#[derive(Default)]
pub(super) struct Window {
    pub revoked: Arc<AtomicBool>,
    pub mode: Option<String>,
    stamp: Option<(String, String, u64, u64, u64)>,
    pub busy: bool,
    /// The password history was read for this view; typing uses that answer.
    listed: Option<Reading>,
    /// What could not be kept, for as long as this view is there.
    unsaved: Option<String>,
    since: Option<Instant>,
    ready: Option<Vec<rustcast_core::Command>>,
    /// The list is read again, and this row stays selected.
    keep: Option<Place>,
    /// Names and masks of the texts in the list, by row.
    notes: HashMap<String, Note>,
}
/// The selected row of a list.
struct Place {
    mode: String,
    query: String,
    epoch: u64,
    row: String,
    at: usize,
}
impl Window {
    pub fn note(&self, row: &str) -> Option<&Note> {
        self.notes.get(row)
    }
    pub fn subtitles(&self) -> impl Iterator<Item = (String, String)> + '_ {
        self.notes.iter().filter_map(|(row, note)| Some((row.clone(), note.subtitle.clone()?)))
    }
    pub fn progress(&self) -> &'static str {
        if self.asked() { crate::empty_states::KEYCHAIN } else { "Loading…" }
    }
    pub fn asked(&self) -> bool {
        self.busy && self.since.is_some_and(|since| since.elapsed() >= ASKED_AFTER)
    }
    /// When the text of a slow list changes.
    pub fn wake(&self) -> Option<Instant> {
        self.since.filter(|_| self.busy && !self.asked()).map(|since| since + ASKED_AFTER)
    }
}
impl Drop for Window {
    fn drop(&mut self) {
        self.revoked.store(true, Ordering::Release);
    }
}
pub(super) fn kind(mode: &str) -> Option<&'static str> {
    rustcast_core::builtins::history(mode).map(|history| match history {
        History::Text => "text",
        History::Password => "password",
        History::Username => "username",
    })
}
pub(super) fn recognizes(command: &rustcast_core::Command) -> bool {
    rustcast_core::builtins::of(command).is_some_and(|builtin| matches!(builtin.run, Run::Utility(_)))
        || (command.kind == "builtin" && command.target.starts_with("utility.history:"))
}
pub(super) fn show(
    state: &mut SharedState,
    w: &mut WindowRuntime,
    ui: &Arc<Connection>,
    mode: &str,
    query: Option<&str>,
    received: Instant,
) -> Result<(), String> {
    let history = rustcast_core::builtins::history(mode).ok_or("Unknown Utility history.")?;
    w.show(query.or(Some("")), received, ui)?;
    w.session.allow_extras(false);
    w.utility.mode = Some(rustcast_core::builtins::find(Run::Utility(Utility::History(history))).target.into());
    w.utility.stamp = None;
    refresh(state, w, ui);
    Ok(())
}
/// Opens it from the app. What is written about it waits until it shows.
pub(super) fn show_command(
    state: &mut SharedState,
    w: &mut WindowRuntime,
    ui: &Arc<Connection>,
    command: &rustcast_core::Command,
    received: Instant,
    values: &Value,
) -> Result<(), String> {
    let (result, account) = open_command(state, w, ui, command, received, values);
    let opened = result.is_ok();
    w.after_publish(move |state, w| {
        if let (Err(error), _) = account(state) {
            if opened {
                w.message = error;
                w.stamp = None;
            }
        }
    });
    result
}
/// How it went, and the ID of its log entry when it went wrong.
pub(super) type Noted = (Result<(), String>, Option<String>);
/// Opens it, and gives back what still has to be written: the log, the usage
/// and the ranking. That gives the outcome with the ID of its log entry.
pub(super) fn open_command(
    state: &mut SharedState,
    w: &mut WindowRuntime,
    ui: &Arc<Connection>,
    command: &rustcast_core::Command,
    received: Instant,
    values: &Value,
) -> (Result<(), String>, impl FnOnce(&mut SharedState) -> Noted + 'static) {
    let source = w.native_source;
    let started = Instant::now();
    let trace = uuid();
    let mut span = crate::analytics::Span::new(state.analytics.client(), &command.id, source);
    let logged_id = crate::activity::Activity::log_id(&command.id, values, &state.configuration.paths.home);
    let shown = show(state, w, ui, &command.target, None, received);
    let (took, secrets, id) = (started.elapsed(), log_secrets(values), command.id.clone());
    if let Some(span) = &mut span { span.stop(); }
    if shown.is_ok() { system::note_use(state, &id, source); }
    learn(state, w, &command.id, shown.is_ok());
    let mut result = shown.clone();
    (shown, move |state: &mut SharedState| {
        state.activity.record(&trace, &logged_id, source, None);
        if result.is_ok() {
            if let Err(error) = state.activity.success(&id) {
                result = Err(format!(
                    "History opened, but usage could not be saved: {error}"
                ));
            }
            if source == "launcher" {
                if let Err(error) = state
                    .ranking
                    .record_success(&id, crate::activity::now())
                {
                    result = Err(format!(
                        "History opened, but search ranking could not be saved: {error}"
                    ));
                }
            }
        }
        let success = result.is_ok();
        let response=match &result {Ok(())=>json!({"ok":true}),Err(error)=>json!({"ok":false,"error":error})};
        state.activity.record_response(
            &trace,
            &logged_id,
            source,
            took.as_secs_f64() * 1000.,
            &response,
            (&secrets, &state.configuration.paths.home),
        );
        if let Some(span) = span {
            span.finish(
                success,
                crate::analytics::failure_code(result.as_ref().err().map(String::as_str).unwrap_or("")),
            );
        }
        let diagnostic = result.is_err().then_some(trace);
        (result, diagnostic)
    })
}
pub(super) fn refresh(state: &mut SharedState, w: &mut WindowRuntime, ui: &Arc<Connection>) {
    if w.editing.token().is_none() && !w.session.actions_open {
        if let Some(rows) = w.utility.ready.take() {
            let selected = w.session.selection.is_some();
            w.session.set_external_results(rows, selected);
            w.stamp = None;
        }
    }
    if !w.session.visible {
        // Nobody looks at the passwords any more.
        w.utility.listed = None;
    }
    let Some(mode) = w
        .utility
        .mode
        .clone()
        .filter(|_| w.session.visible && w.session.library.is_none())
    else {
        return;
    };
    let stamp = (
        mode.clone(),
        w.session.query.clone(),
        w.epoch,
        ui.latest_dismissal(),
        state.configuration.revision,
    );
    if w.utility.stamp.as_ref() == Some(&stamp) {
        return;
    }
    w.utility.stamp = Some(stamp);
    let passwords = crate::utility_jobs::passwords(&mode);
    if !std::mem::replace(&mut w.utility.busy, true) {
        w.utility.since = passwords.then(Instant::now);
    }
    if w.utility.unsaved.is_some() {
        // It comes back below the list.
        w.message.clear();
    }
    // What is read again stays there until the new rows come, with its menu.
    w.utility.keep = w.utility.keep.take().filter(|place| place.mode == mode && place.query == w.session.query && place.epoch == w.epoch);
    if w.utility.keep.is_none() {
        w.session.set_external_results(vec![], false);
    }
    w.stamp = None;
    let epoch = w.epoch;
    let intent = ui.latest_intent();
    let dismissal = ui.latest_dismissal();
    let revision = state.configuration.revision;
    let weak = Arc::downgrade(ui);
    let revoked = w.utility.revoked.clone();
    let query_revoked = revoked.clone();
    let live: crate::execution::Live = Arc::new(move || {
        !revoked.load(Ordering::Acquire)
            && weak.upgrade().is_some_and(|ui| {
                !ui.stop_requested()
                    && ui.latest_epoch() == epoch
                    && ui.latest_dismissal() == dismissal
            })
    });
    let context = QueryContext::Native {
        revoked: query_revoked,
        mode: mode.clone(),
        epoch,
        intent,
        dismissal,
        revision,
        changes: state.utility.told,
    };
    if passwords && w.utility.listed.is_none() {
        w.utility.listed = Some(state.utility.passwords.view());
    }
    if let Err((error, _)) = state.utility.jobs.start(
        Operation::Search {
            mode,
            query: w.session.query.clone(),
            caller: Caller::Launcher,
        },
        live,
        // A person may need any time for the question of macOS.
        (!passwords).then(|| Instant::now() + Duration::from_secs(5)),
        context,
    ) {
        w.utility.busy = false;
        w.utility.stamp = None;
        w.message = error;
    }
}
pub(super) fn request(
    state: &mut SharedState,
    request: crate::control::Envelope,
) -> Result<(), crate::control::Envelope> {
    let operation = match request.value["op"].as_str() {
        Some("search") => {
            let mode = request.value["mode"]
                .as_str()
                .or(request.value["scope"].as_str())
                .unwrap_or("commands");
            if kind(mode).is_none() {
                return Err(request);
            }
            Operation::Search {
                mode: mode.into(),
                query: request.value["query"].as_str().unwrap_or("").into(),
                caller: Caller::Outside,
            }
        }
        Some("utilities.import") => {
            if !request.value["profile"].is_object() {
                let _ = request.respond(json!({"ok":false,"error":"Missing utilities profile."}));
                return Ok(());
            }
            Operation::Import(
                request.value["profile"].clone(),
                request.context.utility_publication(false),
            )
        }
        _ => return Err(request),
    };
    let mode = match &operation {
        Operation::Search { mode, .. } => Some(mode.clone()),
        _ => None,
    };
    if mode.as_deref().is_some_and(crate::utility_jobs::passwords) {
        state.utility.passwords.forget();
    }
    let context = request.context.clone();
    let deadline = Some(context.deadline());
    let live = Arc::new(move || context.is_live());
    if let Err((error, QueryContext::Cli { request, .. })) = state.utility.jobs.start(
        operation,
        live,
        deadline,
        QueryContext::Cli { request, mode },
    ) {
        let _ = request.respond(json!({"ok":false,"error":error}));
    }
    Ok(())
}
pub(super) fn poll(state: &mut SharedState, w: &mut WindowRuntime, ui: Option<&Arc<Connection>>) {
    let done = state.utility.jobs.poll();
    state.utility.forget();
    for (context, result) in done {
        match context {
            QueryContext::Cli { request, mode } => {
                let response = match result {
                    Ok(Output::Rows(Listed { rows, .. })) => {
                        if let Some(mode) = mode {
                            state.utility.remember(Caller::Outside, &mode, &rows);
                        }
                        json!({"ok":true,"result":rows})
                    }
                    Ok(Output::Imported(result, warning)) => {
                        json!({"ok":true,"result":result,"durabilityWarning":warning})
                    }
                    Ok(Output::Changed(..)) => json!({"ok":false,"error":"Unexpected answer."}),
                    Err(error) => json!({"ok":false,"error":error}),
                };
                let _ = request.respond(response);
            }
            QueryContext::Change { query, form, claim } => {
                state.utility.changing = false;
                state.utility.told += 1;
                w.stamp = None;
                match result {
                    Ok(Output::Changed(changed, warning, listed)) => {
                        if let Some(claim) = claim {
                            claim.done();
                        }
                        if let Some(token) = form {
                            w.editing.cancel(token);
                        }
                        changed_text(state, w, ui, changed, warning, listed, query);
                    }
                    Ok(_) => {}
                    Err(error) => {
                        // Its row may be gone: show what there is now.
                        read_again(w);
                        if form.is_some_and(|token| w.editing.token() == Some(token)) {
                            w.editing.set_saving(false);
                            w.editing.fail(error.clone());
                            w.message = error;
                        } else {
                            tell(w, ui, error, false);
                        }
                    }
                }
            }
            QueryContext::Native {
                revoked,
                mode,
                epoch,
                intent,
                dismissal,
                revision,
                changes,
            } => {
                let Some(ui) = ui else {
                    continue;
                };
                if revoked.load(Ordering::Acquire)
                    || !Arc::ptr_eq(&revoked, &w.utility.revoked)
                    || w.utility.mode.as_deref() != Some(&mode)
                    || w.epoch != epoch
                    || ui.latest_epoch() != epoch
                    || ui.latest_dismissal() != dismissal
                    || !w.session.visible
                    || state.configuration.revision != revision
                {
                    continue;
                }
                w.utility.busy = false;
                w.stamp = None;
                if changes != state.utility.told {
                    // Read before a text changed, perhaps before it was masked.
                    read_again(w);
                    continue;
                }
                match result {
                    Ok(Output::Rows(Listed { rows, notes })) => {
                        state.utility.remember(Caller::Launcher, &mode, &rows);
                        w.utility.notes = notes;
                        let free = !w.session.actions_open && w.editing.token().is_none();
                        if let Some(place) = w.utility.keep.take() {
                            replace(w, rows, Some(place.row), place.at);
                            if free {
                                w.message.clear();
                            }
                        } else if free {
                            w.session
                                .set_external_results(rows, ui.latest_intent() != intent);
                            w.message.clear();
                        } else {
                            w.utility.ready = Some(rows);
                        }
                    }
                    Err(error) => {
                        w.utility.keep = None;
                        w.session.set_external_results(vec![], false);
                        w.message = error;
                    }
                    _ => {}
                }
            }
        }
    }
}
/// Gives a notice about a change, wherever it was started and also when the
/// launcher closed in the meantime.
fn tell(w: &mut WindowRuntime, ui: Option<&Arc<Connection>>, text: String, success: bool) {
    w.notify(text, success);
    if let (Some(ui), Some(notice)) = (ui, &mut w.passive_notice) {
        (notice.epoch, notice.intent, notice.dismissal) = (ui.latest_epoch(), ui.latest_intent(), ui.latest_dismissal());
    }
}
/// Reads the list once more, for the same view and with the same row selected.
fn read_again(w: &mut WindowRuntime) {
    w.utility.stamp = None;
    let (Some(mode), Some(at), Some(row)) = (w.utility.mode.clone(), w.session.selection, w.session.selected()) else { return };
    w.utility.keep = Some(Place { mode, query: w.session.query.clone(), epoch: w.epoch, row: row.id.clone(), at });
}
/// Puts new rows in the place of the old ones, also behind an open menu or
/// form. The row that was selected stays so. When it is gone its neighbour is
/// selected, and the menu closes: that was about the other row.
fn replace(w: &mut WindowRuntime, rows: Vec<rustcast_core::Command>, row: Option<String>, at: usize) {
    let (row, at) = w.session.selected().map(|now| now.id.clone()).zip(w.session.selection).map_or((row, at), |(now, at)| (Some(now), at));
    w.session.set_external_results(rows, true);
    if w.session.selection.is_some() {
        return;
    }
    let open = w.session.actions_open;
    let same = w.session.rows().position(|command| Some(&command.id) == row.as_ref());
    w.session.select_row(Some(same.unwrap_or_else(|| at.min(w.session.row_count().saturating_sub(1)))));
    w.session.actions_open = open && same.is_some();
}
/// Shows what became of a text: the notice, undo, and the list with the text
/// still selected, or what took its place.
fn changed_text(state: &mut SharedState, w: &mut WindowRuntime, ui: Option<&Arc<Connection>>, changed: Changed, warning: Option<String>, listed: Option<Listed>, query: Option<String>) {
    let undo = changed.removed.and_then(|removed| state.undo.offer(removed.label(), Removed::Text(removed)));
    tell(w, ui, [Some(changed.message), warning].into_iter().flatten().collect::<Vec<_>>().join(" "), true);
    w.offer_undo(undo);
    if let Some(row) = &changed.row {
        state.utility.retitle(row, listed.as_ref().map_or(&[], |listed| &listed.rows));
    }
    if w.utility.mode.as_deref().and_then(kind) != Some("text") {
        return;
    }
    // Rows that were read before this change are out of date.
    (w.utility.ready, w.utility.keep) = (None, None);
    let Some(Listed { rows, notes }) = listed.filter(|_| w.session.visible && query.as_ref() == Some(&w.session.query)) else {
        // Not the old rows until the new ones are there: a text that was just
        // masked would stay readable.
        read_again(w);
        w.session.set_external_results(vec![], false);
        return;
    };
    state.utility.remember(Caller::Launcher, "text-history", &rows);
    w.utility.notes = notes;
    let before = w.session.selection.unwrap_or(0);
    if w.session.actions_open || w.editing.token().is_some() {
        // At once, also behind a menu or a form that was opened meanwhile. That
        // stays, unless its own text is the one that is gone.
        replace(w, rows, None, before);
        return;
    }
    let at = match &changed.row {
        Some(row) => rows.iter().position(|command| command.id == *row).unwrap_or(0),
        // The row that takes the place of a deleted one is selected next.
        None => before.min(rows.len().saturating_sub(1)),
    };
    w.session.set_external_results(rows, false);
    w.session.select_row(Some(at));
    w.session.selection_scroll_serial = w.session.selection_scroll_serial.wrapping_add(1);
}
/// Names, masks or deletes the text of a row. `form` is the editor that waits.
pub(super) fn change(state: &mut SharedState, w: &mut WindowRuntime, ui: &Arc<Connection>, change: TextChange, form: Option<u64>) -> Result<(), String> {
    start_change(state, w, ui, change, form, None)?;
    w.editing.set_saving(form.is_some());
    Ok(())
}
/// Brings back a deleted text, from any view.
pub(super) fn bring_back(state: &mut SharedState, w: &mut WindowRuntime, ui: &Arc<Connection>, removed: RemovedText, claim: Claim) -> Result<(), String> {
    start_change(state, w, ui, TextChange::Restore(removed), None, Some(claim))
}
fn start_change(state: &mut SharedState, w: &mut WindowRuntime, ui: &Arc<Connection>, change: TextChange, form: Option<u64>, claim: Option<Claim>) -> Result<(), String> {
    if std::mem::replace(&mut state.utility.changing, true) {
        return Err("Another change is still being saved. Try again.".into());
    }
    let query = (w.utility.mode.as_deref().and_then(kind) == Some("text")).then(|| w.session.query.clone());
    let ui = Arc::downgrade(ui);
    let live: crate::execution::Live = Arc::new(move || ui.upgrade().is_some_and(|ui| !ui.stop_requested()));
    let context = QueryContext::Change { query: query.clone(), form, claim };
    w.message.clear();
    state.utility.jobs.start(Operation::Change(change, query), live, Some(Instant::now() + Duration::from_secs(5)), context).map_err(|(error, _)| {
        state.utility.changing = false;
        error
    })
}
/// Says which copied value is not in the history. A notice is dropped when the
/// person does something at that moment, so it is offered until it was shown to
/// somebody, and Password History says it too. Another notice has its time first.
pub(super) fn report(state: &mut SharedState, w: &mut WindowRuntime, ui: Option<&Arc<Connection>>) {
    state.utility.again = None;
    if w.session.visible && w.utility.listed.is_some() && !w.utility.busy && w.message.is_empty() {
        if w.utility.unsaved.is_none() && state.utility.passwords.has_lost() && !state.utility.locked() {
            w.utility.unsaved = state.utility.passwords.take_lost();
        }
        if let Some(text) = &w.utility.unsaved {
            w.message = text.clone();
            w.stamp = None;
        }
    }
    let Some((serial, text)) = state.utility.passwords.lost() else { return };
    // The run says "Copied" first.
    if state.execution.any(|c| recognizes(&c.command)) {
        return;
    }
    if state.utility.logged != serial {
        state.utility.logged = serial;
        let trace = uuid();
        let id = rustcast_core::builtins::find(Run::Utility(Utility::History(History::Password))).id;
        state.activity.record_response(&trace, id, "background", 0., &json!({"ok":false,"error":text}), (&[], &state.configuration.paths.home));
    }
    let Some(ui) = ui else {
        return state.utility.passwords.reported(serial);
    };
    if let Some((_, notice)) = state.utility.offered.filter(|(lost, _)| *lost == serial) {
        if ui.notice_shown() == notice {
            state.utility.offered = None;
            return state.utility.passwords.reported(serial);
        }
    }
    if state.utility.locked() {
        state.utility.again = Some(Instant::now() + LOCKED_AGAIN);
        return;
    }
    if let Some(until) = ui.notice_until().into_iter().chain(ui.peer().and_then(|peer| peer.notice_until())).max() {
        state.utility.again = Some(until);
        return;
    }
    if w.passive_notice.as_ref().is_some_and(|n| n.serial != ui.notice_shown() && n.live(ui)) {
        return;
    }
    state.utility.offered = Some((serial, w.offer(text, None, ui)));
}

#[allow(clippy::too_many_arguments)]
pub(super) fn start(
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
    if command.enabled == Some(false) {
        return Err("Command is disabled.".into());
    }
    crate::management_commands::validate_input(&command, &values)?;
    let services = match state.services.clone() {
        Some(services) => services,
        None => {
            let error = "Main-thread service is unavailable.";
            if let ExecutionDestination::Cli(request) = destination {
                let _ = request.respond(json!({"ok":false,"error":error}));
            }
            return Err(error.into());
        }
    };
    let store = state.utility.store.clone();
    let trace = uuid();
    let source = destination.source();
    let permit = crate::main_services::Permit::default();
    let revoked = permit.live();
    let mut authority = Authority::read_write(live.clone(), Arc::new(|| Ok(())));
    if let ExecutionDestination::Cli(request) = &destination {
        authority.changed = request.context.utility_publication(true);
    }
    let dispatch = match &destination {
        ExecutionDestination::Cli(request) => request.context.paste_dispatch(),
        _ => Arc::new(crate::paste::Dispatch::default()),
    };
    let output_dispatch = dispatch.clone();
    let hide = hide_origin
        .as_ref()
        .map(|o| o.slot.clone())
        .unwrap_or_default();
    let has_hide = hide_origin.is_some();
    let grant = owner_native_grant(
        state.events.clone(),
        trace.clone(),
        live.clone(),
        deadline,
        2,
    );
    authority.set_grant(grant);
    let changed = authority.changed.clone();
    let keeps = crate::utilities::makes_password(&command.target);
    let keeping = changed.clone();
    let passwords = state.utility.passwords.clone();
    let destination_context = match &destination {
        ExecutionDestination::Cli(request) => Some(request.context.clone()),
        _ => None,
    };
    let from_cli = destination_context.is_some();
    let logged_id =
        crate::activity::Activity::log_id(&command.id, &values, &state.configuration.paths.home);
    let context = ExecutionContext {
        outside: state.outside.guest,
        values: Value::Null,
        diagnostic_id: None,
        capture_result: None,
        initial_result: None,
        analytics: crate::analytics::Span::new(
            state.analytics.client(),
            analytics_id(&command),
            source,
        ),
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
    let events = state.events.clone();
    let request_trace = trace.clone();
    // Once a password is on the clipboard, the answer to the command line only
    // depends on the request. What the person does in the launcher, or another
    // command there, ends the wait for the history no more.
    let window_live = live.clone();
    let live: crate::execution::Live = match &destination_context {
        Some(request) if keeps => {
            let (request, window, dispatch) = (request.clone(), live, dispatch.clone());
            Arc::new(move || request.is_live() && (dispatch.committed() || window()))
        }
        _ => live,
    };
    match state.execution.admit_snippet(
        source == "cli",
        live,
        deadline,
        dispatch,
        context,
        move |waiting| {
            let request_live = waiting.clone();
            let live: crate::execution::Live = Arc::new(move || request_live() && window_live());
            let result = (|| -> Result<_, String> {
                if !live() {
                    return Err("Utilities request expired or was cancelled.".into());
                }
                let mut store = store.try_lock().map_err(|_| {
                    "Utilities are busy. Try again after the current operation finishes."
                })?;
                store
                    .storage_mut()
                    .set_authority(Some(authority.with_live(live.clone())));
                if keeps && keeping.compare_exchange(0, 4, Ordering::AcqRel, Ordering::Acquire).is_err() {
                    store.storage_mut().set_authority(None);
                    return Err("Utilities request expired or was cancelled.".into());
                }
                let result = store.execute(&command.target, values["input"].as_str());
                let warning = store.take_publication_warning();
                store.storage_mut().set_authority(None);
                result.map(|effect| (effect, warning))
            })();
            let (effect, warning) = match result {
                Ok(value) => value,
                Err(error) => return crate::paste::Outcome::failure(error, false),
            };
            // Paste Text and Type Text type; the other utilities copy.
            let typed_effect = matches!(effect, Effect::Paste(_) | Effect::Type(_));
            let mut copied = None;
            let (mut outcome, notice, manual_hide) = match effect {
                Effect::Saved(notice) => (
                    crate::paste::Outcome {
                        response: json!({"ok":true}),
                        committed: true,
                    },
                    notice,
                    true,
                ),
                Effect::Paste(text)
                | Effect::Type(text)
                | Effect::Copy {
                    text,
                    secret: false,
                    ..
                } => {
                    let copy_only = !typed_effect;
                    // Paste Text is for fields that refuse paste: it types.
                    let prepared = if copy_only {
                        crate::paste::Prepared::utility(text, false, true)
                    } else {
                        crate::paste::Prepared::typed(text)
                    };
                    let grant_events = events.clone();
                    let grant_trace = request_trace.clone();
                    let grant_live = live.clone();
                    let result = services.paste().execute(
                        prepared,
                        hide.clone(),
                        live.clone(),
                        deadline,
                        revoked.clone(),
                        output_dispatch.clone(),
                        move |hide| {
                            owner_native_grant(
                                grant_events.clone(),
                                grant_trace.clone(),
                                grant_live.clone(),
                                deadline,
                                if hide { 4 } else { 3 },
                            )()
                        },
                    );
                    (result, if copy_only { "Copied" } else { "Done" }, copy_only)
                }
                Effect::Copy { text, secret: true, keep } => {
                    let mut announced = keep.map(|entry| passwords.announce(entry, keeping));
                    let prepared = crate::paste::Prepared::utility(text, true, true);
                    let grant_events = events.clone();
                    let grant_trace = request_trace.clone();
                    let grant_live = live.clone();
                    let result = services.paste().execute(
                        prepared,
                        hide.clone(),
                        live.clone(),
                        deadline,
                        revoked.clone(),
                        output_dispatch.clone(),
                        move |hide| {
                            owner_native_grant(
                                grant_events.clone(),
                                grant_trace.clone(),
                                grant_live.clone(),
                                deadline,
                                if hide { 4 } else { 3 },
                            )()
                        },
                    );
                    // From here the value is on the clipboard and will be
                    // kept, whatever happens to the window or to this request.
                    if let Some(announced) = announced.as_mut().filter(|_| result.committed) {
                        announced.copied();
                    }
                    copied = announced.filter(|_| result.committed);
                    (result, "Copied", true)
                }
            };
            if outcome.response["ok"] == true && manual_hide && has_hide {
                let hidden = (|| -> Result<(), String> {
                    owner_native_grant(
                        events.clone(),
                        request_trace.clone(),
                        live.clone(),
                        deadline,
                        3,
                    )()?;
                    owner_native_grant(events, request_trace, live.clone(), deadline, 4)()?;
                    let token = hide
                        .lock()
                        .unwrap_or_else(|p| p.into_inner())
                        .clone()
                        .ok_or("Utility window changed.")?;
                    services.hide_utility(token, deadline, live.clone(), revoked, output_dispatch.clone())
                })();
                // The person did something else in the meantime, so there is
                // nothing left to close.
                if let Err(error) = hidden.or_else(|error| if live() { Err(error) } else { Ok(()) }) {
                    outcome.response = json!({"ok":false,"error":error,"actionCompleted":true});
                }
            }
            // macOS asks its question after the launcher is gone.
            let kept = copied.map(crate::password_history::Announced::keep);
            // The command line reports what became of the history; everybody
            // else is told by `report` when a value could not be kept.
            if let Some(kept) = kept.filter(|_| from_cli && outcome.response["ok"] == true) {
                let end = Instant::now() + KEEP_WAIT;
                let end = deadline.and_then(|d| d.checked_sub(Duration::from_millis(100))).map_or(end, |d| end.min(d));
                loop {
                    match kept.recv_timeout(crate::deadline::poll(Some(end))) {
                        Ok(Ok(())) => {}
                        Ok(Err(error)) => {
                            outcome.response = json!({"ok":false,"actionCompleted":true,"error":error});
                        }
                        Err(mpsc::RecvTimeoutError::Timeout) if waiting() && Instant::now() < end => continue,
                        Err(mpsc::RecvTimeoutError::Disconnected) => {
                            outcome.response = json!({"ok":false,"actionCompleted":true,"error":"Copied, but it is not certain that Password History keeps it. The Keychain worker stopped unexpectedly."});
                        }
                        Err(mpsc::RecvTimeoutError::Timeout) => {
                            outcome.response["durabilityWarning"] = json!("Copied. Keeping it in Password History still waits for the Keychain; macOS may be asking for access.");
                        }
                    }
                    break;
                }
            }
            outcome.response["utilityNotice"] = json!(notice);
            if let Some(warning) = warning {
                outcome.response["durabilityWarning"] = json!(warning);
            }
            output_dispatch.complete(&outcome);
            outcome
        },
    ) {
        Ok(_) => {
            state.utility.changes.insert(trace.clone(), changed);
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

pub(super) fn start_native(
    state: &mut SharedState,
    w: &mut WindowRuntime,
    ui: &Arc<Connection>,
    dismissal: u64,
    command: rustcast_core::Command,
    values: Value,
    input_token: Option<u64>,
) -> Result<(), String> {
    if command.enabled == Some(false) {
        return Err("Command is disabled.".into());
    }
    crate::management_commands::validate_input(&command, &values)?;
    if kind(&command.target).is_some() {
        return show_command(state, w, ui, &command, Instant::now(), &values);
    }
    let serial = w
        .execution_serial
        .checked_add(1)
        .ok_or("Execution sequence exhausted.")?;
    let epoch = w.epoch;
    let intent = w.input_intent;
    let weak = Arc::downgrade(ui);
    let hide = SnippetHideOrigin::capture(ui, Some(serial));
    let check = hide.clone();
    let revoked = w.utility.revoked.clone();
    let live: crate::execution::Live = Arc::new(move || {
        !revoked.load(Ordering::Acquire)
            && check.live()
            && weak
                .upgrade()
                .is_some_and(|ui| input_token.is_none_or(|t| !ui.editor_cancelled(t)))
    });
    let origin = if command.target.starts_with("utility.history:") {
        ExecutionOrigin::Utility
    } else {
        ExecutionOrigin::Saved
    };
    start(
        state,
        command,
        values,
        ExecutionDestination::Native {
            source: w.native_source,
            ui: Arc::downgrade(ui),
            epoch,
            dismissal,
            intent,
            serial,
            input_token,
            result_origin: None,
        },
        origin,
        None,
        live,
        native_open_deadline(state),
        Some(hide),
    )?;
    w.execution_serial = serial;
    w.execution_effect = None;
    w.message.clear();
    w.session.actions_open = false;
    Ok(())
}
