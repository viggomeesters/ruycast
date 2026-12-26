//! Bounded, volatile software-stage measurements. No input or command payloads.
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, VecDeque},
    sync::{atomic::{AtomicBool, Ordering}, Mutex, OnceLock},
    time::{Duration, Instant},
};

const ACTIVE_LIMIT: usize = 32;
const SAMPLE_LIMIT: usize = 256;
const RUN_LIMIT: usize = 32;
const SCOPE: &str = "software stages; field reconciliation is not result drawing or physical presentation; host.drawCallback may be absent for layer-backed display; hotkey queue timing begins at callback receipt";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    SearchModel,
    ClipboardSearchSlice,
    InputModel,
    InputReconcile,
    OpenReady,
    HostDraw,
    HotkeyHandler,
    HotkeyQueue,
    OpenPublish,
    OpenMainQueue,
    OpenAppKit,
    OpenLayout,
    OpenReconcile,
    OpenKeyWindow,
    OpenActivate,
    OpenFocus,
    MenuHealth,
    MenuHealthState,
    MenuHealthActivation,
    MenuHealthLaunch,
    MenuHealthTerminate,
    MenuHealthAccessibility,
    MenuHealthInputMonitoring,
    MenuHealthRaycast,
    MenuHealthRaycastLookup,
    LauncherBecomeKey,
    LauncherOutsideMonitors,
    LauncherMakeKey,
    LauncherOrderFront,
    ScriptHelperSpawn,
    ScriptHelperReady,
    ScriptDispatch,
    ScriptResponse,
    ScriptFinalize,
    LauncherOpenFirst,
    LauncherOpenLater,
    LauncherFieldFocus,
    LauncherFocusFallback,
    LauncherParkedCheck,
    LauncherParkedFallback,
    LauncherRaise,
    ScriptCapability,
    TypingRuntimeQueue,
    TypingWorker,
    TypingMainQueue,
    TypingAppKit,
    TypingTotal,
    #[cfg(feature = "test-tools")]
    TypingBurst,
    #[cfg(feature = "test-tools")]
    TypingMainDelivery,
    #[cfg(feature = "test-tools")]
    TypingCallback,
    #[cfg(feature = "test-tools")]
    TypingLayoutTheme,
    #[cfg(feature = "test-tools")]
    TypingRows,
    #[cfg(feature = "test-tools")]
    TypingViewCopy,
    #[cfg(feature = "test-tools")]
    TypingFullReload,
}
#[derive(Clone, Copy)]
pub enum MenuHealthTrigger { State, Activation, Launch, Terminate }
impl MenuHealthTrigger {
    fn stage(self) -> Stage {
        match self {
            Self::State => Stage::MenuHealthState,
            Self::Activation => Stage::MenuHealthActivation,
            Self::Launch => Stage::MenuHealthLaunch,
            Self::Terminate => Stage::MenuHealthTerminate,
        }
    }
}
impl Stage {
    const ALL: &'static [Self] = &[
        Self::SearchModel,
        Self::ClipboardSearchSlice,
        Self::InputModel,
        Self::InputReconcile,
        Self::OpenReady,
        Self::HostDraw,
        Self::HotkeyHandler,
        Self::HotkeyQueue,
        Self::OpenPublish,
        Self::OpenMainQueue,
        Self::OpenAppKit,
        Self::OpenLayout,
        Self::OpenReconcile,
        Self::OpenKeyWindow,
        Self::OpenActivate,
        Self::OpenFocus,
        Self::MenuHealth,
        Self::MenuHealthState,
        Self::MenuHealthActivation,
        Self::MenuHealthLaunch,
        Self::MenuHealthTerminate,
        Self::MenuHealthAccessibility,
        Self::MenuHealthInputMonitoring,
        Self::MenuHealthRaycast,
        Self::MenuHealthRaycastLookup,
        Self::LauncherBecomeKey,
        Self::LauncherOutsideMonitors,
        Self::LauncherMakeKey,
        Self::LauncherOrderFront,
        Self::ScriptHelperSpawn,
        Self::ScriptHelperReady,
        Self::ScriptDispatch,
        Self::ScriptResponse,
        Self::ScriptFinalize,
        Self::LauncherOpenFirst,
        Self::LauncherOpenLater,
        Self::LauncherFieldFocus,
        Self::LauncherFocusFallback,
        Self::LauncherParkedCheck,
        Self::LauncherParkedFallback,
        Self::LauncherRaise,
        Self::ScriptCapability,
        Self::TypingRuntimeQueue,
        Self::TypingWorker,
        Self::TypingMainQueue,
        Self::TypingAppKit,
        Self::TypingTotal,
        #[cfg(feature = "test-tools")]
        Self::TypingBurst,
        #[cfg(feature = "test-tools")]
        Self::TypingMainDelivery,
        #[cfg(feature = "test-tools")]
        Self::TypingCallback,
        #[cfg(feature = "test-tools")]
        Self::TypingLayoutTheme,
        #[cfg(feature = "test-tools")]
        Self::TypingRows,
        #[cfg(feature = "test-tools")]
        Self::TypingViewCopy,
        #[cfg(feature = "test-tools")]
        Self::TypingFullReload,
    ];
    fn name(self) -> &'static str {
        match self {
            Self::SearchModel => "search.model",
            Self::ClipboardSearchSlice => "clipboard.searchSlice",
            Self::InputModel => "input.model",
            Self::InputReconcile => "input.reconcile",
            Self::OpenReady => "open.ready",
            Self::HostDraw => "host.drawCallback",
            Self::HotkeyHandler => "hotkey.handler",
            Self::HotkeyQueue => "hotkey.queue",
            Self::OpenPublish => "open.publish",
            Self::OpenMainQueue => "open.mainQueue",
            Self::OpenAppKit => "open.appKit",
            Self::OpenLayout => "open.layout",
            Self::OpenReconcile => "open.reconcile",
            Self::OpenKeyWindow => "open.keyWindow",
            Self::OpenActivate => "open.activate",
            Self::OpenFocus => "open.focus",
            Self::MenuHealth => "menu.health",
            Self::MenuHealthState => "menu.health.state",
            Self::MenuHealthActivation => "menu.health.activation",
            Self::MenuHealthLaunch => "menu.health.launch",
            Self::MenuHealthTerminate => "menu.health.terminate",
            Self::MenuHealthAccessibility => "menu.health.accessibility",
            Self::MenuHealthInputMonitoring => "menu.health.inputMonitoring",
            Self::MenuHealthRaycast => "menu.health.raycast",
            Self::MenuHealthRaycastLookup => "menu.health.raycastLookup",
            Self::LauncherBecomeKey => "launcher.becomeKey",
            Self::LauncherOutsideMonitors => "launcher.outsideMonitors",
            Self::LauncherMakeKey => "launcher.makeKey",
            Self::LauncherOrderFront => "launcher.orderFront",
            Self::ScriptHelperSpawn => "script.helperSpawn",
            Self::ScriptHelperReady => "script.helperReady",
            Self::ScriptDispatch => "script.dispatch",
            Self::ScriptResponse => "script.response",
            Self::ScriptFinalize => "script.finalize",
            Self::LauncherOpenFirst => "launcher.openFirst",
            Self::LauncherOpenLater => "launcher.openLater",
            Self::LauncherFieldFocus => "launcher.fieldFocus",
            Self::LauncherFocusFallback => "launcher.focusFallback",
            Self::LauncherParkedCheck => "launcher.parkedCheck",
            Self::LauncherParkedFallback => "launcher.parkedFallback",
            Self::LauncherRaise => "launcher.raise",
            Self::ScriptCapability => "script.writerCapability",
            Self::TypingRuntimeQueue => "typing.runtimeQueue",
            Self::TypingWorker => "typing.worker",
            Self::TypingMainQueue => "typing.mainQueue",
            Self::TypingAppKit => "typing.appKit",
            Self::TypingTotal => "typing.total",
            #[cfg(feature = "test-tools")]
            Self::TypingBurst => "typing.burst",
            #[cfg(feature = "test-tools")]
            Self::TypingMainDelivery => "typing.mainDelivery",
            #[cfg(feature = "test-tools")]
            Self::TypingCallback => "typing.callbackBeforeApply",
            #[cfg(feature = "test-tools")]
            Self::TypingLayoutTheme => "typing.layoutTheme",
            #[cfg(feature = "test-tools")]
            Self::TypingRows => "typing.rows",
            #[cfg(feature = "test-tools")]
            Self::TypingViewCopy => "typing.viewCopy",
            #[cfg(feature = "test-tools")]
            Self::TypingFullReload => "typing.fullReload",
        }
    }
    fn index(self) -> usize {
        self as usize
    }
}

