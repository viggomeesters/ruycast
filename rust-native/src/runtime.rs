//! The runtime thread. It owns the state of the app and handles one event at a
//! time: input of a window, a request of the command line, finished work or a
//! change of the configuration. The parts are in `runtime_*.rs`; here are the
//! state they share and the loop.
use crate::connected::{Action, Connection, View};
use crate::{
    control::{ControlServer, HostEvent, Limits},
    observe::ConfigurationObserver,
    profile::ProfilePaths,
    state::HostState,
};
use serde_json::{json, Value};
#[path = "runtime_system.rs"]
mod system;
#[path = "runtime_utilities.rs"]
mod utilities;
#[path = "runtime_private.rs"]
mod private;
#[path = "runtime_answers.rs"]
mod answers;
#[path = "runtime_clipboard.rs"]
mod clipboard;
#[path = "runtime_outside.rs"]
mod outside;
#[path = "runtime_menu.rs"]
mod menu;
#[path = "runtime_welcome.rs"]
mod welcome;
#[path = "runtime_weekly.rs"]
mod weekly;
#[path = "runtime_paused.rs"]
mod paused;
#[path = "runtime_window.rs"]
mod window;
#[path = "runtime_inputs.rs"]
mod inputs;
#[path = "runtime_management.rs"]
mod management;
#[path = "runtime_fields.rs"]
mod fields;
#[path = "runtime_creation.rs"]
mod creation;
#[path = "runtime_named.rs"]
mod named;
#[path = "runtime_commands.rs"]
mod commands;
#[path = "runtime_jobs.rs"]
mod jobs;
#[path = "runtime_opens.rs"]
mod opens;
#[path = "runtime_snippets.rs"]
mod snippets;
#[path = "runtime_hotkeys.rs"]
mod hotkeys;
#[path = "runtime_completion.rs"]
mod completion;
#[path = "runtime_configuration.rs"]
mod configuration;
#[path = "runtime_records.rs"]
mod records;
#[path = "runtime_requests.rs"]
mod requests;
#[cfg(test)]
#[path = "runtime_tests.rs"]
mod inline_tests;
#[cfg(test)]
use clipboard::clipboard_command;
use clipboard::{clipboard_input, clipboard_lookup, clipboard_request, lookup_clip, show_clipboard, ClipboardScan};
use requests::{analytics_response, analytics_unconfirmed};
use commands::*;
use completion::*;
use configuration::*;
use creation::*;
use fields::*;
use hotkeys::*;
use inputs::*;
use jobs::*;
use management::*;
use named::*;
use opens::*;
use records::*;
use snippets::*;
use window::*;
pub(crate) use commands::command_key;
use std::{
    sync::{mpsc, Arc},
    time::{Duration, Instant},
};

