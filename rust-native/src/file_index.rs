//! Whether Spotlight still takes in new files. `mdutil` keeps saying that it
//! does when it does not, so Ruycast writes a small file of its own where the
//! index looks and sees later whether it is found.
//!
//! A false alarm is worse than none. So the index only stands still where it
//! has worked before: an earlier file was found, and still is, while a newer
//! one is not, and two looks some time apart see no progress of any kind.
//! Without that history nothing is said.
use crate::system_search::Ticket;
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::Write,
    os::unix::fs::OpenOptionsExt,
    path::Path,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum State {
    /// Not looked yet, or no proof of anything.
    #[default]
    Unknown,
    Working,
    /// Many files come in, but not yet the new ones.
    Building,
    Stalled,
    /// The same, and a restart of the Mac did not change it.
    Stuck,
    /// Indexing is off for the disk with the home folder.
    Off,
}
impl State {
    pub const ALL: [Self; 6] = [Self::Unknown, Self::Working, Self::Building, Self::Stalled, Self::Stuck, Self::Off];
    pub fn name(self) -> &'static str {
        match self {
            Self::Unknown => "unknown",
            Self::Working => "working",
            Self::Building => "building",
            Self::Stalled => "stalled",
            Self::Stuck => "stuck",
            Self::Off => "off",
        }
    }
    /// The same in one line, for the bar and the command line. Indexing that
    /// is off was turned off by somebody, so only an empty list explains it.
    pub fn warning(self) -> Option<&'static str> {
        match self {
            Self::Unknown | Self::Working | Self::Off => None,
            Self::Building => Some("Spotlight is still building its index. New files may be missing."),
            Self::Stalled => Some("Spotlight finds no new files. Restarting this Mac may help."),
            Self::Stuck => Some("Spotlight finds no new files. Rebuild its index."),
        }
    }
}
/// Whether this message is about the index. It is news, not a failure.
pub fn is_warning(text: &str) -> bool {
    State::ALL.into_iter().any(|state| state.warning() == Some(text))
}

/// At most one look in this time, and only while files are searched.
pub const EVERY: Duration = Duration::from_secs(180);
pub const BUDGET: Duration = Duration::from_secs(10);
/// How long an answer is still true when nobody looks again.
pub const LASTS: Duration = Duration::from_secs(3600);
/// A healthy index takes in a file within seconds, and under load in minutes.
const PATIENCE: u64 = 30 * 60;
/// After a start or a rebuild the index first catches up.
const SCAN: u64 = 2 * 3600;
/// Two looks this far apart have to see the same.
const APART: u64 = 10 * 60;
/// A file is replaced after this, so the proof stays fresh.
const FRESH: u64 = 3600;
/// So many more files in the sample are a scan at work, some thousand in all.
const MANY: u64 = 20;
const FOLDER: &str = "Library/Application Support/Ruycast";
const NAME: &str = "Spotlight check ";
const MEMORY: &str = "spotlight.json";
const TEXT: &str = "Ruycast sees by this file whether Spotlight still finds new files. It is safe to delete.\n";

