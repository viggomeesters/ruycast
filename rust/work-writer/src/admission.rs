//! Optional private admission channel for a source-bound Work mutation.
use std::{
    cell::RefCell,
    io::{Read, Write},
    os::fd::{FromRawFd, RawFd},
    os::unix::net::UnixStream,
    time::Duration,
};

const PREFIX: &str = "--ruycast-writer-grant-v1";
const REQUEST: u8 = b'W';
const ALLOW: u8 = b'A';
enum State {
    Legacy,
    Pending(UnixStream),
    Granted,
    Declined,
    Denied,
}
thread_local! { static CHANNEL: RefCell<State> = const { RefCell::new(State::Legacy) }; }

/// The explicit prefix makes old writers reject a protected invocation before
/// dispatch; ordinary writers and CLI callers retain their existing protocol.
pub(super) fn configure(args: &mut Vec<String>) -> crate::Result<()> {
    if args.first().map(String::as_str) != Some(PREFIX) {
        return Ok(());
    }
    if args.len() < 3 {
        return Err("Ongeldige writer-toestemming".into());
    }
    let fd: RawFd = args[1]
        .parse()
        .map_err(|_| "Ongeldige writer-toestemming")?;
    if fd < 3 {
        return Err("Ongeldige writer-toestemming".into());
    }
    // Check descriptor validity and stream type before taking ownership.
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFD) };
    if flags < 0 || unsafe { libc::fcntl(fd, libc::F_SETFD, flags | libc::FD_CLOEXEC) } < 0 {
        return Err("Ongeldige writer-toestemming".into());
    }
    let mut kind: libc::c_int = 0;
    let mut len = std::mem::size_of_val(&kind) as libc::socklen_t;
    if unsafe {
        libc::getsockopt(
            fd,
            libc::SOL_SOCKET,
            libc::SO_TYPE,
            (&raw mut kind).cast(),
            &raw mut len,
        )
    } != 0
        || kind != libc::SOCK_STREAM
        || len as usize != std::mem::size_of_val(&kind)
    {
        return Err("Ongeldige writer-toestemming".into());
    }
    let socket = unsafe { UnixStream::from_raw_fd(fd) };
    socket
        .peer_addr()
        .map_err(|_| "Ongeldige writer-toestemming")?;
    socket
        .set_read_timeout(Some(Duration::from_secs(60)))
        .map_err(|_| "Ongeldige writer-toestemming")?;
    socket
        .set_write_timeout(Some(Duration::from_secs(60)))
        .map_err(|_| "Ongeldige writer-toestemming")?;
    args.drain(..2);
    if args.len() != 4 || args[0] != "task-active" || !crate::is_status(&args[1]) {
        return Err("Writer-toestemming past niet bij deze opdracht".into());
    }
    CHANNEL.with(|slot| *slot.borrow_mut() = State::Pending(socket));
    Ok(())
}

pub(super) fn request() -> crate::Result<()> {
    CHANNEL.with(|slot| {
        let mut state = slot.borrow_mut();
        let mut socket = match std::mem::replace(&mut *state, State::Denied) {
            State::Legacy => {
                *state = State::Legacy;
                return Ok(());
            }
            State::Granted => {
                *state = State::Granted;
                return Ok(());
            }
            State::Pending(socket) => socket,
            State::Declined | State::Denied => {
                return Err("Work-schrijfactie is vóór toelating geweigerd".into());
            }
        };
        socket
            .write_all(&[REQUEST])
            .map_err(|_| "Work-schrijfactie is vóór toelating afgebroken")?;
        let mut response = [0];
        socket
            .read_exact(&mut response)
            .map_err(|_| "Work-schrijfactie is vóór toelating afgebroken")?;
        if response != [ALLOW] {
            return Err("Work-schrijfactie is vóór toelating geweigerd".into());
        }
        *state = State::Granted;
        Ok(())
    })
}

/// An action that is no status change keeps its own cancellation contract.
pub(super) fn decline() -> crate::Result<()> {
    CHANNEL.with(|slot| {
        let mut state = slot.borrow_mut();
        if matches!(*state, State::Pending(_))
            && let State::Pending(mut socket) = std::mem::replace(&mut *state, State::Declined)
            && socket.write_all(b"D").is_err()
        {
            *state = State::Denied;
            return Err("Taakactie is vóór toelating afgebroken".into());
        }
        Ok(())
    })
}
pub(super) fn was_granted() -> bool {
    CHANNEL.with(|slot| matches!(*slot.borrow(), State::Granted))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::fd::IntoRawFd;
    #[test]
    fn explicit_capability_accepts_only_allow_and_closes_before_children() {
        let (client, mut server) = UnixStream::pair().unwrap();
        let mut args = vec![
            PREFIX.into(),
            client.into_raw_fd().to_string(),
            "task-active".into(),
            "todo".into(),
            "id".into(),
            "".into(),
        ];
        configure(&mut args).unwrap();
        assert_eq!(args, ["task-active", "todo", "id", ""]);
        let host = std::thread::spawn(move || {
            let mut b = [0];
            server.read_exact(&mut b).unwrap();
            assert_eq!(b, [REQUEST]);
            server.write_all(&[ALLOW]).unwrap();
        });
        request().unwrap();
        request().unwrap();
        let mut response = super::super::failure_response(&args, "Fictieve fout");
        super::super::annotate_admitted_failure(&args, "Fictieve fout", &mut response);
        assert!(
            response["detail"]
                .as_str()
                .unwrap()
                .contains("kan al begonnen zijn")
        );
        host.join().unwrap();
    }
    #[test]
    fn eof_and_invalid_reply_refuse_admission() {
        for reply in [None, Some(b'X')] {
            let (client, mut server) = UnixStream::pair().unwrap();
            let mut args = vec![
                PREFIX.into(),
                client.into_raw_fd().to_string(),
                "task-active".into(),
                "todo".into(),
                "id".into(),
                "".into(),
            ];
            configure(&mut args).unwrap();
            let host = std::thread::spawn(move || {
                let mut b = [0];
                server.read_exact(&mut b).unwrap();
                if let Some(reply) = reply {
                    server.write_all(&[reply]).unwrap();
                }
            });
            assert!(request().is_err());
            assert!(request().is_err(), "a refused invocation stays refused");
            host.join().unwrap();
        }
    }
    #[test]
    fn invalid_and_non_stream_descriptors_are_rejected_without_admission() {
        use std::os::unix::net::UnixDatagram;
        let (datagram, _peer) = UnixDatagram::pair().unwrap();
        let fd = datagram.into_raw_fd();
        let mut args = vec![PREFIX.into(), fd.to_string(), "task-active".into()];
        assert!(configure(&mut args).is_err());
        assert_eq!(unsafe { libc::close(fd) }, 0);
        let mut invalid = vec![PREFIX.into(), "999999".into(), "task-active".into()];
        assert!(configure(&mut invalid).is_err());
    }
}
