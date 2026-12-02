//! Reuse the actual configuration writer over the owner-only control socket.
//! This is a bounded client, not a second configuration mutation authority.
use crate::system_search::Ticket;
use std::{
    io::{Read, Write},
    os::unix::net::UnixStream,
    path::Path,
    time::Duration,
};
pub fn reload(root: &Path, ticket: &Ticket) -> Result<(), String> {
    ticket.check()?;
    let mut stream = UnixStream::connect(root.join("control.sock"))
        .map_err(|_| "Could not reach the configuration owner.")?;
    stream
        .set_write_timeout(Some(Duration::from_millis(50)))
        .map_err(|_| "Could not prepare configuration reload.")?;
    stream
        .set_read_timeout(Some(Duration::from_millis(20)))
        .map_err(|_| "Could not prepare configuration reload.")?;
    stream.write_all(b"{\"op\":\"reload\"}\n").map_err(|_| {
        "Configuration reload result is unknown. Check configuration before retrying."
    })?;
    let mut bytes = vec![];
    let mut chunk = [0u8; 4096];
    loop {
        ticket.check().map_err(|_| {
            "Configuration reload result is unknown. Check configuration before retrying."
        })?;
        match stream.read(&mut chunk) {
            Ok(0) => {
                return Err(
                    "Configuration reload result is unknown. Check configuration before retrying."
                        .into(),
                )
            }
            Ok(n) => {
                bytes.extend_from_slice(&chunk[..n]);
                if bytes.len() > 1_048_576 {
                    return Err("Configuration reload response is too large.".into());
                }
                if let Some(end) = bytes.iter().position(|b| *b == b'\n') {
                    let response: serde_json::Value = serde_json::from_slice(&bytes[..end])
                        .map_err(|_| "Configuration reload returned an invalid response.")?;
                    return if response["ok"] == true {
                        Ok(())
                    } else {
                        Err(response["error"]
                            .as_str()
                            .unwrap_or("Configuration could not be reloaded.")
                            .into())
                    };
                }
            }
            Err(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::WouldBlock
                        | std::io::ErrorKind::TimedOut
                        | std::io::ErrorKind::Interrupted
                ) => {}
            Err(_) => {
                return Err(
                    "Configuration reload result is unknown. Check configuration before retrying."
                        .into(),
                )
            }
        }
    }
}
pub fn validate(
    command: &rustcast_core::Command,
    values: &serde_json::Value,
) -> Result<(), String> {
    if !values.is_null()
        && values
            .as_object()
            .is_none_or(|m| m.values().any(|v| !v.is_string()))
    {
        return Err("Input values must be strings.".into());
    }
    if let Some(prompt) = &command.input_prompt {
        let empty = objc2::rc::autoreleasepool(|_| {
            objc2_foundation::NSString::from_str(values["input"].as_str().unwrap_or(""))
                .stringByTrimmingCharactersInSet(
                    &objc2_foundation::NSCharacterSet::whitespaceAndNewlineCharacterSet(),
                )
                .is_empty()
        });
        if empty {
            return Err(format!("Enter {prompt}."));
        }
    }
    crate::execution::budget(command, values["input"].as_str())
}
/// Set while a restart helper spawned by this host is still running.
static RESTART_HELPER_RUNNING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// Open the profile's launcher.log the way the CLI's `start` does: no symlinks,
/// an owned regular file without hard links.
fn launcher_log(root: &Path) -> Result<std::fs::File, String> {
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
    let log = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC)
        .open(root.join("launcher.log"))
        .map_err(|error| format!("Could not open the profile's launcher.log: {error}"))?;
    let metadata = log.metadata().map_err(|error| error.to_string())?;
    if !metadata.is_file() || metadata.uid() != unsafe { libc::getuid() } || metadata.nlink() != 1 {
        return Err("Launcher log must be an owned regular file without hard links.".into());
    }
    Ok(log)
}
/// Restart this host through the bundled CLI (`ruycast restart`). The helper
/// runs in its own session so it survives this host being stopped, writes to
/// the profile's launcher.log, is pinned to this host's profile and, without
/// launchd, starts this same host binary again. Fixtures never spawn it.
pub fn restart(root: &Path, ticket: &Ticket, fixture: bool) -> Result<(), String> {
    use std::os::unix::process::CommandExt;
    use std::sync::atomic::Ordering;
    ticket.check()?;
    if fixture || cfg!(test) {
        return Ok(());
    }
    let cli = crate::supervision::discover().map_err(|_| {
        "The Ruycast command-line tool is missing. Check the app installation."
    })?;
    let host = std::env::current_exe()
        .map_err(|error| format!("Could not locate the running Ruycast binary: {error}"))?;
    let log = launcher_log(root)?;
    let error_log = log.try_clone().map_err(|error| error.to_string())?;
    if RESTART_HELPER_RUNNING
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return Err("Ruycast is already restarting.".into());
    }
    let mut command = std::process::Command::new(cli);
    command
        .arg("restart")
        .env("RUYCAST_HOME", root)
        .env_remove("RUSTCAST_HOME")
        .env("RUYCAST_APP_BINARY", host)
        .stdin(std::process::Stdio::null())
        .stdout(log)
        .stderr(error_log);
    // SAFETY: setsid is async-signal-safe and touches no Rust state.
    unsafe {
        command.pre_exec(|| {
            if libc::setsid() < 0 {
                Err(std::io::Error::last_os_error())
            } else {
                Ok(())
            }
        });
    }
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(error) => {
            RESTART_HELPER_RUNNING.store(false, Ordering::Release);
            return Err(format!("Could not start the Ruycast restart: {error}"));
        }
    };
    // Reap the helper if this host outlives it; the helper keeps running when
    // the host exits first.
    let reaper = std::thread::Builder::new()
        .name("ruycast-restart-helper".into())
        .spawn(move || {
            let _ = child.wait();
            RESTART_HELPER_RUNNING.store(false, Ordering::Release);
        });
    if reaper.is_err() {
        RESTART_HELPER_RUNNING.store(false, Ordering::Release);
    }
    Ok(())
}
