//! Reads the text in clipboard images with the Vision framework of macOS, on
//! this Mac only. Each image is read by a short-lived copy of this program, so
//! an image that crashes or exhausts it never touches the launcher.
use crate::system_search::Ticket;
use objc2::rc::{autoreleasepool, Retained};
use objc2::runtime::{AnyClass, AnyObject, Bool};
use objc2::{msg_send, sel};
use objc2_foundation::{NSArray, NSData, NSDictionary, NSError, NSString};
use rustcast_core::{Clip, ClipboardSettings};
use serde_json::{json, Value};
use std::{
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{sync_channel, Receiver, TryRecvError},
        Arc,
    },
    time::{Duration, Instant},
};

/// More than this is not kept: search needs words, not whole books.
const TEXT_LIMIT: usize = 20_000;
const TIME_LIMIT: Duration = Duration::from_secs(60);
const MEMORY_LIMIT: u64 = 1_500_000_000;
/// The argument that makes this program read one image and stop.
pub const ARGUMENT: &str = "--read-image-text";
/// Names the item being read. A leftover means that reading it ended badly.
const MARKER: &str = "clipboard-reading";
const FIRST_WAIT: Duration = Duration::from_secs(2);
const LONGEST_WAIT: Duration = Duration::from_secs(600);

enum Outcome {
    Text(String),
    /// This image cannot be read, now or later.
    Failed,
    /// The reader itself could not run; the image is not to blame.
    Unavailable,
}
struct Job {
    id: String,
    stopped: Arc<AtomicBool>,
    result: Receiver<Outcome>,
}
/// Text that still has to reach the history. Empty when the image holds none
/// or cannot be read; either way it is not read again.
struct Unsaved {
    id: String,
    text: String,
    at: Instant,
    wait: Duration,
}
/// The one reading that can run, and its result until that is saved.
#[derive(Default)]
pub struct Reader {
    root: PathBuf,
    job: Option<Job>,
    unsaved: Option<Unsaved>,
    rest_until: Option<Instant>,
}
/// Not while the history is off. That is also so while the configuration
/// cannot be read, when the user's own switch is unknown.
pub fn enabled(settings: &ClipboardSettings) -> bool {
    settings.enabled && settings.recognize_text != Some(false)
}
impl Reader {
    pub fn open(root: &Path) -> Self {
        let mut reader = Self::default();
        reader.root = root.into();
        if let Ok(id) = std::fs::read_to_string(root.join(MARKER)) {
            reader.keep(id.chars().take(200).collect(), String::new());
        }
        reader
    }
    fn mark(&self, id: Option<&str>) -> Result<(), String> {
        let path = self.root.join(MARKER);
        match id {
            Some(id) => crate::private_storage::write(&path, id.as_bytes(), true).map(drop),
            None => match std::fs::remove_file(path) {
                Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error.to_string()),
                _ => Ok(()),
            },
        }
    }
    fn keep(&mut self, id: String, text: String) {
        self.unsaved = Some(Unsaved { id, text, at: Instant::now(), wait: FIRST_WAIT });
    }
    /// The next image to read: the newest that was not read before.
    pub fn next<'a>(&self, items: &'a [Clip], settings: &ClipboardSettings) -> Option<&'a Clip> {
        let resting = self.rest_until.is_some_and(|until| Instant::now() < until);
        if self.job.is_some() || self.unsaved.is_some() || resting || !enabled(settings) {
            return None;
        }
        items.iter().find(|clip| {
            clip.content_type.as_deref() == Some("image")
                && clip.data_file.is_some()
                && clip.recognized_text.is_none()
                && !settings.excluded_apps.contains(&clip.source)
        })
    }
    pub fn start(&mut self, clip: &Clip, wake: Arc<dyn Fn() + Send + Sync>) {
        let Some(asset) = clip.data_file.clone() else { return };
        let root = self.root.clone();
        self.run(clip.id.clone(), wake, move |stopped| in_helper(&root, &asset, stopped));
    }
    fn run(&mut self, id: String, wake: Arc<dyn Fn() + Send + Sync>, read: impl FnOnce(Arc<AtomicBool>) -> Outcome + Send + 'static) {
        let (send, result) = sync_channel(1);
        let stopped = Arc::new(AtomicBool::new(false));
        let own = stopped.clone();
        // Written first: without it a crash could repeat at every start.
        let started = self.mark(Some(&id)).is_ok()
            && std::thread::Builder::new()
                .name("ruycast-clipboard-text".into())
                .spawn(move || {
                    let _ = send.send(read(own));
                    wake();
                })
                .is_ok();
        if started {
            self.job = Some(Job { id, stopped, result });
        } else {
            let _ = self.mark(None);
            self.rest_until = Some(Instant::now() + LONGEST_WAIT);
        }
    }
    /// Stops when the image is deleted, its app is excluded or the setting is
    /// switched off.
    pub fn keep_only(&mut self, items: &[Clip], settings: &ClipboardSettings) {
        if let Some(job) = &self.job {
            let wanted = |clip: &Clip| clip.id == job.id && !settings.excluded_apps.contains(&clip.source);
            if !enabled(settings) || !items.iter().any(wanted) {
                job.stopped.store(true, Ordering::SeqCst);
            }
        }
    }
    /// Takes over a finished reading. The job ends either way, so a stopped
    /// one still has to end before the next image starts.
    pub fn poll(&mut self) {
        let Some(job) = &self.job else { return };
        let outcome = match job.result.try_recv() {
            Ok(outcome) => outcome,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Outcome::Failed,
        };
        let job = self.job.take().expect("finished job");
        if job.stopped.load(Ordering::SeqCst) {
            let _ = self.mark(None);
            return;
        }
        match outcome {
            Outcome::Text(text) => self.keep(job.id, text),
            Outcome::Failed => self.keep(job.id, String::new()),
            Outcome::Unavailable => {
                let _ = self.mark(None);
                self.rest_until = Some(Instant::now() + LONGEST_WAIT);
            }
        }
    }
    /// What has to be saved now, as (item, text).
    pub fn unsaved(&self) -> Option<(String, String)> {
        self.unsaved.as_ref().filter(|unsaved| unsaved.at <= Instant::now()).map(|unsaved| (unsaved.id.clone(), unsaved.text.clone()))
    }
    /// After a failed save only the save is tried again, ever less often.
    pub fn saved(&mut self, done: bool) {
        if done {
            self.unsaved = None;
            let _ = self.mark(None);
        } else if let Some(unsaved) = &mut self.unsaved {
            unsaved.at = Instant::now() + unsaved.wait;
            unsaved.wait = (unsaved.wait * 2).min(LONGEST_WAIT);
        }
    }
    pub fn busy(&self) -> bool {
        self.job.is_some()
    }
    pub fn deadline(&self) -> Option<Instant> {
        self.unsaved.as_ref().map(|unsaved| unsaved.at).filter(|at| *at > Instant::now())
    }
}
impl Drop for Reader {
    fn drop(&mut self) {
        if let Some(job) = &self.job {
            job.stopped.store(true, Ordering::SeqCst);
            let _ = self.mark(None);
        }
    }
}
fn in_helper(root: &Path, asset: &str, stopped: Arc<AtomicBool>) -> Outcome {
    let program = std::env::current_exe().ok().filter(|path| path.is_file());
    let (Some(program), Some(root)) = (program.as_ref().and_then(|path| path.to_str()), root.to_str()) else { return Outcome::Unavailable };
    let ticket = Ticket { deadline: Instant::now() + TIME_LIMIT, live: Arc::new(move || !stopped.load(Ordering::SeqCst)) };
    let mut output = vec![];
    let ended = crate::os_command::stream(program, &[ARGUMENT, root, asset], &ticket, 8 * TEXT_LIMIT, false, |bytes| {
        output.extend_from_slice(bytes);
        false
    });
    match ended {
        Ok(()) => answer(&output).map_or(Outcome::Failed, Outcome::Text),
        Err(error) if error == crate::os_command::NOT_STARTED => Outcome::Unavailable,
        Err(_) => Outcome::Failed,
    }
}
fn answer(output: &[u8]) -> Option<String> {
    let answer: Value = serde_json::from_slice(output).ok()?;
    Some(answer["text"].as_str()?.chars().take(TEXT_LIMIT).collect())
}
/// The whole life of the helper: read one stored image and answer.
pub fn helper(root: &Path, asset: &str) -> Result<Value, String> {
    unsafe { libc::setpriority(libc::PRIO_PROCESS, 0, 10) };
    std::thread::spawn(|| loop {
        if footprint().is_some_and(|bytes| bytes > MEMORY_LIMIT) {
            std::process::exit(3);
        }
        std::thread::sleep(Duration::from_millis(50));
    });
    #[cfg(feature = "test-tools")]
    if std::env::var_os("RUYCAST_NATIVE_TEST_IMAGE_CRASH").is_some() {
        // Ends like a crash, without a crash report on this Mac.
        unsafe { libc::kill(libc::getpid(), libc::SIGKILL) };
    }
    let image = crate::clipboard_history::preview_asset(root, asset)?;
    Ok(json!({"ok":true,"text":autoreleasepool(|_| recognize(&image))?}))
}
fn footprint() -> Option<u64> {
    let mut info: libc::rusage_info_v4 = unsafe { std::mem::zeroed() };
    let read = unsafe { libc::proc_pid_rusage(libc::getpid(), libc::RUSAGE_INFO_V4, (&mut info as *mut libc::rusage_info_v4).cast()) };
    (read == 0).then_some(info.ri_phys_footprint)
}
/// Vision is loaded with the first image, so it costs nothing before that.
fn vision(name: &std::ffi::CStr) -> Result<&'static AnyClass, String> {
    static LOADED: std::sync::Once = std::sync::Once::new();
    LOADED.call_once(|| unsafe {
        libc::dlopen(c"/System/Library/Frameworks/Vision.framework/Vision".as_ptr(), libc::RTLD_LAZY | libc::RTLD_GLOBAL);
    });
    AnyClass::get(name).ok_or_else(|| "Text recognition is unavailable.".into())
}
fn recognize(image: &[u8]) -> Result<String, String> {
    let image = crate::clipboard_image::for_recognition(image)?;
    let (request, handler) = (vision(c"VNRecognizeTextRequest")?, vision(c"VNImageRequestHandler")?);
    // SAFETY: the documented initializers, setters and results of the Vision
    // classes above; every object is retained while it is used.
    unsafe {
        let request: Retained<AnyObject> = msg_send![request, new];
        let _: () = msg_send![&*request, setUsesLanguageCorrection: true];
        // Newer than macOS 13; without it Vision reads the system languages.
        let automatic: Bool = msg_send![&*request, respondsToSelector: sel!(setAutomaticallyDetectsLanguage:)];
        if automatic.as_bool() {
            let _: () = msg_send![&*request, setAutomaticallyDetectsLanguage: true];
        }
        let _: () = msg_send![&*request, setPreferBackgroundProcessing: true];
        let data = NSData::with_bytes(&image);
        let options = NSDictionary::<NSString, AnyObject>::new();
        let handler: objc2::rc::Allocated<AnyObject> = msg_send![handler, alloc];
        let handler: Retained<AnyObject> = msg_send![handler, initWithData: &*data, options: &*options];
        let requests = NSArray::from_slice(&[&*request]);
        let mut error: *mut NSError = std::ptr::null_mut();
        let done: Bool = msg_send![&*handler, performRequests: &*requests, error: &mut error];
        if !done.as_bool() {
            return Err("The text in this image could not be read.".into());
        }
        let results: Option<Retained<NSArray<AnyObject>>> = msg_send![&*request, results];
        let mut lines = vec![];
        for observation in results.iter().flatten() {
            let candidates: Retained<NSArray<AnyObject>> = msg_send![&*observation, topCandidates: 1usize];
            let Some(best) = candidates.firstObject() else { continue };
            let confidence: f32 = msg_send![&*best, confidence];
            let line: Retained<NSString> = msg_send![&*best, string];
            if confidence >= 0.3 {
                lines.push(line.to_string());
            }
        }
        Ok(tidy(&lines))
    }
}
fn tidy(lines: &[String]) -> String {
    let text = lines.iter().map(|line| line.trim()).filter(|line| !line.is_empty()).collect::<Vec<_>>().join("\n");
    text.chars().take(TEXT_LIMIT).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};
    fn image(id: &str) -> Clip {
        Clip { id: id.into(), text: "Image".into(), source: "app".into(), content_type: Some("image".into()), data_file: Some("clipboard-assets/x.png".into()), ..Clip::default() }
    }
    fn settings() -> ClipboardSettings {
        rustcast_core::validate(&rustcast_core::default_config()).unwrap().clipboard
    }
    struct Temp(PathBuf);
    impl Temp {
        fn new(name: &str) -> Self {
            let path = std::env::temp_dir().join(format!("ruycast-reader-{name}-{}", std::process::id()));
            crate::private_storage::secure_directory(&path).unwrap();
            Self(path)
        }
        fn marker(&self) -> Option<String> {
            std::fs::read_to_string(self.0.join(MARKER)).ok()
        }
    }
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    fn settle(reader: &mut Reader) {
        let until = Instant::now() + Duration::from_secs(20);
        while reader.job.is_some() && Instant::now() < until {
            reader.poll();
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(reader.job.is_none());
    }
    fn quiet() -> Arc<dyn Fn() + Send + Sync> {
        Arc::new(|| ())
    }
    #[test]
    fn one_image_at_a_time_newest_first_and_only_when_allowed() {
        let mut settings = settings();
        let mut read = image("read");
        read.recognized_text = Some(String::new());
        let mut text = image("text");
        text.content_type = None;
        let items = [text, read, image("a"), image("b")];
        let temp = Temp::new("order");
        let mut reader = Reader::open(&temp.0);
        assert_eq!(reader.next(&items, &settings).unwrap().id, "a");
        reader.run("a".into(), quiet(), |_| Outcome::Unavailable);
        assert!(reader.next(&items, &settings).is_none());
        settle(&mut reader);
        // A reader that cannot run rests; the image is not to blame.
        assert!(reader.unsaved().is_none() && temp.marker().is_none());
        assert!(reader.next(&items, &settings).is_none());
        reader.rest_until = None;
        settings.recognize_text = Some(false);
        assert!(reader.next(&items, &settings).is_none());
        settings.recognize_text = None;
        settings.enabled = false;
        assert!(reader.next(&items, &settings).is_none());
        settings.enabled = true;
        settings.excluded_apps.push("app".into());
        assert!(reader.next(&items, &settings).is_none());
    }
    #[test]
    fn an_image_that_ended_the_reader_or_the_app_is_never_read_again() {
        let temp = Temp::new("crash");
        let mut reader = Reader::open(&temp.0);
        reader.run("a".into(), quiet(), |_| Outcome::Failed);
        assert_eq!(temp.marker().as_deref(), Some("a"));
        settle(&mut reader);
        assert_eq!(reader.unsaved(), Some(("a".into(), String::new())));
        // The app goes down before this is saved: the next start knows.
        std::mem::forget(reader);
        let mut reader = Reader::open(&temp.0);
        assert_eq!(reader.unsaved(), Some(("a".into(), String::new())));
        assert!(reader.next(&[image("a")], &settings()).is_none());
        reader.saved(true);
        assert!(temp.marker().is_none() && reader.unsaved().is_none());
    }
    #[test]
    fn a_failed_save_is_repeated_without_reading_again() {
        let temp = Temp::new("save");
        let mut reader = Reader::open(&temp.0);
        reader.run("a".into(), quiet(), |_| Outcome::Text("found".into()));
        settle(&mut reader);
        for wait in [2, 4, 8] {
            assert_eq!(reader.unsaved().unwrap().1, "found");
            assert_eq!(reader.unsaved.as_ref().unwrap().wait, Duration::from_secs(wait));
            reader.saved(false);
            assert!(reader.unsaved().is_none() && reader.deadline().is_some());
            assert!(reader.next(&[image("a")], &settings()).is_none(), "no new reading");
            reader.unsaved.as_mut().unwrap().at = Instant::now();
        }
    }
    #[test]
    fn deleting_the_image_stops_its_reading() {
        let mut settings = settings();
        let temp = Temp::new("stop");
        let mut reader = Reader::open(&temp.0);
        let read = |reader: &mut Reader| reader.run("a".into(), quiet(), |stopped| {
            let until = Instant::now() + Duration::from_secs(20);
            while !stopped.load(Ordering::SeqCst) && Instant::now() < until {
                std::thread::sleep(Duration::from_millis(1));
            }
            Outcome::Text("private".into())
        });
        read(&mut reader);
        reader.keep_only(&[image("a")], &settings);
        assert!(!reader.job.as_ref().unwrap().stopped.load(Ordering::SeqCst));
        reader.keep_only(&[image("b")], &settings);
        settle(&mut reader);
        assert!(reader.unsaved().is_none() && temp.marker().is_none());
        read(&mut reader);
        settings.excluded_apps.push("app".into());
        reader.keep_only(&[image("a")], &settings);
        settle(&mut reader);
        assert!(reader.unsaved().is_none());
    }
    #[test]
    fn only_a_whole_answer_counts() {
        assert_eq!(answer(br#"{"ok":true,"text":"a"}"#).as_deref(), Some("a"));
        assert_eq!(answer(br#"{"ok":true,"te"#), None);
        assert_eq!(answer(b""), None);
    }
    #[test]
    fn found_lines_are_tidied_and_bounded() {
        assert_eq!(tidy(&[" one ".into(), "  ".into(), "two".into()]), "one\ntwo");
        assert_eq!(tidy(&["é".repeat(TEXT_LIMIT + 5)]).chars().count(), TEXT_LIMIT);
    }
    /// Draws words into an image and reads them back with the real framework.
    #[cfg(target_os = "macos")]
    #[test]
    fn vision_reads_words_from_an_image_and_nothing_from_an_empty_one() {
        let page = |words: &str| crate::clipboard_image::drawn_for_test(words);
        let text = autoreleasepool(|_| recognize(&page("Invoice 2041"))).unwrap();
        assert!(text.contains("Invoice") && text.contains("2041"), "{text:?}");
        assert_eq!(autoreleasepool(|_| recognize(&page(""))).unwrap(), "");
        assert!(footprint().unwrap() > 0);
        assert!(recognize(b"not an image").is_err());
    }
}
