//! The night run of the full gate on main, and the journal of failed steps.
//! A launch agent starts `night` every half hour; it works once per main
//! commit, only while this Mac is idle, quiet and on AC power. Everything it
//! writes stays in `~/.cache/ruycast`.
use super::{disk_budget, error, process, BuildLock, Command, Result};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File, OpenOptions},
    io::Write,
    os::{fd::AsRawFd, unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt}},
    path::{Path, PathBuf},
    time::Duration,
};

const LABEL: &str = "local.ruycast.nightly-gate";
const IDLE_SECONDS: u64 = 1200;
const LOAD_LIMIT: f64 = 4.0;
/// Build caches go once nothing has written to them for this long.
const UNUSED_SECONDS: i64 = 2 * 3600;
/// The same commit runs again after this, so quick checks keep a fresh base.
const RERUN_SECONDS: u64 = 20 * 3600;
/// Without any night run for this long, a notice says so.
const SILENT_SECONDS: u64 = 4 * 24 * 3600;
const BUILD_LIMIT: Duration = Duration::from_secs(3600);
const GATE_LIMIT: Duration = Duration::from_secs(3 * 3600);
const KEPT_LOGS: usize = 30;

fn home() -> Result<PathBuf> {
    let home = PathBuf::from(std::env::var_os("HOME").ok_or("HOME is not set.")?);
    if !home.is_absolute() {
        return Err("HOME must be absolute.".into());
    }
    Ok(home)
}
fn private_directory(path: &Path) -> Result<()> {
    fs::DirBuilder::new().recursive(true).mode(0o700).create(path).map_err(error)
}
fn now() -> Result<u64> {
    Ok(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_err(error)?.as_secs())
}

// The journal ---------------------------------------------------------------

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Entry {
    epoch: u64,
    /// Digest of every repository file, so equal entries ran equal code.
    repository: String,
    passed: bool,
    steps: Vec<String>,
    #[serde(default)]
    tests: Vec<String>,
}
fn journal() -> Result<PathBuf> {
    Ok(home()?.join(".cache/ruycast/gate-journal.jsonl"))
}
fn append(path: &Path, entry: &Entry) -> Result<()> {
    private_directory(path.parent().ok_or("Missing journal directory.")?)?;
    let mut line = serde_json::to_vec(entry).map_err(error)?;
    line.push(b'\n');
    OpenOptions::new()
        .append(true)
        .create(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path)
        .map_err(error)?
        .write_all(&line)
        .map_err(error)
}
/// The tests a Cargo test log reports as failed.
fn failed_tests(stdout: &str) -> Vec<String> {
    stdout
        .lines()
        .filter_map(|line| line.strip_prefix("test ")?.strip_suffix(" ... FAILED"))
        .map(str::to_owned)
        .collect()
}
/// Records a gate outcome. The journal only informs, so a problem with it is
/// reported and never changes the outcome itself.
pub(super) fn record(repository: Result<String>, passed: bool, steps: Vec<String>, stdout: Option<&Path>) {
    let tests = stdout.and_then(|path| fs::read(path).ok()).map_or_else(Vec::new, |bytes| failed_tests(&String::from_utf8_lossy(&bytes)));
    let written = repository.and_then(|repository| append(&journal()?, &Entry { epoch: now()?, repository, passed, steps, tests }));
    if let Err(reason) = written {
        eprintln!("The gate journal was not updated: {reason}");
    }
}
/// Failures of a step that also passed on exactly the same files.
fn flaky_in(text: &str) -> Vec<serde_json::Value> {
    let entries: Vec<Entry> = text.lines().filter_map(|line| serde_json::from_str(line).ok()).collect();
    let passed: BTreeSet<(&str, &str)> = entries
        .iter()
        .filter(|entry| entry.passed)
        .flat_map(|entry| entry.steps.iter().map(|step| (entry.repository.as_str(), step.as_str())))
        .collect();
    let mut found: BTreeMap<(&str, &str), (u64, u64)> = BTreeMap::new();
    for entry in entries.iter().filter(|entry| !entry.passed) {
        for step in entry.steps.iter().filter(|step| passed.contains(&(entry.repository.as_str(), step.as_str()))) {
            // A step without a named test, such as a timeout, counts as a whole.
            let tests = if entry.tests.is_empty() { vec![""] } else { entry.tests.iter().map(String::as_str).collect() };
            for test in tests {
                let row = found.entry((step, test)).or_default();
                *row = (row.0 + 1, row.1.max(entry.epoch));
            }
        }
    }
    let mut rows: Vec<_> = found.into_iter().collect();
    rows.sort_by_key(|(_, (count, last))| std::cmp::Reverse((*count, *last)));
    rows.into_iter()
        .map(|((step, test), (count, last))| serde_json::json!({"step":step,"test":(!test.is_empty()).then_some(test),"failures":count,"lastEpoch":last}))
        .collect()
}
pub(super) fn flaky() -> Result<serde_json::Value> {
    let path = journal()?;
    let text = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(error(e)),
    };
    Ok(serde_json::json!({"ok":true,"flaky":flaky_in(&text),"journal":path}))
}