/// What the index and the system answer. Tests give their own.
pub trait Ask {
    /// The names of the files in this folder that begin with these words.
    fn found(&self, folder: &Path, words: &str) -> Result<Vec<String>, String>;
    /// Whether the index of the disk with this folder knows anything that was
    /// changed or added since then.
    fn newer(&self, folder: &Path, since: u64) -> Result<bool, String>;
    /// How many files of that index fall in a fixed sample. A scan of old
    /// files shows only here: they keep their dates.
    fn sample(&self, folder: &Path) -> Result<u64, String>;
    /// What `mdutil -s -v` says about that disk.
    fn volume(&self, folder: &Path) -> Result<String, String>;
    fn started(&self) -> Option<u64>;
    /// When the Mac last woke up; nothing when it never slept.
    fn woke(&self) -> Option<u64>;
}
/// What earlier looks saw. Kept beside the files that they are about.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Memory {
    /// The newest file that was found, by the time in its name.
    anchor: Option<u64>,
    /// The sample when the index last worked.
    sample: Option<u64>,
    /// Since when nothing moved.
    still: Option<Still>,
    /// When it was first said that the index stands still.
    stalled: Option<u64>,
}
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
struct Still {
    at: u64,
    sample: u64,
    newest: u64,
}
/// Whether indexing is on, and how long ago the last scan began.
fn volume(text: &str) -> (Option<bool>, Option<u64>) {
    let on = if text.contains("Indexing enabled") {
        Some(true)
    } else {
        ["ndexing disabled", "ndexing and searching disabled"].iter().any(|off| text.contains(off)).then_some(false)
    };
    let scan = text.split_once("Scan base time:").and_then(|(_, rest)| rest.split_once('(')?.1.split_once(" seconds ago")?.0.trim().parse().ok());
    (on, scan)
}
fn name(written: u64) -> String {
    format!("{NAME}{written}.txt")
}
/// The files of earlier looks by their time, the newest last. A time in the
/// future is of a clock that was wrong.
fn probes(folder: &Path, now: u64) -> Vec<u64> {
    let mut found = vec![];
    for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
        let Some(written) = entry.file_name().to_str().and_then(|name| name.strip_prefix(NAME)?.strip_suffix(".txt")?.parse::<u64>().ok()) else { continue };
        if written > now {
            let _ = fs::remove_file(entry.path());
        } else {
            found.push(written);
        }
    }
    found.sort_unstable();
    found
}
fn write(folder: &Path, now: u64) -> Result<(), String> {
    crate::private_storage::secure_directory(folder).map_err(|error| error.to_string())?;
    let file = fs::OpenOptions::new().write(true).create_new(true).mode(0o600).custom_flags(libc::O_NOFOLLOW).open(folder.join(name(now)));
    match file {
        Ok(mut file) => file.write_all(TEXT.as_bytes()).map_err(|error| error.to_string()),
        // Another look in the same second.
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => Ok(()),
        Err(error) => Err(error.to_string()),
    }
}
/// Whether a found file is one of these.
pub fn is_probe(path: &str) -> bool {
    path.contains("/Library/Application Support/Ruycast/") && path.rsplit('/').next().is_some_and(|name| name.starts_with(NAME))
}
pub fn look(home: &Path, now: u64, ask: &dyn Ask) -> Result<State, String> {
    let folder = home.join(FOLDER);
    let path = folder.join(MEMORY);
    let before: Memory = fs::read(&path).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default();
    let mut memory = before.clone();
    let state = judge(home, &folder, now, ask, &mut memory);
    if memory != before {
        let bytes = serde_json::to_vec_pretty(&memory).map_err(|error| error.to_string())?;
        crate::private_storage::write(&path, &bytes, true).map_err(|error| error.to_string())?;
    }
    state
}
fn judge(home: &Path, folder: &Path, now: u64, ask: &dyn Ask, memory: &mut Memory) -> Result<State, String> {
    // Times of a clock that was wrong prove nothing.
    if [memory.anchor, memory.stalled, memory.still.map(|still| still.at)].into_iter().flatten().any(|time| time > now) {
        *memory = Memory::default();
    }
    let probes = probes(folder, now);
    let Some(newest) = probes.last().copied() else {
        *memory = Memory::default();
        write(folder, now)?;
        let off = volume(&ask.volume(home)?).0 == Some(false);
        return Ok(if off { State::Off } else { State::Unknown });
    };
    // The one that was found last stays beside the newest: when the index
    // loses it too, it was rebuilt or this place was left out on purpose.
    for old in probes.iter().copied() {
        if old != newest && Some(old) != memory.anchor {
            let _ = fs::remove_file(folder.join(name(old)));
        }
    }
    let known = ask.found(folder, NAME)?;
    let is_known = |written: u64| known.contains(&name(written));
    if is_known(newest) {
        let due = now - newest >= FRESH;
        let sample = if due || memory.sample.is_none() { ask.sample(home).ok() } else { None };
        *memory = Memory { anchor: Some(newest), sample: sample.or(memory.sample), still: None, stalled: None };
        if due {
            for old in probes.into_iter().filter(|old| *old != newest) {
                let _ = fs::remove_file(folder.join(name(old)));
            }
            write(folder, now)?;
        }
        return Ok(State::Working);
    }
    let (on, scan) = volume(&ask.volume(home)?);
    if on != Some(true) {
        memory.still = None;
        return Ok(if on == Some(false) { State::Off } else { State::Unknown });
    }
    let (Some(started), Some(scan)) = (ask.started(), scan) else { return Ok(State::Unknown) };
    let awake = started.max(ask.woke().unwrap_or(0));
    if now - newest < PATIENCE || now.saturating_sub(awake) < PATIENCE {
        return Ok(State::Unknown);
    }
    let alive = ask.newer(home, newest)?;
    if alive && now - newest >= FRESH {
        // This one was passed over; the next one gets a new chance.
        write(folder, now)?;
    }
    let Some(anchor) = memory.anchor.map(is_known) else { return Ok(State::Unknown) };
    let sample = ask.sample(home)?;
    if sample == 0 {
        // No disk is that empty: this count sees nothing, so no progress either.
        memory.still = None;
        return Ok(State::Unknown);
    }
    let last = memory.still.filter(|still| still.newest == newest);
    let more = last.map_or(0, |last| sample.saturating_sub(last.sample));
    // Fewer files is an index at work too: it takes out what was deleted.
    if alive || last.is_none_or(|last| last.sample != sample) {
        memory.still = Some(Still { at: now, sample, newest });
        // Without the older file it is a rebuild when most of the index is gone.
        let gone = memory.sample.is_some_and(|usual| sample < usual / 5 * 4);
        return Ok(if more >= MANY && (gone || anchor && !alive) { State::Building } else { State::Unknown });
    }
    let Some(still) = memory.still else { return Ok(State::Unknown) };
    let settled = scan.min(now.saturating_sub(started)) >= SCAN && now.saturating_sub(still.at.max(awake)) >= APART;
    if !anchor || !settled {
        return Ok(State::Unknown);
    }
    let first = *memory.stalled.get_or_insert(now);
    Ok(if started > first { State::Stuck } else { State::Stalled })
}