/// A private monotonic identity; copies cannot complete an interval twice.
#[derive(Clone, Copy, Debug)]
pub struct Span {
    id: Option<u64>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RunKind { Launcher, Script }
#[derive(Clone, Copy, Debug)]
pub(crate) enum RunOutcome { Ready, OwnerProcessed, SpawnFailed, Cancelled, Handoff }
#[derive(Clone, Copy, Debug)]
pub(crate) struct Run { id: Option<u64> }
#[derive(Clone, Copy, Debug)]
pub struct OpeningRun(pub(crate) Run);
#[derive(Clone, Copy, Debug)]
pub enum OpeningPhase { Layout, Reconcile, InitialOrder, Raise, Activate, Focus, FallbackOrder }
/// What was opened. Fixed names, never the text or the item in it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub enum OpeningSurface { Launcher, Clipboard, Scope, Search, Utility, Form, Results, Settings }
impl OpeningPhase {
    const ALL: [Self; 7] = [Self::Layout, Self::Reconcile, Self::InitialOrder, Self::Raise, Self::Activate, Self::Focus, Self::FallbackOrder];

    fn stage(self) -> Stage {
        match self {
            Self::Layout => Stage::OpenLayout,
            Self::Reconcile => Stage::OpenReconcile,
            Self::InitialOrder | Self::FallbackOrder => Stage::OpenKeyWindow,
            Self::Raise => Stage::LauncherRaise,
            Self::Activate => Stage::OpenActivate,
            Self::Focus => Stage::OpenFocus,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Layout => "layout",
            Self::Reconcile => "reconcile",
            Self::InitialOrder => "initialOrder",
            Self::Raise => "raise",
            Self::Activate => "activate",
            Self::Focus => "focus",
            Self::FallbackOrder => "fallbackOrder",
        }
    }
}

#[derive(Clone, Copy, serde::Serialize)]
struct FieldFocusAttempt {
    #[serde(rename = "checkMS")]
    check_ms: f64,
    #[serde(rename = "makeFirstResponderMS", skip_serializing_if = "Option::is_none")]
    request_ms: Option<f64>,
    #[serde(rename = "verifyMS", skip_serializing_if = "Option::is_none")]
    verify_ms: Option<f64>,
}

#[derive(Clone, Copy, Debug)]
pub enum OpeningLayoutPhase { ApplyModel, ResultGeometry, DisplayLookup, PanelFrame, Chrome, Appearance, FieldSync }

impl OpeningLayoutPhase {
    const ALL: [Self; 7] = [Self::ApplyModel, Self::ResultGeometry, Self::DisplayLookup,
        Self::PanelFrame, Self::Chrome, Self::Appearance, Self::FieldSync];

    fn name(self) -> &'static str {
        match self {
            Self::ApplyModel => "applyModel",
            Self::ResultGeometry => "resultGeometry",
            Self::DisplayLookup => "displayLookup",
            Self::PanelFrame => "panelFrame",
            Self::Chrome => "chrome",
            Self::Appearance => "appearance",
            Self::FieldSync => "fieldSync",
        }
    }
}

const OPENING_EDIT_LIMIT: usize = 8;
static PROCESS_STARTED: OnceLock<Instant> = OnceLock::new();

pub fn note_process_start() {
    PROCESS_STARTED.get_or_init(Instant::now);
}

fn offset_ms(origin: Instant, point: Instant) -> f64 {
    point.saturating_duration_since(origin).as_secs_f64() * 1000.
}

#[derive(Clone, Copy)]
pub(crate) struct OpeningEdit {
    run: OpeningRun,
    index: usize,
}

#[derive(Clone, Copy, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum EditOutcome { Pending, Acknowledged, Superseded, Cancelled }


pub(crate) struct EditFinish {
    pub worker: Option<Instant>,
    pub published: Option<Instant>,
    pub callback: Option<Instant>,
    pub appkit: Option<Instant>,
    pub finished: Instant,
}

#[derive(Clone, Copy, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct EditTiming {
    ordinal: usize,
    outcome: EditOutcome,
    #[serde(rename = "fieldChangedMS")]
    field_changed_ms: f64,
    #[serde(rename = "submittedMS")]
    submitted_ms: f64,
    #[serde(rename = "workerMS", skip_serializing_if = "Option::is_none")]
    worker_ms: Option<f64>,
    #[serde(rename = "publishedMS", skip_serializing_if = "Option::is_none")]
    published_ms: Option<f64>,
    #[serde(rename = "sourceCallbackMS", skip_serializing_if = "Option::is_none")]
    source_callback_ms: Option<f64>,
    #[serde(rename = "appKitStartMS", skip_serializing_if = "Option::is_none")]
    appkit_start_ms: Option<f64>,
    #[serde(rename = "finishedMS", skip_serializing_if = "Option::is_none")]
    finished_ms: Option<f64>,
}

