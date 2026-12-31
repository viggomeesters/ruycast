//! Local memory of unexpected stops. A run leaves a marker that every intended
//! end removes; a marker found at start means the previous run died. Only time,
//! build and code location are stored: panic messages can hold user data.
use crate::storage_recovery::write_replaceable;
use rustcast_core::RUN_MARKER;
use serde_json::{json, Value};
use std::{
    ffi::CString,
    fs::{self, OpenOptions},
    io::Write,
    os::unix::{ffi::OsStrExt, fs::OpenOptionsExt},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicI32, AtomicPtr, Ordering},
        Mutex, OnceLock,
    },
};

const LOG: &str = "crashes.jsonl";
const KEPT: usize = 50;

static ARMED: AtomicBool = AtomicBool::new(false);
static PROFILE: OnceLock<PathBuf> = OnceLock::new();
/// The marker path for the signal handler, which may neither lock nor allocate.
static MARKER: AtomicPtr<libc::c_char> = AtomicPtr::new(std::ptr::null_mut());
/// Kept until the marker is gone, so a next start never meets this one's.
static LEASE: Mutex<Option<crate::control::ProfileLease>> = Mutex::new(None);
static OWNER: AtomicI32 = AtomicI32::new(0);

/// Reports a main-thread panic that unwinds out of `main` as a failed run.
pub struct Armed(());
impl Drop for Armed {
    fn drop(&mut self) {
        if std::thread::panicking() {
            finish(false);
        }
    }
}

/// Only the app process itself arms this; probes and in-process tests do not.
pub fn arm() -> Armed {
    ARMED.store(true, Ordering::Release);
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if let (Some(root), Some(place)) = (PROFILE.get(), info.location()) {
            append(root, &json!({"kind":"panic","at":crate::clipboard_history::now(),
                "build":rustcast_core::product_version::CURRENT,
                "location":format!("{}:{}", source(place.file()), place.line()),
                "thread":std::thread::current().name(),"pid":std::process::id()}));
        }
        // Standard error is launcher.log, and a message can hold what was
        // typed or copied. Only a build for development shows it.
        if cfg!(debug_assertions) {
            previous(info);
        } else {
            // Not eprintln: that panics itself when the disk is full.
            use std::io::Write;
            let _ = std::io::stderr().write_all(told(info.location().map(|place| (place.file(), place.line()))).as_bytes());
        }
    }));
    Armed(())
}

/// The line for launcher.log.
fn told(place: Option<(&str, u32)>) -> String {
    let place = place.map_or_else(|| "an unknown place".into(), |(file, line)| format!("{}:{line}", source(file)));
    let thread = std::thread::current();
    format!("Internal error at {place} in thread {:?}. Its message is left out: it can hold your data.\n", thread.name().unwrap_or("unnamed"))
}

/// Call while holding the profile's single-instance lease.
pub fn begin(root: &Path, lease: crate::control::ProfileLease) {
    if !ARMED.load(Ordering::Acquire) || PROFILE.set(root.into()).is_err() {
        return;
    }
    *LEASE.lock().unwrap_or_else(|p| p.into_inner()) = Some(lease);
    start(root, &boot_session());
    if let Ok(path) = CString::new(root.join(RUN_MARKER).as_os_str().as_bytes()) {
        OWNER.store(std::process::id() as i32, Ordering::Release);
        MARKER.store(path.into_raw(), Ordering::Release);
        unsafe {
            // AppKit ends the process through exit() at Quit and at logout;
            // launchd uses SIGTERM at logout, shutdown and updates.
            libc::atexit(exiting);
            for signal in [libc::SIGTERM, libc::SIGINT, libc::SIGHUP] {
                libc::signal(signal, asked_to_stop as *const () as libc::sighandler_t);
            }
        }
    }
}