// Whether this Mac is free ---------------------------------------------------

fn output(program: &str, arguments: &[&str]) -> Result<String> {
    let mut command = Command::new(program);
    command.args(arguments);
    let captured = process::capture(command, Duration::from_secs(30), 4 * 1024 * 1024)?;
    if !captured.status.success() {
        return Err(format!("{program} failed ({}).", captured.status));
    }
    String::from_utf8(captured.stdout).map_err(error)
}
fn idle_seconds(ioreg: &str) -> Option<u64> {
    let line = ioreg.lines().find(|line| line.contains("\"HIDIdleTime\""))?;
    Some(line.rsplit('=').next()?.trim().parse::<u64>().ok()? / 1_000_000_000)
}
fn load() -> Result<f64> {
    let mut values = [0f64; 1];
    if unsafe { libc::getloadavg(values.as_mut_ptr(), 1) } != 1 {
        return Err("Cannot read the load average.".into());
    }
    Ok(values[0])
}
/// Why the Mac is not free now, from its idle time, load and power source.
fn busy(idle: Option<u64>, load: f64, power: &str) -> Option<String> {
    match idle {
        None => return Some("the idle time is unknown".into()),
        Some(idle) if idle < IDLE_SECONDS => return Some(format!("in use {idle} s ago")),
        Some(_) => {}
    }
    if load >= LOAD_LIMIT {
        return Some(format!("load is {load:.1}"));
    }
    (!power.contains("AC Power")).then(|| "on battery".into())
}

// The run --------------------------------------------------------------------