#[derive(Clone)]
struct OpeningDetails {
    id: u64,
    started: Instant,
    surface: OpeningSurface,
    layout: [Option<[f64; 2]>; OpeningLayoutPhase::ALL.len()],
    edits: [Option<EditTiming>; OPENING_EDIT_LIMIT],
    later: bool,
    field_focus: [Option<FieldFocusAttempt>; 2],
    intervals: [Option<[f64; 2]>; OpeningPhase::ALL.len()],
}
impl OpeningDetails {
    fn json(&self) -> Value {
        let intervals: serde_json::Map<String, Value> = OpeningPhase::ALL.into_iter()
            .zip(self.intervals)
            .filter_map(|(phase, times)| Some((phase.name().into(), json!(times?))))
            .collect();
        let layout: serde_json::Map<String, Value> = OpeningLayoutPhase::ALL.into_iter()
            .zip(self.layout)
            .filter_map(|(phase, times)| Some((phase.name().into(), json!(times?))))
            .collect();
        let mut opening = json!({
            "id": self.id,
            "surface": self.surface,
            "position": if self.later {"later"} else {"first"},
            "intervalsMS": intervals,
            "layoutIntervalsMS": layout,
            "editLimit": OPENING_EDIT_LIMIT,
            "edits": self.edits.iter().flatten().collect::<Vec<_>>(),
        });
        if let Some(&process_started) = PROCESS_STARTED.get() {
            opening["processAgeMS"] = json!(offset_ms(process_started, self.started));
        }
        if self.field_focus[0].is_some() {
            opening["fieldFocusAttempts"] = Value::Array(self.field_focus.iter().flatten().map(|attempt| json!(attempt)).collect());
        }
        opening
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum RunPoint { WorkerStart, WorkerResult, OwnerHarvest, OpenPublish, OpenHandled, OpenMainQueue, OpenAppKit, CapabilityChecked, HelperSpawned, HelperReady, Dispatched, ResponseReceived, HelperExited, FinalizeStart }
impl RunPoint {
    fn index(self) -> usize { self as usize }
    fn name(self) -> &'static str { match self {
        Self::WorkerStart => "workerStart", Self::WorkerResult => "workerResult", Self::OwnerHarvest => "ownerHarvest",
        Self::OpenPublish => "ownerStart", Self::OpenHandled => "handled", Self::OpenMainQueue => "published", Self::OpenAppKit => "appKitStart",
        Self::CapabilityChecked => "capabilityPhaseEnd", Self::HelperSpawned => "helperSpawned", Self::HelperReady => "helperReady", Self::Dispatched => "dispatched", Self::ResponseReceived => "responseReceived", Self::HelperExited => "helperExited", Self::FinalizeStart => "ownerFinalizeStart",
    } }
}
struct RunEntry { kind: RunKind, started: Instant, points: [Option<f64>; 14], opening: Option<OpeningDetails> }
#[derive(Clone)]
struct CompletedRun { kind: RunKind, outcome: RunOutcome, elapsed_ms: f64, points: [Option<f64>; 14], opening: Option<OpeningDetails> }
impl CompletedRun {
    fn json(&self) -> Value {
        let mut points = serde_json::Map::new();
        for point in [RunPoint::WorkerStart, RunPoint::WorkerResult, RunPoint::OwnerHarvest, RunPoint::OpenPublish, RunPoint::OpenHandled, RunPoint::OpenMainQueue, RunPoint::OpenAppKit, RunPoint::CapabilityChecked, RunPoint::HelperSpawned, RunPoint::HelperReady, RunPoint::Dispatched, RunPoint::ResponseReceived, RunPoint::HelperExited, RunPoint::FinalizeStart] {
            if let Some(value) = self.points[point.index()] { points.insert(point.name().into(), json!(value)); }
        }
        let mut value = json!({"kind": match self.kind { RunKind::Launcher => "paletteOpen", RunKind::Script => "script" }, "outcome": match self.outcome { RunOutcome::Ready => "ready", RunOutcome::OwnerProcessed => "ownerProcessed", RunOutcome::SpawnFailed => "spawnFailed", RunOutcome::Cancelled => "cancelled", RunOutcome::Handoff => "handoff" }, "elapsedMS": self.elapsed_ms, "pointsMS": points});
        if let Some(opening) = &self.opening {
            value["opening"] = opening.json();
        }
        value
    }
}
struct Entry {
    started: Instant,
    stage: Stage,
    signpost: Option<crate::performance_signposts::Interval>,
}
#[derive(Clone, Default)]
struct Metric {
    total: u64,
    cancelled: u64,
    samples: VecDeque<f64>,
}
impl Metric {
    fn finish(&mut self, milliseconds: f64, cancelled: bool) {
        if cancelled {
            self.cancelled = self.cancelled.saturating_add(1);
            return;
        }
        self.total = self.total.saturating_add(1);
        if self.samples.len() == SAMPLE_LIMIT {
            self.samples.pop_front();
        }
        self.samples.push_back(milliseconds);
    }
}
struct State {
    sequence: u64,
    active: BTreeMap<u64, Entry>,
    metrics: [Metric; Stage::ALL.len()],
    pending_input: Option<(Span, u64)>,
    runs: BTreeMap<u64, RunEntry>,
    completed_runs: VecDeque<CompletedRun>,
    /// Apart from `completed_runs`, which scripts share.
    openings: VecDeque<f64>,
    unfinished_openings: u64,
    unfinished_queries: u64,
    ready_ms: Option<f64>,
    idle: crate::performance_budget::IdleMeter,
}
impl Default for State {
    fn default() -> Self {
        Self { sequence: 0, active: BTreeMap::new(), metrics: std::array::from_fn(|_| Metric::default()), pending_input: None, runs: BTreeMap::new(), completed_runs: VecDeque::new(), openings: VecDeque::new(), unfinished_openings: 0, unfinished_queries: 0, ready_ms: None, idle: Default::default() }
    }
}
impl State {
    fn opening_mut(&mut self, OpeningRun(run): OpeningRun) -> Option<&mut OpeningDetails> {
        let id = run.id?;
        if let Some(active) = self.runs.get_mut(&id) {
            return active.opening.as_mut();
        }
        self.completed_runs.iter_mut().rev()
            .filter_map(|run| run.opening.as_mut())
            .find(|opening| opening.id == id)
    }

    fn begin(&mut self, stage: Stage) -> Span {
        // Reset never reuses identities. Exhaustion cannot resurrect a stale span.
        let Some(id) = self.sequence.checked_add(1) else {
            return Span { id: None };
        };
        self.sequence = id;
        if self.active.len() >= ACTIVE_LIMIT {
            if let Some((_, oldest)) = self.active.pop_first() {
                if let Some(interval) = oldest.signpost {
                    crate::performance_signposts::end(interval);
                }
                self.metrics[oldest.stage.index()].finish(0., true);
            }
        }
        // Match Swift: first close an evicted interval, then start the clock
        // before the fixed OS begin call. No application callback runs here.
        let started = Instant::now();
        let signpost = crate::performance_signposts::begin(stage);
        self.active.insert(
            id,
            Entry {
                started,
                stage,
                signpost,
            },
        );
        Span { id: Some(id) }
    }
    fn finish(&mut self, span: Span, cancelled: bool) {
        self.finish_with_opening(span, cancelled, None);
    }
    fn finish_with_opening(&mut self, span: Span, cancelled: bool, opening: Option<(OpeningRun, OpeningPhase)>) {
        if let Some(entry) = span.id.and_then(|id| self.active.remove(&id)) {
            if let Some(interval) = entry.signpost {
                crate::performance_signposts::end(interval);
            }
            let ended = Instant::now();
            let ms = ended.duration_since(entry.started).as_secs_f64() * 1000.;
            self.metrics[entry.stage.index()].finish(ms, cancelled);
            let Some((OpeningRun(run), phase)) = opening.filter(|_| !cancelled) else { return; };
            let Some(run) = run.id.and_then(|id| self.runs.get_mut(&id)) else { return; };
            if let Some(detail) = &mut run.opening {
                let offset = |time: Instant| time.saturating_duration_since(run.started).as_secs_f64() * 1000.;
                detail.intervals[phase as usize] = Some([offset(entry.started), offset(ended)]);
            }
        }
    }
}