/// The app reached its own end. A failed run keeps the marker, so the restart
/// that follows is reported.
pub fn finish(clean: bool) {
    if clean {
        remove_marker();
    } else if let Some(root) = PROFILE.get() {
        MARKER.store(std::ptr::null_mut(), Ordering::Release);
        append(root, &json!({"kind":"error","at":crate::clipboard_history::now(),
            "build":rustcast_core::product_version::CURRENT,"pid":std::process::id()}));
    }
    LEASE.lock().unwrap_or_else(|p| p.into_inner()).take();
}

/// Newest unexpected restart and newest recorded panic, for `ruycast status`.
pub fn status(root: &Path) -> Value {
    let entries = entries(root);
    let newest = |kind: &str| entries.iter().rev().find(|e| e["kind"] == kind);
    let restart = newest("restart").map(|e| json!({"at":e["at"],"startedAt":e["startedAt"],"build":e["build"],"reason":e["reason"]}));
    let panic = newest("panic").map(|e| json!({"at":e["at"],"build":e["build"],"location":e["location"],"thread":e["thread"]}));
    json!({"lastUnexpectedRestart":restart,"lastInternalError":panic})
}

fn start(root: &Path, boot: &str) {
    let marker = root.join(RUN_MARKER);
    let previous = fs::read(&marker)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok());
    let mut entries = entries(root);
    // After a shutdown or power cut nobody could remove the marker.
    let died = previous.filter(|previous| previous["boot"] == boot);
    if let Some(previous) = &died {
        let reason = reason(&entries, previous);
        entries.push(json!({"kind":"restart","at":crate::clipboard_history::now(),
            "startedAt":previous["startedAt"],"build":previous["build"],"reason":reason}));
    }
    let first = entries.len().saturating_sub(KEPT);
    if died.is_some() || first > 0 {
        let text: String = entries[first..].iter().map(|e| format!("{e}\n")).collect();
        let _ = write_replaceable(&root.join(LOG), text.as_bytes());
    }
    let now = json!({"pid":std::process::id(),"startedAt":crate::clipboard_history::now(),
        "build":rustcast_core::product_version::CURRENT,"boot":boot});
    let _ = write_replaceable(&marker, now.to_string().as_bytes());
}
/// A panic can be caught and survived, so it is only the cause when the run
/// itself ended in an error.
fn reason(entries: &[Value], run: &Value) -> String {
    let newest = |kind: &str| {
        entries.iter().rev().find(|e| {
            e["kind"] == kind && e["pid"] == run["pid"] && e["at"].as_str() >= run["startedAt"].as_str()
        })
    };
    let place = newest("panic").and_then(|e| e["location"].as_str());
    match (newest("error"), place) {
        (Some(_), Some(place)) => format!("Internal error at {place}"),
        (Some(_), None) => "Ruycast stopped itself after an error; launcher.log holds the message".into(),
        (None, place) => {
            let last = place.map(|place| format!(" The last internal error of that run was at {place}.")).unwrap_or_default();
            format!("Crash in system code or ended from outside; Console → Crash Reports may hold a report.{last}")
        }
    }
}
fn entries(root: &Path) -> Vec<Value> {
    let Ok(text) = fs::read_to_string(root.join(LOG)) else {
        return vec![];
    };
    text.lines()
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect()
}
fn append(root: &Path, entry: &Value) {
    let file = OpenOptions::new()
        .append(true)
        .create(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK)
        .open(root.join(LOG));
    if let Ok(mut file) = file {
        // A service that keeps failing must not grow the file without end.
        if file.metadata().is_ok_and(|m| m.len() < 64 * 1024) {
            let _ = file.write_all(format!("{entry}\n").as_bytes());
        }
    }
}
/// Dependencies carry the build machine's absolute path; keep the crate part.
fn source(file: &str) -> String {
    let parts: Vec<&str> = file.split('/').collect();
    match file.starts_with('/') {
        true => match parts.iter().rposition(|part| *part == "src") {
            Some(at) if at > 1 => parts[at - 1..].join("/"),
            _ => parts.last().copied().unwrap_or_default().into(),
        },
        false => file.into(),
    }
}
pub(crate) fn boot_session() -> String {
    let mut bytes = [0u8; 64];
    let mut length = bytes.len();
    let read = unsafe {
        libc::sysctlbyname(
            c"kern.bootsessionuuid".as_ptr(),
            bytes.as_mut_ptr().cast(),
            &mut length,
            std::ptr::null_mut(),
            0,
        )
    };
    if read != 0 {
        return String::new();
    }
    let end = bytes.iter().position(|b| *b == 0).unwrap_or(bytes.len());
    String::from_utf8_lossy(&bytes[..end]).into_owned()
}
/// Async-signal-safe: atomics, getpid and unlink only. A forked child that has
/// not reached exec yet must not remove its parent's marker.
fn remove_marker() {
    let path = MARKER.swap(std::ptr::null_mut(), Ordering::AcqRel);
    if !path.is_null() && unsafe { libc::getpid() } == OWNER.load(Ordering::Acquire) {
        unsafe {
            libc::unlink(path);
        }
    }
}
extern "C" fn exiting() {
    remove_marker();
}
extern "C" fn asked_to_stop(signal: libc::c_int) {
    remove_marker();
    unsafe {
        libc::signal(signal, libc::SIG_DFL);
        libc::raise(signal);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Temp(PathBuf);
    impl Temp {
        fn new(name: &str) -> Self {
            let root = std::env::temp_dir().join(format!("ruycast-crash-{name}-{}", std::process::id()));
            fs::create_dir_all(&root).unwrap();
            Self(root)
        }
    }
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_left_marker_is_an_unexpected_restart_and_an_intended_end_is_not() {
        let temp = Temp::new("marker");
        start(&temp.0, "boot");
        assert_eq!(status(&temp.0)["lastUnexpectedRestart"], Value::Null);
        fs::remove_file(temp.0.join(RUN_MARKER)).unwrap();
        start(&temp.0, "boot");
        assert_eq!(status(&temp.0)["lastUnexpectedRestart"], Value::Null);
        start(&temp.0, "boot");
        let restart = status(&temp.0)["lastUnexpectedRestart"].clone();
        assert_eq!(restart["build"], rustcast_core::product_version::CURRENT);
        assert!(restart["reason"].as_str().unwrap().contains("Crash Reports"));
    }
    #[test]
    fn a_restarted_computer_is_not_a_crash() {
        let temp = Temp::new("boot");
        start(&temp.0, "before");
        start(&temp.0, "after");
        assert_eq!(status(&temp.0)["lastUnexpectedRestart"], Value::Null);
    }
    #[test]
    fn the_restart_names_the_panic_of_the_run_that_died() {
        let temp = Temp::new("panic");
        start(&temp.0, "boot");
        let entry = |kind: &str| json!({"kind":kind,"at":crate::clipboard_history::now(),"location":"src/a.rs:7","pid":std::process::id()});
        append(&temp.0, &entry("panic"));
        append(&temp.0, &entry("error"));
        start(&temp.0, "boot");
        assert_eq!(status(&temp.0)["lastUnexpectedRestart"]["reason"], "Internal error at src/a.rs:7");
        let other = json!({"pid":2,"startedAt":"2000-01-01T00:00:00Z","boot":"boot"});
        fs::write(temp.0.join(RUN_MARKER), other.to_string()).unwrap();
        start(&temp.0, "boot");
        assert!(!status(&temp.0)["lastUnexpectedRestart"]["reason"].as_str().unwrap().contains("src/a.rs"));
    }
    #[test]
    fn recorded_locations_never_name_the_build_machine() {
        assert_eq!(source("src/native.rs"), "src/native.rs");
        assert_eq!(source("/Users/someone/.cargo/registry/src/index-1/objc2-0.6.1/src/rc.rs"), "objc2-0.6.1/src/rc.rs");
        assert_eq!(source("/Users/someone/build.rs"), "build.rs");
    }
    #[test]
    fn the_log_stays_bounded() {
        let temp = Temp::new("bound");
        for _ in 0..KEPT + 5 {
            start(&temp.0, "boot");
        }
        assert_eq!(entries(&temp.0).len(), KEPT);
    }
}