#[derive(Debug, PartialEq)]
struct Outcome {
    ok: bool,
    /// Steps that failed first and passed on the resumed run.
    flaky: Vec<String>,
}
/// Builds, runs the gate, and resumes it once after a failure.
fn gate(mut tool: impl FnMut(&[&str]) -> Result<Option<String>>) -> Result<Outcome> {
    let failed = Outcome { ok: false, flaky: vec![] };
    if tool(&["build"])?.is_none() {
        return Ok(failed);
    }
    if tool(&["check-native"])?.is_some() {
        return Ok(Outcome { ok: true, flaky: vec![] });
    }
    let Some(stdout) = tool(&["check-native", "--resume"])? else { return Ok(failed) };
    let value: serde_json::Value = stdout.lines().last().and_then(|line| serde_json::from_str(line).ok()).unwrap_or_default();
    let flaky = value["resumedAfter"].as_array().into_iter().flatten().filter_map(|step| step.as_str().map(str::to_owned)).collect();
    Ok(Outcome { ok: value["ok"] == true, flaky })
}
fn path_variable(home: &Path) -> String {
    format!("{0}/.cargo/bin:/opt/homebrew/bin:{0}/.local/bin:/usr/bin:/bin:/usr/sbin:/sbin", home.display())
}
/// Runs the build tool of the checked-out main; its stdout when it succeeds.
/// A run past its limit is killed and is an error: it kept no checkpoint, so
/// there is nothing to resume.
fn delivery_tool(root: &Path, home: &Path, log: &File, arguments: &[&str]) -> Result<Option<String>> {
    let mut command = Command::new("cargo");
    command
        .args(["run", "--quiet", "--locked", "--offline", "--release", "--manifest-path", "rust-native/Cargo.toml"])
        .args(["--target-dir", ".build/delivery-tools", "--bin", "ruycast-build", "--"])
        .arg(arguments[0])
        .arg("--repo")
        .arg(root)
        .args(&arguments[1..])
        .current_dir(root)
        .env("PATH", path_variable(home))
        .env("CARGO_INCREMENTAL", "0");
    let logs = (log.try_clone().map_err(error)?, log.try_clone().map_err(error)?);
    let limit = if arguments[0] == "build" { BUILD_LIMIT } else { GATE_LIMIT };
    let mut log = log;
    match process::capture_logged(command, limit, 64 * 1024 * 1024, Some(logs)) {
        Ok(result) => {
            writeln!(log, "== {} ({})", arguments.join(" "), result.status).map_err(error)?;
            Ok(if result.status.success() { Some(String::from_utf8(result.stdout).map_err(error)?) } else { None })
        }
        Err(reason) => {
            Err(format!("{}: {reason}", arguments.join(" ")))
        }
    }
}
fn git(root: &Path, arguments: &[&str]) -> Result<String> {
    let mut all = vec!["-C", root.to_str().ok_or("The repository path must be UTF-8.")?];
    all.extend(arguments);
    Ok(output("/usr/bin/git", &all)?.trim().to_owned())
}
fn prune_logs(directory: &Path) -> Result<()> {
    let mut logs = vec![];
    for entry in fs::read_dir(directory).map_err(error)? {
        let entry = entry.map_err(error)?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with("20") && (name.ends_with(".log") || name.ends_with(".json")) && entry.file_type().map_err(error)?.is_file() {
            logs.push(name);
        }
    }
    logs.sort();
    // Older runs also wrote a .json next to each log; the names sort by date.
    let keep = logs.len().saturating_sub(KEPT_LOGS);
    for name in &logs[..keep] {
        fs::remove_file(directory.join(name)).map_err(error)?;
    }
    Ok(())
}
/// Whether no Cargo, build tool or other lease holder is at work. Direct Cargo
/// runs do not take the lease, and taking it would wait for its holder.
fn builds_are_quiet(root: &Path) -> Result<bool> {
    for name in ["cargo", "ruycast-build"] {
        if output("/usr/bin/pgrep", &["-x", name]).is_ok() {
            return Ok(false);
        }
    }
    let lease = match OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC).open(root.join(".build/artifacts.lock")) {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(true),
        Err(e) => return Err(error(e)),
    };
    Ok(unsafe { libc::flock(lease.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0)
}
/// Removes the build caches: right after a green night run, otherwise once
/// they have been unused for a while. A later build recreates what it needs.
fn tidy(root: &Path, after_green: bool) -> Result<Option<serde_json::Value>> {
    let unused = || -> Result<bool> { Ok(after_green || disk_budget::unused_for(root, UNUSED_SECONDS, now()? as i64)?) };
    if !builds_are_quiet(root)? || !unused()? {
        return Ok(None);
    }
    let lease = BuildLock::acquire(root)?;
    // A build can have come first while this waited for the lease.
    if output("/usr/bin/pgrep", &["-x", "cargo"]).is_ok() || !unused()? {
        return Ok(None);
    }
    disk_budget::clean(root, &lease).map(Some)
}
fn read_json(path: &Path) -> serde_json::Value {
    fs::read(path).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default()
}
fn write_json(path: &Path, value: &serde_json::Value) -> Result<()> {
    let staged = path.with_extension("tmp");
    fs::write(&staged, value.to_string()).map_err(error)?;
    fs::rename(&staged, path).map_err(error)
}
/// Whether `commit` still needs a run, given the last recorded one.
fn due(previous: &serde_json::Value, commit: &str, now: u64) -> bool {
    previous["commit"] != commit || previous["epoch"].as_u64().is_none_or(|epoch| now.saturating_sub(epoch) > RERUN_SECONDS)
}
/// A step that needs a second try night after night fails in every full run,
/// so it only counts as flaky once.
fn settle(outcome: Outcome, previous: &serde_json::Value) -> Outcome {
    let before: Vec<&str> = previous["flaky"].as_array().into_iter().flatten().filter_map(|step| step.as_str()).collect();
    let repeated = outcome.flaky.iter().any(|step| before.contains(&step.as_str()));
    Outcome { ok: outcome.ok && !repeated, flaky: outcome.flaky }
}
fn on_clean_main(root: &Path) -> Result<bool> {
    Ok(git(root, &["branch", "--show-current"])? == "main" && git(root, &["status", "--porcelain"])?.is_empty())
}
/// Why no night run can start now, or the commit to run.
fn ready(root: &Path, previous: &serde_json::Value) -> Result<std::result::Result<String, String>> {
    let idle = idle_seconds(&output("/usr/sbin/ioreg", &["-c", "IOHIDSystem"])?);
    if let Some(reason) = busy(idle, load()?, &output("/usr/bin/pmset", &["-g", "batt"])?) {
        return Ok(Err(reason));
    }
    if !builds_are_quiet(root)? {
        return Ok(Err("a build or check is active".into()));
    }
    if !on_clean_main(root)? {
        return Ok(Err("the clone is not on a clean main".into()));
    }
    if let Err(reason) = git(root, &["fetch", "-q", "origin", "main"]).and_then(|_| git(root, &["merge", "-q", "--ff-only", "origin/main"])) {
        return Ok(Err(format!("main could not be updated: {reason}")));
    }
    let commit = git(root, &["rev-parse", "HEAD"])?;
    if !due(previous, &commit, now()?) {
        return Ok(Err("this commit already had its night run".into()));
    }
    Ok(Ok(commit))
}
fn lock(directory: &Path) -> Result<Option<File>> {
    let lock = OpenOptions::new().write(true).create(true).truncate(false).mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC).open(directory.join("night.lock")).map_err(error)?;
    Ok((unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0).then_some(lock))
}
/// Says once per silent period that night runs have stopped happening.
fn warn_when_silent(directory: &Path, previous: &serde_json::Value, reason: &str) -> Result<()> {
    let marker = directory.join("silent.json");
    let last = [previous["epoch"].as_u64(), read_json(&marker)["epoch"].as_u64()].into_iter().flatten().max();
    let now = now()?;
    if last.is_some_and(|last| now.saturating_sub(last) <= SILENT_SECONDS) {
        return Ok(());
    }
    write_json(&marker, &serde_json::json!({"epoch":now}))?;
    if last.is_none() {
        // A fresh installation starts counting now.
        return Ok(());
    }
    notice("Ruycast: no night run for days", &format!("The last attempt was skipped: {reason}."))
}
/// One attempt at a night run; it skips, with the reason, unless all is free.
pub(super) fn run(root: &Path) -> Result<serde_json::Value> {
    let home = home()?;
    let directory = home.join(".cache/ruycast/nightly");
    private_directory(&directory)?;
    let Some(_lock) = lock(&directory)? else {
        return Ok(serde_json::json!({"ok":true,"ran":false,"reason":"another night run is active"}));
    };
    let tidied = tidy(root, false).unwrap_or_else(|reason| Some(serde_json::json!({"ok":false,"reason":reason})));
    let latest = directory.join("latest.json");
    let previous = read_json(&latest);
    let opened = ready(root, &previous).and_then(|ready| {
        let commit = match ready {
            Ok(commit) => commit,
            Err(reason) => return Ok(Err(reason)),
        };
        let path = directory.join(format!("{}-{}.log", output("/bin/date", &["+%Y%m%d-%H%M"])?.trim(), &commit[..7]));
        let log = OpenOptions::new().append(true).create(true).mode(0o600).open(&path).map_err(error)?;
        Ok(Ok((commit, path, log)))
    });
    let (commit, path, mut log) = match opened.unwrap_or_else(Err) {
        Ok(opened) => opened,
        Err(reason) => {
            warn_when_silent(&directory, &previous, &reason)?;
            return Ok(serde_json::json!({"ok":true,"ran":false,"reason":reason,"tidied":tidied}));
        }
    };
    let started = now()?;
    let outcome = gate(|arguments| delivery_tool(root, &home, &log, arguments)).unwrap_or_else(|reason| {
        let _ = writeln!(log, "== {reason}");
        Outcome { ok: false, flaky: vec![] }
    });
    // The result only says something about this commit if it is still there.
    if !on_clean_main(root).unwrap_or(false) || git(root, &["rev-parse", "HEAD"]).ok().as_deref() != Some(commit.as_str()) {
        let reason = "the clone changed during the run";
        let _ = writeln!(log, "== {reason}");
        return Ok(serde_json::json!({"ok":true,"ran":false,"reason":reason,"log":path}));
    }
    let outcome = settle(outcome, &previous);
    let finished = now()?;
    let value = serde_json::json!({"commit":commit,"ok":outcome.ok,"epoch":finished,"minutes":(finished - started) / 60,"flaky":outcome.flaky,"log":path});
    let written = write_json(&latest, &value);
    if !outcome.ok || written.is_err() {
        notice("Ruycast: night run failed", &format!("The full gate on main ({}) is not green. See {}", &commit[..7], path.display()))?;
    }
    written?;
    let mut upkeep = vec![prune_logs(&directory)];
    if outcome.ok {
        // A green main may replace the installed copy that starts the next one.
        upkeep.push(install_tool(&root.join(".build/delivery-tools/release/ruycast-build"), &installed(&home)));
        upkeep.push(tidy(root, true).map(|_| ()));
    }
    let problems: Vec<String> = upkeep.into_iter().filter_map(Result::err).collect();
    if !problems.is_empty() {
        let _ = writeln!(log, "== upkeep: {}", problems.join(" "));
        notice("Ruycast: cleanup after the night run failed", &format!("See {}", path.display()))?;
    }
    Ok(serde_json::json!({"ok":outcome.ok,"ran":true,"night":value}))
}