#[derive(Default)]
pub struct Trace {
    state: Mutex<State>,
    launcher_open_seen: AtomicBool,
}
pub fn shared() -> &'static Trace {
    static TRACE: OnceLock<Trace> = OnceLock::new();
    TRACE.get_or_init(Trace::default)
}
pub struct Guard<'a> {
    trace: &'a Trace,
    span: Span,
}
impl Drop for Guard<'_> {
    fn drop(&mut self) {
        if self.span.id.is_some() {
            self.trace.finish(self.span, false);
        }
    }
}
pub struct OpeningGuard<'a> {
    trace: &'a Trace,
    span: Span,
    opening: Option<(OpeningRun, OpeningPhase)>,
}
impl Drop for OpeningGuard<'_> {
    fn drop(&mut self) {
        if self.span.id.is_some() {
            self.trace.lock().finish_with_opening(self.span, false, self.opening);
        }
    }
}
pub struct OpeningLayoutGuard<'a> {
    trace: &'a Trace,
    run: OpeningRun,
    phase: OpeningLayoutPhase,
    started: Instant,
}

impl Drop for OpeningLayoutGuard<'_> {
    fn drop(&mut self) {
        let ended = Instant::now();
        if let Some(detail) = self.trace.lock().opening_mut(self.run) {
            detail.layout[self.phase as usize] = Some([
                offset_ms(detail.started, self.started),
                offset_ms(detail.started, ended),
            ]);
        }
    }
}

