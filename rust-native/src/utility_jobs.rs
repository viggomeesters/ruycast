//! Bounded Utilities I/O jobs. SDK/Keychain latency never blocks AppKit or the
//! serialized runtime. A timed-out worker keeps its capacity/profile lease
//! until its actual syscall returns; no replacement thread is launched for it.
use crate::{
    control::HostEvent,
    execution::Live,
    password_history::PasswordHistory,
    utilities::{Caller, Changed, Note, TextChange, Utilities},
    utility_storage::{Authority, NativeStorage},
};
use rustcast_core::Command;
use serde_json::Value;
use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc::SyncSender,
        Arc, Mutex,
    },
    thread::{self, JoinHandle},
    time::Instant,
};

pub type Store = Arc<Mutex<Utilities<NativeStorage>>>;
const LIMIT: usize = 2;
/// Who waits for the password history, and with that perhaps for a person,
/// takes no place of the other histories.
static WORKERS: [AtomicUsize; 2] = [AtomicUsize::new(0), AtomicUsize::new(0)];
struct Lease(usize);
impl Lease {
    fn acquire(lane: usize) -> Result<Self, String> {
        WORKERS[lane]
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |n| {
                (n < LIMIT).then_some(n + 1)
            })
            .map(|_| Self(lane))
            .map_err(|_| {
                "Utilities are busy. Try again after the current operation finishes.".into()
            })
    }
}
impl Drop for Lease {
    fn drop(&mut self) {
        WORKERS[self.0].fetch_sub(1, Ordering::AcqRel);
    }
}
pub enum Operation {
    Search { mode: String, query: String, caller: Caller },
    Import(Value, Arc<std::sync::atomic::AtomicU8>),
    /// Changes one text. With a query it also lists what Text History shows then.
    Change(TextChange, Option<String>),
}
impl Operation {
    fn passwords(&self) -> bool {
        matches!(self, Self::Search { mode, .. } if passwords(mode))
    }
}
pub fn passwords(mode: &str) -> bool {
    rustcast_core::builtins::history(mode) == Some(rustcast_core::builtins::History::Password)
}
/// The rows of a history, with what the launcher shows and offers for texts.
pub struct Listed {
    pub rows: Vec<Command>,
    pub notes: HashMap<String, Note>,
}
pub enum Output {
    Rows(Listed),
    Imported(Value, Option<String>),
    /// The change, a warning about the file, and the new list.
    Changed(Changed, Option<String>, Option<Listed>),
}
type Slot = Arc<Mutex<Option<Result<Output, String>>>>;
struct Job<C> {
    context: Option<C>,
    thread: JoinHandle<()>,
    result: Slot,
    stop: Arc<AtomicBool>,
    live: Live,
    /// None while a person may still have to answer macOS, and for a change: a
    /// late one is not begun any more, but what came of it is always told.
    deadline: Option<Instant>,
    lane: usize,
}
pub struct Jobs<C> {
    jobs: Vec<Job<C>>,
    store: Store,
    history: Arc<PasswordHistory>,
    wake: SyncSender<HostEvent>,
}
impl<C> Jobs<C> {
    pub fn new(store: Store, history: Arc<PasswordHistory>, wake: SyncSender<HostEvent>) -> Self {
        Self {
            jobs: vec![],
            store,
            history,
            wake,
        }
    }
    pub fn busy(&self) -> bool {
        !self.jobs.is_empty()
    }
    pub fn start(
        &mut self,
        operation: Operation,
        live: Live,
        deadline: Option<Instant>,
        context: C,
    ) -> Result<(), (String, C)> {
        let lane = usize::from(operation.passwords());
        if self.jobs.iter().filter(|job| job.lane == lane).count() >= LIMIT || !live() || crate::deadline::expired(deadline) {
            return Err((
                "Utilities are busy or this request expired. Try again.".into(),
                context,
            ));
        }
        let lease = match Lease::acquire(lane) {
            Ok(v) => v,
            Err(e) => return Err((e, context)),
        };
        let store = self.store.clone();
        let history = self.history.clone();
        let stop = Arc::new(AtomicBool::new(false));
        let cancel = stop.clone();
        let check = live.clone();
        let told = matches!(operation, Operation::Change(..));
        let wake = self.wake.clone();
        let result: Slot = Default::default();
        let output = result.clone();
        let thread = thread::Builder::new()
            .name("ruycast-utilities-io".into())
            .spawn(move || {
                let _lease = lease;
                let live: Live = Arc::new(move || {
                    !cancel.load(Ordering::Acquire) && !crate::deadline::expired(deadline) && check()
                });
                let value = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    if !live() {
                        return Err("Utilities request expired or was cancelled.".into());
                    }
                    // Before the store is taken: the others go on meanwhile.
                    let entries = if operation.passwords() { Some(history.read(&live)?) } else { None };
                    let mut store = loop {
                        if !live(){return Err("Utilities request expired or was cancelled.".into());}
                        match store.try_lock(){Ok(store)=>break store,Err(std::sync::TryLockError::WouldBlock)=>std::thread::sleep(std::time::Duration::from_millis(10)),Err(_)=>return Err("Utilities storage stopped unexpectedly. Restart Ruycast before retrying.".into())}
                    };
                    let mut authority=Authority::read_write(live.clone(),Arc::new(||Ok(())));
                    if let Operation::Import(_,publication)=&operation{authority.changed=publication.clone();}
                    store.storage_mut().set_authority(Some(authority));
                    let value = match operation {
                        Operation::Search { mode, query, caller } => match entries {
                            Some(entries) => store.passwords_for(caller, entries, &query),
                            None => store.commands_for(caller, &mode, &query),
                        }
                        .map(|rows| Output::Rows(Listed { rows, notes: store.notes() })),
                        Operation::Change(change, query) => store.change(change).map(|changed| {
                            let warning = store.take_publication_warning();
                            // The change is made: a list that fails now is read again.
                            let listed = query.and_then(|query| store.commands_for(Caller::Launcher, "text-history", &query).ok());
                            Output::Changed(changed, warning, listed.map(|rows| Listed { rows, notes: store.notes() }))
                        }),
                        Operation::Import(value,_) => store
                            .import_profile(value)
                            .map(|value| Output::Imported(value, store.take_publication_warning())),
                    };
                    store.storage_mut().set_authority(None);
                    value
                }))
                .unwrap_or_else(|_| Err("Utilities operation stopped unexpectedly.".into()));
                if told || live() {
                    *output.lock().unwrap_or_else(|p| p.into_inner()) = Some(value);
                }
                let _ = wake.try_send(HostEvent::UiWake);
            });
        match thread {
            Ok(thread) => {
                self.jobs.push(Job {
                    context: Some(context),
                    thread,
                    result,
                    stop,
                    live: if told { Arc::new(|| true) } else { live },
                    deadline: deadline.filter(|_| !told),
                    lane,
                });
                Ok(())
            }
            Err(_) => Err(("Could not start Utilities operation.".into(), context)),
        }
    }
    pub fn poll(&mut self) -> Vec<(C, Result<Output, String>)> {
        let mut done = vec![];
        for job in &mut self.jobs {
            if job.context.is_none() {
                continue;
            }
            let value = job.result.lock().unwrap_or_else(|p| p.into_inner()).take();
            if let Some(value) = value {
                done.push((job.context.take().unwrap(), value));
            } else if !(job.live)() || crate::deadline::expired(job.deadline) {
                job.stop.store(true, Ordering::Release);
                done.push((
                    job.context.take().unwrap(),
                    Err("Utilities request expired or was cancelled.".into()),
                ));
            }
        }
        let mut i = 0;
        while i < self.jobs.len() {
            if self.jobs[i].context.is_none() && self.jobs[i].thread.is_finished() {
                let job = self.jobs.swap_remove(i);
                let _ = job.thread.join();
            } else {
                i += 1;
            }
        }
        done
    }
    pub fn next_wake(&self) -> Option<Instant> {
        self.jobs
            .iter()
            .filter(|j| j.context.is_some())
            .filter_map(|j| j.deadline)
            .min()
    }
}
impl<C> Drop for Jobs<C> {
    fn drop(&mut self) {
        for job in &self.jobs {
            job.stop.store(true, Ordering::Release);
        }
        for job in self.jobs.drain(..) {
            if job.thread.is_finished() {
                let _ = job.thread.join();
            }
        }
    }
}