// A notice that stays on screen until it is dismissed ------------------------

#[cfg(target_os = "macos")]
fn notice(title: &str, message: &str) -> Result<()> {
    use std::ffi::c_void;
    type Ref = *const c_void;
    #[link(name = "CoreFoundation", kind = "framework")]
    extern "C" {
        fn CFStringCreateWithBytes(allocator: Ref, bytes: *const u8, length: isize, encoding: u32, external: u8) -> Ref;
        fn CFRelease(value: Ref);
        fn CFUserNotificationDisplayNotice(timeout: f64, flags: usize, icon: Ref, sound: Ref, localization: Ref, header: Ref, message: Ref, button: Ref) -> i32;
    }
    const UTF8: u32 = 0x0800_0100;
    let text = |value: &str| unsafe { CFStringCreateWithBytes(std::ptr::null(), value.as_ptr(), value.len() as isize, UTF8, 0) };
    let (header, body) = (text(title), text(message));
    if header.is_null() || body.is_null() {
        return Err("Cannot create the notice text.".into());
    }
    let none = std::ptr::null();
    let status = unsafe { CFUserNotificationDisplayNotice(0.0, 1, none, none, none, header, body, none) };
    unsafe {
        CFRelease(header);
        CFRelease(body);
    }
    if status != 0 {
        return Err(format!("The notice could not be shown ({status})."));
    }
    Ok(())
}
#[cfg(not(target_os = "macos"))]
fn notice(title: &str, message: &str) -> Result<()> {
    eprintln!("{title}: {message}");
    Ok(())
}