impl Trace {
    pub fn opening_layout(&self, run: Option<OpeningRun>, phase: OpeningLayoutPhase) -> Option<OpeningLayoutGuard<'_>> {
        Some(OpeningLayoutGuard { trace: self, run: run?, phase, started: Instant::now() })
    }

    pub(crate) fn begin_opening_edit(&self, run: OpeningRun, changed: Instant, submitted: Instant) -> Option<OpeningEdit> {
        let mut state = self.lock();
        let opening = state.opening_mut(run)?;
        let index = opening.edits.iter().position(Option::is_none)?;
        opening.edits[index] = Some(EditTiming {
            ordinal: index + 1,
            outcome: EditOutcome::Pending,
            field_changed_ms: offset_ms(opening.started, changed),
            submitted_ms: offset_ms(opening.started, submitted),
            worker_ms: None,
            published_ms: None,
            source_callback_ms: None,
            appkit_start_ms: None,
            finished_ms: None,
        });
        Some(OpeningEdit { run, index })
    }

    pub(crate) fn finish_opening_edit(&self, edit: OpeningEdit, outcome: EditOutcome, points: EditFinish) {
        let mut state = self.lock();
        if let Some(opening) = state.opening_mut(edit.run) {
            let since_open = |at| offset_ms(opening.started, at);
            if let Some(timing) = opening.edits[edit.index].as_mut().filter(|timing| timing.finished_ms.is_none()) {
                timing.outcome = outcome;
                timing.worker_ms = points.worker.map(since_open);
                timing.published_ms = points.published.map(since_open);
                timing.source_callback_ms = points.callback.map(since_open);
                timing.appkit_start_ms = points.appkit.map(since_open);
                timing.finished_ms = Some(since_open(points.finished));
            }
        }
    }

    pub(crate) fn begin_run(&self, kind: RunKind, started: Instant) -> Run {
        let mut state = self.lock();
        let Some(id) = state.sequence.checked_add(1) else { return Run { id: None }; };
        state.sequence = id;
        if state.runs.len() >= ACTIVE_LIMIT { state.runs.pop_first(); }
        state.runs.insert(id, RunEntry { kind, started, points: [None; 14], opening: None });
        Run { id: Some(id) }
    }
    pub(crate) fn mark_run(&self, run: Run, point: RunPoint) {
        let mut state = self.lock();
        if let Some(entry) = run.id.and_then(|id| state.runs.get_mut(&id)) {
            if entry.points[point.index()].is_none() {
                entry.points[point.index()] = Some(entry.started.elapsed().as_secs_f64() * 1000.);
            }
        }
    }
    pub(crate) fn finish_run(&self, run: Run, outcome: RunOutcome) {
        let mut state = self.lock();
        if let Some(entry) = run.id.and_then(|id| state.runs.remove(&id)) {
            let value = CompletedRun { kind: entry.kind, outcome, elapsed_ms: entry.started.elapsed().as_secs_f64() * 1000., points: entry.points, opening: entry.opening };
            if matches!(value.kind, RunKind::Launcher) {
                if matches!(value.outcome, RunOutcome::Ready) {
                    if state.openings.len() == SAMPLE_LIMIT { state.openings.pop_front(); }
                    state.openings.push_back(value.elapsed_ms);
                } else if value.elapsed_ms > crate::performance_budget::OPENING_LIMIT_MS {
                    state.unfinished_openings += 1;
                }
            }
            if state.completed_runs.len() == RUN_LIMIT { state.completed_runs.pop_front(); }
            state.completed_runs.push_back(value);
        }
    }
    pub fn launcher_open(&self) -> Guard<'_> {
        self.launcher_open_for(None)
    }
    pub fn launcher_open_for(&self, opening: Option<OpeningRun>) -> Guard<'_> {
        let later = self.launcher_open_seen.swap(true, Ordering::Relaxed);
        let stage = if later { Stage::LauncherOpenLater } else { Stage::LauncherOpenFirst };
        crate::performance_signposts::prepare();
        let mut state = self.lock();
        Self::start_opening_details(&mut state, opening, later, OpeningSurface::Launcher);
        Guard { trace: self, span: state.begin(stage) }
    }
    fn start_opening_details(state: &mut State, opening: Option<OpeningRun>, later: bool, surface: OpeningSurface) {
        if let Some(id) = opening.and_then(|OpeningRun(run)| run.id) {
            if let Some(run) = state.runs.get_mut(&id).filter(|run| run.kind == RunKind::Launcher) {
                run.opening.get_or_insert(OpeningDetails {
                    id, started: run.started, surface, later,
                    layout: [None; OpeningLayoutPhase::ALL.len()],
                    edits: [None; OPENING_EDIT_LIMIT],
                    field_focus: [None; 2],
                    intervals: [None; OpeningPhase::ALL.len()],
                });
            }
        }
    }

    #[cfg(feature = "test-tools")]
    pub fn trace_hidden_opening(&self, opening: Option<OpeningRun>) {
        let later = self.launcher_open_seen.swap(true, Ordering::Relaxed);
        Self::start_opening_details(&mut self.lock(), opening, later, OpeningSurface::Launcher);
    }
    /// Everything else that opens: the phases, without the first-opening
    /// samples, which are about the search alone.
    pub fn describe_opening(&self, opening: Option<OpeningRun>, surface: OpeningSurface) {
        let later = self.launcher_open_seen.load(Ordering::Relaxed);
        Self::start_opening_details(&mut self.lock(), opening, later, surface);
    }

    pub fn opening_scope(&self, opening: Option<OpeningRun>, phase: OpeningPhase) -> OpeningGuard<'_> {
        OpeningGuard { trace: self, span: self.begin(phase.stage()), opening: opening.map(|run| (run, phase)) }
    }
    pub fn measure_opening<T>(&self, opening: Option<OpeningRun>, phase: OpeningPhase, work: impl FnOnce() -> T) -> T {
        let _scope = self.opening_scope(opening, phase);
        work()
    }
    /// AppKit may retry once after ordering a parked window. Preserve each attempt
    /// in call order, and distinguish skipped operations from zero-duration work.
    pub fn field_focus(&self, opening: Option<OpeningRun>, mut has_focus: impl FnMut() -> bool, request: impl FnOnce() -> bool) -> bool {
        let Some(OpeningRun(run)) = opening else {
            return has_focus() || (request() && has_focus());
        };
        let start = Instant::now();
        let mut focused = has_focus();
        let checked = Instant::now();
        let mut attempt = FieldFocusAttempt {
            check_ms: (checked - start).as_secs_f64() * 1000.,
            request_ms: None,
            verify_ms: None,
        };
        if !focused {
            let started = Instant::now();
            let accepted = request();
            let requested = Instant::now();
            attempt.request_ms = Some((requested - started).as_secs_f64() * 1000.);
            if accepted {
                focused = has_focus();
                attempt.verify_ms = Some(requested.elapsed().as_secs_f64() * 1000.);
            }
        }
        let mut state = self.lock();
        if let Some(detail) = run.id.and_then(|id| state.runs.get_mut(&id)).and_then(|entry| entry.opening.as_mut()) {
            if let Some(slot) = detail.field_focus.iter_mut().find(|slot| slot.is_none()) {
                *slot = Some(attempt);
            }
        }
        focused
    }
    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }
    pub fn begin(&self, stage: Stage) -> Span {
        // Fixed log-handle initialization stays outside the measured interval.
        crate::performance_signposts::prepare();
        self.lock().begin(stage)
    }
    pub fn finish(&self, span: Span, cancelled: bool) {
        self.lock().finish(span, cancelled);
    }
    pub(crate) fn begin_open(&self) -> (Span, Span) {
        crate::performance_signposts::prepare();
        let mut state = self.lock();
        (state.begin(Stage::OpenReady), state.begin(Stage::OpenPublish))
    }
    pub(crate) fn advance(&self, parent: Span, previous: Span, next: Stage) -> Option<Span> {
        let mut state = self.lock();
        if !parent.id.is_some_and(|id| state.active.contains_key(&id))
            || !previous.id.is_some_and(|id| state.active.contains_key(&id))
        {
            return None;
        }
        state.finish(previous, false);
        Some(state.begin(next))
    }
    pub fn record(&self, stage: Stage, elapsed: Duration) {
        self.lock().metrics[stage.index()].finish(elapsed.as_secs_f64() * 1000., false);
    }
    pub(crate) fn record_batch(&self, samples: &[(Stage, Duration)]) {
        let mut state = self.lock();
        for &(stage, elapsed) in samples {
            state.metrics[stage.index()].finish(elapsed.as_secs_f64() * 1000., false);
        }
    }
    pub fn scope(&self, stage: Stage) -> Guard<'_> {
        Guard {
            trace: self,
            span: self.begin(stage),
        }
    }
    pub fn measure<T>(&self, stage: Stage, work: impl FnOnce() -> T) -> T {
        let _scope = self.scope(stage);
        work()
    }
    pub fn measure_menu_health(
        &self,
        reason: MenuHealthTrigger,
        accessibility: impl FnOnce() -> bool,
        input_monitoring: impl FnOnce() -> bool,
        raycast_absent: impl FnOnce() -> bool,
    ) -> bool {
        self.measure_menu_checks(reason, accessibility, input_monitoring, Some(raycast_absent))
    }
    pub fn measure_menu_permissions(
        &self,
        reason: MenuHealthTrigger,
        accessibility: impl FnOnce() -> bool,
        input_monitoring: impl FnOnce() -> bool,
    ) -> bool {
        self.measure_menu_checks(reason, accessibility, input_monitoring, None::<fn() -> bool>)
    }
    fn measure_menu_checks(
        &self,
        reason: MenuHealthTrigger,
        accessibility: impl FnOnce() -> bool,
        input_monitoring: impl FnOnce() -> bool,
        raycast_absent: Option<impl FnOnce() -> bool>,
    ) -> bool {
        fn timed(work: impl FnOnce() -> bool) -> (bool, Duration) {
            let began = Instant::now();
            let result = work();
            (result, began.elapsed())
        }
        let mut guard = self.scope(Stage::MenuHealth);
        let start = Instant::now();
        let mut elapsed = [None; 3];
        let (ax, ax_time) = timed(accessibility);
        elapsed[0] = Some(ax_time);
        let healthy = if ax {
            let (input, input_time) = timed(input_monitoring);
            elapsed[1] = Some(input_time);
            if input {
                if let Some(raycast_absent) = raycast_absent {
                    let (raycast, raycast_time) = timed(raycast_absent);
                    elapsed[2] = Some(raycast_time);
                    raycast
                } else { true }
            } else { false }
        } else { false };
        let ended = Instant::now();
        let total = ended.duration_since(start);
        let span = std::mem::replace(&mut guard.span, Span { id: None });
        let mut state = self.lock();
        let Some(entry) = span.id.and_then(|id| state.active.remove(&id)) else {
            return healthy;
        };
        if let Some(interval) = entry.signpost {
            crate::performance_signposts::end(interval);
        }
        state.metrics[Stage::MenuHealth.index()].finish(ended.duration_since(entry.started).as_secs_f64() * 1000., false);
        state.metrics[reason.stage().index()].finish(total.as_secs_f64() * 1000., false);
        for (stage, duration) in [Stage::MenuHealthAccessibility, Stage::MenuHealthInputMonitoring, Stage::MenuHealthRaycast]
            .into_iter().zip(elapsed)
        {
            if let Some(duration) = duration {
                state.metrics[stage.index()].finish(duration.as_secs_f64() * 1000., false);
            }
        }
        healthy
    }
    pub fn input_changed(&self, owner: u64) {
        crate::performance_signposts::prepare();
        let mut state = self.lock();
        if let Some((span, _)) = state.pending_input.take() {
            state.finish(span, true);
        }
        let span = state.begin(Stage::InputReconcile);
        state.pending_input = Some((span, owner));
    }
    pub fn did_reconcile_field(&self, owner: u64) {
        let mut state = self.lock();
        if state.pending_input.is_some_and(|(_, field)| field == owner) {
            if let Some((span, _)) = state.pending_input.take() {
                state.finish(span, false);
            }
        }
    }
    pub fn cancel_input(&self, owner: Option<u64>) {
        let mut state = self.lock();
        if state
            .pending_input
            .is_some_and(|(_, field)| owner.is_none_or(|owner| owner == field))
        {
            if let Some((span, _)) = state.pending_input.take() {
                state.finish(span, true);
            }
        }
    }
    pub fn reset(&self) {
        let mut state = self.lock();
        state.active.clear();
        state.metrics = std::array::from_fn(|_| Metric::default());
        state.pending_input = None;
        state.runs.clear();
        state.completed_runs.clear();
        state.idle.reset();
        state.openings.clear();
        (state.unfinished_openings, state.unfinished_queries) = (0, 0);
    }
    /// The next key came before the results of this one were shown.
    pub(crate) fn query_replaced(&self, after: Duration) {
        if after.as_secs_f64() * 1000. > crate::performance_budget::TYPING_LIMIT_MS {
            self.lock().unfinished_queries += 1;
        }
    }
    /// The launcher can find apps now. Only the first call counts.
    pub fn note_ready(&self) {
        let age = crate::performance_budget::process_age();
        let mut state = self.lock();
        if state.ready_ms.is_none() {
            state.ready_ms = age.map(|age| age.as_secs_f64() * 1000.);
        }
    }
    /// One pass of the runtime; `busy` when someone used Ruycast meanwhile.
    pub fn idle_pass(&self, busy: bool) {
        self.lock().idle.pass(Instant::now(), busy, crate::performance_budget::processor_time);
    }
    pub fn check_budgets(&self) -> Value {
        let samples = {
            let state = self.lock();
            crate::performance_budget::Samples {
                opening: state.openings.iter().copied().collect(),
                unfinished_openings: state.unfinished_openings,
                unfinished_queries: state.unfinished_queries,
                typing: state.metrics[Stage::TypingTotal.index()].samples.iter().copied().collect(),
                start: state.ready_ms.into_iter().collect(),
                memory: crate::performance_budget::footprint_megabytes().into_iter().collect(),
                idle_cpu: state.idle.samples(),
            }
        };
        crate::performance_budget::check(&samples)
    }
    pub fn snapshot(&self) -> Value {
        let (active, metrics, active_runs, completed_runs) = {
            let state = self.lock();
            (state.active.len(), state.metrics.clone(), state.runs.len(), state.completed_runs.clone())
        };
        let mut stages = serde_json::Map::new();
        for &stage in Stage::ALL {
            let metric = &metrics[stage.index()];
            let mut samples: Vec<_> = metric.samples.iter().copied().collect();
            samples.sort_by(f64::total_cmp);
            let percentile = |fraction: f64| {
                samples
                    .get(((samples.len() as f64 * fraction).ceil() as usize).saturating_sub(1))
                    .copied()
            };
            let summary = json!({"count":metric.total,"retainedSamples":samples.len(),"cancelled":metric.cancelled,"p50MS":percentile(0.5),"p95MS":percentile(0.95),"maxMS":samples.last()});
            #[cfg(feature = "test-tools")]
            let summary = if matches!(stage, Stage::TypingRuntimeQueue | Stage::TypingWorker
                | Stage::TypingMainQueue | Stage::TypingAppKit | Stage::TypingTotal | Stage::TypingBurst
                | Stage::TypingMainDelivery | Stage::TypingCallback | Stage::TypingLayoutTheme | Stage::TypingRows | Stage::TypingViewCopy) {
                let mut summary = summary;
                summary["samplesMS"] = json!(samples);
                summary
            } else {
                summary
            };
            stages.insert(stage.name().into(), summary);
        }
        let completed_runs: Vec<_> = completed_runs.iter().map(CompletedRun::json).collect();
        json!({"schema":2,"scope":SCOPE,"sampleLimitPerStage":SAMPLE_LIMIT,"activeIntervals":active,"activeRuns":active_runs,"completedRunLimit":RUN_LIMIT,"completedRuns":completed_runs,"stages":stages})
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn openings_survive_many_scripts_and_unfinished_slow_ones_are_counted() {
        let trace = Trace::default();
        let run = |kind, ago, outcome| trace.finish_run(trace.begin_run(kind, Instant::now() - Duration::from_millis(ago)), outcome);
        run(RunKind::Launcher, 5, RunOutcome::Ready);
        run(RunKind::Launcher, 5, RunOutcome::Cancelled);
        run(RunKind::Launcher, 900, RunOutcome::Cancelled);
        for _ in 0..RUN_LIMIT + 1 { run(RunKind::Script, 5, RunOutcome::OwnerProcessed); }
        trace.query_replaced(Duration::from_millis(3));
        trace.query_replaced(Duration::from_millis(40));
        let rows = trace.check_budgets()["result"].clone();
        assert_eq!((&rows[0]["samples"], &rows[0]["unfinished"], &rows[1]["unfinished"]), (&json!(1), &json!(1), &json!(1)));
        trace.reset();
        let rows = trace.check_budgets()["result"].clone();
        assert_eq!((&rows[0]["samples"], &rows[0]["unfinished"], &rows[1]["unfinished"]), (&json!(0), &json!(0), &json!(0)));
    }
    #[test]
    fn permission_snapshot_short_circuits_and_reset_is_atomic() {
        let trace = Trace::default();
        let input_calls = std::cell::Cell::new(0);
        assert!(!trace.measure_menu_permissions(MenuHealthTrigger::State, || false, || { input_calls.set(1); true }));
        assert_eq!(input_calls.get(), 0);
        assert!(trace.measure_menu_permissions(MenuHealthTrigger::Launch, || true, || true));
        let snapshot = trace.snapshot();
        assert_eq!(snapshot["stages"]["menu.health.accessibility"]["count"], 2);
        assert_eq!(snapshot["stages"]["menu.health.inputMonitoring"]["count"], 1);
        assert_eq!(snapshot["stages"]["menu.health.raycast"]["count"], 0);
        assert!(trace.measure_menu_permissions(MenuHealthTrigger::Activation, || { trace.reset(); true }, || true));
        for stage in ["menu.health", "menu.health.activation", "menu.health.accessibility", "menu.health.inputMonitoring"] {
            assert_eq!(trace.snapshot()["stages"][stage]["count"], 0);
        }
    }
    #[test]
    fn menu_health_preserves_short_circuit_and_counts_only_executed_checks() {
        use std::cell::RefCell;
        let trace = Trace::default();
        for (pass_ax, pass_input, pass_raycast, expected) in [
            (false, true, true, vec!["ax"]),
            (true, false, true, vec!["ax", "input"]),
            (true, true, false, vec!["ax", "input", "raycast"]),
            (true, true, true, vec!["ax", "input", "raycast"]),
        ] {
            let calls = RefCell::new(Vec::new());
            assert_eq!(trace.measure_menu_health(MenuHealthTrigger::Launch,
                || { calls.borrow_mut().push("ax"); pass_ax },
                || { calls.borrow_mut().push("input"); pass_input },
                || { calls.borrow_mut().push("raycast"); pass_raycast },
            ), pass_ax && pass_input && pass_raycast);
            assert_eq!(*calls.borrow(), expected);
        }
        let snapshot = trace.snapshot();
        assert_eq!(snapshot["stages"]["menu.health.launch"]["count"], 4);
        assert_eq!(snapshot["stages"]["menu.health.accessibility"]["count"], 4);
        assert_eq!(snapshot["stages"]["menu.health.inputMonitoring"]["count"], 3);
        assert_eq!(snapshot["stages"]["menu.health.raycast"]["count"], 2);
        trace.reset();
        assert_eq!(trace.snapshot()["stages"]["menu.health.launch"]["count"], 0);
    }
    #[test]
    fn menu_health_reset_during_preflight_discards_the_entire_measurement() {
        let trace = Trace::default();
        assert!(trace.measure_menu_health(MenuHealthTrigger::Activation,
            || { trace.reset(); true }, || true, || true));
        let snapshot = trace.snapshot();
        for stage in ["menu.health", "menu.health.activation", "menu.health.accessibility", "menu.health.inputMonitoring", "menu.health.raycast"] {
            assert_eq!(snapshot["stages"][stage]["count"], 0, "{stage}");
        }
    }
    #[test]
    fn correlated_run_outlives_legacy_span_eviction() {
        let trace = Trace::default();
        let (ready, publish) = trace.begin_open();
        let run = trace.begin_run(RunKind::Launcher, Instant::now());
        let spans: Vec<_> = (0..31).map(|_| trace.begin(Stage::SearchModel)).collect();
        assert!(trace.advance(ready, publish, Stage::OpenMainQueue).is_none());
        trace.finish(publish, true);
        trace.mark_run(run, RunPoint::OpenMainQueue);
        trace.mark_run(run, RunPoint::OpenAppKit);
        trace.finish_run(run, RunOutcome::Ready);
        let snapshot = trace.snapshot();
        assert_eq!(snapshot["completedRuns"][0]["outcome"], "ready");
        assert_eq!(snapshot["stages"]["open.publish"]["count"], 0);
        assert_eq!(snapshot["stages"]["open.publish"]["cancelled"], 1);
        for span in spans { trace.finish(span, true); }
    }
    #[test]
    fn correlated_runs_are_bounded_private_and_reset_does_not_resurrect_old_work() {
        let trace = Trace::default();
        let old = trace.begin_run(RunKind::Script, Instant::now());
        let other = trace.begin_run(RunKind::Launcher, Instant::now());
        trace.mark_run(old, RunPoint::WorkerStart);
        trace.finish_run(other, RunOutcome::Cancelled);
        trace.reset();
        trace.mark_run(old, RunPoint::WorkerResult);
        trace.finish_run(old, RunOutcome::OwnerProcessed);
        assert_eq!(trace.snapshot()["completedRuns"].as_array().unwrap().len(), 0);
        let evicted = trace.begin_run(RunKind::Script, Instant::now());
        let live: Vec<_> = (0..ACTIVE_LIMIT).map(|_| trace.begin_run(RunKind::Script, Instant::now())).collect();
        trace.finish_run(evicted, RunOutcome::OwnerProcessed);
        assert_eq!(trace.snapshot()["completedRuns"].as_array().unwrap().len(), 0);
        for run in live { trace.finish_run(run, RunOutcome::Cancelled); }
        trace.reset();
        for _ in 0..(RUN_LIMIT + 3) {
            let run = trace.begin_run(RunKind::Script, Instant::now());
            trace.mark_run(run, RunPoint::WorkerStart);
            trace.mark_run(run, RunPoint::WorkerResult);
            trace.mark_run(run, RunPoint::OwnerHarvest);
            trace.finish_run(run, RunOutcome::OwnerProcessed);
            trace.finish_run(run, RunOutcome::Ready);
        }
        let snapshot = trace.snapshot();
        let runs = snapshot["completedRuns"].as_array().unwrap();
        assert_eq!(runs.len(), RUN_LIMIT);
        for run in runs {
            assert_eq!(run["kind"], "script");
            assert_eq!(run["outcome"], "ownerProcessed");
            let start = run["pointsMS"]["workerStart"].as_f64().unwrap();
            let end = run["pointsMS"]["workerResult"].as_f64().unwrap();
            assert!(start <= end && end <= run["elapsedMS"].as_f64().unwrap());
            assert!(!run.to_string().contains("path"));
        }
    }
    #[test]
    fn original_retention_field_ownership_cancellation_reset_and_overflow_contract() {
        let trace = Trace::default();
        for _ in 0..350 {
            trace.measure(Stage::SearchModel, || {});
        }
        let value = trace.snapshot();
        assert_eq!(value["stages"]["search.model"]["count"], 350);
        assert_eq!(value["stages"]["search.model"]["retainedSamples"], 256);
        trace.input_changed(1);
        trace.did_reconcile_field(2);
        trace.cancel_input(Some(2));
        assert_eq!(trace.snapshot()["activeIntervals"], 1);
        trace.input_changed(1);
        trace.cancel_input(None);
        assert_eq!(
            trace.snapshot()["stages"]["input.reconcile"]["cancelled"],
            2
        );
        assert_eq!(trace.snapshot()["stages"]["input.reconcile"]["count"], 0);
        let stale = trace.begin(Stage::OpenReady);
        trace.reset();
        let fresh = trace.begin(Stage::OpenReady);
        trace.finish(stale, false);
        assert_eq!(trace.snapshot()["activeIntervals"], 1);
        trace.finish(fresh, false);
        let spans: Vec<_> = (0..100).map(|_| trace.begin(Stage::InputModel)).collect();
        assert_eq!(trace.snapshot()["activeIntervals"], 32);
        for span in spans {
            trace.finish(span, true);
        }
        assert_eq!(trace.snapshot()["stages"]["input.model"]["cancelled"], 100);
        trace.reset();
        assert_eq!(trace.snapshot()["activeIntervals"], 0);
    }
    #[test]
    fn schema_nearest_rank_percentiles_real_completion_and_reset_are_separate_from_analytics() {
        let trace = Trace::default();
        let empty = trace.snapshot();
        assert_eq!(empty["schema"], 2);
        assert_eq!(empty["scope"], SCOPE);
        assert_eq!(empty["stages"].as_object().unwrap().len(), Stage::ALL.len());
        for metric in empty["stages"].as_object().unwrap().values() {
            assert_eq!(metric["count"], 0);
            assert!(metric["p50MS"].is_null());
            assert!(metric["p95MS"].is_null());
            assert!(metric["maxMS"].is_null());
        }
        {
            let mut state = trace.lock();
            for n in 1..=10 {
                // Percentile arithmetic uses fixed metric data; production
                // timestamps always surround the actual OS begin/end calls.
                state.metrics[Stage::HostDraw.index()].finish(f64::from(n), false);
            }
        }
        let result = trace.snapshot();
        let metric = &result["stages"]["host.drawCallback"];
        assert_eq!(metric["p50MS"], 5.);
        assert_eq!(metric["p95MS"], 10.);
        assert_eq!(metric["maxMS"], 10.);
        trace.record(Stage::LauncherFieldFocus, Duration::from_millis(54));
        trace.record(Stage::LauncherFieldFocus, Duration::from_millis(1459));
        assert_eq!(trace.snapshot()["stages"]["launcher.fieldFocus"]["p95MS"], 1459.);
        trace.input_changed(u64::MAX);
        trace.did_reconcile_field(u64::MAX);
        assert_eq!(trace.snapshot()["stages"]["input.reconcile"]["count"], 1);
        let span = trace.begin(Stage::HotkeyHandler);
        trace.finish(span, false);
        trace.finish(span, false);
        assert_eq!(trace.snapshot()["stages"]["hotkey.handler"]["count"], 1);
        assert!(!trace.snapshot().to_string().contains(&u64::MAX.to_string()));
        trace.reset();
        assert!(trace.snapshot()["stages"]["host.drawCallback"]["p50MS"].is_null());
    }
    #[test]
    fn reset_cannot_start_another_phase_of_an_old_open() {
        let trace = Trace::default();
        let ready = trace.begin(Stage::OpenReady);
        let publish = trace.begin(Stage::OpenPublish);
        let queued = trace.advance(ready, publish, Stage::OpenMainQueue).unwrap();
        trace.reset();
        assert!(trace.advance(ready, queued, Stage::OpenAppKit).is_none());
        trace.finish(ready, false);
        let value = trace.snapshot();
        assert_eq!(value["activeIntervals"], 0);
        assert_eq!(value["stages"]["open.ready"]["count"], 0);
        assert_eq!(value["stages"]["open.appKit"]["count"], 0);
    }
    #[test]
    fn first_launcher_open_is_per_process_and_survives_measurement_reset() {
        let trace = Trace::default();
        drop(trace.launcher_open());
        drop(trace.launcher_open());
        let snapshot = trace.snapshot();
        assert_eq!(snapshot["stages"]["launcher.openFirst"]["count"], 1);
        assert_eq!(snapshot["stages"]["launcher.openLater"]["count"], 1);
        trace.reset();
        drop(trace.launcher_open());
        let after = trace.snapshot();
        assert_eq!(after["stages"]["launcher.openFirst"]["count"], 0);
        assert_eq!(after["stages"]["launcher.openLater"]["count"], 1);
    }
    #[test]
    fn focus_attempts_preserve_short_circuits_and_separate_fallback() {
        let trace = Trace::default();
        for initially_focused in [false, true] {
            let run = trace.begin_run(RunKind::Launcher, Instant::now());
            let opening = Some(OpeningRun(run));
            let guard = trace.launcher_open_for(opening);
            if initially_focused {
                assert!(trace.field_focus(opening, || true, || panic!("unnecessary responder request")));
            } else {
                let mut checks = [false].into_iter();
                assert!(!trace.field_focus(opening, || checks.next().unwrap(), || false));
                let mut checks = [false, true].into_iter();
                assert!(trace.field_focus(opening, || checks.next().unwrap(), || true));
                assert!(checks.next().is_none());
            }
            drop(guard);
            trace.finish_run(run, RunOutcome::Ready);
        }
        let snapshot = trace.snapshot();
        let runs = snapshot["completedRuns"].as_array().unwrap();
        let first = runs[0]["opening"]["fieldFocusAttempts"].as_array().unwrap();
        assert_eq!(first.len(), 2);
        assert!(first[0]["checkMS"].is_number() && first[0]["makeFirstResponderMS"].is_number());
        assert!(first[0].get("verifyMS").is_none());
        assert!(first[1]["verifyMS"].is_number());
        let later = runs[1]["opening"]["fieldFocusAttempts"].as_array().unwrap();
        assert_eq!(later.len(), 1);
        assert_eq!(later[0].as_object().unwrap().len(), 1);
        assert!(later[0]["checkMS"].is_number());
    }

    #[test]
    fn opening_edits_stay_bounded_and_reset_cannot_resurrect_them() {
        let trace = Trace::default();
        let now = Instant::now();
        let run = trace.begin_run(RunKind::Launcher, now);
        let opening = OpeningRun(run);
        drop(trace.launcher_open_for(Some(opening)));
        trace.finish_run(run, RunOutcome::Ready);
        let edits: Vec<_> = (0..OPENING_EDIT_LIMIT)
            .map(|_| trace.begin_opening_edit(opening, now, now).unwrap())
            .collect();
        assert!(trace.begin_opening_edit(opening, now, now).is_none());
        let points = || EditFinish {
            worker: None, published: None, callback: None, appkit: None, finished: Instant::now(),
        };
        trace.finish_opening_edit(edits[0], EditOutcome::Cancelled, points());
        trace.finish_opening_edit(edits[0], EditOutcome::Acknowledged, points());
        assert_eq!(trace.snapshot()["completedRuns"][0]["opening"]["edits"][0]["outcome"], "cancelled");

        trace.reset();
        trace.finish_opening_edit(edits[1], EditOutcome::Cancelled, points());
        assert!(trace.begin_opening_edit(opening, now, now).is_none());
        assert_eq!(trace.snapshot()["completedRuns"], json!([]));
    }

    #[test]
    fn launcher_intervals_belong_to_one_opening_and_keep_nested_ordering() {
        let trace = Trace::default();
        let first = trace.begin_run(RunKind::Launcher, Instant::now());
        let opening = Some(OpeningRun(first));
        {
            let _sample = trace.launcher_open_for(opening);
            drop(trace.opening_scope(opening, OpeningPhase::Layout));
            drop(trace.opening_scope(opening, OpeningPhase::Reconcile));
            {
                let _order = trace.opening_scope(opening, OpeningPhase::InitialOrder);
                drop(trace.opening_scope(opening, OpeningPhase::Raise));
            }
            drop(trace.opening_scope(opening, OpeningPhase::Activate));
            let _focus = trace.opening_scope(opening, OpeningPhase::Focus);
            drop(trace.opening_scope(opening, OpeningPhase::FallbackOrder));
        }
        trace.finish_run(first, RunOutcome::Ready);

        let script = trace.begin_run(RunKind::Script, Instant::now());
        drop(trace.opening_scope(Some(OpeningRun(script)), OpeningPhase::Layout));
        trace.finish_run(script, RunOutcome::OwnerProcessed);
        let later = trace.begin_run(RunKind::Launcher, Instant::now());
        let opening = Some(OpeningRun(later));
        drop(trace.launcher_open_for(opening));
        let cancelled = trace.opening_scope(opening, OpeningPhase::Activate);
        trace.finish_run(later, RunOutcome::Cancelled);
        let replacement = trace.begin_run(RunKind::Launcher, Instant::now());
        let opening = Some(OpeningRun(replacement));
        drop(trace.launcher_open_for(opening));
        drop(cancelled);
        drop(trace.opening_scope(opening, OpeningPhase::Focus));
        trace.finish_run(replacement, RunOutcome::Ready);

        let report = trace.snapshot();
        let runs = report["completedRuns"].as_array().unwrap();
        assert_eq!(runs[0]["opening"]["position"], "first");
        let phases = runs[0]["opening"]["intervalsMS"].as_object().unwrap();
        assert_eq!(phases.len(), OpeningPhase::ALL.len());
        let elapsed = runs[0]["elapsedMS"].as_f64().unwrap();
        for times in phases.values() {
            let (start, end) = (times[0].as_f64().unwrap(), times[1].as_f64().unwrap());
            assert!(0. <= start && start <= end && end <= elapsed);
        }
        let start = |phase: &str| phases[phase][0].as_f64().unwrap();
        let end = |phase: &str| phases[phase][1].as_f64().unwrap();
        assert!(start("initialOrder") <= start("raise") && end("raise") <= end("initialOrder"));
        assert!(end("initialOrder") <= start("activate"));
        assert!(start("focus") <= start("fallbackOrder") && end("fallbackOrder") <= end("focus"));
        assert_eq!(report["stages"]["open.keyWindow"]["count"], 2);
        assert!(runs[1].get("opening").is_none());
        let unopened = &runs[2]["opening"];
        assert_eq!(unopened["position"], "later");
        assert_eq!(unopened["intervalsMS"], json!({}));
        assert_eq!(unopened["layoutIntervalsMS"], json!({}));
        assert_eq!(unopened["edits"], json!([]));
        assert_eq!(unopened["editLimit"], OPENING_EDIT_LIMIT);
        assert!(unopened["id"].is_u64());
        assert_eq!(runs[3]["opening"]["position"], "later");
        assert!(runs[3]["opening"]["intervalsMS"].get("activate").is_none());

        let stale = trace.begin_run(RunKind::Launcher, Instant::now());
        drop(trace.launcher_open_for(Some(OpeningRun(stale))));
        let previous = trace.opening_scope(Some(OpeningRun(stale)), OpeningPhase::Layout);
        trace.reset();
        drop(previous);
        trace.finish_run(stale, RunOutcome::Ready);
        assert_eq!(trace.snapshot()["completedRuns"], json!([]));
    }
}
