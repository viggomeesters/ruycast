//! Coalesced vnode notifications for the configuration folders and files, with
//! a slow metadata check behind them and a quicker one where macOS cannot report
//! every change. One worker owns registrations; it never sends native objects or
//! config payloads.
use crate::{control::HostEvent, profile::ProfilePaths};
use rustcast_core::script_folder;
use std::{
    fs::{self, File, OpenOptions},
    os::{
        fd::{AsRawFd, FromRawFd},
        unix::fs::{MetadataExt, OpenOptionsExt},
    },
    path::Path,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::SyncSender,
        Arc,
    },
    thread::{self, JoinHandle},
    time::Duration,
};

/// Files watched one by one; each takes a descriptor.
const WATCHED_SCRIPTS: usize = 128;
/// The script folder this configuration names; the default one when unreadable.
fn scripts_beside(config: &Path, home: &Path) -> std::path::PathBuf {
    let value = fs::metadata(config).ok()
        .filter(|m| m.is_file() && m.len() <= 32_000_000)
        .and_then(|_| fs::read(config).ok())
        .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok());
    let setting = value.as_ref().and_then(|value| value["scriptFolder"].as_str());
    script_folder::location(setting, config, home)
}
type Stamp = Option<(u64, u64, u64, i64, i64, i64, i64)>;
fn stamp(path: &Path) -> Stamp {
    let m = fs::metadata(path).ok()?;
    Some((
        m.dev(),
        m.ino(),
        m.len(),
        m.mtime(),
        m.mtime_nsec(),
        m.ctime(),
        m.ctime_nsec(),
    ))
}
/// Changes nobody reports, such as another folder behind the same link.
const WATCHED: Duration = Duration::from_secs(60);
/// A folder or file that is missing, not registered or on another computer.
const UNWATCHED: Duration = Duration::from_secs(5);
fn local(file: &File) -> bool {
    let mut info = std::mem::MaybeUninit::<libc::statfs>::zeroed();
    // SAFETY: fstatfs fills the owned structure when it returns zero.
    unsafe { libc::fstatfs(file.as_raw_fd(), info.as_mut_ptr()) == 0 && info.assume_init().f_flags & libc::MNT_LOCAL as u32 != 0 }
}
fn key(ident: usize, filter: i16, flags: u16, fflags: u32) -> libc::kevent {
    libc::kevent {
        ident,
        filter,
        flags,
        fflags,
        data: 0,
        udata: std::ptr::null_mut(),
    }
}
fn change(queue: &File, event: &libc::kevent) -> bool {
    (unsafe {
        libc::kevent(
            queue.as_raw_fd(),
            event,
            1,
            std::ptr::null_mut(),
            0,
            std::ptr::null(),
        )
    }) == 0
}
struct State {
    running: AtomicBool,
    queued: AtomicBool,
}
/// The kernel queue, or nothing when it could not be opened and the observer
/// falls back to its timed metadata check.
struct ObserverQueue(Option<File>);
impl ObserverQueue {
    fn new() -> Self {
        let fd = unsafe { libc::kqueue() };
        if fd < 0 {
            return Self(None);
        }
        let file = unsafe { File::from_raw_fd(fd) };
        let ready = unsafe { libc::fcntl(file.as_raw_fd(), libc::F_SETFD, libc::FD_CLOEXEC) } >= 0
            && change(
                &file,
                &key(1, libc::EVFILT_USER, libc::EV_ADD | libc::EV_CLEAR, 0),
            );
        Self(ready.then_some(file))
    }
    fn poll(&self, limit: Duration) -> Result<bool, ()> {
        let queue = self.0.as_ref().ok_or(())?;
        let mut event = key(0, 0, 0, 0);
        let timeout = libc::timespec {
            tv_sec: limit.as_secs() as libc::time_t,
            tv_nsec: 0,
        };
        let count = unsafe {
            libc::kevent(
                queue.as_raw_fd(),
                std::ptr::null(),
                0,
                &mut event,
                1,
                &timeout,
            )
        };
        if count < 0 && std::io::Error::last_os_error().kind() != std::io::ErrorKind::Interrupted {
            Err(())
        } else {
            Ok(count > 0 && event.filter == libc::EVFILT_VNODE)
        }
    }
    fn wake(&self) {
        if let Some(queue) = &self.0 {
            let _ = change(queue, &key(1, libc::EVFILT_USER, 0, libc::NOTE_TRIGGER));
        }
    }
}
pub struct ConfigurationObserver {
    state: Arc<State>,
    queue: Arc<ObserverQueue>,
    worker: Option<JoinHandle<()>>,
}
impl ConfigurationObserver {
    pub fn start(paths: ProfilePaths, events: SyncSender<HostEvent>) -> Result<Self, String> {
        let state = Arc::new(State {
            running: AtomicBool::new(true),
            queued: AtomicBool::new(false),
        });
        let queue = Arc::new(ObserverQueue::new());
        let worker_queue = queue.clone();
        let worker_state = state.clone();
        let worker = thread::Builder::new()
            .name("ruycast-config".into())
            .spawn(move || {
                let mut registrations: Vec<File> = vec![];
                let mut registered = vec![];
                let mut complete = false;
                let mut previous = None;
                let mut script_folder = (None, None);
                let mut use_queue = worker_queue.0.is_some();
                while worker_state.running.load(Ordering::Acquire) {
                    let config = match paths.config_file() {
                        Ok(path) => Some(path),
                        Err(_) => Some(paths.root.join("config.json")),
                    };
                    let mut directories = vec![paths.root.clone()];
                    if let Some(parent) = config.as_deref().and_then(std::path::Path::parent) {
                        if parent != paths.root {
                            directories.push(parent.into());
                        }
                    }
                    let config_stamp = config.as_ref().and_then(|file| stamp(file));
                    let source = Some((config.clone(), config_stamp));
                    if let Some(file) = config.as_ref().filter(|_| script_folder.0 != source) {
                        script_folder = (source, Some(scripts_beside(file, &paths.home)));
                    }
                    let scripts = script_folder.1.as_deref().map(script_folder::Signature::of);
                    // An edit in place changes the file, not its folder. The
                    // rest is seen by the timed check when there are many.
                    let mut watched: Vec<_> = scripts.iter().flat_map(|scripts| scripts.paths()).take(WATCHED_SCRIPTS + 1).collect();
                    let every_script = watched.len() <= WATCHED_SCRIPTS;
                    watched.truncate(WATCHED_SCRIPTS);
                    directories.extend(watched);
                    // Folders first: they report a file that is replaced while
                    // it is being registered. A file reports edits in place.
                    let folders = directories.len();
                    let location = paths.root.join("config-location.json");
                    let targets = directories.into_iter().chain(config.clone()).chain([location]);
                    let identities: Vec<_> = targets
                        .map(|p| {
                            let identity = stamp(&p).map(|s| (s.0, s.1));
                            (p, identity)
                        })
                        .collect();
                    if identities != registered {
                        registrations.clear();
                        registered = identities;
                        complete = true;
                        for (index, (path, identity)) in registered.iter().enumerate() {
                            // The folder reports a file that does not exist yet.
                            if identity.is_none() && index >= folders && fs::symlink_metadata(path).is_err() {
                                continue;
                            }
                            let file = OpenOptions::new()
                                .read(true)
                                .custom_flags(libc::O_EVTONLY | libc::O_CLOEXEC)
                                .open(path)
                                .ok()
                                .filter(|file| {
                                    worker_queue.0.as_ref().is_some_and(|queue| {
                                        change(
                                            queue,
                                            &key(
                                                file.as_raw_fd() as usize,
                                                libc::EVFILT_VNODE,
                                                libc::EV_ADD | libc::EV_CLEAR,
                                                libc::NOTE_WRITE
                                                    | libc::NOTE_EXTEND
                                                    | libc::NOTE_RENAME
                                                    | libc::NOTE_DELETE
                                                    | libc::NOTE_ATTRIB
                                                    | libc::NOTE_REVOKE,
                                            ),
                                        )
                                    })
                                });
                            complete &= file.as_ref().is_some_and(local);
                            registrations.extend(file);
                        }
                    }
                    let current = (
                        config,
                        config_stamp,
                        stamp(&paths.root.join("config-location.json")),
                        scripts,
                    );
                    let changed = previous.as_ref() != Some(&current);
                    let mut retry = false;
                    if changed
                        && !worker_state.queued.swap(true, Ordering::AcqRel)
                        && events.try_send(HostEvent::ConfigurationChanged).is_err()
                    {
                        worker_state.queued.store(false, Ordering::Release);
                        retry = true;
                    }
                    if !retry {
                        previous = Some(current);
                    }
                    // Stop may race with publishing a replacement watch. Check
                    // after publication so either this exits or stop can wake
                    // the exact currently retained queue before its poll.
                    if !worker_state.running.load(Ordering::Acquire) {
                        break;
                    }
                    if use_queue {
                        match worker_queue.poll(if complete && every_script && !retry { WATCHED } else { UNWATCHED }) {
                            Err(()) => {
                                use_queue = false;
                            }
                            Ok(true) => {
                                // Match the existing short editor-burst debounce. Stop
                                // unparks this wait, so teardown never waits for a timer.
                                thread::park_timeout(Duration::from_millis(80));
                            }
                            Ok(false) => (),
                        }
                    } else {
                        thread::park_timeout(UNWATCHED);
                    }
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(Self {
            state,
            queue,
            worker: Some(worker),
        })
    }
    pub fn acknowledge(&self) {
        self.state.queued.store(false, Ordering::Release);
    }
    pub fn is_running(&self) -> bool {
        self.state.running.load(Ordering::Acquire)
    }
    pub fn stop(&mut self) {
        self.state.running.store(false, Ordering::Release);
        self.queue.wake();
        if let Some(worker) = self.worker.take() {
            worker.thread().unpark();
            let _ = worker.join();
        }
    }
}
impl Drop for ConfigurationObserver {
    fn drop(&mut self) {
        self.stop();
    }
}
