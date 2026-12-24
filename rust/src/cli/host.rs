//! Starting and restarting the app that owns the active profile.
use crate::{absolute_profile, account_home, binary, private_dir, root, rpc, rpc_within, Result};
use serde_json::{json, Value};
use std::{
    fs::OpenOptions,
    io,
    os::unix::{
        fs::{MetadataExt, OpenOptionsExt},
        net::UnixStream,
    },
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::Duration,
};

/// Start a host for the active profile, or return the running host's status.
pub fn start_host(headless: bool) -> Result<Value> {
    if let Ok(v) = rpc(json!({"op":"status"})) {
        return Ok(v);
    }
    private_dir(&root()?)?;
    let log = OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW|libc::O_NONBLOCK|libc::O_CLOEXEC)
        .open(root()?.join("launcher.log"))
        .map_err(|e| e.to_string())?;
    let metadata=log.metadata().map_err(|e|e.to_string())?;
    if !metadata.is_file()||metadata.uid()!=unsafe{libc::getuid()}||metadata.nlink()!=1 {
        return Err("Launcher log must be an owned regular file without hard links.".into());
    }
    let mut cmd = Command::new(binary()?);
    cmd.env("RUYCAST_HOME", root()?)
        .stdin(Stdio::null())
        .stdout(log.try_clone().map_err(|e| e.to_string())?)
        .stderr(log);
    if headless {
        cmd.arg("--headless");
    }
    let mut child = cmd.spawn().map_err(|e| e.to_string())?;
    for _ in 0..60 {
        if let Ok(v) = rpc(json!({"op":"status"})) {
            if v["ok"] == true {
                return Ok(v);
            }
        };
        if child.try_wait().map_err(|e| e.to_string())?.is_some() {
            break;
        }
        thread::sleep(Duration::from_millis(50));
    }
    Err("Ruycast could not start; inspect the profile's launcher.log.".into())
}
const LAUNCH_AGENT_LABEL: &str = "nl.viggomeesters.ruycast";
/// The job's own top-level fields from `launchctl print` output.
#[derive(Debug, PartialEq)]
pub struct LaunchJob {
    /// The profile the job pins. Only the job's own `environment` block counts;
    /// inherited and default environments are ignored. A job without
    /// RUYCAST_HOME uses the account default.
    pub profile: Option<PathBuf>,
    pub pid: Option<u64>,
    pub running: bool,
}
pub fn launch_agent_job(print: &str, account_home: impl FnOnce() -> Result<PathBuf>) -> LaunchJob {
    let (mut depth, mut in_environment) = (0usize, false);
    let (mut profile, mut pid, mut running) = (None, None, false);
    for line in print.lines().map(str::trim) {
        if line.ends_with('{') {
            in_environment = depth == 1 && line == "environment = {";
            depth += 1;
        } else if line == "}" {
            depth = depth.saturating_sub(1);
            in_environment = false;
        } else if in_environment && depth == 2 {
            for key in ["RUYCAST_HOME", "RUSTCAST_HOME"] {
                if let Some(value) = line.strip_prefix(key).and_then(|rest| rest.trim_start().strip_prefix("=>")) {
                    if profile.is_none() || key == "RUYCAST_HOME" {
                        profile = Some(PathBuf::from(value.trim()));
                    }
                }
            }
        } else if depth == 1 {
            if let Some(value) = line.strip_prefix("pid = ") {
                pid = value.trim().parse().ok();
            } else if let Some(value) = line.strip_prefix("state = ") {
                running = value.trim() == "running";
            }
        }
    }
    let profile = profile.or_else(|| account_home().ok().map(|home| home.join(".config/ruycast")));
    LaunchJob { profile, pid, running }
}
pub fn same_profile(a: &Path, b: &Path) -> bool {
    a == b || matches!((a.canonicalize(), b.canonicalize()), (Ok(x), Ok(y)) if x == y)
}
/// The production LaunchAgent's service target and job when it is loaded and
/// pins the active profile; `None` when it is not loaded or pins another
/// profile, so the CLI owns the restart itself. An inspection failure other
/// than "service not found" refuses instead of guessing.
fn launch_agent_owner(profile: &Path) -> Result<Option<(String, LaunchJob)>> {
    let service = format!("gui/{}/{LAUNCH_AGENT_LABEL}", unsafe { libc::getuid() });
    let output = Command::new("/bin/launchctl")
        .args(["print", &service])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .map_err(|e| format!("Could not inspect {service} with launchctl ({e}); Ruycast was not restarted."))?;
    // launchctl exits 113 when the service is not loaded in this domain.
    if output.status.code() == Some(113) {
        return Ok(None);
    }
    if !output.status.success() {
        return Err(format!(
            "Could not inspect {service} with launchctl ({}); Ruycast was not restarted.",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    let job = launch_agent_job(&String::from_utf8_lossy(&output.stdout), account_home);
    let Some(pinned) = job.profile.as_deref() else {
        return Err(format!("Could not resolve the profile {service} uses; Ruycast was not restarted."));
    };
    let pinned = absolute_profile(pinned, Path::new("/"))?;
    Ok(same_profile(&pinned, profile).then_some((service, job)))
}
pub fn host_pid(status: &Value) -> Option<u64> {
    (status["ok"] == true).then(|| status["result"]["pid"].as_u64()).flatten()
}
fn process_alive(pid: u64) -> bool {
    let Ok(pid) = libc::pid_t::try_from(pid) else { return false };
    pid > 1 && (unsafe { libc::kill(pid, 0) } == 0 || io::Error::last_os_error().raw_os_error() == Some(libc::EPERM))
}
const RESTART_PROBE: Duration = Duration::from_secs(5);
/// Ask the running host to quit and wait, bounded, until its socket and process are gone.
fn stop_host(old_pid: Option<u64>, socket: &Path) -> Result<()> {
    let stopped = rpc_within(json!({"op":"quit"}), RESTART_PROBE)?;
    if stopped["ok"] != true {
        return Err(stopped["error"].as_str().unwrap_or("Ruycast refused to quit.").into());
    }
    let deadline = std::time::Instant::now() + Duration::from_secs(6);
    while socket.exists() || old_pid.is_some_and(process_alive) {
        if std::time::Instant::now() >= deadline {
            return Err("Ruycast did not stop within 6 seconds; its control socket or process is still present.".into());
        }
        thread::sleep(Duration::from_millis(25));
    }
    Ok(())
}
/// Restart the LaunchAgent job and wait, bounded, for a host with a new pid.
fn kickstart_host(service: &str, old_pid: Option<u64>) -> Result<Value> {
    use std::time::Instant;
    let output = Command::new("/bin/launchctl")
        .args(["kickstart", "-k", service])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .output()
        .map_err(|e| format!("Could not run launchctl: {e}"))?;
    if !output.status.success() {
        return Err(format!(
            "launchctl kickstart failed for {service}: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(format!("Ruycast did not come back within 20 seconds after launchctl kickstart of {service}; inspect the profile's launcher.log."));
        }
        // Each probe ends before the overall deadline.
        let probe = remaining.min(Duration::from_secs(2)).max(Duration::from_millis(50));
        if let Ok(status) = rpc_within(json!({"op":"status"}), probe) {
            if host_pid(&status).is_some_and(|pid| Some(pid) != old_pid) {
                return Ok(status);
            }
        }
        thread::sleep(Duration::from_millis(50));
    }
}
/// Stop the active profile's host and start it again, through launchd when the
/// LaunchAgent owns it. With no running host this behaves like `start`.
pub fn restart_host(headless: bool) -> Result<Value> {
    let profile = root()?;
    let socket = profile.join("control.sock");
    let previous = rpc_within(json!({"op":"status"}), RESTART_PROBE).ok();
    let old_pid = previous.as_ref().and_then(host_pid);
    let unresponsive = previous.is_none() && UnixStream::connect(&socket).is_ok();
    if let Some((service, job)) = launch_agent_owner(&profile)? {
        if headless {
            return Err(format!("restart --headless is not available while the LaunchAgent {LAUNCH_AGENT_LABEL} owns this profile; run restart without --headless."));
        }
        if old_pid.is_some() && job.pid != old_pid {
            // A manually started host serves this profile while the job is
            // loaded but not serving it: stop that host before launchd starts one.
            stop_host(old_pid, &socket)?;
        } else if unresponsive && !job.running {
            return Err("Ruycast is running but not responding to status; stop it before restarting.".into());
        }
        // launchd kills the old host here, which is no crash. A host that hangs
        // or already died is one, and keeps its marker.
        let marker = profile.join(rustcast_core::RUN_MARKER);
        let recorded = std::fs::read(&marker).ok().and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok()).and_then(|run| run["pid"].as_u64());
        if old_pid.is_some() && job.pid == old_pid && recorded == old_pid {
            let _ = std::fs::remove_file(&marker);
        }
        return kickstart_host(&service, old_pid);
    }
    let headless = headless || previous.as_ref().is_some_and(|status| status["result"]["headless"] == true);
    if unresponsive {
        return Err("Ruycast is running but not responding to status; stop it before restarting.".into());
    }
    if previous.is_some() {
        stop_host(old_pid, &socket)?;
    }
    let started = |status: &Value| status["ok"] == true && !(old_pid.is_some() && host_pid(status) == old_pid);
    let status = match start_host(headless) {
        Ok(status) if started(&status) => status,
        _ => {
            // One bounded retry covers a start that raced the old host's teardown.
            thread::sleep(Duration::from_millis(250));
            start_host(headless)?
        }
    };
    if !started(&status) {
        return Err(status["error"].as_str().unwrap_or("Ruycast restart did not replace the running host.").into());
    }
    Ok(status)
}
