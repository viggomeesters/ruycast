//! Main-owned Auto Quit monitor. Hidden test hosts never attach real observers,
//! query user applications or send termination requests.
use objc2::{rc::Retained, runtime::ProtocolObject, MainThreadMarker};
use objc2_app_kit::{
    NSRunningApplication, NSWorkspace, NSWorkspaceApplicationKey,
    NSWorkspaceDidActivateApplicationNotification, NSWorkspaceDidLaunchApplicationNotification,
    NSWorkspaceDidWakeNotification,
    NSWorkspaceSessionDidBecomeActiveNotification, NSWorkspaceSessionDidResignActiveNotification,
    NSWorkspaceWillSleepNotification,
};
use objc2_foundation::{NSNotification, NSNotificationCenter, NSObjectProtocol, NSOperationQueue};
use ruycast_native::{
    auto_quit::{
        native::Native,
        runtime::{Adapter, Runtime},
    },
    background::Board,
    profile::ProfilePaths,
};
use std::{
    cell::{Cell, RefCell},
    collections::HashSet,
    ptr::NonNull,
    rc::Rc,
    sync::Arc,
};
type Wake = Arc<dyn Fn() + Send + Sync>;
thread_local! {
    /// Main-thread Auto Quit countdowns: lowercased bundle → whole minutes
    /// left, or `REQUESTED_ONCE + n - 1` once Ruycast asked it n times.
    static COUNTDOWN: RefCell<std::collections::HashMap<String, u64>> = RefCell::default();
    static COUNTDOWN_CHANGED: Cell<bool> = const { Cell::new(false) };
}
/// Countdown values from here up mean "asked to quit", once and more.
const REQUESTED_ONCE: u64 = 1 << 32;
/// Row label for an application that Auto Quit is counting down.
pub fn countdown(application: &str) -> Option<String> {
    COUNTDOWN.with(|c| {
        c.borrow()
            .get(&application.to_ascii_lowercase())
            .map(|&minutes| match minutes {
                REQUESTED_ONCE => "Quit requested".to_string(),
                minutes if minutes > REQUESTED_ONCE => {
                    format!("Quit requested {}×", minutes - REQUESTED_ONCE + 1)
                }
                minutes => format!("Quits in {minutes} min"),
            })
    })
}
/// True once after the shown countdowns changed.
pub fn take_countdown_changed() -> bool {
    COUNTDOWN_CHANGED.with(|c| c.replace(false))
}
fn publish_countdown(next: std::collections::HashMap<String, u64>) {
    COUNTDOWN.with(|c| {
        if *c.borrow() != next {
            *c.borrow_mut() = next;
            COUNTDOWN_CHANGED.with(|changed| changed.set(true));
        }
    });
}
struct State {
    closed: Cell<bool>,
    paused: Cell<u8>,
    epoch: Cell<u64>,
    expected: Cell<u64>,
    due: Cell<bool>,
    reset: Cell<bool>,
    applications: RefCell<HashSet<String>>,
    wake: RefCell<Option<Wake>>,
}
impl State {
    fn notify(&self) {
        if let Some(epoch) = self.epoch.get().checked_add(1) {
            self.epoch.set(epoch);
        } else {
            self.closed.set(true);
        }
        self.look();
    }
    fn look(&self) {
        self.due.set(true);
        if let Some(wake) = self.wake.borrow().as_ref() {
            wake();
        }
    }
}
const LAUNCHED: u8 = 4;
/// Seconds between looks while an app counts down.
const COUNTING: f64 = 2.;
/// Nothing counts down. Starting, switching apps and changed settings are
/// reported; this only finds an app that started without a report.
const WAITING: f64 = 30.;
pub struct Monitor {
    main: MainThreadMarker,
    board: Board,
    wanted: Option<u64>,
    state: Rc<State>,
    runtime: Runtime,
    native: Native,
    center: Retained<NSNotificationCenter>,
    observers: Vec<Retained<ProtocolObject<dyn NSObjectProtocol>>>,
    timer: Option<crate::main_loop::Timer>,
}
impl Monitor {
    pub fn new(main: MainThreadMarker, paths: ProfilePaths, board: Board) -> Self {
        let state = Rc::new(State {
            closed: Cell::new(false),
            paused: Cell::new(0),
            epoch: Cell::new(0),
            expected: Cell::new(0),
            due: Cell::new(false),
            reset: Cell::new(false),
            applications: RefCell::new(HashSet::new()),
            wake: RefCell::new(None),
        });
        let weak = Rc::downgrade(&state);
        let native = Native::new(
            main,
            paths,
            Rc::new(move || {
                weak.upgrade().is_some_and(|s| {
                    !s.closed.get() && s.paused.get() == 0 && s.epoch.get() == s.expected.get()
                })
            }),
        );
        let center = NSWorkspace::sharedWorkspace().notificationCenter();
        let mut observers = vec![];
        let events = unsafe {
            [
                (NSWorkspaceWillSleepNotification, 1, true),
                (NSWorkspaceDidWakeNotification, 1, false),
                (NSWorkspaceSessionDidResignActiveNotification, 2, true),
                (NSWorkspaceSessionDidBecomeActiveNotification, 2, false),
                (NSWorkspaceDidActivateApplicationNotification, 0, false),
                (NSWorkspaceDidLaunchApplicationNotification, LAUNCHED, false),
            ]
        };
        for (name, reason, paused) in events {
            let weak = Rc::downgrade(&state);
            let block = block2::RcBlock::new(move |notification: NonNull<NSNotification>| {
                let Some(state) = weak.upgrade() else {
                    return;
                };
                if state.closed.get() {
                    return;
                }
                if reason == LAUNCHED {
                    // Look soon, and leave the countdown of an instance that
                    // already ran alone.
                    state.look();
                    return;
                }
                if reason != 0 {
                    state.paused.set(if paused {
                        state.paused.get() | reason
                    } else {
                        state.paused.get() & !reason
                    });
                    // Both edges reset, even when sleep and wake arrive before
                    // the next tick. Session-lock time never expires a timer.
                    state.reset.set(true);
                } else {
                    let app = unsafe { notification.as_ref() }
                        .userInfo()
                        .and_then(|info| info.objectForKey(unsafe { NSWorkspaceApplicationKey }))
                        .and_then(|value| value.downcast::<NSRunningApplication>().ok())
                        .and_then(|app| app.bundleIdentifier());
                    if let Some(application) = app {
                        state
                            .applications
                            .borrow_mut()
                            .insert(application.to_string());
                    } else {
                        state.reset.set(true);
                    }
                }
                state.notify();
            });
            observers.push(unsafe {
                center.addObserverForName_object_queue_usingBlock(
                    Some(name),
                    None,
                    Some(&NSOperationQueue::mainQueue()),
                    &block,
                )
            });
        }
        Self {
            main,
            board,
            wanted: None,
            state,
            runtime: Runtime::default(),
            native,
            center,
            observers,
            timer: None,
        }
    }
    pub fn start(&mut self, wake: Wake) -> Result<(), String> {
        *self.state.wake.borrow_mut() = Some(wake);
        self.state.due.set(true);
        self.pump()
    }
    fn arm(&mut self, seconds: f64) -> Result<(), String> {
        if self.state.closed.get() {
            return Ok(());
        }
        let weak = Rc::downgrade(&self.state);
        self.timer = Some(crate::main_loop::Timer::new_common(
            self.main,
            seconds,
            move || {
                if let Some(state) = weak.upgrade() {
                    state.look();
                }
            },
        )?.tolerant(seconds));
        Ok(())
    }
    pub fn pump(&mut self) -> Result<(), String> {
        let wanted = self.board.auto_quit_wanted();
        let changed = std::mem::replace(&mut self.wanted, wanted) != wanted;
        if !(self.state.due.replace(false) || changed) || self.state.closed.get() {
            return Ok(());
        }
        self.timer.take();
        if wanted.is_none() {
            // Off for every app: no timer until the settings change.
            self.state.applications.borrow_mut().clear();
            self.runtime.reset();
            publish_countdown(Default::default());
            return Ok(());
        }
        if self.state.reset.replace(false) {
            self.runtime.reset();
        }
        for application in self.state.applications.borrow_mut().drain() {
            self.runtime.reset_application(&application);
        }
        self.state.expected.set(self.state.epoch.get());
        let mut failed = false;
        if self.state.paused.get() != 0 {
            self.runtime.reset();
        } else {
            // Missing/invalid/transitioning config fails closed and retires the
            // intervals. It is retried on the next bounded main-loop tick.
            failed = self.runtime.tick(&mut self.native).is_err();
        }
        let now = Adapter::now(&self.native);
        let remaining = self.runtime.remaining(now);
        let next = if failed || !remaining.is_empty() { COUNTING } else { WAITING };
        let mut shown: std::collections::HashMap<String, u64> = remaining
            .into_iter()
            // Past its deadline a safeguard held the app: no countdown is
            // left to show.
            .filter(|(_, left)| !left.is_zero())
            .map(|(application, left)| (application, left.as_secs().div_ceil(60).max(1)))
            .collect();
        // An app that was asked to quit and is still running says so, so a
        // "Save changes?" prompt that kept it open is not a mystery.
        for (application, count) in self.runtime.requested() {
            shown.insert(application, REQUESTED_ONCE + u64::from(count.max(1)) - 1);
        }
        publish_countdown(shown);
        self.arm(next)
    }
    pub fn stop(&mut self) {
        publish_countdown(Default::default());
        self.state.closed.set(true);
        self.timer.take();
        self.state.wake.borrow_mut().take();
        self.runtime.reset();
    }
}
impl Drop for Monitor {
    fn drop(&mut self) {
        self.stop();
        for observer in self.observers.drain(..) {
            unsafe {
                self.center.removeObserver(
                    std::convert::AsRef::<objc2::runtime::AnyObject>::as_ref(&*observer),
                );
            }
        }
    }
}
