//! Which main-thread background services stopped after an error. A failing
//! service ends alone: the launcher keeps running, says so and can restart it.
use serde::Serialize;
use std::{
    panic::{catch_unwind, AssertUnwindSafe},
    sync::{Arc, Mutex, MutexGuard},
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Service {
    ClipboardCapture,
    AutoQuit,
}
impl Service {
    pub fn title(self) -> &'static str {
        match self {
            Self::ClipboardCapture => "Clipboard Capture",
            Self::AutoQuit => "Auto Quit",
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Failure {
    pub service: Service,
    pub error: String,
    pub at: String,
    /// Ruycast starts it again by itself at this moment; after that, the user.
    #[serde(skip)]
    pub retry: Option<Instant>,
}
/// Two attempts, then it is no passing problem. A failure long after the last
/// one counts as a first again.
const RETRIES: [Duration; 2] = [Duration::from_secs(10), Duration::from_secs(60)];
const FORGET: Duration = Duration::from_secs(600);
type Wake = Arc<dyn Fn() + Send + Sync>;
#[derive(Default)]
struct State {
    failures: Vec<Failure>,
    restart: Vec<Service>,
    tried: Vec<(Service, Instant)>,
    wake: Option<Wake>,
    auto_quit: Option<u64>,
    #[cfg(any(test, feature = "test-tools"))]
    auto_quit_changed: Option<Instant>,
    #[cfg(any(test, feature = "test-tools"))]
    fail_next: Option<Service>,
}
/// Shared by the main thread, which runs the services, and the runtime, which
/// reports them.
#[derive(Clone, Default)]
pub struct Board(Arc<Mutex<State>>);
impl Board {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(|p| p.into_inner())
    }
    pub fn attach_wake(&self, wake: Wake) {
        self.lock().wake = Some(wake);
    }
    /// The configuration revision while Auto Quit is on for at least one app.
    /// Any change wakes the main thread, so Auto Quit needs no timer when off.
    pub fn want_auto_quit(&self, revision: Option<u64>) {
        let wake = {
            let mut state = self.lock();
            if state.auto_quit == revision {
                return;
            }
            state.auto_quit = revision;
            #[cfg(any(test, feature = "test-tools"))]
            {
                state.auto_quit_changed = Some(Instant::now());
            }
            state.wake.clone()
        };
        if let Some(wake) = wake {
            wake();
        }
    }
    pub fn auto_quit_wanted(&self) -> Option<u64> {
        self.lock().auto_quit
    }
    /// Runs one step of a service that is not stopped. Returns true when this
    /// step failed; the caller then retires the service.
    pub fn failed_step(&self, service: Service, step: impl FnOnce() -> Result<(), String>) -> bool {
        {
            let state = self.lock();
            if state.failures.iter().any(|f| f.service == service) {
                return false;
            }
        }
        #[cfg(any(test, feature = "test-tools"))]
        let injected = {
            let mut state = self.lock();
            (state.fail_next == Some(service)).then(|| state.fail_next.take()).is_some()
        };
        #[cfg(not(any(test, feature = "test-tools")))]
        let injected = false;
        let result = if injected {
            Err("Owned service failure.".into())
        } else {
            catch_unwind(AssertUnwindSafe(step)).unwrap_or_else(|_| Err("Internal error.".into()))
        };
        let Err(error) = result else {
            return false;
        };
        let mut state = self.lock();
        let now = Instant::now();
        state.tried.retain(|(_, at)| now.duration_since(*at) < FORGET);
        let tried = state.tried.iter().filter(|(s, _)| *s == service).count();
        state.tried.push((service, now));
        state.failures.push(Failure {
            service,
            error,
            at: crate::clipboard_history::now(),
            retry: RETRIES.get(tried).map(|delay| now + *delay),
        });
        true
    }
    pub fn failures(&self) -> Vec<Failure> {
        self.lock().failures.clone()
    }
    /// Asks the main thread to start every stopped service again.
    pub fn restart(&self) -> Vec<Service> {
        let (stopped, wake) = {
            let mut state = self.lock();
            let stopped: Vec<_> = state.failures.iter().map(|f| f.service).collect();
            state.restart = stopped.clone();
            state.tried.clear();
            (stopped, state.wake.clone())
        };
        if let Some(wake) = wake {
            wake();
        }
        stopped
    }
    /// When `retry_due` has something to do.
    pub fn next_retry(&self) -> Option<Instant> {
        self.lock().failures.iter().filter_map(|f| f.retry).min()
    }
    /// The runtime calls this on every pass; no extra timer is needed.
    pub fn retry_due(&self, now: Instant) {
        let wake = {
            let mut state = self.lock();
            let due: Vec<_> = state
                .failures
                .iter_mut()
                .filter(|f| f.retry.is_some_and(|at| at <= now))
                .map(|f| {
                    // Not "given up" while the main thread still has to act.
                    f.retry = Some(now + FORGET);
                    f.service
                })
                .collect();
            if due.is_empty() {
                return;
            }
            state.restart.extend(due);
            state.wake.clone()
        };
        if let Some(wake) = wake {
            wake();
        }
    }
    pub fn take_restart(&self) -> Vec<Service> {
        let mut state = self.lock();
        let restart = std::mem::take(&mut state.restart);
        state.failures.retain(|f| !restart.contains(&f.service));
        restart
    }
    /// How long ago Auto Quit heard of its current settings.
    #[cfg(any(test, feature = "test-tools"))]
    pub fn auto_quit_age(&self) -> Option<Duration> {
        self.lock().auto_quit_changed.map(|at| at.elapsed())
    }
    #[cfg(any(test, feature = "test-tools"))]
    pub fn fail_next(&self, service: Service) {
        let wake = {
            let mut state = self.lock();
            state.fail_next = Some(service);
            state.wake.clone()
        };
        if let Some(wake) = wake {
            wake();
        }
    }
}
/// The launcher shows this while a service is off, menu bar icon or not.
pub fn message(failures: &[Failure]) -> Option<String> {
    let title = titles(failures);
    if failures.is_empty() {
        None
    } else if failures.iter().any(|f| f.retry.is_some()) {
        Some(format!("{title} stopped after an error and starts again shortly."))
    } else {
        Some(format!("{title} stopped after an error. Run ruycast services restart."))
    }
}
pub fn titles(failures: &[Failure]) -> String {
    failures.iter().map(|f| f.service.title()).collect::<Vec<_>>().join(" and ")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn an_error_or_panic_stops_only_its_own_service_until_a_restart() {
        let board = Board::default();
        assert!(!board.failed_step(Service::AutoQuit, || Ok(())));
        assert!(board.failed_step(Service::AutoQuit, || Err("timer".into())));
        assert!(!board.failed_step(Service::AutoQuit, || panic!("a stopped service must not run")));
        assert!(!board.failed_step(Service::ClipboardCapture, || Ok(())));
        assert!(board.failed_step(Service::ClipboardCapture, || panic!("private text")));
        let failures = board.failures();
        assert_eq!(failures.len(), 2);
        assert!(!failures.iter().any(|f| f.error.contains("private text")));
        assert!(board.take_restart().is_empty());
        assert_eq!(board.restart(), [Service::AutoQuit, Service::ClipboardCapture]);
        assert_eq!(board.take_restart(), [Service::AutoQuit, Service::ClipboardCapture]);
        assert!(board.failures().is_empty() && board.take_restart().is_empty());
        assert!(!board.failed_step(Service::AutoQuit, || Ok(())));
    }
    #[test]
    fn auto_quit_wakes_the_main_thread_only_when_its_settings_change() {
        let board = Board::default();
        let wakes = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let count = wakes.clone();
        board.attach_wake(Arc::new(move || {
            count.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }));
        for (revision, expected) in [(None, 0), (Some(4), 1), (Some(4), 1), (Some(5), 2), (None, 3)] {
            board.want_auto_quit(revision);
            assert_eq!((board.auto_quit_wanted(), wakes.load(std::sync::atomic::Ordering::Relaxed)), (revision, expected));
        }
    }
    #[test]
    fn a_stopped_service_is_retried_twice_and_then_left_to_the_user() {
        let board = Board::default();
        let late = Instant::now() + Duration::from_secs(120);
        for _ in RETRIES {
            assert!(board.failed_step(Service::AutoQuit, || Err("timer".into())));
            assert!(message(&board.failures()).unwrap().contains("shortly"));
            board.retry_due(Instant::now());
            assert!(board.take_restart().is_empty(), "not before its time");
            assert!(board.next_retry().is_some_and(|at| at > Instant::now() && at < late));
            board.retry_due(late);
            assert_eq!(board.take_restart(), [Service::AutoQuit]);
        }
        assert!(board.failed_step(Service::AutoQuit, || Err("timer".into())));
        board.retry_due(late);
        assert!(board.take_restart().is_empty());
        assert!(message(&board.failures()).unwrap().contains("services restart"));
        board.restart();
        board.take_restart();
        assert!(message(&board.failures()).is_none());
    }
}
