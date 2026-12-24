//! Notices added, updated and removed apps without looking every few seconds:
//! macOS reports changes in the app folders, and a rare check covers a report
//! that never came.
use crate::{
    applications::{signature, Roots, Signature},
    control::HostEvent,
};
use objc2::rc::Retained;
use objc2_foundation::{NSArray, NSString};
use std::{
    ffi::{c_char, c_void},
    path::PathBuf,
    ptr,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::SyncSender,
        Arc,
    },
    time::{Duration, Instant},
};

/// Folders must look the same this long before a scan, so a copy in progress
/// is read when it is complete.
const SETTLE: Duration = Duration::from_secs(3);
const SAFETY: Duration = Duration::from_secs(15 * 60);
/// Pause before a scan that failed is repeated, whatever the folders say.
const RETRY: Duration = Duration::from_secs(30);

/// Decides when the app folders are compared and when they are scanned.
struct Schedule<S> {
    applied: S,
    retry: bool,
    seen: S,
    checked: Instant,
    due: Instant,
    /// Time to the next check when nothing is reported.
    rest: Duration,
}
impl<S: Clone + PartialEq> Schedule<S> {
    fn new(now: Instant, current: S, rest: Duration) -> Self {
        Self { applied: current.clone(), retry: false, seen: current, checked: now, due: now + rest, rest }
    }
    fn reported(&mut self, now: Instant) {
        self.due = self.due.min(now.max(self.checked + SETTLE));
    }
    fn scan_due(&mut self, now: Instant, scanning: bool, read: impl FnOnce() -> S) -> bool {
        if now < self.due {
            return false;
        }
        let current = read();
        let settled = current == self.seen;
        self.seen = current;
        self.checked = now;
        let changed = self.retry || self.seen != self.applied;
        let scan = changed && settled && !scanning;
        self.due = now + if changed && !scan { SETTLE } else { self.rest };
        if scan {
            self.applied = self.seen.clone();
            self.retry = false;
        }
        scan
    }
    fn scan_failed(&mut self, now: Instant) {
        self.retry = true;
        self.due = self.due.min(now + RETRY);
    }
}

pub struct Watch {
    roots: Roots,
    schedule: Schedule<Signature>,
    reported: Arc<AtomicBool>,
    _stream: Option<Stream>,
}
impl Watch {
    pub fn start(roots: Roots, events: SyncSender<HostEvent>) -> Self {
        let reported = Arc::new(AtomicBool::new(false));
        let flag = reported.clone();
        // macOS reports real paths, so a linked folder is watched there too.
        let mut folders = roots.folders().to_vec();
        for folder in roots.folders() {
            folders.extend(folder.canonicalize().ok().filter(|real| real != folder));
        }
        // Reports start before the first look, so no change falls in between.
        let stream = Stream::start(&folders, move || {
            flag.store(true, Ordering::Release);
            // A full queue wakes the runtime just as well.
            let _ = events.try_send(HostEvent::UiWake);
        });
        let rest = if stream.is_some() { SAFETY } else { SETTLE };
        let schedule = Schedule::new(Instant::now(), signature(&roots), rest);
        Self { roots, schedule, reported, _stream: stream }
    }
    pub fn next_check(&self) -> Instant {
        self.schedule.due
    }
    /// True when the folders changed and have settled: scan them now.
    pub fn scan_due(&mut self, scanning: bool) -> bool {
        let now = Instant::now();
        if self.reported.swap(false, Ordering::AcqRel) {
            self.schedule.reported(now);
        }
        self.schedule.scan_due(now, scanning, || signature(&self.roots))
    }
    pub fn scan_failed(&mut self) {
        self.schedule.scan_failed(Instant::now());
    }
}

