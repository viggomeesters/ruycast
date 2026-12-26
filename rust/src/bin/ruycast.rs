#[path = "../private_storage.rs"]
mod private_storage;
#[path = "../cli/mod.rs"]
mod cli;
use serde_json::{json, Value};
use std::{
    env,
    fs::OpenOptions,
    io::{BufRead, BufReader, Read, Write},
    os::unix::{fs::OpenOptionsExt, net::UnixStream},
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};
type Result<T> = std::result::Result<T, String>;
fn selected_home(value:Option<std::ffi::OsString>,fallback:impl FnOnce()->Result<PathBuf>)->Result<PathBuf>{
    value.filter(|v|!v.is_empty()).map(PathBuf::from).map(Ok).unwrap_or_else(fallback)
}
fn account_home()->Result<PathBuf>{
    use std::os::unix::ffi::OsStrExt;
    let mut size=16384;
    loop {
        let mut buffer=vec![0u8;size];let mut record=std::mem::MaybeUninit::<libc::passwd>::uninit();let mut found=std::ptr::null_mut();
        let code=unsafe{libc::getpwuid_r(libc::getuid(),record.as_mut_ptr(),buffer.as_mut_ptr().cast(),buffer.len(),&mut found)};
        if code==libc::ERANGE&&size<1024*1024 {size*=2;continue;}
        if code!=0||found.is_null(){return Err("Cannot determine the home directory for the default Ruycast profile.".into());}
        let record=unsafe{record.assume_init()};if record.pw_dir.is_null(){return Err("The account home directory is unavailable.".into());}
        let bytes=unsafe{std::ffi::CStr::from_ptr(record.pw_dir)}.to_bytes();
        let path=PathBuf::from(std::ffi::OsStr::from_bytes(bytes));
        return if path.is_absolute(){Ok(path)}else{Err("The account home directory must be absolute.".into())};
    }
}
fn home() -> Result<PathBuf> { selected_home(env::var_os("HOME"),account_home) }
fn root() -> Result<PathBuf> {
    let path = env::var_os("RUYCAST_HOME")
        .or_else(|| env::var_os("RUSTCAST_HOME"))
        .map(|v|Ok(PathBuf::from(v)))
        .unwrap_or_else(|| home().map(|p|p.join(".config/ruycast")))?;
    absolute_profile(&path, &env::current_dir().map_err(|e| e.to_string())?)
}
fn absolute_profile(path: &Path, cwd: &Path) -> Result<PathBuf> {
    use std::os::unix::ffi::OsStrExt;
    if path.as_os_str().is_empty() || path.to_str().is_none() || path.as_os_str().as_bytes().contains(&0) {
        return Err("Choose a nonempty UTF-8 profile path without NUL characters.".into());
    }
    let path = if path.is_absolute() {path.to_owned()} else {cwd.join(path)};
    if !path.is_absolute() || path.components().any(|p| p == std::path::Component::ParentDir) {
        return Err("Choose an absolute profile path without '..' components.".into());
    }
    Ok(path.components().collect())
}
fn config_override() -> Result<Option<String>> {
    env::var_os("RUYCAST_CONFIG_DIR")
        .or_else(|| env::var_os("RUSTCAST_CONFIG_DIR"))
        .map(|value| value.into_string().map_err(|_| "Choose a UTF-8 configuration folder path.".into()))
        .transpose()
}
fn absolute_directory(value: &str) -> Result<PathBuf> {
    let path = if value == "~" {
        home()?
    } else if let Some(tail) = value.strip_prefix("~/") {
        home()?.join(tail)
    } else {
        PathBuf::from(value)
    };
    if !path.is_absolute() || value.contains(['\n', '\r']) {
        return Err("Choose an absolute configuration folder path.".into());
    }
    if path
        .components()
        .any(|part| matches!(part, std::path::Component::ParentDir))
    {
        return Err("Choose a configuration folder without '..' components.".into());
    }
    Ok(path.components().collect())
}
fn config_directory() -> Result<PathBuf> {
    let root = root()?;
    if let Some(value) = config_override()? {
        if !value.is_empty() {
            return absolute_directory(&value);
        }
    }
    let selector = root.join("config-location.json");
    if !selector.exists() {
        return Ok(root);
    }
    let value = parse(&read(&selector)?)?;
    absolute_directory(
        value["directory"]
            .as_str()
            .ok_or("Invalid configuration location; fix config-location.json.")?,
    )
}
fn relocate_config(path: &str) -> Result<Value> {
    absolute_directory(path)?;
    if config_override()?.is_some_and(|v| !v.is_empty()) {
        return Err(
            "RUYCAST_CONFIG_DIR controls this configuration. Change or unset it first.".into(),
        );
    }
    if root()?.join("control.sock").exists() {
        return rpc(json!({"op":"config.directory","directory":path}));
    }
    let output = Command::new(binary()?)
        .args(["--set-config-directory", path])
        .env("RUYCAST_HOME", root()?)
        .output()
        .map_err(|e| e.to_string())?;
    let value = parse(&output.stdout).map_err(|_| {
        format!(
            "Could not change configuration folder: {}",
            String::from_utf8_lossy(&output.stderr)
        )
    })?;
    Ok(value)
}
fn private_dir(p: &Path) -> Result<()> {
    private_storage::secure_directory(p)
}
fn read(p: &Path) -> Result<Vec<u8>> {
    let mut file=OpenOptions::new().read(true).custom_flags(libc::O_NONBLOCK|libc::O_CLOEXEC)
        .open(p).map_err(|e|format!("{}: {e}",p.display()))?;
    if !file.metadata().map_err(|e|e.to_string())?.is_file(){return Err("Expected a regular configuration file.".into());}
    let mut bytes=Vec::new();file.read_to_end(&mut bytes).map_err(|e|e.to_string())?;Ok(bytes)
}
fn parse(bytes: &[u8]) -> Result<Value> {
    serde_json::from_slice(bytes).map_err(|e| e.to_string())
}
fn atomically(p: &Path, bytes: &[u8]) -> Result<()> {
    private_storage::write(p, bytes, true)
}
fn rpc(payload: Value) -> Result<Value> {
    rpc_within(payload, Duration::from_secs(312))
}
/// The app behind the private socket, for a server that ends its own calls.
struct RunningApp;
impl cli::mcp::App for RunningApp {
    fn ask(&self, request: Value, opened: &dyn Fn(UnixStream)) -> Result<Value> {
        rpc_opened(request, Duration::from_secs(312), opened)
    }
}
fn rpc_within(payload: Value, timeout: Duration) -> Result<Value> {
    rpc_opened(payload, timeout, &|_| ())
}
fn rpc_opened(payload: Value, timeout: Duration, opened: &dyn Fn(UnixStream)) -> Result<Value> {
    let mut s = UnixStream::connect(root()?.join("control.sock")).map_err(|e| {
        format!("Ruycast is not running or its socket is unavailable ({e}). Run: ruycast start")
    })?;
    s.set_read_timeout(Some(timeout))
        .map_err(|e| e.to_string())?;
    opened(s.try_clone().map_err(|e| e.to_string())?);
    writeln!(s, "{payload}").map_err(|e| e.to_string())?;
    let mut line = String::new();
    BufReader::new(s)
        .take(256 * 1024 * 1024)
        .read_line(&mut line)
        .map_err(|e| e.to_string())?;
    if !line.ends_with('\n') {
        return Err("Ruycast disconnected or its response exceeded 256 MiB.".into());
    }
    parse(line.as_bytes())
}
fn binary_candidates(exe:&Path,explicit:Option<PathBuf>,source:&Path)->Vec<PathBuf>{
    let target=if cfg!(target_arch="aarch64"){"aarch64-apple-darwin"}else{"x86_64-apple-darwin"};
    [
        explicit,
        exe.parent()
            .and_then(|p| p.parent())
            .map(|p| p.join("MacOS/RuycastApp")),
        Some(PathBuf::from(
            "/Applications/Ruycast.app/Contents/MacOS/RuycastApp",
        )),
        Some(source.join(format!(".build/full-rust-release/native/{target}/release/ruycast-native"))),
        Some(source.join("rust-native/.build/release/ruycast-native")),
        Some(source.join("rust-native/.build/debug/ruycast-native")),
    ].into_iter().flatten().collect()
}
fn binary() -> Result<PathBuf> {
    let exe=env::current_exe().map_err(|e|e.to_string())?;
    let source=Path::new(env!("CARGO_MANIFEST_DIR")).parent().ok_or("Rust source root unavailable.")?;
    binary_candidates(&exe,env::var_os("RUYCAST_APP_BINARY").or_else(||env::var_os("RUSTCAST_APP_BINARY")).map(PathBuf::from),source)
        .into_iter()
        .find(|p| p.is_file())
        .ok_or("Ruycast app is not installed or built. Build the Rust host or install the matching Ruycast app.".into())
}
/// Private protocol between the host and its script runner: always one JSON line.
fn script_runner(args: &[String]) -> Option<Result<Value>> {
    match args.first().map(String::as_str) {
        Some("__run-script") => Some((|| {
            let mut data = String::new();
            std::io::stdin().take(2 * 1024 * 1024).read_to_string(&mut data).map_err(|e| e.to_string())?;
            cli::script_runner::run_script(parse(data.as_bytes())?)
        })()),
        Some("__run-script-supervised") if args.len() == 1 => Some(cli::script_runner::supervised_script()),
        _ => None,
    }
}
fn main() {
    let args = env::args().skip(1).collect::<Vec<_>>();
    let code = match script_runner(&args) {
        Some(result) => {
            let result = result.unwrap_or_else(|e| json!({"ok":false,"error":e}));
            println!("{result}");
            i32::from(result["ok"] != true)
        }
        None => cli::dispatch::main(&args),
    };
    if code != 0 {
        std::process::exit(code)
    }
}
#[cfg(test)]mod startup_discovery_tests{
    use super::*;
    use cli::{clipboard_import::{clipboard_import_request, ImportReader}, host::{host_pid, launch_agent_job, same_profile, LaunchJob}, library::list_request};
    use rustcast_core::{default_config, validate};
    use sha2::{Digest, Sha256};
    use std::{fs, io, process::Stdio, thread};
    #[test]
    fn library_lists_use_an_uncapped_search_of_their_own_kind_and_forward_the_query() {
        assert_eq!(
            list_request("snippets", ""),
            json!({"op":"search","query":"","mode":"snippets","limit":0})
        );
        assert_eq!(
            list_request("quicklinks", "needle"),
            json!({"op":"search","query":"needle","mode":"quicklinks","limit":0})
        );
    }
    fn wait_owned_cli_output(mut child:std::process::Child,timeout:Duration,max_output_bytes:usize)->io::Result<std::process::Output>{
        use std::{io::{Error,ErrorKind},os::fd::AsRawFd,time::Instant};
        let deadline=Instant::now()+timeout;
        let result=(||->io::Result<std::process::Output>{
            let mut stdout=child.stdout.take().ok_or_else(||Error::other("Owned CLI stdout unavailable"))?;
            let mut stderr=child.stderr.take().ok_or_else(||Error::other("Owned CLI stderr unavailable"))?;
            for fd in [stdout.as_raw_fd(),stderr.as_raw_fd()] {
                let flags=unsafe{libc::fcntl(fd,libc::F_GETFL)};
                if flags<0||unsafe{libc::fcntl(fd,libc::F_SETFL,flags|libc::O_NONBLOCK)}<0 {return Err(Error::last_os_error());}
            }
            let mut output=[Vec::new(),Vec::new()];let mut eof=[false,false];let mut oversized=false;let mut status=None;
            loop {
                for (index,pipe) in [&mut stdout as &mut dyn io::Read,&mut stderr as &mut dyn io::Read].into_iter().enumerate() {
                    if eof[index] {continue;}
                    for _ in 0..8 {
                        let mut buffer=[0u8;8192];
                        match pipe.read(&mut buffer) {
                            Ok(0)=>{eof[index]=true;break;}
                            Ok(count)=>{
                                let remaining=max_output_bytes.saturating_sub(output[index].len());
                                let retained=count.min(remaining);
                                output[index].extend_from_slice(&buffer[..retained]);
                                oversized|=retained<count;
                            }
                            Err(error) if error.kind()==ErrorKind::WouldBlock=>break,
                            Err(error) if error.kind()==ErrorKind::Interrupted=>continue,
                            Err(error)=>return Err(error),
                        }
                    }
                }
                if status.is_none(){status=child.try_wait()?;}
                if let Some(status)=status.filter(|_|eof[0]&&eof[1]) {
                    if oversized{return Err(Error::other("Owned CLI output exceeds its explicit per-stream limit"));}
                    return Ok(std::process::Output{status,stdout:std::mem::take(&mut output[0]),stderr:std::mem::take(&mut output[1])});
                }
                if Instant::now()>=deadline{return Err(Error::new(ErrorKind::TimedOut,"Owned CLI operation deadline expired"));}
                let mut descriptors=[
                    libc::pollfd{fd:if eof[0]{-1}else{stdout.as_raw_fd()},events:libc::POLLIN,revents:0},
                    libc::pollfd{fd:if eof[1]{-1}else{stderr.as_raw_fd()},events:libc::POLLIN,revents:0},
                ];
                rustcast_core::script::wait_pipe_readiness(&mut descriptors,Some(deadline))?;
            }
        })();
        if result.is_err(){if matches!(child.try_wait(),Ok(None)){let _=child.kill();}let _=child.wait();}
        result
    }
    fn wait_socket(fd: libc::c_int, events: libc::c_short, deadline: std::time::Instant) -> io::Result<()> {
        loop {
            let remaining = deadline.saturating_duration_since(std::time::Instant::now());
            if remaining.is_zero() {
                return Err(io::Error::new(io::ErrorKind::TimedOut, "Unix socket deadline expired"));
            }
            let timeout = remaining.as_millis().saturating_add(1).min(i32::MAX as u128) as i32;
            let mut descriptor = libc::pollfd { fd, events, revents: 0 };
            let result = unsafe { libc::poll(&mut descriptor, 1, timeout) };
            if std::time::Instant::now() >= deadline {
                return Err(io::Error::new(io::ErrorKind::TimedOut, "Unix socket deadline expired"));
            }
            if result > 0 {
                if descriptor.revents & libc::POLLNVAL != 0 {
                    return Err(io::Error::from_raw_os_error(libc::EBADF));
                }
                if descriptor.revents & (events | libc::POLLERR | libc::POLLHUP) != 0 {
                    return Ok(());
                }
            } else if result == 0 {
                return Err(io::Error::new(io::ErrorKind::TimedOut, "Unix socket deadline expired"));
            } else {
                let error = io::Error::last_os_error();
                if error.kind() != io::ErrorKind::Interrupted {
                    return Err(error);
                }
            }
        }
    }
    fn connect_socket_until(path: &Path, deadline: std::time::Instant) -> io::Result<UnixStream> {
        use std::os::{fd::FromRawFd, unix::ffi::OsStrExt};
        let fd = unsafe { libc::socket(libc::AF_UNIX, libc::SOCK_STREAM, 0) };
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        let stream = unsafe { UnixStream::from_raw_fd(fd) };
        stream.set_nonblocking(true)?;
        #[cfg(target_os = "macos")]
        let one: libc::c_int = 1;
        #[cfg(target_os = "macos")]
        if unsafe {
            libc::setsockopt(
                fd,
                libc::SOL_SOCKET,
                libc::SO_NOSIGPIPE,
                (&one as *const libc::c_int).cast(),
                std::mem::size_of_val(&one) as libc::socklen_t,
            )
        } < 0
        {
            return Err(io::Error::last_os_error());
        }
        let mut address: libc::sockaddr_un = unsafe { std::mem::zeroed() };
        let bytes = path.as_os_str().as_bytes();
        if bytes.is_empty() || bytes.contains(&0) || bytes.len() >= address.sun_path.len() {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "Invalid Unix socket path"));
        }
        let address_len = std::mem::offset_of!(libc::sockaddr_un, sun_path) + bytes.len() + 1;
        if address_len > u8::MAX as usize {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "Invalid Unix socket path"));
        }
        #[cfg(target_os = "macos")]
        {
            address.sun_len = address_len as u8;
        }
        address.sun_family = libc::AF_UNIX as libc::sa_family_t;
        for (destination, source) in address.sun_path.iter_mut().zip(bytes) {
            *destination = *source as libc::c_char;
        }
        let result = unsafe {
            libc::connect(
                fd,
                (&address as *const libc::sockaddr_un).cast(),
                address_len as libc::socklen_t,
            )
        };
        if result < 0 {
            let error = io::Error::last_os_error();
            if error.raw_os_error() != Some(libc::EINPROGRESS)
                && error.raw_os_error() != Some(libc::EINTR)
                && error.raw_os_error() != Some(libc::EAGAIN)
            {
                return Err(error);
            }
            wait_socket(fd, libc::POLLOUT, deadline)?;
            let mut socket_error: libc::c_int = 0;
            let mut length = std::mem::size_of_val(&socket_error) as libc::socklen_t;
            if unsafe {
                libc::getsockopt(
                    fd,
                    libc::SOL_SOCKET,
                    libc::SO_ERROR,
                    (&mut socket_error as *mut libc::c_int).cast(),
                    &mut length,
                )
            } < 0
            {
                return Err(io::Error::last_os_error());
            }
            if socket_error != 0 {
                return Err(io::Error::from_raw_os_error(socket_error));
            }
        }
        if std::time::Instant::now() >= deadline {
            return Err(io::Error::new(io::ErrorKind::TimedOut, "Unix socket deadline expired"));
        }
        Ok(stream)
    }
    fn unix_request_until(path: &Path, request: &[u8], timeout: Duration) -> io::Result<Vec<u8>> {
        use std::os::fd::AsRawFd;
        let deadline = std::time::Instant::now() + timeout;
        let stream = connect_socket_until(path, deadline)?;
        let mut written = 0;
        while written < request.len() {
            if std::time::Instant::now() >= deadline {
                return Err(io::Error::new(io::ErrorKind::TimedOut, "Unix socket deadline expired"));
            }
            let count = unsafe {
                libc::send(
                    stream.as_raw_fd(),
                    request[written..].as_ptr().cast(),
                    request.len() - written,
                    0,
                )
            };
            if count > 0 {
                written += count as usize;
            } else if count == 0 {
                return Err(io::Error::new(io::ErrorKind::WriteZero, "Unix socket closed while writing"));
            } else {
                let error = io::Error::last_os_error();
                if error.kind() == io::ErrorKind::WouldBlock {
                    wait_socket(stream.as_raw_fd(), libc::POLLOUT, deadline)?;
                } else if error.kind() != io::ErrorKind::Interrupted {
                    return Err(error);
                }
            }
        }
        let mut response = Vec::new();
        loop {
            wait_socket(stream.as_raw_fd(), libc::POLLIN, deadline)?;
            let mut byte = 0u8;
            let count = unsafe {
                libc::recv(stream.as_raw_fd(), (&mut byte as *mut u8).cast(), 1, 0)
            };
            if count == 1 {
                response.push(byte);
                if byte == b'\n' {
                    if std::time::Instant::now() >= deadline {
                        return Err(io::Error::new(io::ErrorKind::TimedOut, "Unix socket deadline expired"));
                    }
                    return Ok(response);
                }
                if response.len() > 8192 {
                    return Err(io::Error::new(io::ErrorKind::InvalidData, "Unix response exceeds 8192 bytes"));
                }
            } else if count == 0 {
                return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "Unix socket closed before newline"));
            } else {
                let error = io::Error::last_os_error();
                if error.kind() != io::ErrorKind::WouldBlock
                    && error.kind() != io::ErrorKind::Interrupted
                {
                    return Err(error);
                }
            }
        }
    }
    fn bound_test_binary(path_key:&str,sha_key:&str)->(PathBuf,String) {
        let path=PathBuf::from(env::var_os(path_key).unwrap_or_else(||panic!("Builder must supply {path_key}")));
        let sha=env::var(sha_key).unwrap_or_else(|_|panic!("Builder must supply {sha_key}"));
        assert!(path.is_absolute()&&fs::symlink_metadata(&path).unwrap().is_file(),"Builder-bound binary must be an absolute regular file");
        assert!(sha.len()==64&&sha.bytes().all(|b|b.is_ascii_digit()||(b'a'..=b'f').contains(&b)),"Expected builder-bound lowercase SHA256");
        assert_test_binary(&path,&sha);(path,sha)
    }
    fn assert_test_binary(path:&Path,sha:&str) {
        assert_eq!(format!("{:x}",Sha256::digest(fs::read(path).unwrap())),sha,"Builder-bound binary changed");
    }
    #[test]
    fn clipboard_import_refuses_owned_fifo_without_waiting_for_a_writer() {
        use std::os::unix::{ffi::OsStrExt, fs::DirBuilderExt};
        struct Cleanup(PathBuf);
        impl Drop for Cleanup { fn drop(&mut self) { let _ = fs::remove_dir_all(&self.0); } }
        struct OwnedChild(std::process::Child);
        impl Drop for OwnedChild { fn drop(&mut self) { if self.0.try_wait().ok().flatten().is_none() { let _ = self.0.kill(); } let _ = self.0.wait(); } }
        let parent=PathBuf::from(env::var_os("RUYCAST_NATIVE_TEST_FIXTURE_DIR").expect("Explicit owned fixture parent required"));
        assert!(parent.is_absolute() && fs::symlink_metadata(&parent).unwrap().is_dir());
        let path=parent.join(format!("cli-fifo-{}",std::process::id()));
        fs::DirBuilder::new().mode(0o700).create(&path).unwrap();
        let owned=Cleanup(path);
        let fifo=owned.0.join("clipboard.json");
        let raw=std::ffi::CString::new(fifo.as_os_str().as_bytes()).unwrap();
        assert_eq!(unsafe{libc::mkfifo(raw.as_ptr(),0o600)},0);
        let binary=PathBuf::from(env::var_os("RUYCAST_TEST_CLI").expect("Explicit freshly built validation CLI required"));
        assert!(binary.is_absolute());
        let mut child=OwnedChild(Command::new(binary).args(["clipboard","import",&format!("@{}",fifo.display())])
            .env_clear().env("HOME",&owned.0).env("RUYCAST_HOME",owned.0.join("p")).env("PATH","/usr/bin:/bin")
            .stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap());
        let deadline=std::time::Instant::now()+Duration::from_secs(3);
        let status=loop {
            if let Some(status)=child.0.try_wait().unwrap(){break Some(status);}
            if std::time::Instant::now()>=deadline{break None;}
            thread::sleep(Duration::from_millis(5));
        };
        assert!(status.is_some(),"Clipboard @FIFO import blocked waiting for a writer before any RPC; owned child is killed/reaped by guard");
        assert_eq!(status.unwrap().code(),Some(1));
        let mut stdout=String::new();child.0.stdout.take().unwrap().read_to_string(&mut stdout).unwrap();
        let value:Value=serde_json::from_str(&stdout).unwrap();
        assert_eq!(value["ok"],false);
        assert!(value["error"].as_str().unwrap().contains("regular"),"Must reject the input type before an unrelated missing-runtime error: {value}");
        assert!(!owned.0.join("p").exists(),"Failed input must not create a profile");
    }
    #[test]
    fn clipboard_import_bounds_ast_before_allocation_without_rewriting_json() {
        let bytes=format!("[{}null]","null,".repeat(1000)).into_bytes();
        let mut input=ImportReader::new(std::io::Cursor::new(&bytes),64);
        let error=serde_json::from_reader::<_,Value>(&mut input).unwrap_err();
        assert!(error.to_string().contains("before allocation"));
        assert!(input.input.position()<(bytes.len() as u64),"Reject while consuming, before a complete oversized AST");
        let number=format!("1.{}","0".repeat(10_000));
        assert_eq!(serde_json::from_reader::<_,Value>(ImportReader::new(number.as_bytes(),8)).unwrap(),json!(1.0));
        for text in [r#""\\\\\\\"[]{}""#,r#""\u00c5\ud83d\ude00""#] {
            assert_eq!(serde_json::from_reader::<_,Value>(ImportReader::new(text.as_bytes(),64)).unwrap(),parse(text.as_bytes()).unwrap());
        }
    }
    #[test]
    fn output_that_cannot_be_written_fails_but_a_reader_that_stops_does_not() {
        use std::os::fd::OwnedFd;
        let cli=env::var_os("RUYCAST_TEST_CLI").expect("Fresh validation CLI required");
        let run=|command:&mut Command,stdout:Stdio| command.stdin(Stdio::null()).stdout(stdout).stderr(Stdio::piped()).output().unwrap();
        let target=PathBuf::from(env::var_os("RUYCAST_NATIVE_TEST_FIXTURE_DIR").expect("Owned fixture parent required")).join(format!("cli-full-{}",std::process::id()));
        // A file that may not grow refuses the write like a full disk does.
        let mut limited=Command::new(&cli);
        limited.args(["completion","bash"]);
        // SAFETY: only async-signal-safe calls between fork and exec.
        unsafe{std::os::unix::process::CommandExt::pre_exec(&mut limited,||{
            let none=libc::rlimit{rlim_cur:0,rlim_max:0};
            if libc::signal(libc::SIGXFSZ,libc::SIG_IGN)==libc::SIG_ERR||libc::setrlimit(libc::RLIMIT_FSIZE,&none)!=0{return Err(std::io::Error::last_os_error());}
            Ok(())
        });}
        let full=run(&mut limited,fs::File::create(&target).unwrap().into());
        let _=fs::remove_file(&target);
        assert_eq!(full.status.code(),Some(1));
        assert!(String::from_utf8_lossy(&full.stderr).contains("Cannot write the output"));
        let (reader,writer)=UnixStream::pair().unwrap();drop(reader);
        let stopped=run(Command::new(&cli).args(["completion","bash"]),OwnedFd::from(writer).into());
        assert_eq!(stopped.status.code(),Some(0));assert!(stopped.stderr.is_empty());
    }
    #[test]
    fn offline_cli_config_lock_refuses_link_without_creating_an_external_file() {
        use std::os::unix::fs::DirBuilderExt;
        struct Cleanup(PathBuf);
        impl Drop for Cleanup {fn drop(&mut self){let _=fs::remove_dir_all(&self.0);}}
        let parent=PathBuf::from(env::var_os("RUYCAST_NATIVE_TEST_FIXTURE_DIR").expect("Owned fixture parent required"));
        assert!(parent.is_absolute());
        let base=parent.join(format!("cli-lock-{}",std::process::id()));
        fs::DirBuilder::new().mode(0o700).create(&base).unwrap();let owned=Cleanup(base);
        fs::DirBuilder::new().mode(0o700).create(owned.0.join("p")).unwrap();
        let config=serde_json::to_vec(&default_config()).unwrap();fs::write(owned.0.join("p/config.json"),&config).unwrap();
        let outside=owned.0.join("must-not-create.lock");
        std::os::unix::fs::symlink(&outside,owned.0.join("p/config.lock")).unwrap();
        let cli=PathBuf::from(env::var_os("RUYCAST_TEST_CLI").expect("Fresh validation CLI required"));assert!(cli.is_absolute());
        let output=Command::new(cli).args(["config","set","theme","\"dark\""]).env_clear()
            .env("HOME",&owned.0).env("RUYCAST_HOME",owned.0.join("p")).env("PATH","/usr/bin:/bin")
            .stdin(Stdio::null()).output().unwrap();
        assert_eq!(output.status.code(),Some(1));assert!(output.stderr.is_empty());
        assert_eq!(serde_json::from_slice::<Value>(&output.stdout).unwrap()["ok"],false);
        assert!(!outside.exists());assert_eq!(fs::read(owned.0.join("p/config.json")).unwrap(),config);
    }
    #[test]
    fn clipboard_import_keeps_large_pretty_exports_and_checks_compact_wire_and_input_types() {
        use std::os::unix::fs::{DirBuilderExt,PermissionsExt,symlink};
        struct Cleanup(PathBuf);
        impl Drop for Cleanup { fn drop(&mut self) { let _=fs::remove_dir_all(&self.0); } }
        let parent=PathBuf::from(env::var_os("RUYCAST_NATIVE_TEST_FIXTURE_DIR").expect("Explicit owned fixture parent required"));
        assert!(parent.is_absolute());
        let path=parent.join(format!("cli-import-{}",std::process::id()));
        fs::DirBuilder::new().mode(0o700).create(&path).unwrap();let owned=Cleanup(path);
        let items=json!([{"id":"raycast-owned","text":"Owned Å","source":"owned","date":"2026-11-01T00:00:00Z"}]);
        let expected=json!({"op":"clipboard.import","items":items});
        assert_eq!(clipboard_import_request(&items.to_string()).unwrap(),expected,"Full JSON argv contract");
        let file=owned.0.join("pretty.json");
        let pretty=format!("{}{}", " ".repeat(1_048_577),serde_json::to_string_pretty(&items).unwrap().replace('Å',"\\u00c5"));
        fs::write(&file,pretty).unwrap();
        fs::set_permissions(&file,fs::Permissions::from_mode(0o400)).unwrap();
        assert!(fs::metadata(&file).unwrap().len()>1_048_576);
        assert_eq!(clipboard_import_request(&format!("@{}",file.display())).unwrap(),expected,"Raw whitespace/escapes above 1 MiB must not reject a valid compact request");
        let link=owned.0.join("linked.json");symlink(&file,&link).unwrap();
        assert!(clipboard_import_request(&format!("@{}",link.display())).is_err());
        assert!(clipboard_import_request(&format!("@{}",owned.0.display())).unwrap_err().contains("regular"));
        let oversized=owned.0.join("oversized.json");
        let sparse=fs::File::create(&oversized).unwrap();sparse.set_len(256*1024*1024+1).unwrap();
        assert!(clipboard_import_request(&format!("@{}",oversized.display())).unwrap_err().contains("256 MiB"));
        let large=json!([{"text":"x".repeat(1_048_576)}]);
        assert!(clipboard_import_request(&large.to_string()).unwrap_err().contains("1 MiB"));
        assert!(clipboard_import_request("[1 2]").is_err(),"Streaming must retain JSON token boundaries");
        assert!(!owned.0.join("p").exists());
    }
    #[test]
    #[ignore = "Requires the mandatory late CLI parity matrix route with fresh builder-bound CLI and fixture binaries"]
    fn current_cli_roundtrips_owned_headless_clipboard_files_and_json_argv_without_dry_run_effects() {
        use std::os::unix::fs::DirBuilderExt;
        struct Cleanup(PathBuf);
        impl Drop for Cleanup { fn drop(&mut self) { let _=fs::remove_dir_all(&self.0); } }
        struct OwnedChild(std::process::Child);
        impl Drop for OwnedChild { fn drop(&mut self) { if self.0.try_wait().ok().flatten().is_none() { let _=self.0.kill(); } let _=self.0.wait(); } }
        let parent=PathBuf::from(env::var_os("RUYCAST_NATIVE_TEST_FIXTURE_DIR").expect("Explicit owned fixture parent required"));
        assert!(parent.is_absolute());
        let base=parent.join(format!("cli-roundtrip-{}",std::process::id()));
        fs::DirBuilder::new().mode(0o700).create(&base).unwrap();let owned=Cleanup(base);
        fs::write(owned.0.join(".ruycast-test-fixture"),b"own-disposable-fixture-v1").unwrap();
        let apps=owned.0.join("Applications");fs::create_dir(&apps).unwrap();
        let (cli,cli_sha)=bound_test_binary("RUYCAST_CLI_PARITY_BINARY","RUYCAST_CLI_PARITY_BINARY_SHA256");
        let (host,host_sha)=bound_test_binary("RUYCAST_CLI_PARITY_HOST","RUYCAST_CLI_PARITY_HOST_SHA256");
        let run=|args:&[&str]| {
            let child=Command::new(&cli).args(args).env_clear()
                .env("HOME",&owned.0).env("RUYCAST_HOME",owned.0.join("p")).env("PATH","/usr/bin:/bin")
                .stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
            let output=wait_owned_cli_output(child,Duration::from_secs(8),1024*1024)
                .unwrap_or_else(|error|panic!("Owned CLI operation failed or exceeded its deadline: {args:?}: {error}"));
            let stdout=String::from_utf8(output.stdout).expect("CLI JSON envelope is UTF-8");
            let stderr=String::from_utf8(output.stderr).expect("CLI stderr is UTF-8");
            assert!(stderr.is_empty(),"CLI contract writes envelopes to stdout: {stderr}");
            assert_eq!(stdout.lines().count(),1,"One complete JSON envelope per command");
            let value:Value=serde_json::from_str(&stdout).unwrap();
            assert!(matches!((output.status.code(),value["ok"]==true),(Some(0),true)|(Some(1|2),false)),"JSON/exit contract: {value}");
            // Shown when a later assertion fails.
            println!("{args:?}: {value}");
            value
        };
        // The socket file is there just before the host listens on it, so the
        // file alone does not say that a command gets an answer.
        let answering=|server:&mut OwnedChild| {
            let deadline=std::time::Instant::now()+Duration::from_secs(5);
            loop {
                let status=run(&["status"]);
                if status["ok"]==true {return status;}
                assert!(status["error"].as_str().unwrap().contains("socket is unavailable"),"{status}");
                assert!(server.0.try_wait().unwrap().is_none(),"Owned headless fixture failed to start");
                assert!(std::time::Instant::now()<deadline,"{status}");
                thread::sleep(Duration::from_millis(5));
            }
        };
        assert_eq!(run(&["config","init"])["ok"],true);
        assert_eq!(run(&["config","set","theme","\"light\""])["ok"],true,"Healthy offline lock/edit path");
        assert_eq!(run(&["config","validate"])["ok"],true);
        let mut config=default_config();
        config["commands"]=json!([{"id":"owned.cli","title":"Owned CLI command","kind":"script","target":host,"arguments":["fake","echo",owned.0.join("must-not-run"),"owned"],"aliases":["owned-alias"]}]);
        fs::write(owned.0.join("p/config.json"),serde_json::to_vec(&config).unwrap()).unwrap();
        let mut server=OwnedChild(Command::new(&host).args(["host",owned.0.to_str().unwrap()]).env_clear()
            .env("HOME",&owned.0).env("RUYCAST_NATIVE_TEST_APP_ROOTS",json!([apps]).to_string()).env("PATH","/usr/bin:/bin")
            .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped()).spawn().unwrap());
        let status=answering(&mut server);assert_eq!(status["result"]["headless"],true);
        for key in ["version","name","profile","configPath","configDirectory","snippetExpansion","keyboard","hyper","modifierTaps","theme","health"] {
            assert!(status["result"][key].is_string(),"Original status string field missing: {key}: {status}");
        }
        for key in ["headless","clipboardEnabled","clipboardPaused","accessibility","inputMonitoring","separateCommandKeys","menuBarVisible"] {
            assert!(status["result"][key].is_boolean(),"Original status boolean field missing: {key}: {status}");
        }
        for key in ["pid","commands","discoveredApps","clipboardCount"] {
            assert!(status["result"][key].as_u64().is_some(),"Original status count field missing: {key}: {status}");
        }
        assert!(status["result"]["hotkeyWarnings"].is_array());
        for key in ["configError","clipboardCleanupError"] { assert!(status["result"][key].is_null()||status["result"][key].is_string()); }
        assert!(["healthy","needs-attention"].iter().any(|s|status["result"]["health"]==*s));
        assert_eq!(status["result"]["profile"],owned.0.join("p").to_string_lossy().as_ref());
        assert_eq!(run(&["config","set","theme","\"dark\""])["ok"],true,"Healthy live activation still uses the one owner");
        let expected_ranking = json!({"entries":0,"limit":512,"retentionDays":90,"queries":{"entries":0,"limit":512,"retentionDays":90}});
        for args in [vec!["search-ranking"], vec!["search-ranking", "summary"]] {
            let summary = run(&args);
            assert_eq!(summary["ok"], true);
            assert_eq!(summary["result"], expected_ranking);
        }
        assert_eq!(run(&["search-ranking", "reset"])["ok"], false);
        assert_eq!(run(&["search-ranking", "summary", "unexpected"])["ok"], false);
        let ranking_reset = run(&["search-ranking", "reset", "--confirm"]);
        assert_eq!(ranking_reset["ok"], true);
        assert_eq!(ranking_reset["result"]["entries"], 0);
        assert_eq!(run(&["run","owned-alias","--dry-run"])["dryRun"],true);
        assert!(!owned.0.join("must-not-run").exists());assert_eq!(run(&["usage"])["result"],json!({}));
        let snippet=json!({"id":"snippet.test","title":"Greeting","kind":"snippet","target":"Hello {cursor}","keyword":";hello"});
        assert_eq!(run(&["snippets","add",&snippet.to_string()])["ok"],true);
        let snippets=run(&["snippets","list"]);
        assert_eq!(snippets["result"].as_array().unwrap().iter().map(|row|row["id"].as_str().unwrap()).collect::<Vec<_>>(),vec!["snippet.test"]);
        assert_eq!(run(&["search",";hello"])["result"][0]["id"],"snippet.test");
        let link=json!({"id":"link.test","title":"Find","kind":"url","target":"https://example.com/?q={query}","aliases":["find-test"]});
        assert_eq!(run(&["quicklinks","add",&link.to_string()])["ok"],true);
        assert_eq!(run(&["quicklinks","list","find-test"])["result"][0]["target"],link["target"]);
        let input_marker=owned.0.join("literal-input-runs");
        let input=json!({"id":"test.input","title":"Input","kind":"script","target":host,"arguments":["fake","echo",input_marker,"{input}"],"inputPrompt":"Text"});
        assert_eq!(run(&["config","add",&input.to_string()])["ok"],true);
        assert_eq!(run(&["run","test.input"])["ok"],false);
        assert!(!input_marker.exists());
        let literal="literal $(do not run)\nΩ";
        assert_eq!(run(&["run","test.input","--input",&json!({"input":literal}).to_string()])["result"]["stdout"],literal);
        assert_eq!(run(&["run","test.input","--input","123"])["result"]["stdout"],"123");
        assert_eq!(fs::read_to_string(&input_marker).unwrap(),"run\nrun\n");
        assert_eq!(run(&["snippets","remove","snippet.test"])["ok"],true);
        assert_eq!(run(&["snippets","list"])["result"],json!([]));
        assert_eq!(run(&["config","set","snippetExpansionEnabled","true"])["ok"],true);
        assert_eq!(run(&["config","get"])["result"]["snippetExpansionEnabled"],true);
        // Original CLI conjuncts use the real frontend and the same owned
        // headless owner; none executes a snippet, URL, app or hotkey.
        {
            assert_eq!(run(&["config","set","theme","\"light\""])["ok"],true);
            let rich=json!({"id":"test.rich-snippet","title":"Rich fixture","kind":"snippet","target":"Hello\n\n[Guide](https://example.com/?a=1&b=2)","keyword":";fixture-rich","snippetOutput":"teams"});
            assert_eq!(run(&["config","add",&rich.to_string()])["ok"],true);
            for unrelated_save in [false,true] {
                if unrelated_save {assert_eq!(run(&["config","set","theme","\"dark\""])["ok"],true);}
                let current=run(&["config","get"]);
                let saved=current["result"]["commands"].as_array().unwrap().iter().find(|c|c["id"]==rich["id"]).unwrap();
                assert_eq!(saved["snippetOutput"],"teams");
                assert_eq!(saved["target"],rich["target"]);
            }
            let before=run(&["config","get"])["sha256"].clone();
            let mut invalid=rich.clone();invalid["id"]=json!("test.bad-output");invalid["keyword"]=json!(";bad-output");invalid["snippetOutput"]=json!("unknown");
            assert_eq!(run(&["config","add",&invalid.to_string()])["ok"],false);
            let mut wrong_kind=rich.clone();wrong_kind["id"]=json!("test.bad-kind");wrong_kind["kind"]=json!("url");wrong_kind["target"]=json!("https://example.com/");wrong_kind.as_object_mut().unwrap().remove("keyword");
            assert_eq!(run(&["config","add",&wrong_kind.to_string()])["ok"],false);
            let mut wrong_kind_null=rich.clone();wrong_kind_null["id"]=json!("test.bad-kind-null");wrong_kind_null["kind"]=json!("url");wrong_kind_null["keyword"]=Value::Null;
            assert_eq!(run(&["config","add",&wrong_kind_null.to_string()])["ok"],false);
            assert_eq!(run(&["config","get"])["sha256"],before,"Rejected snippet output/kind must not publish configuration");
            assert_eq!(run(&["config","remove","test.rich-snippet"])["ok"],true);
        }
        {
            let snapshot=run(&["config","get"]);
            let mut candidate=snapshot["result"].clone();candidate["hyperKeyEnabled"]=json!(true);
            let chosen=json!({"id":"chosen-app","title":"Chosen app","kind":"url","target":"https://example.com/","applicationID":"com.apple.Safari","hotkey":"ctrl+alt+delete"});
            candidate["commands"].as_array_mut().unwrap().push(chosen.clone());
            let file=owned.0.join("cas-candidate.json");fs::write(&file,serde_json::to_vec(&candidate).unwrap()).unwrap();
            let input=format!("@{}",file.display());
            assert_eq!(run(&["config","replace",&input])["ok"],false);
            assert_eq!(run(&["config","replace",&input,"--expect-sha256",&"0".repeat(64)])["ok"],false);
            assert_eq!(run(&["config","get"])["sha256"],snapshot["sha256"]);
            assert_eq!(run(&["config","replace",&input,"--expect-sha256",snapshot["sha256"].as_str().unwrap()])["ok"],true);
            let published=run(&["config","get"]);
            assert_eq!(published["result"]["hyperKeyEnabled"],true);
            let saved=published["result"]["commands"].as_array().unwrap().iter().find(|c|c["id"]=="chosen-app").unwrap();
            for key in ["id","title","kind","target","applicationID","hotkey"] {assert_eq!(saved[key],chosen[key]);}
            assert_eq!(run(&["config","replace",&input,"--expect-sha256",snapshot["sha256"].as_str().unwrap()])["ok"],false);
            assert_eq!(run(&["config","get"])["sha256"],published["sha256"],"A stale CAS must preserve the newer complete configuration");
            fs::write(&file,serde_json::to_vec(&snapshot["result"]).unwrap()).unwrap();
            assert_eq!(run(&["config","replace",&input,"--expect-sha256",published["sha256"].as_str().unwrap()])["ok"],true);
        }
        {
            let snapshot=run(&["config","get"]);
            let mut legacy=snapshot["result"].clone();legacy.as_object_mut().unwrap().remove("separateCommandKeys");
            let file=owned.0.join("legacy-command-keys.json");fs::write(&file,serde_json::to_vec(&legacy).unwrap()).unwrap();
            let input=format!("@{}",file.display());
            assert_eq!(run(&["config","replace",&input,"--expect-sha256",snapshot["sha256"].as_str().unwrap()])["ok"],true);
            assert_eq!(run(&["status"])["result"]["separateCommandKeys"],true,"Absent legacy setting must retain its original default");
            for enabled in [false,true,false] {
                assert_eq!(run(&["config","set","separateCommandKeys",&enabled.to_string()])["ok"],true);
                assert_eq!(run(&["config","get"])["result"]["separateCommandKeys"],enabled);
                assert_eq!(run(&["status"])["result"]["separateCommandKeys"],enabled);
            }
            let current=run(&["config","get"]);
            assert_eq!(run(&["config","set","separateCommandKeys","\"invalid\""])["ok"],false);
            assert_eq!(run(&["config","get"])["sha256"],current["sha256"]);
            assert_eq!(run(&["status"])["result"]["separateCommandKeys"],false);
            fs::write(&file,serde_json::to_vec(&snapshot["result"]).unwrap()).unwrap();
            assert_eq!(run(&["config","replace",&input,"--expect-sha256",current["sha256"].as_str().unwrap()])["ok"],true);
        }
        {
            let snapshot=run(&["config","get"]);
            std::thread::scope(|scope| {
                let first=scope.spawn(||run(&["config","set","clipboard.limit","77"]));
                let second=scope.spawn(||run(&["config","set","clipboard.retentionDays","12"]));
                assert_eq!(first.join().unwrap()["ok"],true,"The first concurrent CLI edit must succeed");
                assert_eq!(second.join().unwrap()["ok"],true,"The second concurrent CLI edit must succeed");
            });
            let current=run(&["config","get"]);
            assert_eq!(current["result"]["clipboard"]["limit"],77);
            assert_eq!(current["result"]["clipboard"]["retentionDays"],12);
            let file=owned.0.join("concurrent-restore.json");fs::write(&file,serde_json::to_vec(&snapshot["result"]).unwrap()).unwrap();
            assert_eq!(run(&["config","replace",&format!("@{}",file.display()),"--expect-sha256",current["sha256"].as_str().unwrap()])["ok"],true);
        }
        {
            let command=json!({"id":"test.added","title":"Added","kind":"path","target":"/","aliases":["added"]});
            let usage=run(&["usage"])["result"].clone();
            assert_eq!(run(&["config","add",&command.to_string()])["ok"],true);
            let dry=run(&["run","added","--dry-run"]);
            assert_eq!(dry["ok"],true);assert_eq!(dry["dryRun"],true);assert_eq!(dry["result"]["id"],"test.added");
            let before=run(&["config","get"])["sha256"].clone();
            assert_eq!(run(&["config","add",&command.to_string()])["ok"],false);
            assert_eq!(run(&["config","get"])["sha256"],before);
            assert_eq!(run(&["config","remove","test.added"])["ok"],true);
            assert_eq!(run(&["run","added","--dry-run"])["ok"],false);
            assert_eq!(run(&["usage"])["result"],usage,"Alias dry run must not count an execution");
        }
        {
            let file=owned.0.join("p/config.json");let before=fs::read(&file).unwrap();
            let mut invalid:Value=serde_json::from_slice(&before).unwrap();invalid["misspelledSetting"]=json!(true);
            fs::write(&file,serde_json::to_vec(&invalid).unwrap()).unwrap();
            assert_eq!(run(&["config","validate"])["ok"],false);
            assert_eq!(run(&["reload"])["ok"],false);
            assert_eq!(run(&["search","owned-alias"])["result"][0]["id"],"owned.cli","An invalid external field must preserve the last-good runtime catalog");
            assert_eq!(run(&["status"])["result"]["headless"],true);
            fs::write(&file,&before).unwrap();assert_eq!(run(&["reload"])["ok"],true);
        }
        {
            // The original unknown-operation case is a valid wire request,
            // distinct from CLI syntax or malformed-JSON refusal.
            let line=unix_request_until(
                &owned.0.join("p/control.sock"),
                b"{\"op\":\"missing\"}\n",
                Duration::from_secs(3),
            ).unwrap();
            assert!(line.len()<=8192&&line.ends_with(b"\n"));
            let response:Value=serde_json::from_slice(&line).unwrap();
            assert_eq!(response["ok"],false);assert!(response["error"].is_string());
        }
        let now=std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64;
        let items=json!([{"id":"raycast-cli-owned","text":"Owned CLI Å","source":"owned","date":chrono::DateTime::from_timestamp(now,0).unwrap().to_rfc3339()}]);
        let file=owned.0.join("pretty-export.json");
        fs::write(&file,format!("{}{}"," ".repeat(1_048_577),serde_json::to_string_pretty(&items).unwrap())).unwrap();
        assert_eq!(run(&["clipboard","import",&format!("@{}",file.display())])["result"]["accepted"],1);
        assert_eq!(run(&["clipboard","export"])["result"],items);
        assert_eq!(run(&["clipboard","import",&items.to_string()])["result"]["deduplicated"],1);
        assert_eq!(run(&["clipboard","list","cli å"])["result"],items);
        assert_eq!(run(&["clipboard","delete","raycast-cli-owned"])["result"]["count"],0);
        assert_eq!(run(&["clipboard","clear"])["ok"],true);
        assert_eq!(run(&["run","no-such-owned-command"])["ok"],false);
        assert_eq!(run(&["quit"])["ok"],true);
        let deadline=std::time::Instant::now()+Duration::from_secs(5);
        loop {if let Some(status)=server.0.try_wait().unwrap(){assert!(status.success());break;}assert!(std::time::Instant::now()<deadline);thread::sleep(Duration::from_millis(5));}
        assert!(!owned.0.join("p/control.sock").exists());
        let configuration=owned.0.join("p/config.json");
        let before=fs::read(&configuration).unwrap();
        let lock=owned.0.join("p/config.lock");
        if lock.exists(){assert!(fs::symlink_metadata(&lock).unwrap().is_file());fs::remove_file(&lock).unwrap();}
        let outside=owned.0.join("must-not-create-outside-profile.lock");
        std::os::unix::fs::symlink(&outside,&lock).unwrap();
        let refused=run(&["config","set","theme","\"dark\""]);
        assert!(!outside.exists(),"A linked config.lock created a file outside its profile: {refused}");
        assert_eq!(refused["ok"],false);
        assert_eq!(fs::read(configuration).unwrap(),before,"Unsafe locking must fail before config publication");
        fs::remove_file(&lock).unwrap();
        let relocated=owned.0.join("Synced vault with spaces/.appdata/ruycast");
        let original_configuration=fs::read(owned.0.join("p/config.json")).unwrap();
        let original_history=fs::read(owned.0.join("p/clipboard.json")).unwrap();
        assert_eq!(run(&["config","directory",relocated.to_str().unwrap()])["ok"],true);
        assert_eq!(fs::read(relocated.join("config.json")).unwrap(),original_configuration);
        assert_eq!(fs::read(owned.0.join("p/config.json")).unwrap(),original_configuration);
        let selector=fs::read(owned.0.join("p/config-location.json")).unwrap();
        for _ in 0..2 {
            let mut restarted=OwnedChild(Command::new(&host).args(["host",owned.0.to_str().unwrap()]).env_clear()
                .env("HOME",&owned.0).env("RUYCAST_NATIVE_TEST_APP_ROOTS",json!([apps]).to_string()).env("PATH","/usr/bin:/bin")
                .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped()).spawn().unwrap());
            let restarted_status=answering(&mut restarted);
            assert_eq!(restarted_status["result"]["pid"],restarted.0.id());
            assert_eq!(restarted_status["result"]["configPath"],relocated.join("config.json").to_string_lossy().as_ref());
            assert_eq!(restarted_status["result"]["profile"],owned.0.join("p").to_string_lossy().as_ref());
            assert_eq!(run(&["quit"])["ok"],true);
            let deadline=std::time::Instant::now()+Duration::from_secs(5);
            loop {if let Some(status)=restarted.0.try_wait().unwrap(){assert!(status.success());break;}assert!(std::time::Instant::now()<deadline);thread::sleep(Duration::from_millis(5));}
            assert!(!owned.0.join("p/control.sock").exists());
            assert_eq!(fs::read(owned.0.join("p/config-location.json")).unwrap(),selector);
            assert_eq!(fs::read(owned.0.join("p/config.json")).unwrap(),original_configuration);
            assert_eq!(fs::read(owned.0.join("p/clipboard.json")).unwrap(),original_history);
            assert_eq!(fs::read(relocated.join("config.json")).unwrap(),original_configuration);
        }
        assert_test_binary(&cli,&cli_sha);assert_test_binary(&host,&host_sha);
    }
    #[test]
    #[ignore = "Requires the mandatory late CLI parity matrix route with fresh builder-bound CLI and native binaries"]
    fn current_cli_starts_one_real_headless_owner_and_quits_without_capture_or_input() {
        use std::os::unix::{fs::DirBuilderExt, process::CommandExt};
        struct OwnedGroup { base: PathBuf, group: std::cell::Cell<Option<i32>> }
        impl Drop for OwnedGroup {
            fn drop(&mut self) {
                if self.base.join("p/control.sock").exists() {
                    if let Some(group)=self.group.get() { unsafe { libc::kill(-group,libc::SIGKILL); } }
                }
                let _=fs::remove_dir_all(&self.base);
            }
        }
        let parent=PathBuf::from(env::var_os("RUYCAST_NATIVE_TEST_FIXTURE_DIR").expect("Owned fixture parent required"));
        let (cli,cli_sha)=bound_test_binary("RUYCAST_CLI_PARITY_BINARY","RUYCAST_CLI_PARITY_BINARY_SHA256");
        let (host,host_sha)=bound_test_binary("RUYCAST_CLI_PARITY_NATIVE","RUYCAST_CLI_PARITY_NATIVE_SHA256");
        assert!(parent.is_absolute());
        let base=parent.join(format!("cli-start-{}",std::process::id()));
        fs::DirBuilder::new().mode(0o700).create(&base).unwrap();
        let owned=OwnedGroup{base,group:std::cell::Cell::new(None)};
        fs::create_dir(owned.base.join("Applications")).unwrap();
        fs::DirBuilder::new().mode(0o700).create(owned.base.join("p")).unwrap();
        let mut config=default_config();
        config["commands"]=json!([]);config["clipboard"]["enabled"]=json!(false);
        config["snippetExpansionEnabled"]=json!(false);config["hyperKeyEnabled"]=json!(false);
        validate(&config).unwrap();
        let bytes=serde_json::to_vec(&config).unwrap();fs::write(owned.base.join("p/config.json"),&bytes).unwrap();
        let run=|args:&[&str],group:&mut Option<i32>| {
            let mut command=Command::new(&cli);
            command.args(args).env_clear().env("HOME",&owned.base).env("RUYCAST_HOME",owned.base.join("p"))
                .env("RUYCAST_APP_BINARY",&host).env("PATH","/usr/bin:/bin")
                .stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
            if group.is_none(){command.process_group(0);}
            let child=command.spawn().unwrap();
            if group.is_none(){*group=Some(i32::try_from(child.id()).unwrap());}
            owned.group.set(*group);
            let output=wait_owned_cli_output(child,Duration::from_secs(8),1024*1024).expect("Owned CLI start/control deadline or output limit");
            let stdout=String::from_utf8(output.stdout).expect("CLI JSON envelope is UTF-8");
            let stderr=String::from_utf8(output.stderr).expect("CLI stderr is UTF-8");assert!(stderr.is_empty());
            assert!(output.status.success());assert_eq!(stdout.lines().count(),1);
            let response:Value=serde_json::from_str(&stdout).unwrap();assert_eq!(response["ok"],true);response
        };
        let mut group=None;
        let first=run(&["start","--headless"],&mut group);
        let pid=first["result"]["pid"].as_u64().unwrap();assert!(pid>1);
        let again=run(&["start","--headless"],&mut group);assert_eq!(again["result"]["pid"],pid);
        let status=run(&["status"],&mut group);
        assert_eq!(status["result"]["pid"],pid);assert_eq!(status["result"]["headless"],true);
        assert_eq!(status["result"]["profile"],owned.base.join("p").to_string_lossy().as_ref());
        assert_eq!(status["result"]["commands"],0);assert_eq!(status["result"]["clipboardEnabled"],false);
        assert_eq!(status["result"]["clipboardCaptureActive"],false);
        assert_eq!(fs::read(owned.base.join("p/config.json")).unwrap(),bytes);
        run(&["quit"],&mut group);
        let deadline=std::time::Instant::now()+Duration::from_secs(5);
        while owned.base.join("p/control.sock").exists(){assert!(std::time::Instant::now()<deadline);thread::sleep(Duration::from_millis(5));}
        assert_eq!(fs::read(owned.base.join("p/config.json")).unwrap(),bytes);
        assert_test_binary(&cli,&cli_sha);assert_test_binary(&host,&host_sha);
    }
    #[test]
    #[ignore = "Requires the mandatory late CLI parity matrix route with fresh builder-bound CLI and native binaries"]
    fn current_cli_restarts_one_real_headless_owner_with_a_new_pid_and_socket() {
        use std::os::unix::{fs::DirBuilderExt, process::CommandExt};
        struct OwnedGroup { base: PathBuf, group: std::cell::Cell<Option<i32>> }
        impl Drop for OwnedGroup {
            fn drop(&mut self) {
                if self.base.join("p/control.sock").exists() {
                    if let Some(group)=self.group.get() { unsafe { libc::kill(-group,libc::SIGKILL); } }
                }
                let _=fs::remove_dir_all(&self.base);
            }
        }
        let parent=PathBuf::from(env::var_os("RUYCAST_NATIVE_TEST_FIXTURE_DIR").expect("Owned fixture parent required"));
        let (cli,cli_sha)=bound_test_binary("RUYCAST_CLI_PARITY_BINARY","RUYCAST_CLI_PARITY_BINARY_SHA256");
        let (host,host_sha)=bound_test_binary("RUYCAST_CLI_PARITY_NATIVE","RUYCAST_CLI_PARITY_NATIVE_SHA256");
        assert!(parent.is_absolute());
        let base=parent.join(format!("cli-restart-{}",std::process::id()));
        fs::DirBuilder::new().mode(0o700).create(&base).unwrap();
        let owned=OwnedGroup{base,group:std::cell::Cell::new(None)};
        fs::create_dir(owned.base.join("Applications")).unwrap();
        fs::DirBuilder::new().mode(0o700).create(owned.base.join("p")).unwrap();
        let mut config=default_config();
        config["commands"]=json!([]);config["clipboard"]["enabled"]=json!(false);
        config["snippetExpansionEnabled"]=json!(false);config["hyperKeyEnabled"]=json!(false);
        validate(&config).unwrap();
        let bytes=serde_json::to_vec(&config).unwrap();fs::write(owned.base.join("p/config.json"),&bytes).unwrap();
        // Every CLI joins one owned process group, so each host it starts stays
        // inside the group that the fixture kills on failure.
        let run=|args:&[&str]| {
            let mut command=Command::new(&cli);
            command.args(args).env_clear().env("HOME",&owned.base).env("RUYCAST_HOME",owned.base.join("p"))
                .env("RUYCAST_APP_BINARY",&host).env("PATH","/usr/bin:/bin")
                .stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped())
                .process_group(owned.group.get().unwrap_or(0));
            let child=command.spawn().unwrap();
            if owned.group.get().is_none(){owned.group.set(Some(i32::try_from(child.id()).unwrap()));}
            let output=wait_owned_cli_output(child,Duration::from_secs(20),1024*1024).expect("Owned CLI restart/control deadline or output limit");
            let stdout=String::from_utf8(output.stdout).expect("CLI JSON envelope is UTF-8");
            let stderr=String::from_utf8(output.stderr).expect("CLI stderr is UTF-8");assert!(stderr.is_empty());
            assert!(output.status.success(),"{stdout}");assert_eq!(stdout.lines().count(),1);
            let response:Value=serde_json::from_str(&stdout).unwrap();assert_eq!(response["ok"],true);response
        };
        let gone=|pid:u64| unsafe{libc::kill(libc::pid_t::try_from(pid).unwrap(),0)}!=0&&io::Error::last_os_error().raw_os_error()==Some(libc::ESRCH);
        // Nothing runs yet: restart behaves like start.
        assert!(!owned.base.join("p/control.sock").exists());
        let first=run(&["restart","--headless"]);
        let first_pid=first["result"]["pid"].as_u64().unwrap();assert!(first_pid>1);
        assert_eq!(first["result"]["headless"],true);
        assert_eq!(run(&["status"])["result"]["pid"],first_pid);
        // A running host is replaced by a new process with a working socket.
        let second=run(&["restart","--headless"]);
        let second_pid=second["result"]["pid"].as_u64().unwrap();
        assert!(second_pid>1);assert_ne!(second_pid,first_pid);
        assert!(gone(first_pid),"The previous host must have exited");
        let status=run(&["status"]);
        assert_eq!(status["result"]["pid"],second_pid);assert_eq!(status["result"]["headless"],true);
        assert_eq!(status["result"]["profile"],owned.base.join("p").to_string_lossy().as_ref());
        assert_eq!(status["result"]["commands"],0);assert_eq!(status["result"]["clipboardCaptureActive"],false);
        assert!(run(&["commands"])["result"].is_array());
        assert_eq!(fs::read(owned.base.join("p/config.json")).unwrap(),bytes);
        run(&["quit"]);
        let deadline=std::time::Instant::now()+Duration::from_secs(5);
        while owned.base.join("p/control.sock").exists(){assert!(std::time::Instant::now()<deadline);thread::sleep(Duration::from_millis(5));}
        assert_eq!(fs::read(owned.base.join("p/config.json")).unwrap(),bytes);
        assert_test_binary(&cli,&cli_sha);assert_test_binary(&host,&host_sha);
    }
    #[test]fn restart_reads_only_the_launch_agent_job_environment_pid_and_state(){
        let print="gui/501/nl.viggomeesters.ruycast = {\n\tactive count = 1\n\tstate = running\n\tinherited environment = {\n\t\tRUYCAST_HOME => /inherited\n\t}\n\n\tdefault environment = {\n\t\tPATH => /usr/bin\n\t}\n\n\tenvironment = {\n\t\tOSLogRateLimit => 64\n\t\tRUYCAST_HOME => /Owned/Å profile\n\t\tXPC_SERVICE_NAME => nl.viggomeesters.ruycast\n\t}\n\tendpoints = {\n\t\t\"x\" = {\n\t\t\tpid = 99\n\t\t\tstate = waiting\n\t\t}\n\t}\n\tpid = 42\n}\n";
        let job=launch_agent_job(print,||panic!("unexpected account query"));
        assert_eq!(job,LaunchJob{profile:Some("/Owned/Å profile".into()),pid:Some(42),running:true});
        let legacy=print.replace("RUYCAST_HOME => /Owned/Å profile","RUSTCAST_HOME => /Owned/legacy");
        assert_eq!(launch_agent_job(&legacy,||panic!("unexpected account query")).profile.unwrap(),Path::new("/Owned/legacy"));
        let unset=print.replace("\t\tRUYCAST_HOME => /Owned/Å profile\n","");
        assert_eq!(launch_agent_job(&unset,||Ok("/Owned/account".into())).profile.unwrap(),Path::new("/Owned/account/.config/ruycast"));
        assert_eq!(launch_agent_job(&unset,||Err("unavailable".into())).profile,None);
        let stopped=print.replace("\tstate = running\n","\tstate = not running\n").replace("\tpid = 42\n","");
        assert_eq!(launch_agent_job(&stopped,||panic!("unexpected account query")),LaunchJob{profile:Some("/Owned/Å profile".into()),pid:None,running:false});
        assert!(same_profile(Path::new("/Owned/p"),Path::new("/Owned/p")));
        assert!(!same_profile(Path::new("/Owned/missing-a"),Path::new("/Owned/missing-b")));
        assert_eq!(host_pid(&json!({"ok":true,"result":{"pid":7}})),Some(7));
        assert_eq!(host_pid(&json!({"ok":false,"result":{"pid":7}})),None);
    }
    #[test]fn explicit_profile_validation_matches_native_planning(){
        for value in ["","../escape","/owned/../escape","bad\0path"] {assert!(absolute_profile(Path::new(value),Path::new("/owned/cwd")).is_err());}
        use std::os::unix::ffi::OsStringExt;
        assert!(absolute_profile(Path::new(&std::ffi::OsString::from_vec(vec![0xff])),Path::new("/owned/cwd")).is_err());
        assert_eq!(absolute_profile(Path::new("p"),Path::new("/owned/cwd")).unwrap(),Path::new("/owned/cwd/p"));
    }
    #[test]fn missing_or_empty_home_uses_only_injected_account_home(){
        assert_eq!(selected_home(Some("/owned/Å".into()),||panic!("unexpected account query")).unwrap(),Path::new("/owned/Å"));
        for value in [None,Some(std::ffi::OsString::new())]{assert_eq!(selected_home(value,||Ok("/owned/account".into())).unwrap().join(".config/ruycast"),Path::new("/owned/account/.config/ruycast"));}
        assert!(selected_home(None,||Err("unavailable".into())).is_err());
    }
    #[test]fn packaged_cli_prefers_override_then_same_bundle_without_swift_fallback(){
        let items=binary_candidates(Path::new("/Owned/Ruycast.app/Contents/Resources/ruycast"),Some("/Owned/explicit".into()),Path::new("/Owned/source"));
        assert_eq!(items[0],Path::new("/Owned/explicit"));assert_eq!(items[1],Path::new("/Owned/Ruycast.app/Contents/MacOS/RuycastApp"));
        assert_eq!(items[2],Path::new("/Applications/Ruycast.app/Contents/MacOS/RuycastApp"));
        assert!(items.iter().all(|p|!p.to_string_lossy().contains("/swift/")));
        assert!(items.iter().any(|p|p.ends_with("rust-native/.build/debug/ruycast-native")));
        assert!(items.iter().any(|p|p.to_string_lossy().contains("/native/")&&p.ends_with("release/ruycast-native")));
    }
}
