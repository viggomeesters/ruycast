//! The password history in the Keychain. macOS may ask a person before it
//! gives access, and that takes as long as the person needs. Everything that
//! touches the item therefore goes through one worker with one access at a
//! time: a generated value is copied first and kept here afterwards, and
//! everybody who waits for the list shares the answer to one question.
use crate::{
    control::{HostEvent, ProfileLease},
    execution::Live,
    utilities::{decode_passwords, encode_passwords, Entry, PASSWORD_LIMIT},
};
use std::{
    fs::OpenOptions,
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU8, Ordering},
        mpsc::{sync_channel, Receiver, SyncSender},
        Arc, Condvar, Mutex, MutexGuard,
    },
    time::{Duration, Instant},
};

type Result<T> = std::result::Result<T, String>;
/// Present from just before a value is copied until it is kept or its loss was
/// told. Found at start, it means that Ruycast stopped in between. It holds no
/// value.
pub const MARKER: &str = "password-unsaved";
const STOPPED: &str = "Ruycast stopped before it could keep a generated password. If it was copied, it may be missing in Password History.";
const LOST: &str = "not kept in Password History.";
const DOUBT: &str = "it is not certain that Password History keeps";
const CHANGED: &str = "The history changed at the same time.";
/// The storage outcome of a value that is copied and certainly not kept, see
/// `utility_storage`.
pub(crate) const NOT_KEPT: u8 = 5;
/// Whether this message is about a loss, not about the list below it.
pub fn is_loss(text: &str) -> bool {
    text == STOPPED || text.contains(LOST) || text.contains(DOUBT)
}