type Ref = *mut c_void;
#[repr(C)]
struct Context {
    version: isize,
    info: *mut c_void,
    retain: *const c_void,
    release: *const c_void,
    describe: *const c_void,
}
type Callback = unsafe extern "C-unwind" fn(Ref, *mut c_void, usize, *mut c_void, *const u32, *const u64);
#[link(name = "CoreServices", kind = "framework")]
unsafe extern "C" {
    fn FSEventStreamCreate(allocator: *const c_void, callback: Callback, context: *const Context, paths: *const c_void, since: u64, latency: f64, flags: u32) -> Ref;
    fn FSEventStreamSetDispatchQueue(stream: Ref, queue: Ref);
    fn FSEventStreamStart(stream: Ref) -> u8;
    fn FSEventStreamStop(stream: Ref);
    fn FSEventStreamInvalidate(stream: Ref);
    fn FSEventStreamRelease(stream: Ref);
}
unsafe extern "C" {
    fn dispatch_queue_create(label: *const c_char, attributes: *const c_void) -> Ref;
    fn dispatch_sync_f(queue: Ref, context: *mut c_void, work: extern "C" fn(*mut c_void));
    fn dispatch_release(object: Ref);
}
const SINCE_NOW: u64 = u64::MAX;
/// Report the first change at once and only group the ones after it.
const NO_DEFER: u32 = 0x2;
const LATENCY: f64 = 1.;

