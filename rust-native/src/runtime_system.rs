//! Searches and actions of macOS for the one owner of the state: what is asked
//! now, and what a window gets to see of it.
use super::*;
#[path = "runtime_builtins.rs"]
pub(super) mod builtins;
#[path = "runtime_system_actions.rs"]
mod actions;
#[path = "runtime_system_cli.rs"]
mod cli;
#[cfg(feature = "test-tools")]
#[path = "runtime_system_fixture.rs"]
mod fixture;
#[path = "runtime_system_local.rs"]
mod local;
#[cfg(test)]
#[path = "runtime_system_tests.rs"]
mod shortcut_budget_tests;
use actions::*;
use cli::*;
use local::*;
pub(super) use actions::{ConsentOrigin, consent, consent_on_open, finish_shutdown, force_quit, note_use, poll_native, start_native, start_native_values};
pub(super) use cli::{cli_execute, cli_monitor, cli_open_builtin, cli_search, poll_cli};
#[cfg(feature = "test-tools")]
pub(super) use fixture::fixture;
pub(super) use local::{cli_commands, cli_local_search, local};
use crate::system_search::{self as os, service::Pending, Application, Results, Scope, Ticket};
use std::{
    collections::{HashMap, VecDeque},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Mutex,
    },
};

pub(super) struct Shared {
    monitor_effect:Option<(u64,Pending<()>)>,
    pub monitor:crate::monitor::Owner,
    monitor_cli:Arc<Mutex<crate::resource_sampler::Sampler>>,
    sampler_source:Arc<dyn crate::resource_sampler::Source>,
    pub service: os::service::Service,
    pub main_tabs_enabled: bool,
    revision: Arc<AtomicU64>,
    commands: Mutex<(HashMap<String, rustcast_core::Command>, VecDeque<String>)>,
    local_catalog: Mutex<Option<LocalCatalog>>,
    cli: Vec<Cli>,
    index: Mutex<Index>,
    #[cfg(any(test, feature = "test-tools"))]
    pub fixture: Option<Arc<os::fixture::Fixture>>,
}
/// What is known about the Spotlight index.
#[derive(Default)]
struct Index {
    /// The last answer, and when it came.
    seen: Option<(crate::file_index::State, Instant)>,
    /// When the last look began.
    looked: Option<Instant>,
    pending: Option<Pending<crate::file_index::State>>,
}
/// How long a search on the command line waits for a look that began with it.
const LOOK_WAIT: Duration = Duration::from_millis(1500);
/// Files are being searched, so now and then this looks at the index as well.
fn look_at_index(state: &SharedState) {
    let mut index = state.system.index.lock().unwrap_or_else(|p| p.into_inner());
    if index.pending.is_none() && index.looked.is_none_or(|looked| looked.elapsed() >= crate::file_index::EVERY) {
        let ticket = Ticket { deadline: Instant::now() + crate::file_index::BUDGET, live: Arc::new(|| true) };
        index.looked = Some(Instant::now());
        index.pending = state.system.service.file_index(state.configuration.paths.home.clone(), ticket, wake(state)).ok();
    }
}
/// Takes the answer whenever it is there, in every pass of the runtime.
fn collect_index(state: &SharedState) {
    use crate::file_index::State;
    let mut index = state.system.index.lock().unwrap_or_else(|p| p.into_inner());
    let Some(answer) = index.pending.as_ref().and_then(Pending::finished) else { return };
    index.pending = None;
    match answer {
        // A newer file is on its way; that it worked a moment ago stays true.
        Ok(State::Unknown) if index.seen.is_some_and(|(seen, _)| seen == State::Working) => {}
        Ok(next) => index.seen = Some((next, Instant::now())),
        // No answer proves nothing, also not that the last one was wrong.
        Err(_) => {}
    }
}
impl Shared {
    /// The last answer, as long as it can be true.
    pub fn file_index(&self) -> crate::file_index::State {
        let index = self.index.lock().unwrap_or_else(|p| p.into_inner());
        index.seen.filter(|(_, at)| at.elapsed() < crate::file_index::LASTS).map(|(state, _)| state).unwrap_or_default()
    }
    /// A look that began a moment ago has no answer yet.
    fn index_is_near(&self) -> bool {
        let index = self.index.lock().unwrap_or_else(|p| p.into_inner());
        index.pending.is_some() && index.looked.is_some_and(|looked| looked.elapsed() < LOOK_WAIT)
    }
    pub fn new(fixture: bool, main: Option<os::main_bridge::Client>) -> Self {
        let sampler_source:Arc<dyn crate::resource_sampler::Source>={
            #[cfg(any(test,feature="test-tools"))]{if fixture{Arc::new(crate::resource_sampler::Fixture::default())}else{Arc::new(crate::resource_sampler::Native)}}
            #[cfg(not(any(test,feature="test-tools")))]{Arc::new(crate::resource_sampler::Native)}
        };
        #[cfg(any(test, feature = "test-tools"))]
        let owned = fixture.then(|| {
            let f = Arc::new(os::fixture::Fixture::default());
            #[cfg(feature="test-tools")]
            if let Some(home)=std::env::var_os("RUYCAST_WORKSPACE_FIXTURE_HOME").map(std::path::PathBuf::from).filter(|home|crate::workspace::fixture_installed(home)) {
                *f.file_paths.lock().unwrap()=["Fixture Document.txt","Fixture Folder"].iter().map(|name|home.join(name).to_string_lossy().into_owned()).collect();
            }
            if std::env::var("RUYCAST_NATIVE_TEST_SYSTEM_SEARCH").as_deref() != Ok("owned") {
                f.tabs.lock().unwrap().clear();
                f.apps.lock().unwrap().clear();
                f.shortcuts.lock().unwrap().clear();
            }
            f
        });
        let platform: Arc<dyn os::Platform> = {
            #[cfg(any(test, feature = "test-tools"))]
            {
                if let Some(f) = &owned {
                    f.clone()
                } else {
                    Arc::new(os::native::Native::new(main))
                }
            }
            #[cfg(not(any(test, feature = "test-tools")))]
            {
                let _ = fixture;
                Arc::new(os::native::Native::new(main))
            }
        };
        Self {
            monitor_effect:None,
            monitor:Default::default(),monitor_cli:Default::default(),sampler_source,
            service: os::service::Service::new(platform),
            main_tabs_enabled: false,
            revision: Arc::new(AtomicU64::new(0)),
            commands: Default::default(),
            local_catalog: Default::default(),
            cli: vec![],
            index: Default::default(),
            #[cfg(any(test, feature = "test-tools"))]
            fixture: owned,
        }
    }
    pub fn invalidate_if_revision(&self, revision: u64) {
        self.revision.store(revision, Ordering::Release);
    }
    fn pin(&self, revision: u64) -> Arc<AtomicU64> {
        self.revision.store(revision, Ordering::Release);
        self.revision.clone()
    }
    pub(super) fn remember(&self, r: &Results) {
        let mut store = self.commands.lock().unwrap_or_else(|p| p.into_inner());
        for c in &r.commands {
            if !store.0.contains_key(&c.id) {
                if store.1.len() >= 4096 {
                    if let Some(old) = store.1.pop_front() {
                        store.0.remove(&old);
                    }
                }
                store.1.push_back(c.id.clone());
            }
            store.0.insert(c.id.clone(), c.clone());
        }
    }
    pub fn command(&self, id: &str) -> Option<rustcast_core::Command> {
        self.commands
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .0
            .get(id)
            .cloned()
    }
    pub(super) fn selection(&self, state: &SharedState) -> crate::selection::Source {
        crate::selection::Source {
            platform: self.service.dedicated.platform.clone(),
            previous: self.previous(),
            foreground: state.services.as_ref().map(|s| s.system.clone()),
            excluded: state.configuration.current().clipboard.excluded_apps.clone(),
        }
    }
    pub(super) fn previous(&self) -> Option<Application> {
        #[cfg(any(test, feature = "test-tools"))]
        if let Some(f) = &self.fixture {
            return f.previous();
        }
        None
    }
    fn activate(
        &self,
        state: &SharedState,
        menu: Option<os::Identity>,
    ) -> Result<os::Activate, String> {
        #[cfg(any(test, feature = "test-tools"))]
        if let Some(f) = &self.fixture {
            return Ok(f.activate());
        }
        let services = state
            .services
            .as_ref()
            .ok_or("Native system service unavailable.")?
            .system
            .clone();
        Ok(Arc::new(move |id, t| {
            if let Some(expected) = menu {
                if services.foreground(t)?.map(|a| a.identity) != Some(expected) {
                    return Err("The original app changed. Search its menu again.".into());
                }
            }
            services.activate(id, t)
        }))
    }
    pub fn busy(&self) -> bool {
        !self.cli.is_empty() || self.monitor.busy() || self.monitor_effect.is_some()
    }
}
type SearchStamp = (u64, u64, u64, u64, String);
struct Search {
    stamp: SearchStamp,
    pending: Pending<Results>,
    intent: u64,
}
struct SearchRetry {
    stamp: SearchStamp,
    deadline: Instant,
}
pub(super) struct Owner {
    pub process_sort:crate::processes::Sort,
    next_refresh:Option<Instant>,
    refreshing:bool,
    pub scope: Scope,
    /// What was known about the index when these files were found.
    pub index: crate::file_index::State,
    search: Option<Search>,
    completed: Option<SearchStamp>,
    pub snapshot: Results,
    action: Option<ActionJob>,
    retry: Option<SearchRetry>,
    local_projection: Option<(SearchStamp, u64)>,
    scope_live: Arc<AtomicBool>,
    /// The window hotkey pressed while another move was still running.
    queued: Option<Queued>,
    /// Presses that the layout being started stands for.
    presses: usize,
}
struct Queued {
    command: rustcast_core::Command,
    presses: usize,
    at: Instant,
}
/// A press that could not run by then is dropped: a window that moves long
/// after the key would surprise.
const QUEUE_LIMIT: Duration = Duration::from_secs(3);
impl Default for Owner {
    fn default() -> Self {
        Self {
            process_sort:Default::default(),next_refresh:None,refreshing:false,
            scope: Scope::MainTabs,
            index: Default::default(),
            search: None,
            completed: None,
            snapshot: Default::default(),
            action: None,
            retry: None,
            local_projection: None,
            scope_live: Arc::new(AtomicBool::new(true)),
            queued: None,
            presses: 1,
        }
    }
}
impl Owner {
    pub fn busy(&self) -> bool {
        self.search.is_some() || self.action.is_some()
    }
    pub fn action_running(&self) -> bool {
        self.action.is_some()
    }
    /// Whether the running action was started for this command.
    pub fn runs(&self, id: &str) -> bool {
        self.action.as_ref().and_then(|action| action.record.as_ref()).is_some_and(|record| record.id == id)
    }
    /// Keeps a window hotkey for when the running move is done; the latest
    /// one wins and repeats of it are counted. An arrangement gives way at
    /// once. False when something else is running.
    pub fn queue_window(&mut self, command: rustcast_core::Command) -> bool {
        let Some(action) = &mut self.action else { return false };
        match action.pending {
            ActionPending::Layout(_) => {}
            ActionPending::Arrange(_) => action.superseded = true,
            ActionPending::Action(_) => return false,
        }
        let presses = self.queued.as_ref().filter(|q| q.command.id == command.id).map_or(1, |q| q.presses + 1);
        self.queued = Some(Queued { command, presses, at: Instant::now() });
        true
    }
    pub fn background_tab_consent_pending(&self) -> bool {
        self.scope == Scope::MainTabs && self.action.as_ref().is_some_and(|action| action.consent == Some(ConsentOrigin::LauncherOpen))
    }
    pub fn deadline(&self) -> Option<Instant> {
        self.search
            .as_ref()
            .map(|s| s.pending.deadline)
            .into_iter()
            .chain(self.action.as_ref().map(|a| a.pending.deadline()))
            .chain(self.retry.as_ref().map(|retry| retry.deadline))
            .chain(self.next_refresh)
            .chain(self.queued.as_ref().map(|q| q.at + QUEUE_LIMIT))
            .min()
    }
    /// Whether the search for exactly this query is over, also when it failed.
    pub fn answered(&self, stamp: SearchStamp) -> bool {
        self.completed.as_ref() == Some(&stamp)
    }
    pub fn refresh(&mut self) {
        self.search = None;
        self.completed = None;
        self.retry = None;
        self.local_projection = None;
        self.next_refresh=None;
        self.refreshing=false;
    }
    pub fn enter(&mut self, scope: Scope) {
        // Revoke the old ticket before starting another mode, even if its query,
        // epoch and configuration happen to be unchanged. Keep the action until
        // poll_native accounts for its outcome; never let it close the new UI.
        self.scope_live.store(false, Ordering::Release);
        self.scope_live = Arc::new(AtomicBool::new(true));
        self.refresh();
        self.scope = scope;
        self.index = Default::default();
        self.snapshot = Default::default();
    }
}
fn wake(state: &SharedState) -> Arc<dyn Fn() + Send + Sync> {
    let tx = state.events.clone();
    Arc::new(move || {
        let _ = tx.try_send(HostEvent::UiWake);
    })
}
pub(super) fn search_stamp(state: &SharedState, w: &WindowRuntime) -> SearchStamp {
    (w.epoch, state.configuration.revision, state.applications_revision, w.show_serial, w.session.query.clone())
}
pub(super) fn tick(w: &mut WindowRuntime, state: &SharedState, ui: &Arc<Connection>) {
    let revision = state.configuration.revision;
    state.system.pin(revision);
    let active = w.session.visible
        && w.utility.mode.is_none()
        && !w.session.clipboard_mode
        && w.session.launcher_scope.is_none()
        && w.session.library.is_none()
        && w.results.token().is_none()
        && !state.config_busy()
        && !state.config_dirty;
    if !active {
        w.system.refresh();
        return;
    }
    if w.system.scope==Scope::Processes && w.system.next_refresh.is_some_and(|at|Instant::now()>=at){
        w.system.next_refresh=Some(Instant::now()+Duration::from_secs(2));
        if !w.session.actions_open&&w.editing.token().is_none()&&w.system.action.is_none(){w.system.completed=None;w.system.refreshing=true;}
    }
    if w.system.scope == Scope::Files {
        look_at_index(state);
    }
    let stamp = search_stamp(state, w);
    if w.system.scope == Scope::MainTabs && w.session.query.is_empty() {
        let cancel_search = w.system.search.is_some()
            || w.system.completed.is_some()
            || w.system.retry.is_some()
            || w.system.refreshing;
        // Favorites and suggestions are no results of a search.
        let clear_rows = w.session.home().is_none() && (w.session.row_count() != 0 || w.session.selected().is_some());
        let clear_snapshot = !w.system.snapshot.commands.is_empty()
            || !w.system.snapshot.metadata.is_empty()
            || w.system.snapshot.foreground.is_some();
        if cancel_search {
            w.system.refresh();
        }
        if clear_rows {
            w.session.set_external_results(vec![], false);
        }
        if clear_snapshot {
            w.system.snapshot = Results::default();
        }
        if cancel_search || clear_rows || clear_snapshot {
            w.stamp = None;
        }
        return;
    }
    if w.system.search.as_ref().is_some_and(|s| s.stamp != stamp) {
        w.system.refresh();
    }
    if w.system.retry.as_ref().is_some_and(|retry| retry.stamp != stamp) {
        // An earlier provider admission must not delay new local results.
        w.system.retry = None;
    }
    if let Some(result) = w.system.search.as_ref().and_then(|s| s.pending.poll()) {
        let search = w.system.search.take().unwrap();
        if search.stamp == stamp
            && !ui.stop_requested()
            && ui.latest_epoch() == w.epoch
            && ui.latest_dismissal() == w.dismissal
        {
            w.system.completed = Some(stamp.clone());
            // Fixed with the rows: what the list says, and what its button
            // does, never changes under a hand that is on its way to it.
            w.system.index = if w.system.scope == Scope::Files { state.system.file_index() } else { Default::default() };
            match result {
                Ok(results) => {
                    // A late optional group cannot retarget an open action menu,
                    // input draft or a result the user has already activated.
                    if !w.session.actions_open
                        && w.editing.token().is_none()
                        && w.system.action.is_none()
                    {
                        state.system.remember(&results);
                        let mut rows = if w.system.scope == Scope::MainTabs {
                            let session = &w.session;
                            w.system.local_projection = Some((stamp.clone(), session.local_rank_revision()));
                            combine_local_rows(&session.catalog, session.local_ranks(), &session.query, &results.commands, 100)
                        } else {
                            combine(state, w.system.scope, &w.session.query, &results, 100, 100)
                        };
                        if w.system.scope==Scope::Processes {sort_process_rows(&mut rows,&results,w.system.process_sort);}
                        // The admission watermark may already include queued arrows.
                        // Preserve a selection the owner has applied for this query.
                        let preserve = w.system.refreshing
                            || search.intent != ui.latest_intent()
                            || (w.system.scope == Scope::MainTabs && w.session.selection_is_explicit());
                        w.session.set_external_results(rows, preserve);
                        w.system.snapshot = results;
                    }
                }
                Err(e) => {
                    if w.system.scope != Scope::MainTabs {
                        w.message = e;
                    }
                }
            }
            w.stamp = None;
            if w.system.scope==Scope::Processes {w.system.next_refresh=Some(Instant::now()+Duration::from_secs(2));w.system.refreshing=false;}
            // The consent refresh's selection-preserving handoff is one-shot.
            if w.system.scope==Scope::MainTabs {w.system.refreshing=false;}
        }
    }
    if w.system.scope == Scope::MainTabs
        && !w.system.refreshing
        && !w.session.actions_open
        && w.editing.token().is_none()
        && w.system.action.is_none()
        && !ui.stop_requested()
        && ui.latest_epoch() == w.epoch
        && ui.latest_dismissal() == w.dismissal
    {
        let revision = w.session.local_rank_revision();
        let already_projected = w.system.local_projection.as_ref()
            .filter(|(previous, _)| previous == &stamp);
        if already_projected.is_none_or(|(_, previous)| *previous != revision) {
            if already_projected.is_none() {
                w.system.snapshot = Results::default();
            }
            let rows = combine_local_rows(&w.session.catalog, w.session.local_ranks(),
                &w.session.query, &w.system.snapshot.commands, 100);
            w.session.set_external_results(rows, w.session.selection_is_explicit());
            w.system.local_projection = Some((stamp.clone(), revision));
            w.stamp = None;
        }
    }
    if w.system.completed.as_ref() == Some(&stamp) && w.session.finish_sources() {
        w.stamp = None;
    }
    if w.system.search.is_some()
        || w.system.completed.as_ref() == Some(&stamp)
        || w.system.action.is_some()
        || w.system.retry.as_ref().is_some_and(|retry| Instant::now() < retry.deadline)
    {
        return;
    }
    w.system.retry = None;
    if w.session.actions_open || w.editing.token().is_some() {
        return;
    }
    let scope = w.system.scope;
    // A normal edit has already published its local projection. During the
    // provider's retry window there are no optional rows to wait for.
    if scope == Scope::MainTabs
        && !w.system.refreshing
        && w.system.local_projection.as_ref().is_some_and(|(current, rank)| {
            current == &stamp && *rank == w.session.local_rank_revision()
        })
        && w.system.snapshot.commands.is_empty()
        && state.system.service.main_tabs_backing_off()
    {
        w.system.completed = Some(stamp);
        if w.session.finish_sources() {
            w.stamp = None;
        }
        return;
    }
    let empty = Results::default();
    if scope != Scope::MainTabs && !w.system.refreshing {
        let rows = combine(state, scope, &w.session.query, &empty, 100, 100);
        w.session.set_external_results(rows, false);
        w.system.snapshot = empty;
    }
    let config = state.system.pin(revision);
    let weak = Arc::downgrade(ui);
    let epoch = w.epoch;
    let dismissal = w.dismissal;
    let ticket = Ticket {
        deadline: Instant::now() + scope.budget(),
        live: Arc::new(move || {
            config.load(Ordering::Acquire) == revision
                && weak.upgrade().is_some_and(|ui| {
                    !ui.stop_requested()
                        && ui.latest_epoch() == epoch
                        && ui.latest_dismissal() == dismissal
                })
        }),
    };
    let foreground = state.services.as_ref().map(|s| s.system.clone());
    match state.system.service.search_with_foreground(
        scope,
        w.session.query.clone(),
        state.system.previous(),
        foreground,
        ticket,
        wake(state),
    ) {
        Ok(pending) => {
            w.system.search = Some(Search {
                stamp,
                pending,
                intent: ui.latest_intent(),
            })
        }
        Err(_) => {
            w.system.retry = Some(SearchRetry {
                stamp,
                deadline: Instant::now() + Duration::from_millis(25),
            });
        }
    }
    w.stamp = None;
}
pub(super) fn open_monitor(state:&mut SharedState,window:&mut WindowRuntime,command:&rustcast_core::Command)->Result<(),String>{
    let record=record_start(state,command,window.native_source,&json!({}));let result=state.system.monitor.open();let mut response=match &result{Ok(_)=>json!({"ok":true}),Err(error)=>json!({"ok":false,"error":error})};let _=record_finish(state,record,&mut response,true);result?;window.session.visible=false;window.stamp=None;Ok(())
}
pub(super) fn monitor_operation(state:&mut SharedState,token:u64,operation:crate::monitor::Operation){
    if !state.system.monitor.operation(token,operation){return;}
    if operation==crate::monitor::Operation::Close{state.system.monitor_effect=None;}
    if operation==crate::monitor::Operation::ActivityMonitor{
        if state.system.monitor_effect.is_some(){return;}
        let services=state.services.as_ref().map(|s|s.system.clone());let live=state.system.monitor.live();let ticket=Ticket{deadline:Instant::now()+Duration::from_secs(3),live};
        match state.system.service.effect(ticket,wake(state),move|ticket|services.ok_or("Native system service unavailable.")?.effect(crate::system_actions::Effect::ActivityMonitor,&ticket)){Ok(pending)=>state.system.monitor_effect=Some((token,pending)),Err(error)=>state.system.monitor.fail(token,error)}
    }
}
pub(super) fn ephemeral(c: &rustcast_core::Command) -> bool {
    ["system.tab:", "system.menu:", "system.window:","system.kill:"]
        .iter()
        .any(|p| c.target.starts_with(p))
}
pub(super) fn subtitles(results: &Results) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for (id, m) in &results.metadata {
        map.insert(
            id.clone(),
            match m {
                os::Metadata::Menu { menu } => {
                    if menu.path.is_empty() {
                        menu.application.clone()
                    } else {
                        format!("{} › {}", menu.application, menu.path)
                    }
                }
                os::Metadata::Window { window } => format!(
                    "{}{}",
                    window.application,
                    if window.minimized == Some(true) {
                        " · Minimized"
                    } else {
                        ""
                    }
                ),
                os::Metadata::Tab { tab } => tab.url.clone(),
                os::Metadata::Process{process}=>format!("{} · {:.1}% CPU · {}",process.identity.pid,process.cpu_percent,byte_label(process.memory_bytes)),
            },
        );
    }
    for c in &results.commands {
        if os::apple_shortcuts::recognizes(c) {
            let duplicate = results
                .commands
                .iter()
                .filter(|r| r.title == c.title)
                .count()
                > 1;
            map.insert(
                c.id.clone(),
                if duplicate {
                    format!("Apple Shortcuts · {}", &c.id[c.id.len() - 8..])
                } else {
                    "Apple Shortcuts".into()
                },
            );
        }
    }
    map
}
fn byte_label(bytes:u64)->String{crate::resource_sampler::memory_label(bytes)}
fn sort_process_rows(rows:&mut[rustcast_core::Command],results:&Results,sort:crate::processes::Sort){rows.sort_by(|a,b|match(results.metadata.get(&a.id),results.metadata.get(&b.id)){(Some(os::Metadata::Process{process:a}),Some(os::Metadata::Process{process:b}))=>crate::processes::compare(a,b,sort),_=>a.id.cmp(&b.id)});}
pub(super) fn process_sort(w:&mut WindowRuntime,sort:crate::processes::Sort){w.system.process_sort=sort;let mut rows=w.session.rows().cloned().collect::<Vec<_>>();sort_process_rows(&mut rows,&w.system.snapshot,sort);w.session.set_external_results(rows,true);w.stamp=None;}
/// Whether the menu offers to refresh the list, and to allow Safari access.
pub(super) fn menu_sources(window: &WindowRuntime) -> (bool, bool) {
    let refresh = window.session.library.is_none()
        && window.session.launcher_scope.is_none()
        && window.utility.mode.is_none()
        && !window.session.clipboard_mode
        && window.editing.token().is_none()
        && window.results.token().is_none()
        && (window.system.scope != Scope::MainTabs
            || window.session.selected().is_none_or(|command|
                matches!(window.system.snapshot.metadata.get(&command.id), Some(os::Metadata::Tab { .. }))));
    (refresh, refresh && [Scope::MainTabs, Scope::Tabs].contains(&window.system.scope))
}
