//! Once a week a short notice when commands failed. It has no timer: the
//! regular pass of the runtime sees that it is time. The notice waits for a
//! quiet moment just after somebody used Ruycast, so that it is seen and does
//! not come in between.
use super::*;
use crate::connected::NoticeAction;
use rustcast_core::weekly_errors::{message, Clock, Schedule, DAYS, FILE};

/// After the start of the app, which is often that of the Mac.
const START: Duration = Duration::from_secs(300);
/// Since somebody used Ruycast: long enough to be done, short enough to be there.
const QUIET: Duration = Duration::from_secs(3);
const NEAR: Duration = Duration::from_secs(120);
/// After a file that could not be written.
const RETRY: Duration = Duration::from_secs(3600);

/// The summary, when it was time to look.
type Done = Result<Option<Value>, String>;

pub(super) struct Weekly {
    /// None where nobody would see a notice, and in a test host that did not ask.
    schedule: Option<Schedule>,
    file: std::path::PathBuf,
    boot: String,
    started: Instant,
    start: Duration,
    quiet: Duration,
    retry: Duration,
    used: Option<Instant>,
    /// A worker that saves this schedule, which counts once it did.
    job: Option<(Schedule, mpsc::Receiver<Done>)>,
    /// Failures that somebody still has to hear about.
    found: Option<Value>,
    /// The notice about them, with or without error text, until it was on screen.
    offered: Option<(u64, bool)>,
    /// Why the schedule is not saved, and when to try again.
    pub error: Option<String>,
    again: Option<Instant>,
}
impl Weekly {
    pub fn new(root: &std::path::Path, shown: bool, fixture: bool) -> Self {
        let asked = if cfg!(feature = "test-tools") { std::env::var("RUYCAST_NATIVE_TEST_WEEKLY_START_MS").ok().and_then(|ms| ms.parse().ok()).map(Duration::from_millis) } else { None };
        let file = root.join(FILE);
        let boot = crate::crash_record::boot_session();
        let schedule = (shown && (!fixture || asked.is_some())).then(|| {
            let saved = if file.symlink_metadata().is_err() { None } else { Some(crate::ranking::read_bytes(&file).unwrap_or_default()) };
            Schedule::read(saved.as_deref(), &clock(&boot))
        });
        let (start, quiet, retry) = asked.filter(|_| fixture).map_or((START, QUIET, RETRY), |start| (start, Duration::from_millis(200), Duration::from_millis(500)));
        Self { schedule, file, boot, started: Instant::now(), start, quiet, retry, used: None, job: None, found: None, offered: None, error: None, again: None }
    }
}
/// `CLOCK_MONOTONIC_RAW` also counts while the Mac sleeps; `Instant` does not.
fn clock(boot: &str) -> Clock {
    let mut up = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    let known = unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC_RAW, &mut up) } == 0;
    Clock { wall: crate::activity::now() as i64, up: up.tv_sec, boot: if known { boot.into() } else { String::new() } }
}
/// Nobody is in Ruycast now, and no other notice has its time.
fn calm(state: &SharedState, palette: &WindowRuntime, management: &WindowRuntime, ui: &Connection) -> bool {
    let weekly = &state.weekly;
    let free = |ui: &Connection| !ui.palette_visible() && ui.notice_until().is_none();
    weekly.started.elapsed() >= weekly.start
        && weekly.used.is_some_and(|used| (weekly.quiet..NEAR).contains(&used.elapsed()))
        && !palette.session.visible && !management.session.visible
        && !state.working() && !state.welcome.unfinished() && !state.outside.asks()
        && free(ui) && ui.peer().is_none_or(|peer| free(&peer))
        && palette.passive_notice.as_ref().is_none_or(|notice| notice.serial == ui.notice_shown() || !notice.live(ui))
        && !state.utility.locked()
}
/// Whether this pass belongs to somebody who uses Ruycast. What is copied or
/// typed in another app does not count, though Ruycast sees it.
pub(super) fn uses(event: &HostEvent, palette: &WindowRuntime, management: &WindowRuntime) -> bool {
    palette.session.visible || management.session.visible || matches!(event, HostEvent::Hotkey(_))
}
/// On a worker, as it waits for the disk. Saves first and then looks: a crash
/// may cost a notice, but never gives two.
fn save(file: &std::path::Path, schedule: &Schedule) -> Result<(), String> {
    saved(crate::private_storage::write_outcome(file, &schedule.bytes(), true))
}
/// The new file is there, also when macOS could not say that it survives a
/// loss of power.
fn saved(outcome: Result<crate::private_storage::WriteOutcome, String>) -> Result<(), String> {
    outcome.map(|_| ()).map_err(|error| format!("The weekly notice cannot save when it comes next: {error}"))
}
impl Weekly {
    fn start(&mut self, schedule: Schedule, look: Option<std::path::PathBuf>, events: mpsc::SyncSender<HostEvent>) {
        let (send, receive) = mpsc::sync_channel(1);
        let (file, next) = (self.file.clone(), schedule.clone());
        let work = move || {
            let result = save(&file, &next).map(|()| look.and_then(|root| crate::activity::Activity::open(&root).ok()).map(|activity| activity.own_failures(DAYS)));
            let _ = send.send(result);
            let _ = events.try_send(HostEvent::UiWake);
        };
        match std::thread::Builder::new().name("ruycast-weekly-errors".into()).spawn(work) {
            Ok(_) => self.job = Some((schedule, receive)),
            Err(error) => self.failed(error.to_string()),
        }
    }
    fn failed(&mut self, error: String) {
        (self.error, self.again) = (Some(error), Some(Instant::now() + self.retry));
    }
    /// Takes what the worker did. True while it is busy.
    fn busy(&mut self) -> bool {
        let Some((next, receive)) = &self.job else { return false };
        let result = match receive.try_recv() {
            Err(mpsc::TryRecvError::Empty) => return true,
            Err(mpsc::TryRecvError::Disconnected) => Err("The weekly notice stopped while it was saved.".into()),
            Ok(result) => result,
        };
        let next = next.clone();
        self.job = None;
        match result {
            Ok(found) => {
                let mut next = next;
                next.saved();
                (self.schedule, self.error, self.again) = (Some(next), None, None);
                self.found = found.or(self.found.take());
            }
            // The next look stays when it was, so no week is lost.
            Err(error) => self.failed(error),
        }
        false
    }
    /// Takes back a notice that did not come on screen yet.
    fn withdraw(&mut self, palette: &mut WindowRuntime) {
        if let Some((serial, _)) = self.offered.take() {
            palette.passive_notice.take_if(|notice| notice.serial == serial);
        }
    }
}
/// Every pass of the runtime, before the view is published. `used` says that
/// this pass belongs to somebody who uses Ruycast.
pub(super) fn tick(state: &mut SharedState, palette: &mut WindowRuntime, management: &WindowRuntime, ui: Option<&Arc<Connection>>, used: bool) {
    let Some(ui) = ui else { return };
    let config = state.configuration.current();
    let (on, error_text) = (config.weekly_errors != Some(false), config.weekly_error_text == Some(true));
    let weekly = &mut state.weekly;
    if weekly.schedule.is_none() { return }
    // Also while somebody already uses Ruycast again.
    if weekly.offered.is_some_and(|(serial, _)| serial == ui.notice_shown()) {
        (weekly.found, weekly.offered) = (None, None);
    }
    if weekly.offered.is_some_and(|(serial, _)| serial == ui.notice_held()) {
        // The next time that somebody used Ruycast is soon enough.
        weekly.withdraw(palette);
        weekly.used = None;
    }
    // Also one that another notice or an opened launcher took the place of.
    let waits = |serial| palette.passive_notice.as_ref().is_some_and(|notice| notice.serial == serial && notice.live(ui));
    if !on || weekly.offered.is_some_and(|(serial, text)| text != error_text || !waits(serial)) {
        weekly.withdraw(palette);
    }
    let busy = weekly.busy();
    if used {
        weekly.used = Some(Instant::now());
    }
    let now = clock(&weekly.boot);
    let unsaved = weekly.schedule.as_mut().is_some_and(|schedule| schedule.follow(&now));
    if !on {
        (weekly.found, weekly.error) = (None, None);
        return;
    }
    if busy || used {
        return;
    }
    if weekly.found.is_some() {
        if weekly.offered.is_none() && calm(state, palette, management, ui) {
            let text = state.weekly.found.as_ref().and_then(|found| {
                let known = if found["failures"].as_i64().unwrap_or(0) > 0 { known_commands(state).0 } else { vec![] };
                message(found, |id| known.iter().find(|command| command.id == id).map(|command| command.title.clone()), error_text)
            });
            match text {
                Some(text) => state.weekly.offered = Some((palette.offer(text, Some(NoticeAction::Errors), ui), error_text)),
                None => state.weekly.found = None,
            }
        }
        return;
    }
    if weekly.again.is_some_and(|again| again > Instant::now()) {
        return;
    }
    let events = state.events.clone();
    if weekly.schedule.as_ref().is_some_and(|schedule| schedule.due(&now)) {
        if calm(state, palette, management, ui) {
            let root = state.configuration.paths.root.clone();
            state.weekly.start(Schedule::looked(&now), Some(root), events);
        }
    } else if unsaved {
        let schedule = weekly.schedule.clone().unwrap_or_default();
        weekly.start(schedule, None, events);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::connected::View;
    struct Host {
        state: SharedState,
        palette: WindowRuntime,
        management: WindowRuntime,
        ui: Arc<Connection>,
        peer: Arc<Connection>,
        // Last, so that the profile goes after what uses it.
        _temp: Box<dyn std::any::Any>,
    }
    impl Host {
        /// Somebody just used Ruycast, a command failed, and it is time to say so.
        fn new() -> Self {
            let (temp, mut state, mut management, peer, _) = super::super::inline_tests::setup();
            management.session.visible = false;
            let palette = WindowRuntime::new(crate::session::Session::new(vec![]), Default::default(), &state);
            let (send, _) = mpsc::sync_channel(1);
            let ui = Connection::new(send, true);
            Connection::link_windows(&ui, &peer);
            let failure = json!({"ok":false,"error":"No such file"});
            let paths = state.configuration.paths.clone();
            state.activity.record_response("trace", "app.finder", "launcher", 1., &failure, (&[], &paths.home));
            let mut host = Self { state, palette, management, ui, peer, _temp: Box::new(temp) };
            host.restart();
            host
        }
        fn restart(&mut self) {
            let weekly = Weekly::new(&self.state.configuration.paths.root, true, false);
            self.state.weekly = Weekly { start: Duration::ZERO, quiet: Duration::ZERO, retry: Duration::ZERO, used: Some(Instant::now()), ..weekly };
        }
        fn calm(&self) -> bool {
            calm(&self.state, &self.palette, &self.management, &self.ui)
        }
        fn pass(&mut self, event: &HostEvent) {
            let used = uses(event, &self.palette, &self.management);
            tick(&mut self.state, &mut self.palette, &self.management, Some(&self.ui), used);
        }
        /// Passes until the worker is done.
        fn turn(&mut self) {
            self.pass(&HostEvent::UiWake);
            let end = Instant::now() + Duration::from_secs(60);
            while self.state.weekly.job.is_some() {
                assert!(Instant::now() < end, "the worker does not end");
                std::thread::sleep(Duration::from_millis(2));
                self.pass(&HostEvent::UiWake);
            }
        }
        fn text(&self) -> Option<&str> {
            self.palette.passive_notice.as_ref().map(|notice| notice.text.as_str())
        }
        fn shown(&self) {
            let notice = self.palette.passive_notice.as_ref().unwrap();
            self.ui.note_notice_shown(notice.serial, Duration::ZERO);
        }
        fn set(&mut self, change: impl Fn(&mut Value)) {
            let store = &mut self.state.configuration;
            let mut value: Value = serde_json::from_slice(&std::fs::read(&store.file).unwrap()).unwrap();
            change(&mut value);
            std::fs::write(&store.file, value.to_string()).unwrap();
            store.reload().unwrap();
        }
        fn file(&self) -> std::path::PathBuf {
            self.state.configuration.paths.root.join(FILE)
        }
    }
    const TEXT: &str = "“Finder” failed once this week.";
    #[test]
    fn everything_that_somebody_is_busy_with_keeps_it_back() {
        assert!(Host::new().calm());
        type Busy = fn(&mut Host);
        let busy: [(&str, Busy); 14] = [
            ("start of the app", |h| h.state.weekly.start = START),
            ("used a moment ago", |h| h.state.weekly.quiet = NEAR),
            ("used long ago", |h| h.state.weekly.used = Instant::now().checked_sub(NEAR)),
            ("not used", |h| h.state.weekly.used = None),
            ("launcher opens", |h| h.palette.session.visible = true),
            ("Settings opens", |h| h.management.session.visible = true),
            ("work", |h| h.state.config_dirty = true),
            ("welcome guide", |h| {
                let paths = &h.state.configuration.paths;
                let fresh = ProfilePaths::new(paths.root.join("fresh"), paths.root.join("fresh"), None);
                h.state.welcome = welcome::Welcome::new(&fresh, true, false);
            }),
            ("open question", |h| outside::ask_something(&mut h.state)),
            ("launcher on screen", |h| h.ui.publish(View { visible: true, ..Default::default() })),
            ("Settings on screen", |h| h.peer.publish(View { visible: true, ..Default::default() })),
            ("another notice on screen", |h| h.ui.note_notice_shown(1, Duration::from_secs(9))),
            ("a notice of Settings on screen", |h| h.peer.note_notice_shown(1, Duration::from_secs(9))),
            ("screen locked", |h| std::fs::write(h.state.configuration.paths.root.join("test-screen-locked"), "").unwrap()),
        ];
        for (name, begin) in busy {
            let mut host = Host::new();
            begin(&mut host);
            assert!(!host.calm(), "{name}");
        }
    }
    #[test]
    fn an_undo_that_waits_or_is_on_screen_is_not_replaced() {
        let mut host = Host::new();
        let ui = host.ui.clone();
        let undo = host.palette.offer("Moved to the Trash.".into(), Some(NoticeAction::Undo(1)), &ui);
        host.turn();
        assert!(!host.file().exists(), "it does not even look");
        ui.note_notice_shown(undo, Duration::from_secs(3600));
        host.turn();
        assert_eq!((host.text(), host.file().exists()), (Some("Moved to the Trash."), false));
        let undo = host.palette.offer("Moved to the Trash.".into(), Some(NoticeAction::Undo(1)), &ui);
        ui.note_notice_shown(undo, Duration::ZERO);
        host.turn();
        assert_eq!(host.text(), Some(TEXT));
        // One that comes in between has its place too, and then this one again.
        let undo = host.palette.offer("Moved to the Trash.".into(), Some(NoticeAction::Undo(2)), &ui);
        host.turn();
        assert_eq!(host.text(), Some("Moved to the Trash."));
        ui.note_notice_shown(undo, Duration::ZERO);
        host.turn();
        assert_eq!(host.text(), Some(TEXT));
    }
    #[test]
    fn a_copy_or_a_snippet_in_another_app_is_no_use_of_ruycast() {
        let mut host = Host::new();
        host.state.weekly.used = None;
        let port = crate::clipboard_history::CapturePort::default();
        let capture = crate::clipboard_history::Capture {
            payload: crate::clipboard_history::Payload::Text("copied".into()), source: "another.app".into(),
            at: crate::clipboard_history::now(), taken: Instant::now(), _lease: port.acquire().unwrap(),
        };
        for event in [HostEvent::ClipboardCapture(capture), HostEvent::SnippetExpanded("own".into()), HostEvent::ConfigurationChanged] {
            host.pass(&event);
            host.turn();
            assert!(host.state.weekly.used.is_none() && !host.file().exists());
        }
        host.palette.session.visible = true;
        host.pass(&HostEvent::UiWake);
        host.palette.session.visible = false;
        host.turn();
        assert_eq!(host.text(), Some(TEXT));
    }
    #[test]
    fn a_week_with_only_interrupted_actions_is_a_good_one() {
        for (code, said) in [("interrupted", false), ("action-failed", true)] {
            let mut host = Host::new();
            host.state.activity.clear();
            let home = host.state.configuration.paths.home.clone();
            host.state.activity.record_response("trace", "app.finder", "launcher", 1., &json!({"ok":false,"code":code,"error":"Stopped"}), (&[], &home));
            host.turn();
            assert_eq!(host.text().is_some(), said, "{code}");
            assert!(host.file().exists());
        }
    }
    #[test]
    fn a_run_whose_time_was_up_is_a_failure_and_one_that_was_stopped_is_not() {
        for text in ["Request expired or was cancelled.", "Utilities request expired or was cancelled.", "Script cancelled; execution may have already occurred."] {
            for late in [false, true] {
                let mut host = Host::new();
                host.state.activity.clear();
                let command = host.state.configuration.current().commands.iter().find(|command| command.id == "app.finder").unwrap().clone();
                let mut run = super::super::inline_tests::private_finished(&host.state, &host.palette, &host.ui, &command, json!({}), None);
                (run.result, run.late) = (Err(text.into()), late);
                finish_executions(&mut host.state, &mut host.palette, &mut host.management, vec![run]);
                host.palette.passive_notice = None;
                host.turn();
                assert_eq!(host.text(), late.then_some(TEXT), "{text}");
                assert_eq!(host.state.activity.summary(DAYS)["failures"], 1, "the dashboard has both");
            }
        }
    }
    #[test]
    fn a_notice_that_was_shown_is_over_even_when_somebody_goes_on() {
        let mut host = Host::new();
        host.turn();
        host.shown();
        host.palette.session.visible = true;
        host.pass(&HostEvent::UiWake);
        assert!(host.state.weekly.found.is_none() && host.state.weekly.offered.is_none());
        host.palette.session.visible = false;
        host.palette.passive_notice = None;
        host.turn();
        assert_eq!(host.text(), None);
    }
    #[test]
    fn one_that_waits_follows_the_settings() {
        let mut host = Host::new();
        host.turn();
        assert_eq!(host.text(), Some(TEXT));
        host.set(|value| value["weeklyErrorText"] = json!(true));
        host.turn();
        assert_eq!(host.text(), Some("“Finder” failed once this week. Last error: No such file"));
        host.set(|value| value["weeklyErrorText"] = json!(false));
        host.turn();
        assert_eq!(host.text(), Some(TEXT));
        host.set(|value| value["weeklyErrors"] = json!(false));
        host.turn();
        assert_eq!(host.text(), None);
        host.set(|value| value["weeklyErrors"] = json!(true));
        host.turn();
        assert_eq!(host.text(), None, "that week is over");
    }
    #[test]
    fn behind_a_full_screen_app_it_waits_for_the_next_use() {
        let mut host = Host::new();
        host.turn();
        let held = host.palette.passive_notice.as_ref().unwrap().serial;
        host.ui.hold_notice(held);
        host.turn();
        assert_eq!(host.text(), None);
        host.state.weekly.used = Some(Instant::now());
        host.turn();
        assert_eq!(host.text(), Some(TEXT));
        assert_ne!(host.palette.passive_notice.as_ref().unwrap().serial, held);
    }
    #[test]
    fn a_schedule_that_cannot_be_saved_costs_no_week_and_is_reported() {
        let mut host = Host::new();
        // Nothing can take the place of a directory that is not empty.
        std::fs::create_dir(host.file()).unwrap();
        std::fs::write(host.file().join("own"), "").unwrap();
        host.state.weekly.retry = Duration::from_secs(60);
        host.turn();
        assert_eq!(host.text(), None, "none rather than two");
        assert!(host.state.weekly.error.as_ref().is_some_and(|error| error.starts_with("The weekly notice cannot save")));
        assert!(host.state.healthy(true, None), "the rest of Ruycast works");
        std::fs::remove_dir_all(host.file()).unwrap();
        host.pass(&HostEvent::UiWake);
        assert!(host.state.weekly.job.is_none(), "not on every pass");
        host.state.weekly.again = Some(Instant::now());
        host.turn();
        assert_eq!((host.text(), &host.state.weekly.error), (Some(TEXT), &None));
    }
    #[test]
    fn a_schedule_that_is_there_counts_as_saved() {
        use crate::private_storage::{Publication, WriteOutcome};
        let identity = Publication { device: 1, inode: 1 };
        assert!(saved(Ok(WriteOutcome::Published { identity, error: "fsync".into() })).is_ok());
        assert!(saved(Ok(WriteOutcome::Durable(identity))).is_ok());
        assert!(saved(Err("full".into())).is_err());
    }
    #[test]
    fn a_damaged_schedule_is_replaced_at_once_and_a_restart_does_not_begin_again() {
        let mut host = Host::new();
        std::fs::write(host.file(), r#"{"schema":9}"#).unwrap();
        host.restart();
        host.state.weekly.used = None;
        host.turn();
        let saved = std::fs::read(host.file()).unwrap();
        assert!(saved.starts_with(br#"{"schema":1,"#));
        host.restart();
        host.turn();
        assert_eq!((std::fs::read(host.file()).unwrap(), host.text()), (saved, None));
    }
}
