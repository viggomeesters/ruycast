//! Independent supervisor lifetimes through the actual headless host and Rust heartbeat.
#![cfg(feature = "test-tools")]
#[allow(dead_code)]
#[path = "support/runtime_host.rs"]
mod runtime_host;
use runtime_host::{default_config, Config, Host};
use serde_json::{json, Value};
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    path::Path,
    time::{Duration, Instant},
};
// Match the original unittest and matrix sequencing for strict timed host scenarios.
static HOST_SCENARIOS: std::sync::Mutex<()> = std::sync::Mutex::new(());
struct ManagedHost(Host);
impl std::ops::Deref for ManagedHost {
    type Target = Host;
    fn deref(&self) -> &Host {
        &self.0
    }
}
impl std::ops::DerefMut for ManagedHost {
    fn deref_mut(&mut self) -> &mut Host {
        &mut self.0
    }
}
impl Drop for ManagedHost {
    fn drop(&mut self) {
        if std::thread::panicking() {
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.0.stop(true)));
        }
    }
}
struct PausedHost<'a> {
    host: &'a Host,
    resumed: bool,
}
impl<'a> PausedHost<'a> {
    fn new(host: &'a Host) -> Self {
        let pid = host.process.as_ref().unwrap().id() as libc::pid_t;
        assert_eq!(unsafe { libc::kill(pid, libc::SIGSTOP) }, 0);
        Self {
            host,
            resumed: false,
        }
    }
    fn resume(mut self) {
        let pid = self.host.process.as_ref().unwrap().id() as libc::pid_t;
        assert_eq!(unsafe { libc::kill(pid, libc::SIGCONT) }, 0);
        self.resumed = true;
    }
}
impl Drop for PausedHost<'_> {
    fn drop(&mut self) {
        if !self.resumed {
            let _ = unsafe {
                libc::kill(
                    self.host.process.as_ref().unwrap().id() as libc::pid_t,
                    libc::SIGCONT,
                )
            };
        }
    }
}
fn wait_file(path: &Path) -> Value {
    let deadline = Instant::now() + Duration::from_secs(20);
    while Instant::now() < deadline {
        if path.exists() {
            return serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("own script did not start");
}
fn heartbeat_host(timeout: Value) -> ManagedHost {
    heartbeat_hosts(timeout, 1)
}
/// The lifetime tests give the script 2 s to start, also on a busy Mac, and
/// let it beat for 30 s, so only the supervisor can stop it in time.
const DEADLINE: f64 = 2.0;
fn deadline_host() -> ManagedHost {
    heartbeat_hosts_living(json!(DEADLINE), 1, Some(30_000))
}
/// Waits until the script process is gone; false when it outlives `limit`.
fn wait_gone(pid: libc::pid_t, limit: Duration) -> bool {
    let until = Instant::now() + limit;
    while Instant::now() < until {
        if unsafe { libc::kill(pid, 0) } == -1
            && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH)
        {
            return true;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    false
}
fn heartbeat_hosts(timeout: Value, count: usize) -> ManagedHost {
    heartbeat_hosts_living(timeout, count, None)
}
fn heartbeat_hosts_living(timeout: Value, count: usize, life: Option<u64>) -> ManagedHost {
    assert!((1..=15).contains(&count));
    let mut host = ManagedHost(Host::new(Config::current(), false));
    fs::write(
        host.base.join(".ruycast-supervision-fixture"),
        "owned-supervision-helper-v1",
    )
    .unwrap();
    let mut config = default_config();
    for index in 0..count {
        let mut arguments = json!(["__supervision-heartbeat", host.base, index.to_string()]);
        if let Some(life) = life {
            arguments.as_array_mut().unwrap().push(json!(life.to_string()));
        }
        let command = json!({"id":format!("script.life{index}"),"title":format!("Lifecycle fixture{index}"),"kind":"script","target":env!("CARGO_BIN_EXE_supervision-probe"),"arguments":arguments,"timeout":timeout});
        config["commands"].as_array_mut().unwrap().push(command);
    }
    host.replace(&config, None);
    host.start();
    host
}

#[test]
fn host_sigkill_keeps_supervisor_timeout_and_cancellation_alive() {
    let _scenario = HOST_SCENARIOS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut host = deadline_host();
    let mut stream = host.connect(Duration::from_secs(3));
    stream
        .write_all(b"{\"op\":\"execute\",\"id\":\"script.life0\"}\n")
        .unwrap();
    let initial = wait_file(&host.base.join("0"));
    let old_pid = host.process.as_ref().unwrap().id();
    assert_ne!(initial["helper"].as_u64().unwrap(), u64::from(old_pid));
    let pid = libc::pid_t::try_from(initial["pid"].as_i64().unwrap()).unwrap();
    assert!(pid > 0);
    assert_eq!(unsafe { libc::kill(pid, 0) }, 0, "script alive when the host dies");
    host.process.as_mut().unwrap().kill().unwrap();
    host.stop(false);
    host.start();
    let new_pid = host.process.as_ref().unwrap().id();
    assert_ne!(new_pid, old_pid);
    // The host's death closes the supervisor's lifeline, which cancels the
    // script at once; the 2 s deadline must not be what ends it.
    assert!(wait_gone(pid, Duration::from_secs(12)), "the supervisor did not stop the script");
    let last: Value = serde_json::from_slice(&fs::read(host.base.join("0")).unwrap()).unwrap();
    let heartbeat_delta = last["time"].as_f64().unwrap() - initial["time"].as_f64().unwrap();
    assert!(heartbeat_delta < DEADLINE / 2.0, "cancelled by the deadline, not the lifeline: {heartbeat_delta}");
    if let Some(folder) = std::env::var_os("RUYCAST_NATIVE_EVIDENCE_DIR") {
        let folder = std::path::PathBuf::from(folder);
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("supervision-host-sigkill.json"),serde_json::to_vec_pretty(&json!({"initial":initial,"last":last,"oldHostPID":old_pid,"newHostPID":new_pid,"heartbeatDelta":heartbeat_delta,"killZeroErrno":libc::ESRCH})).unwrap()).unwrap();
    }
}

#[test]
fn many_helpers_do_not_inherit_each_others_lifeline_writers() {
    let _scenario = HOST_SCENARIOS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut host = heartbeat_hosts(json!(5), 15);
    let mut streams = Vec::new();
    for index in 0..15 {
        let mut stream = host.connect(Duration::from_secs(3));
        let request = json!({"op":"execute","id":format!("script.life{index}")});
        writeln!(stream, "{request}").unwrap();
        streams.push(stream);
    }
    let initial: Vec<_> = (0..15)
        .map(|index| wait_file(&host.base.join(index.to_string())))
        .collect();
    host.process.as_mut().unwrap().kill().unwrap();
    host.stop(false);
    std::thread::sleep(Duration::from_millis(500));
    let mut observations = Vec::new();
    for (index, first) in initial.iter().enumerate() {
        let last: Value =
            serde_json::from_slice(&fs::read(host.base.join(index.to_string())).unwrap()).unwrap();
        let heartbeat_delta = last["time"].as_f64().unwrap() - first["time"].as_f64().unwrap();
        assert!(heartbeat_delta < 0.5);
        let pid = libc::pid_t::try_from(first["pid"].as_i64().unwrap()).unwrap();
        assert!(pid > 0);
        assert_eq!(unsafe { libc::kill(pid, 0) }, -1);
        assert_eq!(
            std::io::Error::last_os_error().raw_os_error(),
            Some(libc::ESRCH)
        );
        observations.push(json!({"initial":first,"last":last,"heartbeatDelta":heartbeat_delta,"killZeroErrno":libc::ESRCH}));
    }
    if let Some(folder) = std::env::var_os("RUYCAST_NATIVE_EVIDENCE_DIR") {
        let folder = std::path::PathBuf::from(folder);
        fs::create_dir_all(&folder).unwrap();
        fs::write(
            folder.join("supervision-many-host-helpers.json"),
            serde_json::to_vec_pretty(&observations).unwrap(),
        )
        .unwrap();
    }
}
#[test]
fn unexpected_helper_death_reports_unknown_without_retry() {
    let _scenario = HOST_SCENARIOS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let host = heartbeat_host(json!(5));
    let mut stream = host.connect(Duration::from_secs(3));
    stream
        .write_all(b"{\"op\":\"execute\",\"id\":\"script.life0\"}\n")
        .unwrap();
    let initial = wait_file(&host.base.join("0"));
    let helper = libc::pid_t::try_from(initial["helper"].as_i64().unwrap()).unwrap();
    assert!(helper > 0);
    assert_ne!(helper, host.process.as_ref().unwrap().id() as libc::pid_t);
    // The owning parent is stopped first; its unreaped helper PID cannot be recycled.
    let paused = PausedHost::new(&host);
    assert_eq!(unsafe { libc::kill(helper, libc::SIGKILL) }, 0);
    paused.resume();
    let mut line = String::new();
    BufReader::new(&mut stream).read_line(&mut line).unwrap();
    let result: Value = serde_json::from_str(&line).unwrap();
    assert_eq!(result["ok"], false);
    assert!(result["error"]
        .as_str()
        .unwrap()
        .contains("before retrying"));
    let usage = host.rpc(&json!({"op":"usage"}));
    assert_eq!(usage["result"], json!({}));
    std::thread::sleep(Duration::from_millis(1300));
    let last: Value = serde_json::from_slice(&fs::read(host.base.join("0")).unwrap()).unwrap();
    assert_eq!(last.get("pid").unwrap(), initial.get("pid").unwrap());
    let pid = libc::pid_t::try_from(initial["pid"].as_i64().unwrap()).unwrap();
    assert!(pid > 0);
    assert_eq!(unsafe { libc::kill(pid, 0) }, -1);
    assert_eq!(
        std::io::Error::last_os_error().raw_os_error(),
        Some(libc::ESRCH)
    );
    if let Some(folder) = std::env::var_os("RUYCAST_NATIVE_EVIDENCE_DIR") {
        let folder = std::path::PathBuf::from(folder);
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("supervision-host-helper-death.json"),serde_json::to_vec_pretty(&json!({"initial":initial,"last":last,"response":result,"usage":usage,"killZeroErrno":libc::ESRCH})).unwrap()).unwrap();
    }
}

#[test]
fn stopped_host_cannot_stop_its_independent_script_deadline() {
    let _scenario = HOST_SCENARIOS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let host = deadline_host();
    let mut stream = host.connect(Duration::from_secs(3));
    stream
        .write_all(b"{\"op\":\"execute\",\"id\":\"script.life0\"}\n")
        .unwrap();
    let initial = wait_file(&host.base.join("0"));
    let paused = PausedHost::new(&host);
    let pid = libc::pid_t::try_from(initial["pid"].as_i64().unwrap()).unwrap();
    assert!(pid > 0);
    assert_eq!(unsafe { libc::kill(pid, 0) }, 0, "script alive when the host stops");
    // The host stays stopped while the supervisor's own deadline ends the script.
    assert!(wait_gone(pid, Duration::from_secs(12)), "deadline did not stop the script");
    let last: Value = serde_json::from_slice(&fs::read(host.base.join("0")).unwrap()).unwrap();
    let heartbeat_delta = last["time"].as_f64().unwrap() - initial["time"].as_f64().unwrap();
    assert!(heartbeat_delta < DEADLINE + 0.5, "{heartbeat_delta}");
    paused.resume();
    let mut line = String::new();
    BufReader::new(&mut stream).read_line(&mut line).unwrap();
    let response: Value = serde_json::from_str(&line).unwrap();
    assert_eq!(response["ok"], false);
    assert!(response["error"].as_str().unwrap().contains("timed out"));
    if let Some(folder) = std::env::var_os("RUYCAST_NATIVE_EVIDENCE_DIR") {
        let folder = std::path::PathBuf::from(folder);
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("supervision-stopped-host.json"),serde_json::to_vec_pretty(&json!({"initial":initial,"last":last,"heartbeatDelta":heartbeat_delta,"response":response,"killZeroErrno":libc::ESRCH})).unwrap()).unwrap();
    }
}