pub struct Native<'a>(pub &'a Ticket);
impl Native<'_> {
    fn answer(&self, executable: &str, args: &[&str]) -> Result<String, String> {
        let mut bytes = vec![];
        crate::os_command::stream(executable, args, self.0, 65_536, true, |new| {
            bytes.extend_from_slice(new);
            false
        })?;
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    }
    /// How many files on the disk with this folder.
    fn count(&self, folder: &Path, predicate: &str) -> Result<u64, String> {
        let disk = mount(folder).ok_or("Unknown disk.")?;
        self.answer("/usr/bin/mdfind", &["-count", "-onlyin", &disk, predicate])?.trim().parse().map_err(|_| "Unknown answer.".into())
    }
}
impl Ask for Native<'_> {
    fn found(&self, folder: &Path, words: &str) -> Result<Vec<String>, String> {
        let folder = folder.to_str().ok_or("Unusual folder name.")?;
        let paths = self.answer("/usr/bin/mdfind", &["-0", "-onlyin", folder, &format!("kMDItemFSName == \"{words}*\"")])?;
        Ok(paths.split('\0').filter_map(|path| path.rsplit('/').next()).filter(|name| !name.is_empty()).map(str::to_owned).collect())
    }
    fn newer(&self, folder: &Path, since: u64) -> Result<bool, String> {
        let since = chrono::DateTime::<chrono::Utc>::from_timestamp(since as i64, 0).ok_or("Unknown time.")?.format("%Y-%m-%dT%H:%M:%SZ");
        // The own file was not found, so whatever this counts is another one.
        let between = |date: &str| format!("({date} >= $time.iso({since}) && {date} <= $time.now)");
        Ok(self.count(folder, &format!("{} || {}", between("kMDItemFSContentChangeDate"), between("kMDItemDateAdded")))? > 0)
    }
    fn sample(&self, folder: &Path) -> Result<u64, String> {
        // About one file in fifty; all of them would take half a minute.
        self.count(folder, "kMDItemFSSize >= 2000 && kMDItemFSSize <= 2255")
    }
    fn volume(&self, folder: &Path) -> Result<String, String> {
        self.answer("/usr/bin/mdutil", &["-s", "-v", &mount(folder).ok_or("Unknown disk.")?])
    }
    fn started(&self) -> Option<u64> {
        seconds(c"kern.boottime")
    }
    fn woke(&self) -> Option<u64> {
        seconds(c"kern.waketime").filter(|time| *time > 0)
    }
}
fn seconds(name: &std::ffi::CStr) -> Option<u64> {
    let mut time = libc::timeval { tv_sec: 0, tv_usec: 0 };
    let mut size = std::mem::size_of::<libc::timeval>();
    // SAFETY: the buffer is one timeval and its size is given with it.
    let result = unsafe { libc::sysctlbyname(name.as_ptr(), (&raw mut time).cast(), &mut size, std::ptr::null_mut(), 0) };
    (result == 0 && size == std::mem::size_of::<libc::timeval>()).then_some(time.tv_sec as u64)
}
/// The disk that holds a folder, as `mdutil` wants it.
fn mount(folder: &Path) -> Option<String> {
    use std::os::unix::ffi::OsStrExt;
    let path = std::ffi::CString::new(folder.as_os_str().as_bytes()).ok()?;
    let mut info = std::mem::MaybeUninit::<libc::statfs>::zeroed();
    // SAFETY: the path ends with a zero byte and the buffer is one statfs.
    if unsafe { libc::statfs(path.as_ptr(), info.as_mut_ptr()) } != 0 {
        return None;
    }
    // SAFETY: filled by the call, with a name that ends with a zero byte.
    let name = unsafe { std::ffi::CStr::from_ptr(info.assume_init_ref().f_mntonname.as_ptr()) };
    name.to_str().ok().map(str::to_owned)
}
pub fn check(home: &Path, ticket: &Ticket) -> Result<State, String> {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_err(|error| error.to_string())?.as_secs();
    look(home, now, &Native(ticket))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::Cell, path::PathBuf};
    const HOUR: u64 = 3600;
    const START: u64 = 1_800_000_000;
    /// A fake Mac whose index does what the test sets.
    struct Mac {
        home: PathBuf,
        now: Cell<u64>,
        /// The index takes in new files, twenty seconds later.
        works: Cell<bool>,
        excluded: Cell<bool>,
        on: Cell<&'static str>,
        known: std::cell::RefCell<Vec<u64>>,
        /// The newest date of any other file in the index.
        others: Cell<u64>,
        sample: Cell<u64>,
        started: Cell<u64>,
        scanned: Cell<u64>,
        woke: Cell<u64>,
    }
    impl Mac {
        fn new() -> Self {
            static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
            let home = std::env::temp_dir().join(format!("ruycast-index-{}-{}", std::process::id(), NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
            fs::create_dir_all(home.join(FOLDER).parent().unwrap()).unwrap();
            Self { home, now: Cell::new(START), works: Cell::new(true), excluded: Cell::new(false), on: Cell::new("Indexing enabled. "), known: Default::default(), others: Cell::new(START - HOUR), sample: Cell::new(9000), started: Cell::new(START - 100 * HOUR), scanned: Cell::new(START - 100 * HOUR), woke: Cell::new(0) }
        }
        /// One that was seen to work, with a fresh file that is not found yet.
        fn proven() -> Self {
            let mac = Self::new();
            assert_eq!((mac.after(0), mac.after(60), mac.after(FRESH)), (State::Unknown, State::Working, State::Working));
            assert_eq!(mac.files(), 2);
            mac
        }
        fn broken() -> Self {
            let mac = Self::proven();
            mac.works.set(false);
            mac
        }
        fn after(&self, seconds: u64) -> State {
            self.now.set(self.now.get() + seconds);
            look(&self.home, self.now.get(), self).unwrap()
        }
        fn restart(&self) {
            self.started.set(self.now.get());
            self.scanned.set(self.now.get());
        }
        fn files(&self) -> usize {
            probes(&self.home.join(FOLDER), u64::MAX).len()
        }
    }
    impl Drop for Mac {
        fn drop(&mut self) { let _ = fs::remove_dir_all(&self.home); }
    }
    impl Ask for Mac {
        fn found(&self, folder: &Path, _: &str) -> Result<Vec<String>, String> {
            let mut known = self.known.borrow_mut();
            if self.works.get() {
                known.extend(probes(folder, u64::MAX).into_iter().filter(|written| written + 20 <= self.now.get()));
            }
            let silent = self.excluded.get() || self.on.get() != "Indexing enabled. ";
            Ok(probes(folder, u64::MAX).into_iter().filter(|written| !silent && known.contains(written)).map(name).collect())
        }
        fn newer(&self, _: &Path, since: u64) -> Result<bool, String> { Ok(self.others.get() >= since) }
        fn sample(&self, _: &Path) -> Result<u64, String> { Ok(self.sample.get()) }
        fn volume(&self, _: &Path) -> Result<String, String> {
            Ok(format!("/System/Volumes/Data:\n\t{}\n\tScan base time: 2026-12-17 19:04:21 +0000 ({} seconds ago), reasoning: '(null)'\n", self.on.get(), self.now.get() - self.scanned.get()))
        }
        fn started(&self) -> Option<u64> { Some(self.started.get()) }
        fn woke(&self) -> Option<u64> { Some(self.woke.get()).filter(|time| *time > 0) }
    }
    const SILENT: [State; 2] = [State::Unknown, State::Working];
    #[test]
    fn a_healthy_index_never_warns_whatever_the_mac_does() {
        let mac = Mac::new();
        assert_eq!(mac.after(0), State::Unknown);
        for wait in [1, 180, 600, HOUR, 5 * HOUR, 60 * HOUR, 180, 180, 24 * 30 * HOUR] {
            assert!(SILENT.contains(&mac.after(wait)), "after {wait}");
            assert!(mac.files() <= 2);
        }
        // Asleep right after a look and opened after the weekend. The index
        // gets its time, also when somebody looks at once and keeps looking.
        let mac = Mac::broken();
        mac.now.set(mac.now.get() + 60 * HOUR);
        mac.woke.set(mac.now.get());
        for _ in 0..9 {
            assert_eq!(mac.after(180), State::Unknown);
        }
        mac.works.set(true);
        assert_eq!(mac.after(60), State::Working);
        // A restart with files from before it.
        mac.restart();
        for wait in [70, 180, 20 * 60, 3 * HOUR] {
            assert!(SILENT.contains(&mac.after(wait)), "{wait}");
        }
    }
    #[test]
    fn without_a_time_when_it_worked_nothing_is_said() {
        // Broken before Ruycast ever looked: silence is better than a guess.
        let mac = Mac::new();
        mac.works.set(false);
        for wait in [0, 180, HOUR, 600, 600, 50 * HOUR, 600, 3 * HOUR, 600] {
            assert_eq!(mac.after(wait), State::Unknown, "{wait}");
        }
        // Mended, and then it is known.
        mac.works.set(true);
        assert_eq!(mac.after(60), State::Working);
        mac.works.set(false);
        assert_eq!((mac.after(60), mac.after(HOUR), mac.after(APART)), (State::Unknown, State::Unknown, State::Stalled));
    }
    #[test]
    fn an_index_that_stands_still_is_named_after_two_looks_without_progress() {
        let mac = Mac::broken();
        assert_eq!((mac.after(PATIENCE - 1), mac.after(1)), (State::Unknown, State::Unknown));
        assert_eq!((mac.after(180), mac.after(APART - 181), mac.after(1)), (State::Unknown, State::Unknown, State::Stalled));
        assert_eq!((mac.after(180), mac.after(30 * HOUR), mac.files()), (State::Stalled, State::Stalled, 2));
        // Any change is an index at work, also when it only takes files out.
        for sample in [8000, 8001] {
            mac.sample.set(sample);
            assert_eq!((mac.after(180), mac.after(180), mac.after(APART)), (State::Unknown, State::Unknown, State::Stalled), "{sample}");
        }
        // A count that sees nothing proves nothing.
        mac.sample.set(0);
        assert_eq!((mac.after(180), mac.after(APART), mac.after(APART)), (State::Unknown, State::Unknown, State::Unknown));
        mac.sample.set(8001);
        assert_eq!((mac.after(180), mac.after(APART)), (State::Unknown, State::Stalled));
        // Just woken up it says nothing, though the last look was long ago.
        mac.now.set(mac.now.get() + 9 * HOUR);
        mac.woke.set(mac.now.get() - 60);
        assert_eq!((mac.after(0), mac.after(PATIENCE)), (State::Unknown, State::Stalled));
        // A restart gets its time; without effect only a rebuild is left.
        mac.restart();
        assert_eq!((mac.after(60), mac.after(PATIENCE), mac.after(SCAN)), (State::Unknown, State::Unknown, State::Stuck));
        mac.works.set(true);
        assert_eq!(mac.after(60), State::Working);
        // The next time it starts with a restart again.
        mac.works.set(false);
        assert_eq!((mac.after(HOUR), mac.after(APART)), (State::Unknown, State::Stalled));
    }
    #[test]
    fn a_long_queue_of_old_files_is_progress() {
        // A restore or a big copy: no newer dates, but more and more files.
        let mac = Mac::broken();
        mac.after(HOUR);
        for round in 0..20 {
            mac.sample.set(mac.sample.get() + 300);
            assert_eq!(mac.after(180), State::Building, "{round}");
        }
        // It goes slower at the end: then it says nothing, and no alarm.
        for _ in 0..9 {
            mac.sample.set(mac.sample.get() + 1);
            assert_eq!(mac.after(APART), State::Unknown);
        }
        // The same while a lot is taken out.
        let mac = Mac::broken();
        mac.after(HOUR);
        for _ in 0..9 {
            mac.sample.set(mac.sample.get() - 300);
            assert_eq!(mac.after(APART), State::Unknown);
        }
        // Other new files come in, many at once, only not this one.
        let mac = Mac::broken();
        for _ in 0..9 {
            mac.sample.set(mac.sample.get() + 300);
            mac.others.set(mac.now.get());
            assert_eq!(mac.after(HOUR / 2 + 60), State::Unknown);
        }
    }
    #[test]
    fn a_healthy_look_writes_nothing() {
        let mac = Mac::proven();
        assert_eq!(mac.after(60), State::Working);
        let memory = mac.home.join(FOLDER).join(MEMORY);
        fs::remove_file(&memory).unwrap();
        // What it knew is gone, so the first look writes it and the next do not.
        assert_eq!(mac.after(60), State::Working);
        let first = fs::metadata(&memory).unwrap();
        assert_eq!(mac.after(60), State::Working);
        let next = fs::metadata(&memory).unwrap();
        use std::os::unix::fs::MetadataExt;
        assert_eq!((first.ino(), first.mtime_nsec()), (next.ino(), next.mtime_nsec()));
    }
    #[test]
    fn a_file_that_is_passed_over_gets_a_successor() {
        for proven in [false, true] {
            let mac = if proven { Mac::proven() } else { Mac::new() };
            mac.after(0);
            let passed = *probes(&mac.home.join(FOLDER), u64::MAX).last().unwrap();
            mac.works.set(false);
            mac.others.set(mac.now.get() + 9 * HOUR);
            assert_eq!(mac.after(2 * HOUR), State::Unknown);
            let next = *probes(&mac.home.join(FOLDER), u64::MAX).last().unwrap();
            assert!(next > passed, "{proven}");
            // Taken in again, and the one that was found before stays the anchor.
            mac.works.set(true);
            assert_eq!(mac.after(180), State::Working);
            mac.works.set(false);
            assert_eq!((mac.after(FRESH), mac.after(PATIENCE), mac.files()), (State::Working, State::Unknown, 2));
        }
    }
    #[test]
    fn a_place_that_is_left_out_is_no_stall_and_a_rebuild_is_named() {
        for restart in [false, true] {
            for used in [false, true] {
                let mac = Mac::proven();
                mac.excluded.set(true);
                if restart { mac.restart(); }
                for wait in [60, HOUR, 180, APART, 3 * HOUR, APART, 50 * HOUR, APART] {
                    if used {
                        mac.others.set(mac.now.get());
                        mac.sample.set(mac.sample.get() + 40);
                    }
                    assert_eq!(mac.after(wait), State::Unknown, "restart {restart}, used {used}, {wait}");
                }
            }
        }
        // A rebuild forgets everything and then takes in more and more.
        let mac = Mac::proven();
        mac.known.borrow_mut().clear();
        mac.works.set(false);
        mac.scanned.set(mac.now.get());
        mac.sample.set(50);
        assert_eq!((mac.after(60), mac.after(PATIENCE)), (State::Unknown, State::Unknown));
        for sample in [400, 2000, 6000] {
            mac.sample.set(sample);
            mac.others.set(mac.now.get());
            assert_eq!(mac.after(180), State::Building, "{sample}");
        }
        mac.sample.set(8990);
        assert_eq!(mac.after(180), State::Unknown, "nearly done");
        mac.works.set(true);
        assert_eq!(mac.after(60), State::Working);
    }
    #[test]
    fn an_index_that_is_off_or_unclear_is_no_stall() {
        for off in ["Indexing disabled.", "Indexing and searching disabled."] {
            let mac = Mac::new();
            mac.on.set(off);
            assert_eq!((mac.after(0), mac.after(180)), (State::Off, State::Off));
            let mac = Mac::proven();
            mac.on.set(off);
            assert_eq!((mac.after(180), mac.after(5 * HOUR), mac.after(APART)), (State::Off, State::Off, State::Off));
        }
        let mac = Mac::broken();
        mac.on.set("Error: unknown indexing state.");
        assert_eq!((mac.after(HOUR), mac.after(9 * HOUR), mac.after(APART)), (State::Unknown, State::Unknown, State::Unknown));
        // A scan base that says nothing about this start of the Mac.
        let mac = Mac::broken();
        mac.started.set(mac.now.get());
        assert_eq!((mac.after(PATIENCE), mac.after(APART)), (State::Unknown, State::Unknown));
    }
    #[test]
    fn a_wrong_clock_and_foreign_files_are_harmless() {
        let mac = Mac::proven();
        mac.now.set(START + 999 * HOUR);
        mac.after(0);
        mac.now.set(START + 2 * HOUR);
        assert_eq!((mac.after(0), mac.after(60)), (State::Working, State::Working));
        let folder = mac.home.join(FOLDER);
        fs::write(folder.join("Spotlight check of mine.txt"), "mine").unwrap();
        fs::write(folder.join(MEMORY), "damaged").unwrap();
        assert!(SILENT.contains(&mac.after(HOUR)));
        assert!(folder.join("Spotlight check of mine.txt").exists());
        // Twice in one second is fine, and nothing changes the folder by a look.
        write(&folder, mac.now.get()).unwrap();
        write(&folder, mac.now.get()).unwrap();
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&folder, fs::Permissions::from_mode(0o750)).unwrap();
        mac.after(60);
        assert_eq!(fs::metadata(&folder).unwrap().permissions().mode() & 0o777, 0o750);
        assert!(is_probe(&format!("/Users/me/{FOLDER}/{}", name(1))) && !is_probe("/Users/me/Documents/Spotlight check 1.txt"));
    }
    #[test]
    fn the_answer_of_mdutil_and_the_times_of_this_mac_are_read() {
        let text = "/System/Volumes/Data:\n\tIndexing enabled. \n\tScan base time: 2026-12-17 19:04:21 +0000 (698099 seconds ago), reasoning: '(null)'\n";
        assert_eq!(volume(text), (Some(true), Some(698_099)));
        assert_eq!(volume("/:\n\tIndexing and searching disabled.\n"), (Some(false), None));
        assert_eq!(volume("/x:\n\tError: unknown indexing state.\n"), (None, None));
        assert!(mount(Path::new("/")).is_some_and(|mount| mount == "/"));
        let ticket = Ticket { deadline: std::time::Instant::now() + BUDGET, live: std::sync::Arc::new(|| true) };
        assert!(Native(&ticket).started().is_some_and(|since| since > 1_700_000_000));
        for state in State::ALL {
            assert!(state.warning().is_none_or(is_warning));
        }
        assert!(!is_warning("") && State::Off.warning().is_none());
    }
    /// By hand, on a Mac whose index works: a new file in the real folder is
    /// found, how long that takes, and that it moves what a look counts. It
    /// removes its file again.
    #[test]
    #[ignore = "writes one file in the own folder and asks the real Spotlight"]
    fn the_real_index_takes_in_a_new_file() {
        let home = PathBuf::from(std::env::var_os("HOME").unwrap());
        let folder = home.join(FOLDER);
        let clock = || SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs();
        let now = clock();
        let ticket = Ticket { deadline: std::time::Instant::now() + Duration::from_secs(900), live: std::sync::Arc::new(|| true) };
        let ask = Native(&ticket);
        for (what, answer) in [("sample", ask.sample(&home).map(|count| count.to_string())), ("newer than ten minutes", ask.newer(&home, now - 600).map(|any| any.to_string())), ("disk", ask.volume(&home))] {
            println!("{what}: {answer:?}");
        }
        println!("started {:?}, woke {:?}, now {now}", ask.started(), ask.woke());
        write(&folder, now).unwrap();
        let found = loop {
            if ask.found(&folder, NAME).unwrap().contains(&name(now)) { break Some(clock() - now); }
            if clock() - now > 600 { break None; }
            std::thread::sleep(Duration::from_secs(1));
        };
        println!("found after {found:?} s; newer: {:?}", ask.newer(&home, now));
        fs::remove_file(folder.join(name(now))).unwrap();
        assert!(found.is_some(), "not found within ten minutes");
    }
}