pub trait Keychain: Send + Sync {
    /// None only when there is no history yet; a refusal is an error.
    fn read(&self) -> Result<Option<Vec<u8>>>;
    /// `existing` says whether `read` found a history. Without one, a history
    /// that turns up after all must be left as it is: that gives false.
    fn write(&self, bytes: &[u8], existing: bool) -> Result<bool>;
}
struct Generated {
    entry: Entry,
    /// The storage outcome of the run, see `utility_storage`.
    phase: Arc<AtomicU8>,
    done: Option<SyncSender<Result<()>>>,
}
#[derive(Default)]
struct State {
    /// Copied, not kept yet; the oldest first.
    waiting: Vec<Generated>,
    /// Being written now. They stay here, so that none is lost with the worker.
    saving: Vec<Generated>,
    /// Values that are about to be copied.
    announced: usize,
    /// Who waits for the list, and the views that show it.
    readers: usize,
    /// Somebody waits for the list.
    wanted: bool,
    running: bool,
    /// Only while there are readers.
    latest: Option<Result<Vec<Entry>>>,
    lost: Option<Lost>,
    serial: u64,
}
#[derive(Default)]
struct Lost {
    serial: u64,
    /// Since Password History was opened, for that view.
    all: Tally,
    /// Not told on screen yet, for the notice.
    untold: Tally,
    reason: String,
}
#[derive(Clone, Copy, Default)]
struct Tally {
    count: usize,
    /// One of them may be there after all.
    doubt: bool,
}
impl Tally {
    fn add(&mut self, more: Tally) {
        self.count += more.count;
        self.doubt |= more.doubt;
    }
    fn text(self, reason: &str) -> String {
        if reason == STOPPED {
            return reason.into();
        }
        let (what, them) = if self.count == 1 { ("Copied, but".into(), "it") } else { (format!("{} passwords were copied, but", self.count), "them") };
        if self.doubt { format!("{what} {DOUBT} {them}. {reason}") } else { format!("{what} {LOST} {reason}") }
    }
}
struct Shared {
    keychain: Box<dyn Keychain>,
    marker: PathBuf,
    state: Mutex<State>,
    changed: Condvar,
    wake: SyncSender<HostEvent>,
    _lease: Option<ProfileLease>,
}
pub struct PasswordHistory(Arc<Shared>);
/// Holds the list that was read, for as long as somebody uses it.
pub struct Reading(Arc<Shared>);
impl Drop for Reading {
    fn drop(&mut self) {
        let mut state = self.0.lock();
        state.readers -= 1;
        if state.readers == 0 {
            state.wanted = false;
            state.latest = None;
        }
    }
}
/// A value on its way to the clipboard. Once it is there it is kept, also when
/// what comes after the copy fails.
pub struct Announced {
    shared: Arc<Shared>,
    value: Option<(Entry, Arc<AtomicU8>)>,
    copied: bool,
}
impl Announced {
    pub fn copied(&mut self) {
        self.copied = true;
    }
    /// Never waits: the receiver gets the outcome, and `lost` has it for the
    /// person when the value could not be kept.
    pub fn keep(mut self) -> Receiver<Result<()>> {
        self.hand_over().expect("the value is handed over once")
    }
    fn hand_over(&mut self) -> Option<Receiver<Result<()>>> {
        let (entry, phase) = self.value.take()?;
        let (done, outcome) = sync_channel(1);
        phase.store(1, Ordering::Release);
        let mut state = self.shared.lock();
        state.announced -= 1;
        state.latest = None;
        state.waiting.push(Generated { entry, phase, done: Some(done) });
        // The history would not hold more of them either.
        if state.waiting.len() > PASSWORD_LIMIT {
            let oldest = state.waiting.remove(0);
            oldest.finish(1, Ok(()));
        }
        self.shared.start(state);
        Some(outcome)
    }
}
impl Drop for Announced {
    fn drop(&mut self) {
        if self.copied {
            self.hand_over();
        } else if self.value.take().is_some() {
            let mut state = self.shared.lock();
            state.announced -= 1;
            self.shared.settled(state);
        }
    }
}
impl PasswordHistory {
    pub fn new(keychain: Box<dyn Keychain>, root: &Path, lease: Option<ProfileLease>, wake: SyncSender<HostEvent>) -> Self {
        let marker = root.join(MARKER);
        let mut state = State::default();
        if std::fs::symlink_metadata(&marker).is_ok() {
            state.lose(Tally { count: 1, doubt: true }, STOPPED);
        }
        Self(Arc::new(Shared { keychain, marker, state: Mutex::new(state), changed: Condvar::new(), wake, _lease: lease }))
    }
    /// Before the copy, so that also a stop right after it is noticed.
    pub fn announce(&self, entry: Entry, phase: Arc<AtomicU8>) -> Announced {
        let mut state = self.0.lock();
        state.announced += 1;
        self.0.mark();
        Announced { shared: self.0.clone(), value: Some((entry, phase)), copied: false }
    }
    /// The list for a request that comes now is read again, not remembered.
    pub fn forget(&self) {
        self.0.lock().latest = None;
    }
    /// For a view that opens now. What it reads is there until it closes.
    pub fn view(&self) -> Reading {
        self.forget();
        self.reading()
    }
    fn reading(&self) -> Reading {
        self.0.lock().readers += 1;
        Reading(self.0.clone())
    }
    /// Waits for the list, as long as the caller is live.
    pub fn read(&self, live: &Live) -> Result<Vec<Entry>> {
        // Declared first, so that it goes after the lock.
        let _reading = self.reading();
        let mut state = self.0.lock();
        loop {
            if !live() {
                return Err("Utilities request expired or was cancelled.".into());
            }
            if let Some(latest) = &state.latest {
                return latest.clone();
            }
            state.wanted = true;
            self.0.start(state);
            state = self.0.lock();
            if state.latest.is_none() {
                state = self.0.changed.wait_timeout(state, crate::deadline::POLL).unwrap_or_else(|p| p.into_inner()).0;
            }
        }
    }
    /// What could not be kept and was not reported yet, with its number.
    pub fn lost(&self) -> Option<(u64, String)> {
        self.0.lock().lost.as_ref().filter(|lost| lost.untold.count > 0).map(|lost| (lost.serial, lost.untold.text(&lost.reason)))
    }
    pub fn reported(&self, serial: u64) {
        let mut state = self.0.lock();
        if let Some(lost) = state.lost.as_mut().filter(|lost| lost.serial == serial) {
            lost.untold = Tally::default();
        }
        self.0.unmark(&state);
    }
    pub fn has_lost(&self) -> bool {
        self.0.lock().lost.is_some()
    }
    /// The same for Password History itself, which goes on showing it.
    pub fn take_lost(&self) -> Option<String> {
        let mut state = self.0.lock();
        let lost = state.lost.take()?;
        self.0.unmark(&state);
        Some(lost.all.text(&lost.reason))
    }
    /// Lets an access that is almost done finish. A question that is still
    /// open does not hold up the end of the app; the marker stays for it.
    pub fn finish(&self, grace: Duration) {
        let end = Instant::now() + grace;
        let mut state = self.0.lock();
        while state.unsettled() && Instant::now() < end {
            state = self.0.changed.wait_timeout(state, end.saturating_duration_since(Instant::now())).unwrap_or_else(|p| p.into_inner()).0;
        }
    }
}
impl Generated {
    fn finish(mut self, phase: u8, outcome: Result<()>) {
        self.phase.store(phase, Ordering::Release);
        if let Some(done) = self.done.take() {
            let _ = done.try_send(outcome);
        }
    }
}
impl State {
    fn unsettled(&self) -> bool {
        self.announced > 0 || !self.waiting.is_empty() || !self.saving.is_empty()
    }
    fn lose(&mut self, more: Tally, reason: &str) {
        self.serial += 1;
        let lost = self.lost.get_or_insert_default();
        lost.serial = self.serial;
        lost.all.add(more);
        lost.untold.add(more);
        lost.reason = reason.into();
    }
    /// One refusal answers everybody who waited for it, so that the same
    /// question does not come back for the next one in line. What a failed
    /// write left behind is unknown; `broken` says that it did not even end.
    fn refuse(&mut self, reason: &str, broken: bool) {
        let doubt = broken && !self.saving.is_empty();
        let taken = std::mem::take(&mut self.saving).into_iter().map(|g| (g, 1));
        let all: Vec<_> = taken.chain(std::mem::take(&mut self.waiting).into_iter().map(|g| (g, NOT_KEPT))).collect();
        let count = all.len();
        for (generated, phase) in all {
            generated.finish(phase, Err(Tally { count: 1, doubt: broken && phase != NOT_KEPT }.text(reason)));
        }
        if count > 0 {
            self.lose(Tally { count, doubt }, reason);
        }
        self.answer(Err(reason.into()));
    }
    fn answer(&mut self, latest: Result<Vec<Entry>>) {
        if std::mem::take(&mut self.wanted) {
            self.latest = Some(latest);
        }
    }
}
impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }
    fn start(self: &Arc<Self>, mut state: MutexGuard<'_, State>) {
        if state.running {
            return;
        }
        state.running = true;
        let shared = self.clone();
        let started = std::thread::Builder::new().name("ruycast-keychain".into()).spawn(move || shared.run());
        if started.is_err() {
            state.running = false;
            state.refuse("Could not start the Keychain worker.", false);
            self.settled(state);
        }
    }
    fn mark(&self) {
        // Without the marker only the notice after an early stop is missing.
        let _ = OpenOptions::new().write(true).create(true).truncate(false).mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC).open(&self.marker);
    }
    fn unmark(&self, state: &State) {
        if !state.unsettled() && state.lost.as_ref().is_none_or(|lost| lost.untold.count == 0) {
            let _ = std::fs::remove_file(&self.marker);
        }
    }
    fn settled(&self, state: MutexGuard<'_, State>) {
        self.unmark(&state);
        drop(state);
        self.changed.notify_all();
        let _ = self.wake.try_send(HostEvent::UiWake);
    }
    fn run(&self) {
        loop {
            {
                let mut state = self.lock();
                if state.waiting.is_empty() && !state.wanted {
                    state.running = false;
                    return;
                }
            }
            if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.access())).is_err() {
                let mut state = self.lock();
                state.refuse("The Keychain worker stopped unexpectedly.", true);
                self.settled(state);
            }
        }
    }
    fn load(&self) -> Result<(bool, Vec<Entry>)> {
        self.keychain.read().and_then(|bytes| Ok((bytes.is_some(), decode_passwords(bytes)?)))
    }
    /// Reads the history and adds what waits by then. macOS can ask at both.
    fn access(&self) {
        let read = self.load();
        let mut state = self.lock();
        let (existing, before) = match read {
            Ok(read) => read,
            Err(error) => {
                state.refuse(&error, false);
                return self.settled(state);
            }
        };
        if state.waiting.is_empty() {
            state.answer(Ok(before));
            return self.settled(state);
        }
        state.saving = std::mem::take(&mut state.waiting);
        let new: Vec<_> = state.saving.iter().rev().map(|generated| generated.entry.clone()).collect();
        drop(state);
        let (before, written) = self.save(&new, existing, before);
        let mut state = self.lock();
        match written {
            Ok(entries) => {
                for generated in std::mem::take(&mut state.saving) {
                    generated.finish(2, Ok(()));
                }
                // With more waiting, the next round has the complete list.
                if state.waiting.is_empty() {
                    state.answer(Ok(entries));
                }
            }
            Err(error) => {
                // The list itself could be read; only the new values are lost.
                state.answer(before);
                state.refuse(&error, false);
            }
        }
        self.settled(state);
    }
    /// Gives the list that was there and the one that is there now. A history
    /// that turned up since it was read is read once more and added to.
    fn save(&self, new: &[Entry], mut existing: bool, mut before: Vec<Entry>) -> (Result<Vec<Entry>>, Result<Vec<Entry>>) {
        for again in [true, false] {
            let mut entries: Vec<_> = new.iter().chain(&before).cloned().collect();
            entries.truncate(PASSWORD_LIMIT);
            match encode_passwords(&entries).and_then(|bytes| self.keychain.write(&bytes, existing)) {
                Ok(true) => return (Ok(before), Ok(entries)),
                Err(error) => return (Ok(before), Err(error)),
                Ok(false) if again => match self.load() {
                    Ok(read) => (existing, before) = read,
                    Err(error) => return (Err(error.clone()), Err(error)),
                },
                Ok(false) => {}
            }
        }
        (Ok(before), Err(CHANGED.into()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{atomic::{AtomicBool, AtomicU64}, mpsc};
    /// One access at a time, and each waits for the test to answer it.
    struct Asked {
        data: Arc<Mutex<Option<Vec<u8>>>>,
        reads: mpsc::Sender<()>,
        writes: mpsc::Sender<()>,
        answers: Mutex<mpsc::Receiver<bool>>,
        /// The next write ends the worker.
        breaks: Arc<AtomicBool>,
    }
    impl Asked {
        fn wait(&self) -> Result<()> {
            if self.answers.lock().unwrap().recv_timeout(Duration::from_secs(10)).unwrap() { Ok(()) } else { Err("Access was denied (-128).".into()) }
        }
    }
    impl Keychain for Asked {
        fn read(&self) -> Result<Option<Vec<u8>>> {
            self.reads.send(()).unwrap();
            self.wait()?;
            Ok(self.data.lock().unwrap().clone())
        }
        fn write(&self, bytes: &[u8], existing: bool) -> Result<bool> {
            self.writes.send(()).unwrap();
            self.wait()?;
            assert!(!self.breaks.swap(false, Ordering::AcqRel), "owned failure of the worker");
            let mut data = self.data.lock().unwrap();
            if data.is_some() != existing {
                return Ok(false);
            }
            *data = Some(bytes.into());
            Ok(true)
        }
    }
    struct Fixture {
        history: Arc<PasswordHistory>,
        root: PathBuf,
        data: Arc<Mutex<Option<Vec<u8>>>>,
        reads: mpsc::Receiver<()>,
        writes: mpsc::Receiver<()>,
        answer: mpsc::Sender<bool>,
        breaks: Arc<AtomicBool>,
        _events: Receiver<HostEvent>,
    }
    impl Fixture {
        fn new(before: &[&str]) -> Self {
            static NEXT: AtomicU64 = AtomicU64::new(0);
            let root = std::env::temp_dir().canonicalize().unwrap().join(format!("ruycast-passwords-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
            crate::private_storage::secure_directory(&root).unwrap();
            let data = Arc::new(Mutex::new((!before.is_empty()).then(|| encode_passwords(&before.iter().map(|v| entry(v)).collect::<Vec<_>>()).unwrap())));
            let ((reads, read), (writes, written), (answer, answers)) = (mpsc::channel(), mpsc::channel(), mpsc::channel());
            let (wake, events) = sync_channel(64);
            let breaks = Arc::new(AtomicBool::new(false));
            let keychain = Asked { data: data.clone(), reads, writes, answers: Mutex::new(answers), breaks: breaks.clone() };
            let history = Arc::new(PasswordHistory::new(Box::new(keychain), &root, None, wake));
            Self { history, root, data, reads: read, writes: written, answer, breaks, _events: events }
        }
        fn asked(&self) {
            self.reads.recv_timeout(Duration::from_secs(10)).unwrap();
        }
        fn writing(&self) {
            self.writes.recv_timeout(Duration::from_secs(10)).unwrap();
        }
        fn stored(&self) -> Vec<String> {
            decode_passwords(self.data.lock().unwrap().clone()).unwrap().into_iter().map(|e| e.value).collect()
        }
        fn list(&self) -> std::thread::JoinHandle<Result<Vec<Entry>>> {
            let history = self.history.clone();
            std::thread::spawn(move || history.read(&(Arc::new(|| true) as Live)))
        }
        fn settle(&self) {
            let end = Instant::now() + Duration::from_secs(10);
            while self.history.0.lock().running {
                assert!(Instant::now() < end);
                std::thread::sleep(Duration::from_millis(2));
            }
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }
    fn entry(value: &str) -> Entry {
        Entry { value: value.into(), created: "2026-12-26T00:00:00Z".into() }
    }
    fn keep(fixture: &Fixture, value: &str) -> (Arc<AtomicU8>, Receiver<Result<()>>) {
        let phase = Arc::new(AtomicU8::new(4));
        let mut announced = fixture.history.announce(entry(value), phase.clone());
        announced.copied();
        (phase, announced.keep())
    }
    const SOON: Duration = Duration::from_secs(10);

    #[test]
    fn values_that_wait_for_one_question_are_kept_together_the_newest_first() {
        let fixture = Fixture::new(&["old"]);
        let (first, first_done) = keep(&fixture, "first");
        fixture.asked();
        let (second, second_done) = keep(&fixture, "second");
        assert_eq!(first.load(Ordering::Acquire), 1);
        assert!(fixture.root.join(MARKER).exists(), "an early stop is noticed at the next start");
        fixture.answer.send(true).unwrap();
        fixture.writing();
        // A value that comes during the write gets a round of its own.
        let (_, third_done) = keep(&fixture, "third");
        fixture.answer.send(true).unwrap();
        assert!(first_done.recv_timeout(SOON).unwrap().is_ok() && second_done.recv_timeout(SOON).unwrap().is_ok());
        assert_eq!((first.load(Ordering::Acquire), second.load(Ordering::Acquire)), (2, 2));
        assert_eq!(fixture.stored(), ["second", "first", "old"]);
        fixture.asked();
        fixture.answer.send(true).unwrap();
        fixture.writing();
        fixture.answer.send(true).unwrap();
        assert!(third_done.recv_timeout(SOON).unwrap().is_ok());
        assert_eq!(fixture.stored(), ["third", "second", "first", "old"]);
        fixture.settle();
        assert!(!fixture.root.join(MARKER).exists());
        assert!(fixture.history.lost().is_none());
    }
    #[test]
    fn one_refusal_answers_everybody_keeps_the_history_and_does_not_ask_again() {
        let fixture = Fixture::new(&["old"]);
        let (first, first_done) = keep(&fixture, "first");
        fixture.asked();
        let (_, second_done) = keep(&fixture, "second");
        let list = fixture.list();
        while !fixture.history.0.lock().wanted { std::thread::sleep(Duration::from_millis(1)); }
        fixture.answer.send(false).unwrap();
        assert!(first_done.recv_timeout(SOON).unwrap().is_err() && second_done.recv_timeout(SOON).unwrap().is_err());
        assert!(list.join().unwrap().err().unwrap().contains("denied"));
        fixture.settle();
        assert_eq!(fixture.stored(), ["old"]);
        assert_eq!(first.load(Ordering::Acquire), NOT_KEPT, "nothing was written");
        assert!(fixture.reads.try_recv().is_err() && fixture.writes.try_recv().is_err());
        let (serial, text) = fixture.history.lost().unwrap();
        assert!(text.starts_with("2 passwords were copied, but not kept") && text.contains("denied"), "{text}");
        assert!(!text.contains("first") && !text.contains("second"));
        assert!(fixture.root.join(MARKER).exists(), "not reported yet");
        fixture.history.reported(serial);
        assert!(fixture.history.lost().is_none() && !fixture.root.join(MARKER).exists());
        // Password History still says it, until it was opened.
        assert!(fixture.history.take_lost().unwrap().contains("2 passwords") && !fixture.history.has_lost());
        // The next one asks again and can succeed.
        let (_, done) = keep(&fixture, "third");
        fixture.asked();
        fixture.answer.send(true).unwrap();
        fixture.writing();
        fixture.answer.send(true).unwrap();
        assert!(done.recv_timeout(SOON).unwrap().is_ok());
        assert_eq!(fixture.stored(), ["third", "old"]);
    }
    #[test]
    fn a_refused_write_loses_only_the_new_value_and_an_unreadable_history_is_left() {
        let fixture = Fixture::new(&["old"]);
        let (phase, done) = keep(&fixture, "first");
        fixture.asked();
        fixture.answer.send(true).unwrap();
        fixture.writing();
        let list = fixture.list();
        while !fixture.history.0.lock().wanted { std::thread::sleep(Duration::from_millis(1)); }
        fixture.answer.send(false).unwrap();
        assert!(done.recv_timeout(SOON).unwrap().is_err());
        assert_eq!(phase.load(Ordering::Acquire), 1, "the outcome of a failed write is unknown");
        assert_eq!(list.join().unwrap().ok().unwrap().len(), 1);
        assert_eq!(fixture.stored(), ["old"]);
        fixture.settle();
        *fixture.data.lock().unwrap() = Some(b"broken".to_vec());
        let (_, done) = keep(&fixture, "second");
        fixture.asked();
        fixture.answer.send(true).unwrap();
        assert!(done.recv_timeout(SOON).unwrap().unwrap_err().contains("preserved"));
        assert_eq!(fixture.data.lock().unwrap().as_deref(), Some(b"broken".as_slice()));
        assert!(fixture.writes.try_recv().is_err());
    }
    #[test]
    fn readers_share_one_question_and_the_end_of_the_app_does_not_wait_for_it() {
        let fixture = Fixture::new(&["old"]);
        let view = fixture.history.view();
        let lists = [fixture.list(), fixture.list()];
        fixture.asked();
        let given_up = Arc::new(|| false) as Live;
        assert!(fixture.history.read(&given_up).is_err());
        fixture.answer.send(true).unwrap();
        for list in lists {
            assert_eq!(list.join().unwrap().ok().unwrap().len(), 1);
        }
        fixture.settle();
        // Typing in the open view uses what is there; nobody has it afterwards.
        assert_eq!(fixture.list().join().unwrap().ok().unwrap().len(), 1);
        assert!(fixture.reads.try_recv().is_err() && fixture.history.0.lock().latest.is_some());
        drop(view);
        assert!(fixture.history.0.lock().latest.is_none());
        let _done = keep(&fixture, "unsaved");
        fixture.asked();
        let started = Instant::now();
        fixture.history.finish(Duration::from_millis(50));
        assert!(started.elapsed() < Duration::from_secs(5));
        // The next start finds the marker and says so once.
        let (wake, _events) = sync_channel(4);
        let (reads, writes) = (mpsc::channel().0, mpsc::channel().0);
        let next = PasswordHistory::new(Box::new(Asked { data: fixture.data.clone(), reads, writes, answers: Mutex::new(mpsc::channel().1), breaks: Default::default() }), &fixture.root, None, wake);
        let (serial, text) = next.lost().unwrap();
        assert!(text.contains("may be missing") && !text.contains("unsaved"));
        next.reported(serial);
        assert!(next.lost().is_none() && !fixture.root.join(MARKER).exists());
        fixture.answer.send(false).unwrap();
        fixture.settle();
    }
    #[test]
    fn a_list_that_nobody_waits_for_any_more_is_not_remembered() {
        let fixture = Fixture::new(&["old"]);
        let live = Arc::new(AtomicBool::new(true));
        let (history, check) = (fixture.history.clone(), live.clone());
        let gone = std::thread::spawn(move || history.read(&(Arc::new(move || check.load(Ordering::Acquire)) as Live)));
        fixture.asked();
        live.store(false, Ordering::Release);
        assert!(gone.join().unwrap().is_err());
        fixture.answer.send(true).unwrap();
        fixture.settle();
        let state = fixture.history.0.lock();
        assert!(state.latest.is_none() && !state.wanted && state.readers == 0);
    }
    #[test]
    fn the_notice_counts_what_was_not_told_yet_and_password_history_counts_all() {
        let fixture = Fixture::new(&["old"]);
        let refuse = |value: &str| {
            let (_, done) = keep(&fixture, value);
            fixture.asked();
            fixture.answer.send(false).unwrap();
            assert!(done.recv_timeout(SOON).unwrap().is_err());
            fixture.settle();
        };
        refuse("first");
        fixture.history.reported(fixture.history.lost().unwrap().0);
        refuse("second");
        let (serial, text) = fixture.history.lost().unwrap();
        assert!(text.starts_with("Copied, but not kept"), "the first was told already: {text}");
        // Another one before this was told belongs in the same notice.
        refuse("third");
        fixture.history.reported(serial);
        let (serial, text) = fixture.history.lost().unwrap();
        assert!(text.starts_with("2 passwords were copied, but not kept"), "{text}");
        fixture.history.reported(serial);
        assert!(fixture.history.lost().is_none() && !fixture.root.join(MARKER).exists());
        assert!(fixture.history.take_lost().unwrap().starts_with("3 passwords were copied, but not kept"));
        refuse("fourth");
        assert!(fixture.history.take_lost().unwrap().starts_with("Copied, but not kept"));
    }
    #[test]
    fn a_worker_that_breaks_off_during_the_write_loses_nothing_silently() {
        let fixture = Fixture::new(&["old"]);
        let (first, first_done) = keep(&fixture, "first");
        fixture.asked();
        fixture.answer.send(true).unwrap();
        fixture.writing();
        let (second, second_done) = keep(&fixture, "second");
        fixture.breaks.store(true, Ordering::Release);
        fixture.answer.send(true).unwrap();
        let answers = [first_done, second_done].map(|done| done.recv_timeout(SOON).unwrap().unwrap_err());
        assert!(answers.iter().all(|answer| answer.contains("stopped unexpectedly")), "{answers:?}");
        // The first may have been written; the second was not yet.
        assert!(answers[0].starts_with("Copied, but it is not certain that Password History keeps it.") && answers[1].starts_with("Copied, but not kept"), "{answers:?}");
        fixture.settle();
        assert_eq!((first.load(Ordering::Acquire), second.load(Ordering::Acquire)), (1, NOT_KEPT));
        let text = fixture.history.lost().unwrap().1;
        assert!(text.starts_with("2 passwords were copied, but it is not certain that Password History keeps them.") && is_loss(&text), "{text}");
        assert!(fixture.root.join(MARKER).exists());
        assert_eq!(fixture.stored(), ["old"]);
        // The next one gets a new worker.
        let (_, done) = keep(&fixture, "third");
        fixture.asked();
        fixture.answer.send(true).unwrap();
        fixture.writing();
        fixture.answer.send(true).unwrap();
        assert!(done.recv_timeout(SOON).unwrap().is_ok());
        assert_eq!(fixture.stored(), ["third", "old"]);
    }
    #[test]
    fn a_history_that_turns_up_during_the_question_is_read_once_more_and_added_to() {
        let fixture = Fixture::new(&[]);
        let (_, done) = keep(&fixture, "new");
        fixture.asked();
        fixture.answer.send(true).unwrap();
        fixture.writing();
        *fixture.data.lock().unwrap() = Some(encode_passwords(&[entry("other")]).unwrap());
        fixture.answer.send(true).unwrap();
        fixture.asked();
        fixture.answer.send(true).unwrap();
        fixture.writing();
        fixture.answer.send(true).unwrap();
        assert!(done.recv_timeout(SOON).unwrap().is_ok());
        assert_eq!(fixture.stored(), ["new", "other"]);
        // A second change in a row is left alone, and said.
        *fixture.data.lock().unwrap() = None;
        let (_, done) = keep(&fixture, "later");
        for turn in [Some("one"), None] {
            fixture.asked();
            fixture.answer.send(true).unwrap();
            fixture.writing();
            *fixture.data.lock().unwrap() = turn.map(|value| encode_passwords(&[entry(value)]).unwrap());
            fixture.answer.send(true).unwrap();
        }
        assert!(done.recv_timeout(SOON).unwrap().unwrap_err().contains("changed"));
        assert!(fixture.data.lock().unwrap().is_none());
    }
    #[test]
    fn the_marker_is_there_before_the_copy_and_goes_when_nothing_was_copied() {
        let fixture = Fixture::new(&[]);
        let marked = || fixture.root.join(MARKER).exists();
        let announced = fixture.history.announce(entry("cancelled"), Default::default());
        assert!(marked());
        drop(announced);
        assert!(!marked() && fixture.history.lost().is_none() && fixture.reads.try_recv().is_err());
        // What was copied is kept, also when the run breaks off after it.
        let mut announced = fixture.history.announce(entry("copied"), Default::default());
        announced.copied();
        drop(announced);
        fixture.asked();
        assert!(marked());
        fixture.answer.send(true).unwrap();
        fixture.writing();
        fixture.answer.send(true).unwrap();
        fixture.settle();
        assert_eq!(fixture.stored(), ["copied"]);
        assert!(!marked());
    }
    #[test]
    fn a_copied_password_is_never_answered_as_plain_success_before_it_is_kept() {
        let answer = |phase: u8| {
            let mut response = serde_json::json!({"ok":true,"result":{"state":"copied"}});
            crate::utility_storage::answer_publication(&mut response, phase);
            response
        };
        for phase in [1, 4] {
            let response = answer(phase);
            assert_eq!((&response["ok"], &response["utilitiesStorageOutcome"]), (&true.into(), &"unknown".into()));
            assert!(response["durabilityWarning"].as_str().unwrap().contains("not certain"));
        }
        let refused = answer(NOT_KEPT);
        assert_eq!((&refused["ok"], &refused["actionCompleted"], &refused["utilitiesStorageOutcome"]), (&false.into(), &true.into(), &"unchanged".into()));
        assert!(answer(2)["durabilityWarning"].is_null() && answer(2)["ok"] == true);
    }
}