// Installation ---------------------------------------------------------------

fn installed(home: &Path) -> PathBuf {
    home.join(".local/share/ruycast/ruycast-night")
}
/// Replaces the file by rename, so a running copy keeps its own bytes.
fn install_tool(source: &Path, destination: &Path) -> Result<()> {
    private_directory(destination.parent().ok_or("Missing install directory.")?)?;
    let staged = destination.with_extension("tmp");
    fs::copy(source, &staged).map_err(error)?;
    fs::set_permissions(&staged, fs::Permissions::from_mode(0o700)).map_err(error)?;
    fs::rename(&staged, destination).map_err(error)
}
fn agent(home: &Path, root: &Path) -> Result<String> {
    let (home, root) = (home.to_str().ok_or("HOME must be UTF-8.")?, root.to_str().ok_or("The repository path must be UTF-8.")?);
    if [home, root].iter().any(|path| path.contains(['<', '>', '&'])) {
        return Err("Unsupported character in a launch agent path.".into());
    }
    let arguments = ["/usr/bin/caffeinate", "-i", &format!("{home}/.local/share/ruycast/ruycast-night"), "night", "--repo", root]
        .map(|value| format!("<string>{value}</string>"))
        .concat();
    let log = format!("{home}/.cache/ruycast/nightly/launchd.log");
    Ok(format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\">\n<dict>\n  <key>Label</key><string>{LABEL}</string>\n  <key>ProgramArguments</key><array>{arguments}</array>\n  <key>StartInterval</key><integer>1800</integer>\n  <key>ProcessType</key><string>Interactive</string>\n  <key>StandardOutPath</key><string>{log}</string>\n  <key>StandardErrorPath</key><string>{log}</string>\n</dict>\n</plist>\n"
    ))
}
/// Installs or refreshes the launch agent and the tool copy it starts.
pub(super) fn install(root: &Path) -> Result<serde_json::Value> {
    let home = home()?;
    let directory = home.join(".cache/ruycast/nightly");
    private_directory(&directory)?;
    // Reloading the agent would stop a run halfway.
    let Some(_lock) = lock(&directory)? else {
        return Err("A night run is active; install again when it is done.".into());
    };
    let tool = installed(&home);
    let plist = home.join("Library/LaunchAgents").join(format!("{LABEL}.plist"));
    let text = agent(&home, root)?;
    install_tool(&std::env::current_exe().map_err(error)?, &tool)?;
    fs::create_dir_all(plist.parent().ok_or("Missing launch agent directory.")?).map_err(error)?;
    fs::write(&plist, text).map_err(error)?;
    // The first version of this job was a shell script beside the tool.
    match fs::remove_file(home.join(".local/share/ruycast/nightly-gate.sh")) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(error(e)),
        _ => {}
    }
    let domain = format!("gui/{}", unsafe { libc::getuid() });
    // Not loaded yet is fine; bootstrap below reports every real problem.
    let _ = output("/bin/launchctl", &["bootout", &format!("{domain}/{LABEL}")]);
    let path = plist.to_str().ok_or("The launch agent path must be UTF-8.")?;
    // launchd can still be removing the old agent for a moment.
    let mut loaded = output("/bin/launchctl", &["bootstrap", &domain, path]);
    for _ in 0..10 {
        if loaded.is_ok() {
            break;
        }
        std::thread::sleep(Duration::from_secs(1));
        loaded = output("/bin/launchctl", &["bootstrap", &domain, path]);
    }
    loaded?;
    Ok(serde_json::json!({"ok":true,"agent":plist,"tool":tool,"repo":root}))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn the_mac_must_be_idle_quiet_and_on_ac_power() {
        let ioreg = "  | |   \"HIDIdleTime\" = 1500000000000\n";
        assert_eq!(idle_seconds(ioreg), Some(1500));
        assert_eq!(idle_seconds("nothing"), None);
        let power = "Now drawing from 'AC Power'\n";
        assert_eq!(busy(Some(1500), 1.0, power), None);
        assert!(busy(None, 1.0, power).is_some());
        assert!(busy(Some(IDLE_SECONDS - 1), 1.0, power).is_some());
        assert!(busy(Some(1500), LOAD_LIMIT, power).is_some());
        assert!(busy(Some(1500), 1.0, "Now drawing from 'Battery Power'\n").is_some());
    }
    #[test]
    fn a_failed_gate_is_resumed_once_and_names_the_flaky_step() {
        let run = |answers: &[Option<&str>]| {
            let mut calls = vec![];
            let mut answers = answers.iter();
            let outcome = gate(|arguments| {
                calls.push(arguments.join(" "));
                Ok(answers.next().unwrap().map(str::to_owned))
            })
            .unwrap();
            (outcome, calls)
        };
        let green = Outcome { ok: true, flaky: vec![] };
        let red = Outcome { ok: false, flaky: vec![] };
        assert_eq!(run(&[Some(""), Some("{\"ok\":true}")]).0, green);
        assert_eq!(run(&[None]).0, red);
        let (outcome, calls) = run(&[Some(""), None, Some("{\"ok\":true,\"resumedAfter\":[\"input\"]}\n")]);
        assert_eq!(outcome, Outcome { ok: true, flaky: vec!["input".into()] });
        assert_eq!(calls, ["build", "check-native", "check-native --resume"]);
        assert_eq!(run(&[Some(""), None, None]).0, red);
        assert!(!run(&[Some(""), None, Some("not json")]).0.ok);
    }
    #[test]
    fn a_step_that_needs_a_second_try_twice_in_a_row_is_red() {
        let flaky = || Outcome { ok: true, flaky: vec!["input".into()] };
        assert!(settle(flaky(), &serde_json::json!({"flaky":["render"]})).ok);
        assert!(settle(flaky(), &serde_json::Value::Null).ok);
        assert!(!settle(flaky(), &serde_json::json!({"flaky":["input"]})).ok);
        assert!(settle(Outcome { ok: true, flaky: vec![] }, &serde_json::json!({"flaky":["input"]})).ok);
    }
    #[test]
    fn a_commit_runs_again_when_its_result_grows_old() {
        let previous = serde_json::json!({"commit":"one","epoch":1000});
        assert!(!due(&previous, "one", 1000 + RERUN_SECONDS));
        assert!(due(&previous, "one", 1001 + RERUN_SECONDS));
        assert!(due(&previous, "two", 1000));
        assert!(due(&serde_json::Value::Null, "one", 1000));
    }
    #[test]
    fn only_a_failure_that_also_passed_on_the_same_files_is_flaky() {
        assert_eq!(failed_tests("test a::b ... FAILED\ntest c ... ok\ntest d ... FAILED\n"), ["a::b", "d"]);
        let directory = std::env::temp_dir().join(format!("ruycast-journal-{}", std::process::id()));
        let path = directory.join("journal.jsonl");
        let entry = |epoch, repository: &str, passed, step: &str, tests: &[&str]| Entry {
            epoch,
            repository: repository.into(),
            passed,
            steps: vec![step.into()],
            tests: tests.iter().map(|test| (*test).to_owned()).collect(),
        };
        for entry in [
            entry(1, "one", false, "input", &["typing"]),
            entry(2, "one", true, "input", &[]),
            entry(3, "two", false, "input", &["typing"]),
            entry(4, "two", true, "input", &[]),
            entry(5, "three", false, "input", &["broken"]),
            entry(6, "four", true, "input", &[]),
            entry(7, "four", false, "render", &[]),
        ] {
            append(&path, &entry).unwrap();
        }
        let text = fs::read_to_string(&path).unwrap();
        assert_eq!(flaky_in(&format!("{text}half a li")), [serde_json::json!({"step":"input","test":"typing","failures":2,"lastEpoch":3})]);
        fs::remove_dir_all(directory).unwrap();
    }
    #[test]
    fn the_agent_names_the_installed_tool_and_refuses_markup() {
        let text = agent(Path::new("/Users/me"), Path::new("/Users/me/Dev/ruycast")).unwrap();
        assert!(text.contains("<string>/Users/me/.local/share/ruycast/ruycast-night</string><string>night</string><string>--repo</string><string>/Users/me/Dev/ruycast</string>"));
        assert!(agent(Path::new("/Users/a&b"), Path::new("/repo")).is_err());
    }
    #[test]
    fn only_the_oldest_night_logs_go() {
        let directory = std::env::temp_dir().join(format!("ruycast-night-logs-{}", std::process::id()));
        fs::create_dir(&directory).unwrap();
        for day in 0..KEPT_LOGS + 2 {
            fs::write(directory.join(format!("202612{day:02}-0300-abcdefg.log")), b"").unwrap();
        }
        fs::write(directory.join("latest.json"), b"").unwrap();
        prune_logs(&directory).unwrap();
        assert!(directory.join("latest.json").exists());
        assert!(!directory.join("20261201-0300-abcdefg.log").exists());
        assert!(directory.join("20261202-0300-abcdefg.log").exists());
        fs::remove_dir_all(directory).unwrap();
    }
}
