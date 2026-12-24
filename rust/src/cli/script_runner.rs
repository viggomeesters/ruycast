//! The hidden script supervisor the host starts; not a user command.
use crate::{home, Result};
use rustcast_core::Command as Action;
use serde_json::{json, Value};
use std::{
    io::{self, Write},
    path::PathBuf,
    time::Duration,
};

pub fn run_script(value: Value) -> Result<Value> {
    let action: Action = serde_json::from_value(value).map_err(|e| e.to_string())?;
    rustcast_core::script::run(&action, &home()?, None, || false).map(|result| result.response())
}

/// Internal two-line protocol. Keeping stdin open is the owner's lifeline;
/// its EOF cancels the independently owned script group even after host death.
pub fn supervised_script() -> Result<Value> {
    use std::os::unix::ffi::OsStringExt;
    #[derive(serde::Deserialize)]
    #[serde(rename_all = "camelCase", deny_unknown_fields)]
    struct Request {
        command: Action,
        home_bytes: Vec<u8>,
        #[serde(default)]
        admission_fd: Option<i32>,
        #[serde(default)]
        writer_identity: Option<rustcast_core::script::WriterIdentity>,
    }
    let flags = unsafe { libc::fcntl(0, libc::F_GETFL) };
    if flags < 0 || unsafe { libc::fcntl(0, libc::F_SETFL, flags | libc::O_NONBLOCK) } < 0 {
        return Err("Could not prepare script supervision.".into());
    }
    {
        let mut output = io::stdout().lock();
        writeln!(
            output,
            "{}",
            json!({"scriptSupervisor":rustcast_core::script::SUPERVISOR_VERSION,"ready":true})
        )
        .map_err(|e| e.to_string())?;
        output.flush().map_err(|e| e.to_string())?;
    }
    let receive = || -> Result<Request> {
        let deadline = std::time::Instant::now() + Duration::from_secs(3);
        let mut bytes = Vec::new();
        let mut buffer = [0u8; 16384];
        loop {
            if std::time::Instant::now() >= deadline {
                return Err("Script runner input timed out.".into());
            }
            let count = unsafe { libc::read(0, buffer.as_mut_ptr().cast(), buffer.len()) };
            if count == 0 {
                return Err("Script runner input ended before a complete command.".into());
            }
            if count < 0 {
                let error = io::Error::last_os_error();
                if !matches!(
                    error.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
                ) {
                    return Err("Script runner input failed.".into());
                }
                rustcast_core::script::wait_pipe_readiness(
                    &mut [libc::pollfd {
                        fd: 0,
                        events: libc::POLLIN,
                        revents: 0,
                    }],
                    Some(deadline),
                )
                .map_err(|_| "Script runner input failed.".to_string())?;
                continue;
            }
            let chunk = &buffer[..count as usize];
            if bytes.len() + chunk.len() > 8 * 1024 * 1024 {
                return Err("Script runner input exceeds the supported size.".into());
            }
            if let Some(newline) = chunk.iter().position(|b| *b == b'\n') {
                if newline + 1 != chunk.len() {
                    return Err("Unexpected script runner input.".into());
                }
                bytes.extend_from_slice(&chunk[..newline]);
                let request: Request =
                    serde_json::from_slice(&bytes).map_err(|_| "Invalid script runner input.")?;
                if request.home_bytes.len() > 4096 {
                    return Err("Invalid script home path.".into());
                }
                if request.home_bytes.first() != Some(&b'/') || request.home_bytes.contains(&0) {
                    return Err("Invalid script home path.".into());
                }
                return Ok(request);
            }
            bytes.extend_from_slice(chunk);
        }
    };
    let (response, capture) = match receive() {
        Err(error) => (json!({"ok":false,"error":error}), None),
        Ok(request) => {
            let home = PathBuf::from(std::ffi::OsString::from_vec(request.home_bytes));
            let admission = if let Some(fd) = request.admission_fd {
                use std::os::fd::{FromRawFd, OwnedFd};
                let flags = unsafe { libc::fcntl(fd, libc::F_GETFD) };
                if fd < 3 || flags < 0 || unsafe { libc::fcntl(fd, libc::F_SETFD, flags | libc::FD_CLOEXEC) } < 0 {
                    return Err("Invalid writer admission descriptor.".into());
                }
                Some(unsafe { OwnedFd::from_raw_fd(fd) })
            } else { None };
            rustcast_core::script::run_with_admission(&request.command, &home, None, admission, request.writer_identity, || {
                let mut byte = 0u8;
                for _ in 0..4 {
                    let count = unsafe { libc::read(0, (&mut byte as *mut u8).cast(), 1) };
                    if count >= 0 {
                        return true;
                    } // EOF or extra data cancels.
                    match io::Error::last_os_error().kind() {
                        io::ErrorKind::Interrupted => continue,
                        io::ErrorKind::WouldBlock => return false,
                        _ => return true,
                    }
                }
                true
            })
            .map(|r| (r.response(), Some(r.capture)))
            .unwrap_or_else(|error| (json!({"ok":false,"error":error}), None))
        }
    };
    // main prints this final envelope exactly once. A valid script failure is
    // a successful protocol exchange, independent of the script's exit code.
    let mut envelope = json!({"ok":true,"scriptSupervisor":rustcast_core::script::SUPERVISOR_VERSION,"capture":capture});
    envelope["response"] = response;
    Ok(envelope)
}