type Report = Box<dyn Fn() + Send + Sync>;
unsafe extern "C-unwind" fn changed(_: Ref, info: *mut c_void, _: usize, _: *mut c_void, _: *const u32, _: *const u64) {
    // SAFETY: the stream owner frees the report only after draining the queue.
    let report = unsafe { &*info.cast::<Report>() };
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(report));
}
struct Stream {
    stream: Ref,
    queue: Ref,
    report: *mut Report,
}
impl Stream {
    fn start(folders: &[PathBuf], report: impl Fn() + Send + Sync + 'static) -> Option<Self> {
        let paths: Vec<Retained<NSString>> = folders.iter().filter_map(|p| p.to_str()).map(NSString::from_str).collect();
        if paths.is_empty() {
            return None;
        }
        let paths = NSArray::from_retained_slice(&paths);
        // SAFETY: a private serial queue, released by Drop.
        let queue = unsafe { dispatch_queue_create(c"ruycast-app-folders".as_ptr(), ptr::null()) };
        if queue.is_null() {
            return None;
        }
        let report: *mut Report = Box::into_raw(Box::new(Box::new(report)));
        let context = Context { version: 0, info: report.cast(), retain: ptr::null(), release: ptr::null(), describe: ptr::null() };
        // SAFETY: the context is copied, NSArray is a CFArray, and `report`
        // outlives every callback; see Drop.
        let stream = unsafe {
            FSEventStreamCreate(ptr::null(), changed, &context, Retained::as_ptr(&paths).cast(), SINCE_NOW, LATENCY, NO_DEFER)
        };
        let mut owner = Self { stream, queue, report };
        if stream.is_null() {
            return None;
        }
        // SAFETY: one live stream, scheduled once before it starts.
        let started = unsafe {
            FSEventStreamSetDispatchQueue(stream, queue);
            FSEventStreamStart(stream) != 0
        };
        if !started {
            // Stopping a stream that never started is not allowed.
            unsafe {
                FSEventStreamInvalidate(stream);
                FSEventStreamRelease(stream);
            }
            owner.stream = ptr::null_mut();
            return None;
        }
        Some(owner)
    }
}
impl Drop for Stream {
    fn drop(&mut self) {
        extern "C" fn nothing(_: *mut c_void) {}
        // SAFETY: after invalidation no callback is added, and the empty call
        // on the serial queue waits for one that still runs.
        unsafe {
            if !self.stream.is_null() {
                FSEventStreamStop(self.stream);
                FSEventStreamInvalidate(self.stream);
                FSEventStreamRelease(self.stream);
            }
            dispatch_sync_f(self.queue, ptr::null_mut(), nothing);
            dispatch_release(self.queue);
            drop(Box::from_raw(self.report));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_change_is_scanned_once_after_the_folders_settle() {
        let start = Instant::now();
        let at = |seconds| start + Duration::from_secs(seconds);
        let mut schedule = Schedule::new(start, 0, SAFETY);
        assert!(!schedule.scan_due(at(60), false, || panic!("looked without a report")));
        schedule.reported(at(100));
        assert!(!schedule.scan_due(at(100), false, || 1), "still copying");
        assert!(!schedule.scan_due(at(103), false, || 2), "changed again");
        assert!(!schedule.scan_due(at(106), true, || 2), "another scan runs");
        assert!(schedule.scan_due(at(109), false, || 2));
        assert_eq!(schedule.due, at(109) + SAFETY);
        // An unchanged folder ends the matter, however many reports come in.
        schedule.reported(at(110));
        schedule.reported(at(111));
        assert_eq!(schedule.due, at(112), "never more than one look per pause");
        assert!(!schedule.scan_due(at(112), false, || 2));
        assert_eq!(schedule.due, at(112) + SAFETY);
        // A failed scan is repeated although the folders did not change, also
        // when that was the first one, and again when the second one fails.
        for (failed, again) in [(113, 143), (144, 174)] {
            schedule.scan_failed(at(failed));
            assert!(schedule.scan_due(at(again), false, || 2), "{failed}");
        }
        // Without any report the slow check still finds a change.
        let late = at(174) + SAFETY;
        assert!(!schedule.scan_due(late, false, || 3));
        assert!(schedule.scan_due(late + SETTLE, false, || 3));
    }
    #[test]
    fn a_new_app_behind_a_linked_folder_is_found() {
        let base = PathBuf::from(std::env::var_os("RUYCAST_NATIVE_TEST_FIXTURE_DIR").expect("owned fixture parent"))
            .join(format!("app-link-{}", std::process::id()));
        std::fs::create_dir_all(base.join("real")).unwrap();
        std::os::unix::fs::symlink(base.join("real"), base.join("Applications")).unwrap();
        let (send, receive) = std::sync::mpsc::sync_channel(32);
        let mut watch = Watch::start(crate::applications::system_roots(&base), send);
        while receive.recv_timeout(Duration::from_secs(2)).is_ok() {}
        watch.reported.store(false, Ordering::Release);
        std::fs::create_dir_all(base.join("real/New.app/Contents")).unwrap();
        assert!(receive.recv_timeout(Duration::from_secs(5)).is_ok());
        let until = Instant::now() + 4 * SETTLE;
        while !watch.scan_due(false) {
            assert!(Instant::now() < until);
            std::thread::sleep(Duration::from_millis(50));
        }
        drop(watch);
        std::fs::remove_dir_all(base).unwrap();
    }
    #[test]
    fn macos_reports_a_new_app_and_a_folder_made_later() {
        let base = PathBuf::from(std::env::var_os("RUYCAST_NATIVE_TEST_FIXTURE_DIR").expect("owned fixture parent"))
            .join(format!("app-watch-{}", std::process::id()));
        std::fs::create_dir_all(base.join("Applications")).unwrap();
        // FSEvents names real paths, and the temporary folder is a symlink.
        let base = base.canonicalize().unwrap();
        let (send, receive) = std::sync::mpsc::channel();
        let folders = [base.join("Applications"), base.join("Later")];
        let stream = Stream::start(&folders, move || { let _ = send.send(()); }).unwrap();
        // The folder itself may still be reported as new.
        while receive.recv_timeout(Duration::from_secs(2)).is_ok() {}
        for path in ["Applications/New.app/Contents", "Later/Other.app"] {
            std::fs::create_dir_all(base.join(path)).unwrap();
            assert!(receive.recv_timeout(Duration::from_secs(5)).is_ok(), "{path}");
            while receive.recv_timeout(Duration::from_secs(2)).is_ok() {}
        }
        drop(stream);
        std::fs::create_dir(base.join("Applications/After.app")).unwrap();
        assert!(receive.recv_timeout(Duration::from_secs(2)).is_err());
        std::fs::remove_dir_all(base).unwrap();
    }
}
