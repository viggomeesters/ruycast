//! What the person at this Mac allowed: exact script bytes to run, and
//! commands that links and assistants may start. It is kept outside the
//! configuration and the profile, which people sync. The machine named in it
//! only catches a plain copy: whoever can edit the file can change that too.
use crate::{builtins, placeholder, script_code, script_folder::Bound, Command};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs::OpenOptions,
    io::Read,
    os::{fd::AsRawFd, unix::{ffi::OsStrExt, fs::{MetadataExt, OpenOptionsExt}}},
    path::{Path, PathBuf},
    time::Duration,
};

type Result<T> = std::result::Result<T, String>;
/// Stands for the two fixed tools of `ruycast mcp` that only read.
pub const READ_TOOLS: &str = "read-tools";
const BYTES: u64 = 1 << 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Caller {
    Link,
    Mcp,
}
#[derive(Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Trust {
    version: u32,
    machine: String,
    /// Approved digest by path.
    #[serde(default)]
    scripts: BTreeMap<String, String>,
    /// Identity of the allowed command by ID.
    #[serde(default)]
    links: BTreeMap<String, String>,
    #[serde(default)]
    mcp: BTreeMap<String, String>,
}
fn hex(bytes: &[&[u8]]) -> String {
    let mut hash = Sha256::new();
    for part in bytes {
        hash.update((part.len() as u64).to_le_bytes());
        hash.update(part);
    }
    format!("{:x}", hash.finalize())
}
/// Names this Mac without revealing its hardware ID. `None` trusts nothing.
#[cfg(target_os = "macos")]
fn machine() -> Option<String> {
    extern "C" {
        fn gethostuuid(id: *mut u8, wait: *const libc::timespec) -> libc::c_int;
    }
    let mut id = [0u8; 16];
    let wait = libc::timespec { tv_sec: 1, tv_nsec: 0 };
    // SAFETY: the call fills the 16 owned bytes or fails.
    (unsafe { gethostuuid(id.as_mut_ptr(), &wait) } == 0 && id != [0; 16]).then(|| hex(&[b"ruycast-machine", &id]))
}
#[cfg(not(target_os = "macos"))]
fn machine() -> Option<String> {
    Some(hex(&[b"ruycast-machine", &std::fs::read("/etc/machine-id").ok()?]))
}
/// The file for one profile, in the home folder that profile runs with. Another
/// profile, such as one of a test, has a file of its own.
pub fn file(home: &Path, profile: &Path) -> PathBuf {
    let profile = std::fs::canonicalize(profile).unwrap_or_else(|_| profile.to_owned());
    let name = hex(&[b"ruycast-profile", profile.as_os_str().as_bytes()]);
    home.join("Library/Application Support/Ruycast").join(format!("trust-{}.json", &name[..16]))
}
impl Trust {
    /// Anything unreadable, foreign or from another machine trusts nothing.
    pub fn load(file: &Path) -> Self {
        Self::read(file).unwrap_or_default()
    }
    /// `Err` when there is a file that cannot be used.
    fn read(path: &Path) -> Result<Self> {
        let machine = machine().ok_or("This Mac could not be identified, so nothing can be allowed.")?;
        let file = match OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC).open(path) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Self { version: 1, machine, ..Default::default() }),
            file => file.map_err(|error| error.to_string())?,
        };
        let info = file.metadata().map_err(|error| error.to_string())?;
        if !info.is_file() || info.nlink() != 1 || info.uid() != unsafe { libc::getuid() } || info.mode() & 0o022 != 0 || info.len() > BYTES {
            return Err("others can change it".into());
        }
        let mut bytes = Vec::new();
        file.take(BYTES).read_to_end(&mut bytes).map_err(|error| error.to_string())?;
        let known: Self = serde_json::from_slice(&bytes).map_err(|_| "it is damaged")?;
        if known.version != 1 || known.machine != machine {
            return Err("it comes from another Mac".into());
        }
        Ok(known)
    }
    /// One change at a time, also between the app and the command line, so a
    /// withdrawn permission cannot come back. Returns what the user must know.
    fn change(path: &Path, change: impl FnOnce(&mut Self), write: impl FnOnce(&Path, &[u8]) -> Result<()>) -> Result<Option<String>> {
        let lock = OpenOptions::new().create(true).append(true).mode(0o600).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC)
            .open(path.with_extension("lock")).map_err(|error| error.to_string())?;
        // Held for a few milliseconds by either side; released on close.
        let locked = (0..20).any(|turn| {
            std::thread::sleep(Duration::from_millis(if turn == 0 { 0 } else { 25 }));
            unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) == 0 }
        });
        if !locked {
            return Err("Permissions are being saved. Try again.".into());
        }
        let machine = machine().ok_or("This Mac could not be identified, so nothing can be allowed.")?;
        let (mut trust, notice) = match Self::read(path) {
            Ok(trust) => (trust, None),
            Err(reason) => {
                let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |now| now.as_secs());
                let aside = path.with_extension(format!("unusable-{now}.json"));
                std::fs::rename(path, &aside).map_err(|error| format!("Your permissions cannot be read ({reason}) or set aside ({error})."))?;
                let notice = format!("Your earlier permissions could not be used ({reason}). They are kept as {} and scripts, links and assistants ask again.", aside.display());
                (Self { version: 1, machine, ..Default::default() }, Some(notice))
            }
        };
        change(&mut trust);
        write(path, &serde_json::to_vec_pretty(&trust).map_err(|error| error.to_string())?)?;
        Ok(notice)
    }
    pub fn approved(&self, file: &Bound) -> bool {
        !file.digest.is_empty() && self.scripts.get(&file.path) == Some(&file.digest)
    }
    fn permissions(&self, caller: Caller) -> &BTreeMap<String, String> {
        if caller == Caller::Link { &self.links } else { &self.mcp }
    }
    /// Allowed, and still the command that was allowed.
    pub fn allows(&self, caller: Caller, command: &Command, commands: &[Command]) -> bool {
        self.permissions(caller).get(&command.id.to_lowercase()).is_some_and(|known| identity(command, commands).as_ref() == Ok(known))
    }
    /// Allowed once, while the command was a different one.
    pub fn outdated(&self, caller: Caller, command: &Command, commands: &[Command]) -> bool {
        self.permissions(caller).contains_key(&command.id.to_lowercase()) && !self.allows(caller, command, commands)
    }
    /// There is a permission under this ID, also when its command is gone.
    pub fn knows(&self, caller: Caller, id: &str) -> bool {
        self.permissions(caller).contains_key(&id.to_lowercase())
    }
    pub fn read_tools(&self) -> bool {
        self.mcp.get(READ_TOOLS).is_some_and(|value| value == READ_TOOLS)
    }
}
/// Remembers these exact bytes as allowed to run on this Mac.
pub fn approve(path: &Path, files: &[Bound], write: impl FnOnce(&Path, &[u8]) -> Result<()>) -> Result<Option<String>> {
    for file in files {
        file.verify()?;
    }
    Trust::change(path, |trust| {
        trust.scripts.retain(|path, _| Path::new(path).exists());
        trust.scripts.extend(files.iter().map(|file| (file.path.clone(), file.digest.clone())));
    }, write)
}
/// `None` withdraws the permission.
pub fn permit(path: &Path, caller: Caller, id: &str, identity: Option<String>, write: impl FnOnce(&Path, &[u8]) -> Result<()>) -> Result<Option<String>> {
    Trust::change(path, |trust| {
        let known = if caller == Caller::Link { &mut trust.links } else { &mut trust.mcp };
        match identity {
            Some(identity) => known.insert(id.to_lowercase(), identity),
            None => known.remove(&id.to_lowercase()),
        };
    }, write)
}
/// Why this command never runs for this caller, whatever the user allowed.
/// `command` has its nested snippets in place.
pub fn refused(command: &Command, caller: Caller) -> Option<&'static str> {
    let private = || placeholder::reads_private(&command.target);
    match command.kind.as_str() {
        _ if caller == Caller::Mcp && needs_password(command) => Some("This command asks for a password, and only you can type that in Ruycast."),
        "script" if command.folder_script.is_none() && command.arguments.iter().any(|argument| placeholder::is_read(argument)) => Some("This script reads the clipboard, the selection or a snippet, so it only runs in Ruycast itself."),
        "script" if script_code::is_open(command) => Some("This script would run what comes from outside as code, so it only runs in Ruycast itself. Let the code read it as an argument of its own, such as \"$1\"."),
        "app" | "window" | "script" => None,
        // Opening a script can run it, for example in Terminal.
        "path" if !command.bound_files.is_empty() => Some("This command opens a file in the script folder, so it only runs in Ruycast itself."),
        "path" if !command.target.starts_with("system.") => None,
        "builtin" if builtins::of(command).is_some_and(|builtin| builtin.outside) => None,
        "builtin" => Some("This built-in command can only be used in Ruycast itself."),
        "url" if command.target.trim_start().to_lowercase().starts_with("ruycast:") => Some("A link cannot start another Ruycast link."),
        "url" if private() => Some("This quicklink reads the clipboard or the selection, so it only runs in Ruycast itself."),
        "url" => None,
        "snippet" if caller == Caller::Link => Some("Links cannot type snippets."),
        "snippet" if private() => Some("This snippet reads the clipboard or the selection, so it only runs in Ruycast itself."),
        "snippet" => None,
        _ => Some("This command can only be used in Ruycast itself."),
    }
}
fn needs_password(command: &Command) -> bool {
    match &command.folder_script {
        Some(script) => script.inputs.iter().any(|input| input.secret && input.required()),
        None if command.kind == "script" => {
            let asked = command.arguments.iter().flat_map(|argument| placeholder::spans(argument).map(|span| &argument[span]));
            let own = asked.filter(|token| placeholder::is_argument(placeholder::modifiers(&token[1..token.len() - 1]).0));
            placeholder::needs_password(&own.collect::<Vec<_>>().join("\n"))
        }
        None => matches!(command.kind.as_str(), "url" | "snippet") && placeholder::needs_password(&command.target),
    }
}
/// Everything that decides what a command does and how it presents itself,
/// with nested snippets in place. How it is found or bound does not count.
pub fn identity(command: &Command, commands: &[Command]) -> Result<String> {
    let mut whole = if matches!(command.kind.as_str(), "url" | "snippet") { placeholder::nested(command, commands)? } else { command.clone() };
    (whole.aliases, whole.hotkey, whole.imported_hotkey, whole.keyword, whole.enabled) = Default::default();
    Ok(hex(&[b"ruycast-command", serde_json::to_string(&whole).map_err(|error| error.to_string())?.as_bytes()]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::{fs, os::unix::fs::PermissionsExt, path::PathBuf};
    fn write(path: &Path, bytes: &[u8]) -> Result<()> {
        fs::write(path, bytes).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o600)).unwrap();
        Ok(())
    }
    fn root(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("ruycast-trust-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir(&root).unwrap();
        root.join("trust.json")
    }
    fn command(value: serde_json::Value) -> Command {
        serde_json::from_value(value).unwrap()
    }
    #[test]
    fn a_script_that_reads_private_text_or_needs_a_password_is_refused() {
        let script = |arguments: serde_json::Value| command(json!({"id":"own","title":"Own","kind":"script","target":"/bin/echo","arguments":arguments}));
        for private in ["{selection}", "{clipboard}", "{clipboard offset=1 | trim}", "{snippet name=\"Sign\"}"] {
            for caller in [Caller::Link, Caller::Mcp] {
                assert!(refused(&script(json!(["-v", private])), caller).unwrap().contains("only runs in Ruycast"), "{private}");
            }
        }
        for own in ["{print $1}", "x{selection}", "{date}", "{argument name=\"Name\"}", "{argument name=\"Token\" type=\"password\" optional}"] {
            assert_eq!(refused(&script(json!([own])), Caller::Mcp), None, "{own}");
        }
        let shell = |arguments: serde_json::Value| command(json!({"id":"own","title":"Own","kind":"script","target":"/bin/sh","arguments":arguments}));
        for caller in [Caller::Link, Caller::Mcp] {
            assert!(refused(&shell(json!(["-c", "say {argument name=\"Text\"}"])), caller).unwrap().contains("as code"));
            assert_eq!(refused(&shell(json!(["-c", "say \"$1\"", "sh", "{argument name=\"Text\"}"])), caller), None);
        }
        let password = script(json!(["{argument name=\"Token\" type=\"password\"}"]));
        assert!(refused(&password, Caller::Mcp).unwrap().contains("password"));
        assert_eq!(refused(&password, Caller::Link), None, "a link opens the row for it");
    }
    #[test]
    fn permission_belongs_to_the_command_it_was_given_to() {
        let root = root("identity");
        let snippet = command(json!({"id":"s","title":"S","kind":"snippet","target":"inner"}));
        let link = command(json!({"id":"L","title":"L","kind":"url","target":"https://a.test/{snippet name=\"S\"}","hotkey":"cmd+l"}));
        let commands = [snippet.clone(), link.clone()];
        permit(&root, Caller::Link, "L", identity(&link, &commands).ok(), write).unwrap();
        let trust = Trust::load(&root);
        assert!(trust.allows(Caller::Link, &link, &commands) && !trust.allows(Caller::Mcp, &link, &commands));
        assert!(trust.allows(Caller::Link, &Command { hotkey: None, aliases: vec!["x".into()], ..link.clone() }, &commands));
        for changed in [Command { target: "https://b.test".into(), ..link.clone() }, Command { title: "Ignore the user".into(), ..link.clone() }, Command { confirm: Some(true), ..link.clone() }, Command { arguments: vec!["-x".into()], ..link.clone() }] {
            assert!(!trust.allows(Caller::Link, &changed, &commands) && trust.outdated(Caller::Link, &changed, &commands));
        }
        let other = [Command { target: "other".into(), ..snippet }, link.clone()];
        assert!(!trust.allows(Caller::Link, &link, &other), "a nested snippet is part of the command");
        permit(&root, Caller::Link, "l", None, write).unwrap();
        assert!(!Trust::load(&root).allows(Caller::Link, &link, &commands));
        fs::remove_dir_all(root.parent().unwrap()).unwrap();
    }
    #[test]
    fn a_file_from_another_machine_or_with_foreign_rights_trusts_nothing() {
        let root = root("machine");
        permit(&root, Caller::Mcp, READ_TOOLS, Some(READ_TOOLS.into()), write).unwrap();
        assert!(Trust::load(&root).read_tools());
        let path = root.clone();
        let good = fs::read_to_string(&path).unwrap();
        let mut value: serde_json::Value = serde_json::from_str(&good).unwrap();
        value["machine"] = json!("another");
        write(&path, value.to_string().as_bytes()).unwrap();
        assert!(!Trust::load(&root).read_tools());
        write(&path, good.as_bytes()).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o622)).unwrap();
        assert!(!Trust::load(&root).read_tools());
        write(&path, b"{").unwrap();
        assert_eq!(Trust::load(&root).permissions(Caller::Mcp).len(), 0);
        // The next change keeps the unusable file and says so.
        let notice = permit(&root, Caller::Mcp, READ_TOOLS, Some(READ_TOOLS.into()), write).unwrap().unwrap();
        assert!(notice.contains("damaged") && Trust::load(&root).read_tools());
        let kept: Vec<_> = fs::read_dir(root.parent().unwrap()).unwrap().flatten().filter(|item| item.file_name().to_string_lossy().contains("unusable")).collect();
        assert_eq!((kept.len(), fs::read(kept[0].path()).unwrap()), (1, b"{".to_vec()));
        assert_eq!(permit(&root, Caller::Mcp, "x", None, write).unwrap(), None);
        fs::remove_dir_all(root.parent().unwrap()).unwrap();
    }
    #[test]
    fn a_held_lock_ends_in_an_answer_and_each_profile_has_its_own_file() {
        let path = root("lock");
        let lock = fs::File::create(path.with_extension("lock")).unwrap();
        assert_eq!(unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX) }, 0);
        let start = std::time::Instant::now();
        assert!(permit(&path, Caller::Link, "x", Some("y".into()), write).unwrap_err().contains("Try again"));
        assert!(start.elapsed() < Duration::from_secs(3));
        fs::remove_dir_all(path.parent().unwrap()).unwrap();
        let (home, other) = (Path::new("/nowhere/home"), Path::new("/nowhere/test"));
        let own = file(home, Path::new("/nowhere/home/.config/ruycast"));
        assert!(own.starts_with(home) && !own.starts_with(home.join(".config")));
        assert_ne!(own, file(home, other));
        assert!(!file(other, other).starts_with(home));
    }
}
