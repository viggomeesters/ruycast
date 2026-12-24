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
    /// The runtime calls this on its regular pass; no extra timer is needed.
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
    fn a_stopped_service_is_retried_twice_and_then_left_to_the_user() {
        let board = Board::default();
        let late = Instant::now() + Duration::from_secs(120);
        for _ in RETRIES {
            assert!(board.failed_step(Service::AutoQuit, || Err("timer".into())));
            assert!(message(&board.failures()).unwrap().contains("shortly"));
            board.retry_due(Instant::now());
            assert!(board.take_restart().is_empty(), "not before its time");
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