struct SharedState {
    /// What this start set aside, for status.
    recovered_files: Vec<String>,
    outside: outside::State,
    permissions:crate::permissions::Source,
    welcome: welcome::Welcome,
    weekly: weekly::Weekly,
    paused: paused::Paused,
    clipboard: Option<crate::clipboard_history::Store>,
    reader: crate::clipboard_text::Reader,
    undo: crate::undo::Stack,
    clipboard_queries: Option<crate::clipboard_queries::Worker>,
    system: system::Shared,
    utility:utilities::State,
    keyboard: Option<crate::keyboard_service::Client>,
    deferred_hotkey: Option<crate::hotkeys::RoutedPress>,
    writer: Option<crate::configuration_jobs::Writer<ConfigPayload>>,
    config_context: Option<ConfigContext>,
    config_dirty: bool,
    events: mpsc::SyncSender<HostEvent>,
    fixture: bool,
    services: Option<crate::main_services::Client>,
    open_validation_stamp: Option<(u64, u64, bool, std::path::PathBuf)>,
    configuration: crate::profile::ConfigStore,
    ranking: crate::ranking::RankingStore,
    arguments: crate::argument_values::ArgumentValues,
    /// Values of runs that were started here, until they have succeeded.
    remembering: std::collections::HashMap<String, Vec<(String, String)>>,
    execution: crate::execution::Manager<ExecutionContext>,
    activity: crate::activity::Activity,
    diagnostics: crate::analytics_dashboard::Exporter,
    analytics: crate::analytics::Writer,
    applications: Vec<rustcast_core::Command>,
    app_choices: crate::app_choice::Choices,
    applications_revision: u64,
    discovery_pending: bool,
    discovery_error: Option<String>,
}
impl SharedState {
    fn publish_capture(&self) {
        let Some(services) = &self.services else { return };
        services.clipboard_capture.hold(self.welcome.holds());
        services.clipboard_capture.publish(&self.configuration.current().clipboard, self.clipboard.as_ref().is_none_or(|store| store.paused));
    }
    fn healthy(&self,headless:bool,permissions:Option<&crate::permissions::Snapshot>)->bool {
        let hooks=self.keyboard.as_ref().map(|k|k.hook_health()).unwrap_or_default();
        let keyword=self.keyboard.as_ref().map(|k|k.keyword_status()).unwrap_or_else(||"Off".into());
        crate::runtime_health::healthy(crate::runtime_health::Requirements::from_config(self.configuration.current()),&crate::runtime_health::Known{
            permissions,
            storage_error:self.configuration.problem().is_some()||!self.background_failures().is_empty()||self.clipboard.as_ref().is_some_and(|s|s.pause_error.is_some()||s.cleanup_error.is_some()||s.warning.is_some())||self.analytics.client().storage_error().is_some()||self.activity.storage_error.is_some(),
            headless,keyboard_present:self.keyboard.is_some(),keyboard_error:self.keyboard.as_ref().is_some_and(|k|k.error().is_some()),keyboard_pending:self.configuration.needs_effects(),recording:self.keyboard.as_ref().is_some_and(|k|k.recording()),paused:self.keyboard.as_ref().is_some_and(|k|k.paused()),hooks:&hooks,keyword:&keyword,
        })
    }
    /// Shown in the launcher until it is solved.
    fn problem(&self) -> Option<String> {
        self.configuration.problem().or_else(|| self.lost_hotkeys()).or_else(|| crate::background::message(&self.background_failures()))
    }
    /// Says which command has a hotkey that macOS does not give back.
    fn lost_hotkeys(&self) -> Option<String> {
        let error = self.keyboard.as_ref()?.error()?;
        crate::hotkey_conflict::lost(self.configuration.current(), &error)
    }
    fn background_failures(&self) -> Vec<crate::background::Failure> {
        self.services.as_ref().map(|s| s.background.failures()).unwrap_or_default()
    }
    /// Something is running for the user, with or without a window.
    fn working(&self) -> bool {
        self.config_busy() || self.config_dirty || self.execution.count() > 0 || self.utility.busy() || self.system.busy()
            || self.system.monitor.shown() || self.reader.busy() || self.diagnostics.busy()
    }
}
type Afterwards = Box<dyn FnOnce(&mut SharedState, &mut WindowRuntime)>;
struct WindowRuntime {
    /// What may wait until the view is published, in order.
    afterwards: Vec<Afterwards>,
    /// The commands of the launcher, while the clipboard history has their place.
    kept_catalog: Option<crate::catalog::Catalog>,
    inline_command_keys: InlineCommandKeys,
    clipboard_scan: Option<ClipboardScan>,
    clipboard_view: clipboard::View,
    file_job: Option<clipboard::FileJob>,
    clipboard_unpublished: bool,
    clipboard_hidden_cleared: bool,
    clipboard_hidden_selected: Option<Option<String>>,
    clipboard_deferred: std::collections::VecDeque<crate::connected::Input>,
    clipboard_preview: Option<crate::clipboard_preview::Worker>,
    clipboard_preview_key: Option<(String,u64)>,
    system: system::Owner,
    utility:utilities::Window,
    dashboard: crate::analytics_dashboard::Owner,
    dashboard_request: Option<(u64,u64,u64)>,
    // One admitted save may wait behind an internal watcher, never behind a
    // competing user mutation. Preserve its original token/attempt/deadline.
    deferred_save: Option<crate::connected::Input>,
    native_source: &'static str,
    passive_notice: Option<crate::connected::PassiveNotice>,
    notice_serial: u64,
    creation_request: Option<CreationRequest>,
    field_preparation: crate::template_form::Preparation,
    field_request: Option<FieldRequest>,
    /// Until the window shows this editor, keys still arrive as a search.
    typed_editor: Option<TypedEditor>,
    session: crate::session::Session,
    editing: crate::actions::Editing,
    epoch: u64,
    visibility_intent: Option<Instant>,
    query_intent: Option<Instant>,
    message: String,
    /// The last refused hotkey of Ruycast itself; shown while `message` is about it.
    hotkey_offer: Option<crate::settings_surface::Offer>,
    /// The failed script's command id, the query and epoch it failed in, and
    /// the report Return copies while that row is still the one showing.
    failure_report: Option<(String, String, u64, String)>,
    #[cfg(feature = "test-tools")]
    last_named_refusal: Option<Value>,
    dismissal: u64,
    show_serial: u64,
    input_intent: u64,
    execution_serial: u64,
    execution_effect: Option<(u64, bool)>,
    config_revision: u64,
    ranking_revision: u64,
    usage_revision: u64,
    applications_revision: u64,
    clipboard_revision: u64,
    clipboard_return_query: Option<String>,
    filtered_clip_ids: Vec<String>,
    clipboard_query: String,
    clipboard_selection: isize,
    clipboard_data_revision: u64,
    clipboard_results_revision: Option<u64>,
    stamp: Option<Stamp>,
    last_view: Option<View>,
    results: crate::script_session::Owner,
    row_by_id: std::collections::HashMap<String, usize>,
    /// The apps in the Open With submenu.
    open_with: crate::open_with::Lookup,
    /// The command that is being opened once with another app, and that app.
    open_in: Option<(String, String)>,
    /// The query and the command that was chosen for it, until it has run.
    choice: Option<(String, String)>,
}
pub fn run(paths: ProfilePaths) -> Result<Value, String> {
    let (tx, rx) = mpsc::sync_channel(32);
    run_connected(paths, tx, rx, None)
}
#[cfg(feature = "test-tools")]
pub fn run_fixture(paths: ProfilePaths) -> Result<Value, String> {
    let (tx, rx) = mpsc::sync_channel(32);
    run_with_services(paths, tx, rx, None, true, None)
}
pub fn run_connected(
    paths: ProfilePaths,
    tx: mpsc::SyncSender<HostEvent>,
    rx: mpsc::Receiver<HostEvent>,
    ui: Option<Arc<Connection>>,
) -> Result<Value, String> {
    let fixture = ui.as_ref().is_some_and(|ui| ui.hidden_tests);
    run_with_services(paths, tx, rx, ui, fixture, None)
}
pub fn run_with_services(
    paths: ProfilePaths,
    tx: mpsc::SyncSender<HostEvent>,
    rx: mpsc::Receiver<HostEvent>,
    ui: Option<Arc<Connection>>,
    fixture: bool,
    services: Option<crate::main_services::Client>,
) -> Result<Value, String> {
    let roots = if fixture {
        #[cfg(feature = "test-tools")]
        {
            crate::applications::fixture_roots(&paths)?
        }
        #[cfg(not(feature = "test-tools"))]
        {
            return Err("App discovery fixture mode is unavailable.".into());
        }
    } else {
        crate::applications::system_roots(&paths.home)
    };
    let limits = transport_limits(fixture)?;
    let welcome = welcome::Welcome::new(&paths, ui.is_some(), fixture);
    let mut server = ControlServer::start(&paths.root, tx.clone(), limits)?;
    let (mut state, session, editing) = open_state(&paths, &server, &tx, welcome, ui.is_some(), fixture, services)?;
    if let Some(store)=&mut state.clipboard{store.undo=state.undo.clone();}
    state.publish_capture();
    let analytics_events = tx.clone();
    state.analytics.client().attach_wake(Arc::new(move || {
        let _ = analytics_events.try_send(HostEvent::UiWake);
    }));
    state
        .analytics
        .client()
        .import_legacy(&state.activity.counts);
    if let Some(keyboard) = &state.keyboard {
        keyboard.attach_analytics(state.analytics.client());
    }
    // Apps installed while Ruycast runs appear without a restart.
    let mut app_folders = crate::application_watch::Watch::start(roots.clone(), tx.clone());
    let mut discovery_running = true;
    let discovery_roots = roots.clone();
    let discovery_events = tx.clone();
    let mut discovery = crate::applications::Discovery::start(roots, tx.clone())?;
    let mut palette = WindowRuntime::new(session, editing, &state);
    let management_ui = ui.as_ref().and_then(|ui| ui.peer());
    let mut management = WindowRuntime::new(
        if management_ui.is_some() {
            crate::session::Session::management(state.configuration.current().commands.clone())
        } else {
            crate::session::Session::new(vec![])
        },
        Default::default(),
        &state,
    );
    let mut observer = ConfigurationObserver::start(paths, tx)?;
    #[cfg(feature = "test-tools")]
    if fixture && std::env::var_os("RUYCAST_NATIVE_TEST_FAIL_START").is_some() {
        return Err("Owned start failure.".into());
    }
    let recovered: Vec<_> = [
        state.configuration.recovery().map(|r| r.message()),
        state.clipboard.as_ref().filter(|c| c.set_aside_now).and_then(|c| c.cleanup_error.clone().or_else(|| c.recovery.clone())),
    ].into_iter().flatten().chain(state.recovered_files.iter().cloned()).collect();
    match recovered.as_slice() {
        [] => {}
        [one] => palette.notify(one.clone(), false),
        _ => palette.notify("Several files could not be read. The originals are kept; ruycast status names them.".into(), false),
    }
    let mut stopped_services = vec![];
    if state.keyboard.is_some() {
        state.queue_reload(ConfigContext::Watch, Arc::new(|| true), true)?;
    }
    let mut clipboard_settings_revision=state.configuration.revision;
    let mut snippet_revision = state.configuration.revision;
    let mut snippet_baseline = snippet_snapshot(&state);
    let mut last_clipboard_maintenance=Instant::now();
    let mut settle = false;
    let mut history_shown = false;
    let mut replies = Replies::default();
    if let Some(ui) = &ui {
        palette.publish(&state, ui);
    }
    if let Some(ui) = &management_ui {
        welcome::begin(&mut state, &mut management, ui);
        management.publish(&state, ui);
    } else {
        state.welcome.finish();
    }
    while server.is_running() && !replies.quit {
        replies.collect(&state);
        follow_export(&mut state, &mut management, management_ui.as_ref());
        // Work that ends during this pass still counts for the time before it.
        let working = state.working();
        let wake = next_wake(&state, &palette, &management, &app_folders, last_clipboard_maintenance, settle);
        let event = if let Some(event) = state.outside.next() {
            event
        } else if let Some(wake) = wake {
            match rx.recv_timeout(wake.saturating_duration_since(Instant::now())) {
                Ok(event) => event,
                Err(mpsc::RecvTimeoutError::Timeout) => HostEvent::UiWake,
                Err(error) => return Err(error.to_string()),
            }
        } else {
            rx.recv().map_err(|e| e.to_string())?
        };
        outside::tick(&mut state, &mut palette, ui.as_ref());
        // An event is handled at the end of a pass; one more publishes the result.
        settle = !matches!(event, HostEvent::UiWake);
        utilities::poll(&mut state,&mut palette,ui.as_ref());
        if let Some(services) = &state.services { services.background.retry_due(Instant::now()); }
        let failures = state.background_failures();
        for failure in failures.iter().filter(|f| f.retry.is_none() && !stopped_services.contains(*f)) {
            palette.notify(format!("{} stopped after an error. Restart it from the menu bar icon, or with ruycast services restart.", failure.service.title()), false);
        }
        stopped_services = failures;
        finish_configuration(&mut state, &mut palette, &mut management);
        if let Some(services) = &state.services {
            services.background.want_auto_quit(state.configuration.current().auto_quit.values().any(|app| app.enabled).then_some(state.configuration.revision));
        }
        if snippet_revision != state.configuration.revision {
            snippet_revision = state.configuration.revision;
            record_snippet_edits(&mut state, &snippet_baseline);
            snippet_baseline = snippet_snapshot(&state);
        }
        clipboard::tick(&mut state,[(&mut palette,ui.as_ref()),(&mut management,management_ui.as_ref())]);
        if clipboard_settings_revision!=state.configuration.revision || last_clipboard_maintenance.elapsed()>=Duration::from_secs(60) {
            clipboard_settings_revision=state.configuration.revision;
            last_clipboard_maintenance=Instant::now();let settings=&state.configuration.current().clipboard;
            if let Some(store)=&mut state.clipboard {if let Err(error)=store.reconcile_settings(settings,false,||true){store.cleanup_error=Some(error);}}
        }

        system::poll_cli(&mut state);
        if !state.config_busy() && !state.config_dirty {
            if let Some(event) = state.deferred_hotkey.take() {
                if let Some(ui) = &ui {
                    handle_hotkey(&mut state, &mut palette, ui, event);
                }
            }
        }
        if app_folders.scan_due(discovery_running) {
            // The current list stays in use until the new scan arrives.
            discovery = crate::applications::Discovery::start(discovery_roots.clone(), discovery_events.clone())?;
            discovery_running = true;
        }
        if let Some(result) = discovery.take_with_choices() {
            discovery_running = false;
            if !adopt_applications(&mut state, &mut palette, &mut management, result) {
                // Try again soon instead of waiting for another change.
                app_folders.scan_failed();
            }
        }
        if let Some(ui) = &ui {
            expire_fields(&mut palette, ui);
        }
        if let Some(ui) = &management_ui {
            expire_fields(&mut management, ui);
        }
        let mut completed = state.execution.harvest();
        completed.extend(retire_changed_opens(&mut state));
        palette.sync(&state);
        if management_ui.is_some() {
            management.sync(&state);
        }
        if ui
            .as_ref()
            .is_some_and(|ui| process_inputs(&mut state, &mut palette, ui))
            || management_ui
                .as_ref()
                .is_some_and(|ui| process_inputs(&mut state, &mut management, ui))
        {
            palette.retire_creation();
            management.retire_creation();
            replies.deliveries.extend(finish_executions(
                &mut state,
                &mut palette,
                &mut management,
                completed,
            ));
            break;
        }
        if let Some(ui) = &ui { palette.advance_clipboard_scan(ui); }
        if let Some(ui) = &ui {
            finish_creation(&mut state, &mut palette, ui);
            finish_fields(&mut state, &mut palette, ui);
        }
        if let Some(ui) = &management_ui {
            finish_creation(&mut state, &mut management, ui);
            finish_fields(&mut state, &mut management, ui);
        }
        replies.deliveries.extend(finish_executions(
            &mut state,
            &mut palette,
            &mut management,
            completed,
        ));
        palette.sync(&state);
        if management_ui.is_some() {
            management.sync(&state);
        }
        if state.configuration.last_error.is_none() {
            let revision = state.configuration.revision;
            let kept = |id: &str| kept_arguments(&state.configuration, id);
            state.arguments.follow(revision, kept);
        }
        state.publish_capture();
        let (event, admitted) = match event {
            HostEvent::Admitted(request) => (HostEvent::Request(request), true),
            event => (event, false),
        };
        let shown = palette.session.visible && palette.session.clipboard_mode;
        if shown && !history_shown {
            if let Some(services) = &state.services { services.clipboard_capture.look_now(); }
        }
        history_shown = shown;
        // Any event is somebody's or the clipboard's work, not idle time.
        let in_use = working || discovery_running || state.working() || palette.session.visible || management.session.visible
            || match &event {
                HostEvent::UiWake => false,
                HostEvent::Request(request) => request.value["op"] != "performance.check",
                _ => true,
            };
        crate::performance_trace::shared().idle_pass(in_use);
        let used = weekly::uses(&event, &palette, &management);
        match event {
            HostEvent::ClipboardCaptureError(error)=>{palette.message=format!("Clipboard could not be saved: {error}");palette.stamp=None;}
            HostEvent::ClipboardCapture(capture)=>{
                if let Some(store)=&mut state.clipboard {
                    if let Err(error)=store.capture_taken(capture,&state.configuration.current().clipboard){palette.message=format!("Clipboard could not be saved: {error}");}
                }
            }

            HostEvent::ClipboardJoined(joined, source) => clipboard::joined(&mut state, &mut palette, ui.as_ref(), &joined, source),
            HostEvent::SnippetExpanded(id) => record_snippet_expansion(&mut state, &id),
            HostEvent::SnippetFailure {
                epoch,
                routing,
                dismissal,
                failure,
            } => {
                if let Some(ui) = &ui {
                    if !ui.stop_requested()
                        && ui.latest_epoch() == epoch
                        && ui.routing_revision() == routing
                        && ui.latest_dismissal() == dismissal
                    {
                        palette.notify(failure.text().into(), false);
                    }
                }
            }
            HostEvent::OpenCommit(commit) => {
                handle_open_grant(&mut state, &mut palette, &mut management, commit, false)
            }
            HostEvent::OpenHide(commit) => {
                handle_open_grant(&mut state, &mut palette, &mut management, commit, true)
            }
            HostEvent::PasteRead(commit) => handle_paste_grant(&mut state, &mut palette, commit, 0),
            HostEvent::PasteCommit(commit) => {
                handle_paste_grant(&mut state, &mut palette, commit, 1)
            }
            HostEvent::PasteHide(commit) => handle_paste_grant(&mut state, &mut palette, commit, 2),
            HostEvent::Admitted(_) => unreachable!("handled as a request above"),
            HostEvent::ServerStopped => break,
            HostEvent::UiWake => {}
            HostEvent::Hotkey(event) => {
                if let Some(ui) = &ui {
                    handle_hotkey(&mut state, &mut palette, ui, event);
                }
            }
            HostEvent::Link(link) => {
                if let Some(ui) = &ui { outside::link(&mut state, &mut palette, ui, &link); }
            }
            HostEvent::Answer { question, allowed } => outside::answer(&mut state, &mut palette, ui.as_ref(), question, allowed),
            HostEvent::ConfigurationChanged => {
                observer.acknowledge();
                state.configuration_changed();
            }
            HostEvent::Request(request) => {
                let windows = Windows { palette: &mut palette, management: &mut management, ui: ui.as_ref(), management_ui: management_ui.as_ref() };
                if !requests::handle(&mut state, windows, &observer, &mut replies, request, admitted) {
                    continue;
                }
            }
        }
        utilities::report(&mut state, &mut palette, ui.as_ref());
        paused::tick(&mut state, &mut palette, ui.as_ref());
        weekly::tick(&mut state, &mut palette, &management, ui.as_ref(), used);
        if let Some(ui) = &ui {
            system::poll_native(&mut state,&mut palette,ui);
            palette.publish(&state, ui);
        }
        if let Some(ui) = &management_ui {
            system::poll_native(&mut state,&mut management,ui);
            management.publish(&state, ui);
        }
        // What they change is published by one more pass.
        settle |= palette.run_afterwards(&mut state) | management.run_afterwards(&mut state);
    }
    palette.run_afterwards(&mut state);
    management.run_afterwards(&mut state);
    if let Some(worker) = &mut state.clipboard_queries { worker.stop(); }
    palette.retire_creation();
    management.retire_creation();
    replies.deliveries.extend(system::finish_shutdown(&mut state, &mut [&mut palette, &mut management]));
    if let Some(writer) = &state.writer {
        writer.stop();
    }
    state.cancel_configuration_reply(&mut replies.deliveries);
    let completed = state.execution.shutdown();
    replies.deliveries.extend(finish_executions(
        &mut state,
        &mut palette,
        &mut management,
        completed,
    ));
    let reply_deadline = Instant::now() + Duration::from_secs(3);
    for (request, done, reset) in replies.analytics {
        let response =
            match done.recv_timeout(reply_deadline.saturating_duration_since(Instant::now())) {
                Ok(()) => analytics_response(&state.analytics.client(), reset),
                Err(_) => analytics_unconfirmed(),
            };
        replies.deliveries.push(request.respond(response));
    }
    for delivery in replies.deliveries {
        let _ = delivery.recv_timeout(reply_deadline.saturating_duration_since(Instant::now()));
    }
    clipboard::finish(&mut state);
    state.utility.finish();
    state.diagnostics.finish();
    discovery.stop();
    observer.stop();
    server.stop();
    if let Some(worker) = &mut state.clipboard_queries { worker.finish(); }
    if replies.quit
        || ui.as_ref().is_some_and(|ui| ui.stop_requested())
        || management_ui.as_ref().is_some_and(|ui| ui.stop_requested())
    {
        Ok(json!({"ok":true,"result":{"state":"stopped"}}))
    } else {
        Err("Control server stopped unexpectedly.".into())
    }
}
/// What the loop still has to say to its callers.
#[derive(Default)]
struct Replies {
    /// Answers on their way out.
    deliveries: Vec<mpsc::Receiver<bool>>,
    /// Analytics requests that wait for the disk; true for a reset.
    analytics: Vec<(crate::control::Envelope, mpsc::Receiver<()>, bool)>,
    quit: bool,
}
impl Replies {
    fn collect(&mut self, state: &SharedState) {
        self.deliveries.retain(|ack| matches!(ack.try_recv(), Err(mpsc::TryRecvError::Empty)));
        let mut waiting = vec![];
        for (request, done, reset) in self.analytics.drain(..) {
            match done.try_recv() {
                Ok(()) => {
                    let _ = request.respond(analytics_response(&state.analytics.client(), reset));
                }
                Err(mpsc::TryRecvError::Empty) if request.context.is_live() => {
                    waiting.push((request, done, reset))
                }
                Err(_) => {
                    let _ = request.respond(analytics_unconfirmed());
                }
            }
        }
        self.analytics = waiting;
    }
}
/// Both windows with their connections, for a request that can use either.
struct Windows<'a> {
    palette: &'a mut WindowRuntime,
    management: &'a mut WindowRuntime,
    ui: Option<&'a Arc<Connection>>,
    management_ui: Option<&'a Arc<Connection>>,
}
fn transport_limits(fixture: bool) -> Result<Limits, String> {
    #[allow(unused_mut)]
    let mut transport_limits = Limits::default();
    #[cfg(feature = "test-tools")]
    if fixture {
        if let Some(value) = std::env::var_os("RUYCAST_NATIVE_TEST_DISPATCH_MS") {
            let ms = value
                .to_str()
                .and_then(|s| s.parse::<u64>().ok())
                .filter(|n| (100..=3000).contains(n))
                .ok_or("Invalid own dispatch fixture limit")?;
            transport_limits.dispatch = Duration::from_millis(ms);
        }
    }
    #[cfg(not(feature = "test-tools"))]
    let _ = fixture;
    Ok(transport_limits)
}
/// Opens everything in the profile, and sets aside what cannot be read.
fn open_state(paths: &ProfilePaths, server: &ControlServer, tx: &mpsc::SyncSender<HostEvent>, welcome: welcome::Welcome, connected: bool, fixture: bool, services: Option<crate::main_services::Client>) -> Result<(SharedState, crate::session::Session, crate::actions::Editing), String> {
    let recovered_files = crate::storage_recovery::set_damaged_aside(&paths.root);
    let HostState {
        configuration,
        ranking,
        session,
        editing,
    } = HostState::open_or_recover(paths.clone())?;
    crate::crash_record::begin(&paths.root, server.profile_lease());
    let keyboard = services.as_ref().and_then(|s| s.keyboard());
    let mut config_writer = crate::configuration_jobs::Writer::new(
        server.profile_lease(),
        tx.clone(),
        keyboard.clone(),
    );
    if let Some(services) = &services { config_writer.bind_capture(&services.clipboard_capture); }
    let clipboard=Some(crate::clipboard_history::Store::open_with_retention(&paths.root,&configuration.current().clipboard,config_writer.retention_phase())?);
    let mut system = system::Shared::new(fixture, services.as_ref().map(|s| s.system.clone()));
    system.main_tabs_enabled = connected;
    #[cfg(feature = "test-tools")]
    if fixture && std::env::var("RUYCAST_NATIVE_TEST_MAIN_TABS").as_deref() == Ok("1") {
        system.main_tabs_enabled = true;
    }
    let state = SharedState {
        recovered_files,
        outside: Default::default(),
        permissions:crate::permissions::Source::new(fixture),
        weekly: weekly::Weekly::new(&paths.root, connected, fixture),
        paused: Default::default(),
        welcome,
        clipboard,
        reader: crate::clipboard_text::Reader::open(&paths.root),
        undo: Default::default(),
        clipboard_queries: None,
        system,
        utility:utilities::State::new(paths,fixture,Some(server.profile_lease()),tx.clone())?,
        keyboard,
        deferred_hotkey: None,
        writer: Some(config_writer),
        config_context: None,
        config_dirty: false,
        events: tx.clone(),
        fixture,
        services,
        open_validation_stamp: None,
        configuration,
        ranking,
        arguments: crate::argument_values::ArgumentValues::open(&paths.root),
        remembering: std::collections::HashMap::new(),
        execution: crate::execution::Manager::new(paths.home.clone(), tx.clone()),
        activity: crate::activity::Activity::open(&paths.root)?,
        diagnostics: Default::default(),
        analytics: crate::analytics::Writer::open(&paths.root, Some(server.profile_lease()))?,
        applications: vec![],
        app_choices: Default::default(),
        applications_revision: 0,
        discovery_pending: true,
        discovery_error: None,
    };
    Ok((state, session, editing))
}
/// When the loop has to look again without an event.
fn next_wake(state: &SharedState, palette: &WindowRuntime, management: &WindowRuntime, app_folders: &crate::application_watch::Watch, last_clipboard_maintenance: Instant, settle: bool) -> Option<Instant> {
    let wake = state
        .execution
        .next_wake()
        .into_iter()
        .chain(state.utility.next_wake())
        .chain(palette.utility.wake())
        .chain(management.dashboard.wake())
        .chain(Some(last_clipboard_maintenance+Duration::from_secs(60)))
        .chain(palette.clipboard_preview.as_ref().is_some_and(|p|p.loading).then(||Instant::now()+Duration::from_millis(20)))
        .chain(palette.clipboard_scan.is_some().then(||Instant::now()+Duration::from_millis(1)))
        .chain(state.undo.deadline())
        .chain(state.reader.deadline())
        .chain(state.diagnostics.busy().then(||Instant::now()+Duration::from_millis(20)))
        .chain(
            palette
                .creation_request
                .as_ref()
                .map(|r| r.deadline.min(Instant::now() + Duration::from_millis(20))),
        )
        .chain(
            management
                .creation_request
                .as_ref()
                .map(|r| r.deadline.min(Instant::now() + Duration::from_millis(20))),
        )
        .chain(palette.system.deadline())
        .chain(management.system.deadline())
        .chain(state.system.busy().then(||Instant::now()+Duration::from_millis(20)))
        .chain(state.system.monitor.deadline())
        .chain(palette.field_request.as_ref().map(|r| r.deadline))
        .chain(management.field_request.as_ref().map(|r| r.deadline))
        .chain(
            state
                .config_busy()
                .then(|| Instant::now() + Duration::from_millis(20)),
        )
        .chain(Some(app_folders.next_check()))
        .chain(state.services.as_ref().and_then(|s| s.background.next_retry()))
        // What reports no change of its own is seen on this regular pass.
        .chain(Some(Instant::now() + Duration::from_secs(if palette.session.visible || management.session.visible { 3 } else { 10 })))
        .chain(settle.then(Instant::now))
        .min();
    [wake, state.outside.wake()].into_iter().flatten().min()
}
/// Passes an ended export of the diagnostics on to the dashboard.
fn follow_export(state: &mut SharedState, management: &mut WindowRuntime, management_ui: Option<&Arc<Connection>>) {
    if let Some(ui)=management_ui {
        state.diagnostics.cancel_unless(management.dashboard.token(),ui.latest_dismissal(),!ui.stop_requested()&&management.session.visible&&management.session.library.as_ref().is_some_and(|n|n.tab=="dashboard"));
    }
    if let Some((token, dismissal, message)) = state.diagnostics.poll() {
        if management_ui.as_ref().is_some_and(|ui|ui.latest_dismissal()==dismissal) {
            management.dashboard.export_complete(token,message);
        }
    }
}
/// Takes over a list of installed apps. False when they could not be read.
fn adopt_applications(state: &mut SharedState, palette: &mut WindowRuntime, management: &mut WindowRuntime, result: Result<(Vec<rustcast_core::Command>, crate::app_choice::Choices), String>) -> bool {
    state.discovery_pending = false;
    match result {
        Ok((applications, choices)) => {
            state.discovery_error = None;
            // An unchanged rescan keeps the revision, so a launch
            // pinned to it is not retired as a changed selection.
            let same = |a: &[rustcast_core::Command], b: &[rustcast_core::Command]| {
                serde_json::to_value(a).ok() == serde_json::to_value(b).ok()
            };
            let choices_same = choices.0.len() == state.app_choices.0.len()
                && choices.0.iter().zip(state.app_choices.0.iter()).all(|(a, b)| {
                    a.command_id == b.command_id && a.id == b.id && a.label == b.label
                });
            if state.applications_revision == 0
                || !same(&applications, &state.applications)
                || !choices_same
            {
                palette.stamp = None;
                management.stamp = None;
                state.app_choices = choices;
                state.applications = applications;
                state.applications_revision = state
                    .applications_revision
                    .checked_add(1)
                    .expect("application revision exhausted");
            }
            crate::performance_trace::shared().note_ready();
            true
        }
        Err(error) => {
            palette.stamp = None;
            management.stamp = None;
            state.discovery_error = Some(error);
            false
        }
    }
}
/// Ends what is being opened for a command that is not the same any more.
fn retire_changed_opens(state: &mut SharedState) -> Vec<crate::execution::Finished<ExecutionContext>> {
    let stamp_changed =
        state
            .open_validation_stamp
            .as_ref()
            .is_none_or(|(config, apps, error, file)| {
                *config != state.configuration.revision
                    || *apps != state.applications_revision
                    || *error != state.configuration.last_error.is_some()
                    || *file != state.configuration.file
            });
    if stamp_changed && state.execution.find_open(|_| true).is_some() {
        // Poll deadlines/liveness without repeatedly rereading config.
        // Watch/reload updates the snapshot; OpenCommit forces actual I/O.
        let current = state.configuration.last_error.is_none();
        state.open_validation_stamp = Some((
            state.configuration.revision,
            state.applications_revision,
            !current,
            state.configuration.file.clone(),
        ));
        let config = &state.configuration;
        let apps = &state.applications;
        let generation = state.applications_revision;
        let clipboard=state.clipboard.as_ref();
        let utility = &state.utility;
        return state.execution.retire_open_where(|c| {
            // Copied already; only the answer about the history is still to come.
            if utility.keeps(c) { return false; }
            !current || if let ExecutionOrigin::Clipboard(revision)=c.origin { !clipboard.is_some_and(|s|s.revision==revision&&s.items.iter().any(|item|format!("clipboard:{}",item.id)==c.command.id)) }else{!origin_valid_parts(config, apps, generation, c)}
        });
    }
    vec![]
}
