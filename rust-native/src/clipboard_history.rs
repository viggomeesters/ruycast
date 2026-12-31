//! Serialized clipboard history authority. Metadata keeps the legacy JSON schema;
//! only PNG assets are owned. File clipboard entries remain references.
use crate::{private_storage, profile::SaveReceipt};
use rustcast_core::{Clip, ClipboardSettings};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    os::{
        fd::{AsRawFd, FromRawFd},
        unix::fs::{MetadataExt, OpenOptionsExt},
    },
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
};
#[path = "clipboard_restore.rs"]
mod restore;
type Result<T> = std::result::Result<T, String>;
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub enum Payload {
    Text(String),
    Image(Vec<u8>),
    Files(Vec<String>),
    /// Chosen items of different kinds, in order.
    Several(Vec<Payload>),
}
/// What a deletion covers. Only `All` with `pinned` takes pinned items along,
/// besides the items that were named.
pub enum Which<'a> {
    Ids(&'a [String]),
    /// Copied in the last number of seconds.
    Since(i64),
    All { pinned: bool },
}
#[derive(Clone, Debug, PartialEq)]
pub struct Deleted {
    pub items: usize,
    pub pins_kept: usize,
    /// The removal that ⌘Z can still bring back.
    pub undo: Option<u64>,
    pub warning: Option<String>,
}
impl Deleted {
    pub fn message(&self) -> String {
        use crate::clipboard_items::count;
        let mut text = if self.items == 0 { "Nothing to delete.".into() } else { format!("{} deleted.", count(self.items)) };
        if self.pins_kept > 0 {
            text += &format!(" {} pinned {}.", self.pins_kept, if self.pins_kept == 1 { "item stays" } else { "items stay" });
        }
        if self.items > 0 && self.undo.is_none() {
            text += " This was too much to undo.";
        }
        text
    }
}
#[derive(Clone)]
pub struct Policy {
    pub settings: ClipboardSettings,
    pub paused: bool,
}
type Wake = Arc<dyn Fn() + Send + Sync>;
#[derive(Clone, Default)]
pub struct CapturePort {
    pub policy: Arc<Mutex<Option<Policy>>>,
    pub busy: Arc<AtomicBool>,
    retention: Arc<Mutex<Option<Arc<AtomicBool>>>>,
    switched: Arc<Mutex<Option<Wake>>>,
    switches: Arc<Mutex<Switches>>,
    asked: Arc<AtomicBool>,
    put_back: Arc<Mutex<Option<(String, String)>>>,
    /// The first start has not come to clipboard history yet.
    held: Arc<AtomicBool>,
}
#[derive(Clone, Copy, Default)]
pub struct Switches {
    pub count: u64,
    pub last: Option<std::time::Instant>,
}
/// A pause keeps what was copied just before it: the last look follows the
/// switch within this time, or not at all, since a later one could find
/// something copied during the pause.
pub const LAST_LOOK: std::time::Duration = std::time::Duration::from_millis(100);
impl CapturePort {
    pub(crate) fn bind_retention(&self, phase: Arc<AtomicBool>) {
        let mut bound = self.retention.lock().unwrap_or_else(|p|p.into_inner());
        if let Some(previous) = bound.as_ref() { assert!(Arc::ptr_eq(previous, &phase), "capture owner cannot change retention writer"); }
        else { *bound = Some(phase); }
    }
    fn retention_pending(&self) -> bool {
        self.retention.lock().unwrap_or_else(|p|p.into_inner()).as_ref().is_some_and(|p|p.load(Ordering::SeqCst))
    }
    pub fn admission_busy(&self) -> bool { self.busy.load(Ordering::SeqCst) || self.retention_pending() }
    pub fn policy(&self) -> Option<Policy> {
        self.policy
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }
    /// Works as a pause from the next `publish` on, so what was copied until
    /// then is never kept, also not afterwards.
    pub fn hold(&self, held: bool) {
        self.held.store(held, Ordering::SeqCst);
    }
    pub fn publish(&self, settings: &ClipboardSettings, paused: bool) {
        let paused = paused || self.held.load(Ordering::SeqCst);
        let switched = {
            let mut switches = self.switches.lock().unwrap_or_else(|p| p.into_inner());
            let was = self.wanted();
            *self.policy.lock().unwrap_or_else(|p| p.into_inner()) = Some(Policy {
                settings: settings.clone(),
                paused,
            });
            let switched = was != self.wanted();
            if switched {
                *switches = Switches { count: switches.count + 1, last: Some(std::time::Instant::now()) };
            }
            switched
        };
        if switched { self.wake(); }
    }
    /// The policy together with the number of times recording was switched, so
    /// an observer notices a pause that began and ended between two looks.
    pub fn switches(&self) -> (Switches, Option<Policy>) {
        let switches = self.switches.lock().unwrap_or_else(|p| p.into_inner());
        (*switches, self.policy())
    }
    fn wake(&self) {
        let wake = self.switched.lock().unwrap_or_else(|p| p.into_inner()).clone();
        if let Some(wake) = wake { wake(); }
    }
    /// The history is about to be shown: do not wait for the next look.
    pub fn look_now(&self) {
        self.asked.store(true, Ordering::SeqCst);
        self.wake();
    }
    /// Puts `piece` on the clipboard if `text` is still there.
    pub fn put_back(&self, text: String, piece: String) {
        *self.put_back.lock().unwrap_or_else(|p| p.into_inner()) = Some((text, piece));
        self.wake();
    }
    pub fn take_put_back(&self) -> Option<(String, String)> {
        self.put_back.lock().unwrap_or_else(|p| p.into_inner()).take()
    }
    pub fn take_asked(&self) -> bool {
        self.asked.swap(false, Ordering::SeqCst)
    }
    /// Whether history records at all; nothing looks at the clipboard if not.
    pub fn wanted(&self) -> bool {
        self.policy.lock().unwrap_or_else(|p| p.into_inner()).as_ref().is_some_and(|p| p.settings.enabled && !p.paused)
    }
    /// Called when recording starts or stops, a pause included, and when the
    /// history is shown.
    pub fn on_switch(&self, switched: Option<Wake>) {
        *self.switched.lock().unwrap_or_else(|p| p.into_inner()) = switched;
    }
    pub fn acquire(&self) -> Option<CaptureLease> {
        self.busy.compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst).ok()?;
        if self.retention_pending() { self.busy.store(false, Ordering::SeqCst); return None; }
        Some(CaptureLease(self.busy.clone()))
    }
}
pub struct CaptureLease(Arc<AtomicBool>);
impl Drop for CaptureLease {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}
pub struct Capture {
    pub payload: Payload,
    pub source: String,
    pub at: String,
    pub taken: std::time::Instant,
    pub _lease: CaptureLease,
}
pub fn now() -> String {
    chrono::DateTime::<chrono::Utc>::from(std::time::SystemTime::now())
        .to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}
/// Pasteboard marks of content that is not meant to be kept or looked at.
pub const PRIVATE_TYPES: [&str; 3] = ["org.nspasteboard.ConcealedType", "org.nspasteboard.TransientType", "org.nspasteboard.AutoGeneratedType"];
fn epoch() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |since| since.as_secs() as i64)
}
pub fn matches(text: &str, query: &str) -> bool {
    Matcher::new(query).matches(text)
}
/// Retain one Foundation needle per scan, preserving the same locale-aware
/// comparison while not retaining copies of clipboard entries.
pub struct Matcher(objc2::rc::Retained<objc2_foundation::NSString>);
impl Matcher {
    pub fn new(query: &str) -> Self { Self(objc2::rc::autoreleasepool(|_| objc2_foundation::NSString::from_str(query))) }
    pub fn matches(&self, text: &str) -> bool {
        objc2::rc::autoreleasepool(|_| objc2_foundation::NSString::from_str(text).localizedCaseInsensitiveContainsString(&self.0))
    }
}
fn asset_name(path: &str) -> Result<&str> {
    let name = path
        .strip_prefix("clipboard-assets/")
        .ok_or("Unsafe clipboard asset path.")?;
    let id = name
        .strip_suffix(".png")
        .ok_or("Unsafe clipboard asset path.")?;
    if id.len() != 36
        || !id.bytes().enumerate().all(|(i, c)| {
            if [8, 13, 18, 23].contains(&i) {
                c == b'-'
            } else {
                c.is_ascii_hexdigit()
            }
        })
    {
        return Err("Unsafe clipboard asset path.".into());
    }
    Ok(name)
}
pub type ImageSizes = std::collections::HashMap<String, u64>;
fn image_size(clip: &Clip, sizes: &ImageSizes) -> u64 {
    clip.data_file.as_ref().and_then(|path| sizes.get(path)).copied().unwrap_or(0)
}
/// Leaves out the oldest images that are not pinned until the rest and
/// `needed` new bytes fit in the image storage. Only images of the history
/// itself count. With `needed` 0 it applies a lower limit and never fails:
/// pinned images stay, even when they alone are over it.
pub fn make_room(items: &[Clip], sizes: &ImageSizes, needed: u64, settings: &ClipboardSettings) -> Result<Vec<Clip>> {
    let limit = settings.max_total_asset_bytes.unwrap_or(100_000_000) as u64;
    let size = |clip: &Clip| image_size(clip, sizes);
    let mut used: u64 = items.iter().map(size).sum();
    let pinned: u64 = items.iter().filter(|clip| clip.held(settings)).map(size).sum();
    if needed > limit {
        return Err("This image is larger than your clipboard image storage.".into());
    }
    if needed > 0 && pinned + needed > limit {
        let part = |bytes: u64| bytes.div_ceil(1_000_000);
        return Err(format!("Pinned images fill {} of the {} MB for clipboard images. Unpin or delete some to save new ones.", part(pinned), part(limit)));
    }
    let mut kept = items.to_vec();
    // Stored newest first.
    for at in (0..items.len()).rev() {
        if used + needed <= limit {
            break;
        }
        if size(&items[at]) > 0 && !items[at].held(settings) {
            used -= size(&items[at]);
            kept.remove(at);
        }
    }
    Ok(kept)
}
/// The history as the current settings allow it: age, number and image space.
fn within_limits(items: &[Clip], sizes: &ImageSizes, settings: &ClipboardSettings) -> Result<Vec<Clip>> {
    make_room(&rustcast_core::history(items, None, settings, &now())?, sizes, 0, settings)
}
pub fn validate_files(files: &[String]) -> Result<()> {
    use objc2_foundation::{NSString, NSURL};
    if files.is_empty() || files.len() > 1000 {
        return Err("Invalid clipboard file list.".into());
    }
    for raw in files {
        if raw.len() > 16384 {
            return Err("Clipboard file list exceeds the supported size.".into());
        }
        let u = NSURL::URLWithString(&NSString::from_str(raw))
            .ok_or("Invalid clipboard file reference.")?;
        if !u.isFileURL()
            || u.host()
                .is_some_and(|h| !h.is_empty() && h.to_string() != "localhost")
        {
            return Err("Invalid clipboard file reference.".into());
        }
    }
    Ok(())
}
fn read(path: &Path, limit: u64) -> Result<Option<Vec<u8>>> {
    let mut file = match OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK)
        .open(path)
    {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.to_string()),
    };
    let m = file.metadata().map_err(|e| e.to_string())?;
    if !m.is_file() || m.uid() != unsafe { libc::getuid() } || m.nlink() != 1 || m.len() > limit {
        return Err("Unsafe clipboard storage file.".into());
    }
    let mut bytes = vec![];
    (&mut file)
        .take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 > limit {
        return Err("Clipboard storage exceeds the supported size.".into());
    }
    Ok(Some(bytes))
}
struct Lock(File);
impl Lock {
    fn acquire(root: &Path) -> Result<Self> {
        // The profile itself belongs to the profile/control owner, never chmod its parent.
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK)
            .open(root.join("clipboard.lock"))
            .map_err(|e| e.to_string())?;
        let m = file.metadata().map_err(|e| e.to_string())?;
        if !m.is_file() || m.nlink() != 1 || m.uid() != unsafe { libc::getuid() } {
            return Err("Unsafe clipboard lock.".into());
        }
        if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
            return Err("Clipboard history is being updated. Try again.".into());
        }
        Ok(Self(file))
    }
}
impl Drop for Lock {
    fn drop(&mut self) {
        unsafe {
            libc::flock(self.0.as_raw_fd(), libc::LOCK_UN);
        }
    }
}
struct AssetDirectory {
    fd: File,
}
#[link(name = "System")]
extern "C" {
    fn acl_init(count: libc::c_int) -> *mut libc::c_void;
    fn acl_free(acl: *mut libc::c_void) -> libc::c_int;
    fn acl_set_fd_np(fd: libc::c_int, acl: *mut libc::c_void, kind: libc::c_int) -> libc::c_int;
    fn acl_get_fd_np(fd: libc::c_int, kind: libc::c_int) -> *mut libc::c_void;
    fn acl_valid(acl: *mut libc::c_void) -> libc::c_int;
    fn acl_get_entry(
        acl: *mut libc::c_void,
        index: libc::c_int,
        entry: *mut *mut libc::c_void,
    ) -> libc::c_int;
}
fn secure(fd: &File, mode: libc::mode_t) -> Result<()> {
    unsafe {
        if libc::fchmod(fd.as_raw_fd(), mode) != 0 {
            return Err("Clipboard permissions could not be enforced.".into());
        }
        let acl = acl_init(0);
        if acl.is_null() {
            return Err("Clipboard ACL unavailable.".into());
        }
        let result = acl_set_fd_np(fd.as_raw_fd(), acl, 0x100);
        acl_free(acl);
        if result != 0 {
            return Err("Clipboard ACL could not be enforced.".into());
        }
        let acl = acl_get_fd_np(fd.as_raw_fd(), 0x100);
        if !acl.is_null() {
            // Darwin returns 0 when it yields an entry and 1 when none remain.
            let mut entry = std::ptr::null_mut();
            let okay = acl_valid(acl) == 0 && acl_get_entry(acl, 0, &mut entry) != 0;
            acl_free(acl);
            if !okay {
                return Err("Clipboard ACL could not be verified.".into());
            }
        } else if std::io::Error::last_os_error().raw_os_error() != Some(libc::ENOENT) {
            return Err("Clipboard ACL could not be verified.".into());
        }
    }
    Ok(())
}
impl AssetDirectory {
    fn names(&self) -> Result<Vec<String>> {
        unsafe {
            let fd = libc::dup(self.fd.as_raw_fd());
            if fd < 0 {
                return Err(std::io::Error::last_os_error().to_string());
            }
            let dir = libc::fdopendir(fd);
            if dir.is_null() {
                libc::close(fd);
                return Err("Clipboard assets could not be enumerated.".into());
            }
            libc::rewinddir(dir);
            let mut names = vec![];
            loop {
                let e = libc::readdir(dir);
                if e.is_null() {
                    break;
                }
                let name = std::ffi::CStr::from_ptr((*e).d_name.as_ptr())
                    .to_string_lossy()
                    .into_owned();
                if name != "." && name != ".." {
                    names.push(name)
                }
            }
            libc::closedir(dir);
            Ok(names)
        }
    }
    fn open(&self, name: &str) -> Result<File> {
        let name = std::ffi::CString::new(name).map_err(|_| "Invalid clipboard asset name.")?;
        let fd = unsafe {
            libc::openat(
                self.fd.as_raw_fd(),
                name.as_ptr(),
                libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC,
            )
        };
        if fd < 0 {
            return Err("Clipboard image is unavailable.".into());
        }
        let file = unsafe { File::from_raw_fd(fd) };
        let m = file.metadata().map_err(|e| e.to_string())?;
        if !m.is_file() || m.uid() != unsafe { libc::getuid() } || m.nlink() != 1 {
            return Err("Invalid clipboard image asset.".into());
        }
        Ok(file)
    }
    fn remove(&self, name: &str) -> Result<()> {
        let name = std::ffi::CString::new(name).map_err(|_| "Invalid clipboard asset name.")?;
        if unsafe { libc::unlinkat(self.fd.as_raw_fd(), name.as_ptr(), 0) } != 0 {
            return Err("Unused clipboard image could not be removed.".into());
        }
        Ok(())
    }
    fn write(&self, name: &str, bytes: &[u8]) -> Result<()> {
        let name = std::ffi::CString::new(name).map_err(|_| "Invalid clipboard asset name.")?;
        let raw = unsafe {
            libc::openat(
                self.fd.as_raw_fd(),
                name.as_ptr(),
                libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW | libc::O_CLOEXEC,
                0o600,
            )
        };
        if raw < 0 {
            return Err("Clipboard image could not be stored.".into());
        }
        let mut file = unsafe { File::from_raw_fd(raw) };
        let result = (|| {
            secure(&file, 0o600)?;
            let m = file.metadata().map_err(|e| e.to_string())?;
            if !m.is_file() || m.uid() != unsafe { libc::getuid() } || m.nlink() != 1 {
                return Err("Invalid clipboard image asset.".into());
            }
            file.write_all(bytes).map_err(|e| e.to_string())?;
            file.sync_all().map_err(|e| e.to_string())?;
            self.fd.sync_all().map_err(|e| e.to_string())
        })();
        if result.is_err() {
            let info = file.metadata().ok();
            let mut current: libc::stat = unsafe { std::mem::zeroed() };
            if unsafe {
                libc::fstatat(
                    self.fd.as_raw_fd(),
                    name.as_ptr(),
                    &mut current,
                    libc::AT_SYMLINK_NOFOLLOW,
                )
            } == 0
                && info
                    .is_some_and(|m| m.dev() == current.st_dev as u64 && m.ino() == current.st_ino)
            {
                unsafe {
                    libc::unlinkat(self.fd.as_raw_fd(), name.as_ptr(), 0);
                }
            }
        }
        result
    }
}
#[derive(Default)]
pub struct Publication {
    direct: crate::configuration_jobs::Publication,
    configuration: Option<Arc<crate::configuration_jobs::Publication>>,
}
impl Publication {
    fn for_configuration(publication: Arc<crate::configuration_jobs::Publication>) -> Self {
        Self { direct: Default::default(), configuration: Some(publication) }
    }
    pub fn enter(&self, live: impl FnOnce() -> bool) -> Result<()> {
        match &self.configuration {
            Some(configuration) => configuration.enter_retention(live),
            None => self.direct.enter(live),
        }
            .map_err(|_| "Clipboard update cancelled before publication.".into())
    }
    pub fn complete(&self, published: bool) {
        self.complete_with_warning(published, None);
    }
    fn complete_with_warning(&self, published: bool, warning: Option<String>) {
        if let Some(configuration) = &self.configuration { configuration.complete_retention(published, warning); }
        else { self.direct.complete(published); }
    }
    pub fn retire(&self) -> Value {
        if let Some(configuration) = &self.configuration { return configuration.retire(); }
        let state = self.direct.retire();
        json!({"ok":false,"error":"Clipboard history may have changed. List it before trying again.","clipboardWrite":state["configurationWrite"],"clipboardReconciliationRequired":true})
    }
}
pub struct Store {
    publication: Option<Arc<Publication>>,
    root: PathBuf,
    pub items: Arc<Vec<Clip>>,
    pub paused: bool,
    /// Since when, in this process.
    paused_since: Option<std::time::Instant>,
    pub revision: u64,
    pub cleanup_error: Option<String>,
    /// Names unreadable histories kept beside the current one.
    pub recovery: Option<String>,
    /// This start set a history aside, or tried to.
    pub set_aside_now: bool,
    /// An unreadable pause file never grants permission to capture.
    pub pause_error: Option<String>,
    pub warning: Option<String>,
    metadata_confirmed: bool,
    retention_pending: Option<Arc<AtomicBool>>,
    /// Shared with everything else that can be undone.
    pub undo: crate::undo::Stack,
}
impl Store {
    pub fn open(root: &Path, settings: &ClipboardSettings) -> Result<Self> {
        Self::open_with_phase(root, settings, None)
    }
    pub(crate) fn open_with_retention(root: &Path, settings: &ClipboardSettings, pending: Arc<AtomicBool>) -> Result<Self> {
        Self::open_with_phase(root, settings, Some(pending))
    }
    fn open_with_phase(root: &Path, settings: &ClipboardSettings, pending: Option<Arc<AtomicBool>>) -> Result<Self> {
        let mut s = Self {
            root: root.into(),
            items: Arc::new(vec![]),
            paused: false,
            paused_since: None,
            revision: 0,
            cleanup_error: None,
            pause_error: None,
            recovery: None, set_aside_now: false,
            warning: None,
            publication: None,
            metadata_confirmed: false,
            retention_pending: pending,
            undo: Default::default(),
        };
        s.items = Arc::new(match s.load() {
            Ok((_, items)) => items,
            Err(error) => {
                s.set_aside_now = true;
                s.cleanup_error = s.set_damaged_aside(&error).err();
                vec![]
            }
        });
        match read(&root.join("paused.json"), 100).and_then(|bytes| {
            bytes
                .map(|v| {
                    serde_json::from_slice::<bool>(&v)
                        .map_err(|_| String::from("Invalid clipboard pause state."))
                })
                .transpose()
                .map(|value| value.unwrap_or(false))
        }) {
            Ok(paused) => s.paused = paused,
            Err(error) => {
                s.paused = true;
                s.pause_error = Some(format!("Clipboard capture is paused: {error}"));
            }
        }
        if let Err(error) = s.reconcile_settings(settings, false, || true) {
            // A full disk or an unreadable file must not stop the launcher.
            // Later writes refuse too, so what is stored stays as it is.
            s.cleanup_error.get_or_insert(error);
        }
        s.note_damaged();
        s.revision = 0;
        Ok(s)
    }
    /// The images belong to the damaged list: they move along, out of reach of
    /// the cleanup that removes images no current item uses.
    fn set_damaged_aside(&self, error: &str) -> Result<()> {
        const ASSETS: &str = "clipboard-assets";
        (|| -> Result<String> {
            let _lock = Lock::acquire(&self.root)?;
            let stamp = crate::storage_recovery::stamp();
            let assets = match fs::symlink_metadata(self.root.join(ASSETS)) {
                Ok(_) => Some(crate::storage_recovery::set_aside(&self.root, ASSETS, &stamp)?),
                Err(_) => None,
            };
            crate::storage_recovery::set_aside(&self.root, "clipboard.json", &stamp).inspect_err(|_| {
                if let Some(assets) = assets {
                    let _ = fs::rename(self.root.join(assets), self.root.join(ASSETS));
                }
            })
        })()
        .map(drop)
        .map_err(|failure| format!("Clipboard history could not be read and is unavailable. The file is untouched. ({error} {failure})"))
    }
    /// One ephemeral writer-stage value; never adopted as the owner's model.
    /// The existing lock and current disk base remain the transaction authority.
    pub(crate) fn retain_metadata(
        root: &Path,
        settings: &ClipboardSettings,
        live: impl Fn() -> bool,
        publication: Option<Arc<crate::configuration_jobs::Publication>>,
    ) -> Result<SaveReceipt> {
        let mut stage = Self {
            root: root.into(), items: Arc::new(vec![]), paused: false, paused_since: None, revision: 0,
            cleanup_error: None, pause_error: None, recovery: None, set_aside_now: false, warning: None,
            publication: publication.map(|p|Arc::new(Publication::for_configuration(p))),
            metadata_confirmed: false,
            retention_pending: None,
            undo: Default::default(),
        };
        let _lock = Lock::acquire(root)?;
        let sizes = stage.image_sizes().unwrap_or_default();
        stage.update_metadata_locked(live, |base| within_limits(base, &sizes, settings), false)
    }
    /// Rebase the same serialized owner's model after accepted configuration.
    /// A real retry write, rather than byte equality, confirms uncertain sync.
    pub(crate) fn reconcile_settings(
        &mut self,
        settings: &ClipboardSettings,
        force_confirmation: bool,
        live: impl Fn() -> bool,
    ) -> Result<SaveReceipt> {
        let _lock = Lock::acquire(&self.root)?;
        // Sizes that cannot be read never cost an image.
        let sizes = self.image_sizes().unwrap_or_default();
        let mut receipt = self.update_metadata_locked(&live, |base| within_limits(base, &sizes, settings), force_confirmation)?;
        self.finish_cleanup(&mut receipt, &live);
        Ok(receipt)
    }
    pub fn bind_publication(&mut self, value: Option<Arc<Publication>>) {
        self.publication = value;
    }
    fn publish(
        &mut self,
        path: &Path,
        bytes: &[u8],
        live: impl Fn() -> bool,
    ) -> Result<SaveReceipt> {
        if !live() {
            return Err("Clipboard update cancelled before publication.".into());
        }
        if let Some(p) = &self.publication {
            p.enter(live)?;
        }
        let result = private_storage::write_outcome(path, bytes, true);
        if let Some(p) = &self.publication {
            let warning = match &result { Ok(private_storage::WriteOutcome::Published { error, .. }) => Some(error.clone()), _=>None };
            p.complete_with_warning(result.is_ok(), warning);
        }
        result.map(SaveReceipt::from_outcome)
    }
    fn load(&self) -> Result<(Option<Vec<u8>>, Vec<Clip>)> {
        let bytes = read(&self.root.join("clipboard.json"), 1_100_000_000)?;
        let items = bytes
            .as_ref()
            .map(|b| {
                serde_json::from_slice(b).map_err(|_| String::from("Invalid clipboard history."))
            })
            .transpose()?
            .unwrap_or_default();
        Ok((bytes, items))
    }
    fn assets(&self) -> Result<AssetDirectory> {
        use std::os::unix::fs::DirBuilderExt;
        let path = self.root.join("clipboard-assets");
        match fs::DirBuilder::new().mode(0o700).create(&path) {
            Ok(()) => (),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => (),
            Err(e) => return Err(e.to_string()),
        }
        let fd = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC)
            .open(&path)
            .map_err(|_| "Unsafe clipboard asset directory.")?;
        let m = fd.metadata().map_err(|e| e.to_string())?;
        if !m.is_dir() || m.uid() != unsafe { libc::getuid() } {
            return Err("Unsafe clipboard asset directory.".into());
        }
        secure(&fd, 0o700)?;
        Ok(AssetDirectory { fd })
    }
    pub fn image(&self, path: &str) -> Result<Vec<u8>> {
        let name = asset_name(path)?;
        let root = self.assets()?;
        let mut file = root.open(name)?;
        let m = file.metadata().map_err(|e| e.to_string())?;
        if m.len() == 0 || m.len() > 100_000_000 {
            return Err("Invalid clipboard image asset.".into());
        }
        let mut bytes = vec![];
        (&mut file)
            .take(100_000_001)
            .read_to_end(&mut bytes)
            .map_err(|e| e.to_string())?;
        if bytes.len() > 100_000_000 {
            return Err("Invalid clipboard image asset.".into());
        }
        Ok(bytes)
    }
    /// What a paste or copy writes: one item, several in their order, or the
    /// text that was found in an image.
    pub fn chosen(&self, id: &str, values: &Value) -> Result<Payload> {
        if values["_text"] == true {
            let clip = self.items.iter().find(|c| c.id == id).ok_or("Clipboard item not found.")?;
            let text = clip.recognized_text.clone().filter(|text| !text.is_empty()).ok_or("No text was found in this image.")?;
            return Ok(Payload::Text(text));
        }
        match values["_ids"].as_str() {
            Some(ids) => Ok(crate::clipboard_items::together(ids.split('\n').map(|id| self.payload(id)).collect::<Result<_>>()?)),
            None => self.payload(id),
        }
    }
    pub fn payload(&self, id: &str) -> Result<Payload> {
        let c = self
            .items
            .iter()
            .find(|c| c.id == id)
            .ok_or("Clipboard item not found.")?;
        match c.content_type.as_deref().unwrap_or("text") {
            "text" => Ok(Payload::Text(c.text.clone())),
            "files" => {
                let files = c.file_urls.clone().ok_or("Invalid clipboard file list.")?;
                validate_files(&files)?;
                Ok(Payload::Files(files))
            }
            "image" => {
                let data = self.image(
                    c.data_file
                        .as_deref()
                        .ok_or("Clipboard image is missing.")?,
                )?;
                Ok(Payload::Image(crate::clipboard_image::png(
                    &data,
                    100_000_000,
                )?))
            }
            _ => Err("Unsupported clipboard item type.".into()),
        }
    }
    pub fn update(
        &mut self,
        settings: &ClipboardSettings,
        live: impl Fn() -> bool,
        change: impl FnOnce(&[Clip]) -> Result<Vec<Clip>>,
    ) -> Result<SaveReceipt> {
        let _lock = Lock::acquire(&self.root)?;
        self.update_locked(settings, live, change)
    }
    fn update_locked(
        &mut self,
        settings: &ClipboardSettings,
        live: impl Fn() -> bool,
        change: impl FnOnce(&[Clip]) -> Result<Vec<Clip>>,
    ) -> Result<SaveReceipt> {
        let mut receipt = self.update_metadata_locked(&live, change, self.warning.is_some())?;
        self.finish_cleanup(&mut receipt, &live);
        let _ = settings;
        Ok(receipt)
    }
    fn update_metadata_locked(
        &mut self,
        live: impl Fn() -> bool,
        change: impl FnOnce(&[Clip]) -> Result<Vec<Clip>>,
        force_confirmation: bool,
    ) -> Result<SaveReceipt> {
        self.metadata_confirmed = false;
        let (before, base) = self.load()?;
        let next = change(&base)?;
        if !live() {
            return Err("Clipboard update cancelled before publication.".into());
        }
        if read(&self.root.join("clipboard.json"), 1_100_000_000)? != before {
            return Err("Clipboard history changed externally. Try again.".into());
        }
        let bytes = serde_json::to_vec_pretty(&next).map_err(|e| e.to_string())?;
        let receipt = if force_confirmation || (before.as_deref() != Some(bytes.as_slice())
            && !(before.is_none() && next.is_empty()))
        {
            let receipt = self.publish(&self.root.join("clipboard.json"), &bytes, &live)?;
            self.metadata_confirmed = receipt.durable;
            receipt
        } else {
            SaveReceipt {
                durable: true,
                warning: None,
            }
        };
        if self.items.len() != next.len() || self.items.iter().zip(&next).any(|(a, b)| a != b) {
            self.revision = self.revision.wrapping_add(1);
            self.items = Arc::new(next);
        }
        self.warning = receipt.warning.clone();
        Ok(receipt)
    }
    fn finish_cleanup(&mut self, receipt: &mut SaveReceipt, live: &impl Fn() -> bool) {
        if self.retention_pending.as_ref().is_some_and(|p|p.load(Ordering::Acquire)) {
            self.cleanup_error = if !receipt.durable { Some("Clipboard publication durability is unconfirmed; assets retained.".into()) }
                else { match self.pending_prune() {
                    Ok(true) => Some("Clipboard asset cleanup is pending configuration activation.".into()),
                    Ok(false) => None,
                    Err(error) => Some(error),
                }};
            return;
        }
        let result = (|| -> Result<()> {
            if receipt.durable && self.pending_prune()? {
                // Equal bytes alone are not a durability receipt. Only when a
                // real deletion is pending, confirm current metadata under this
                // transaction's existing lock before deleting any owned asset.
                let bytes = serde_json::to_vec_pretty(&self.items).map_err(|e|e.to_string())?;
                if read(&self.root.join("clipboard.json"), 1_100_000_000)?.as_deref() != Some(bytes.as_slice()) {
                    return Err("Clipboard history changed externally. Assets retained.".into());
                }
                if !self.metadata_confirmed {
                    *receipt = self.publish(&self.root.join("clipboard.json"), &bytes, live)?;
                    self.metadata_confirmed = receipt.durable;
                    self.warning = receipt.warning.clone();
                }
                if read(&self.root.join("clipboard.json"), 1_100_000_000)?.as_deref() != Some(bytes.as_slice()) {
                    return Err("Clipboard history changed externally. Assets retained.".into());
                }
            }
            if receipt.durable { self.prune() }
            else { Err("Clipboard publication durability is unconfirmed; assets retained.".into()) }
        })();
        // Published-but-not-durable metadata is authoritative in memory; never roll back
        // or delete assets until publication is confirmed durable.
        self.cleanup_error = result.err();
    }
    /// Images of the history, and of removed items that can still come back.
    fn needed_assets(&self) -> std::collections::HashSet<String> {
        let removed = self.undo.assets();
        self.items.iter().filter_map(|c| c.data_file.as_ref()).chain(&removed)
            .filter_map(|path| asset_name(path).ok().map(str::to_owned)).collect()
    }
    fn pending_prune(&self) -> Result<bool> {
        if !self.root.join("clipboard-assets").try_exists().map_err(|e|e.to_string())? { return Ok(false); }
        let dir = self.assets()?;
        let keep = self.needed_assets();
        Ok(dir.names()?.iter().any(|name|asset_name(&format!("clipboard-assets/{name}")).is_ok() && !keep.contains(name) && dir.open(name).is_ok()))
    }
    /// Saves a capture that may have been on its way when a pause began.
    pub fn capture_taken(&mut self, capture: Capture, settings: &ClipboardSettings) -> Result<SaveReceipt> {
        let paused = self.paused;
        // Publishing the pause and the last look each take a moment.
        if self.paused_since.is_some_and(|since| capture.taken < since + 2 * LAST_LOOK) {
            self.paused = false;
        }
        let saved = self.capture(capture.payload, capture.source, capture.at, settings, || true);
        self.paused = paused;
        saved
    }
    pub fn capture(
        &mut self,
        payload: Payload,
        source: String,
        at: String,
        settings: &ClipboardSettings,
        live: impl Fn() -> bool,
    ) -> Result<SaveReceipt> {
        if !settings.enabled || self.paused || settings.excluded_apps.contains(&source) {
            return Ok(SaveReceipt {
                durable: true,
                warning: None,
            });
        }
        let _lock = Lock::acquire(&self.root)?;
        let mut c = Clip {
            id: objc2_foundation::NSUUID::UUID().UUIDString().to_string(),
            text: String::new(),
            date: at,
            source,
            ..Clip::default()
        };
        let mut sizes = ImageSizes::new();
        let mut needed = 0;
        match payload {
            Payload::Several(_) => return Err("Unsupported clipboard item type.".into()),
            Payload::Text(text) => {
                if text.is_empty() || text.len() > settings.max_text_bytes {
                    return Ok(SaveReceipt {
                        durable: true,
                        warning: None,
                    });
                }
                c.text = text
            }
            Payload::Files(files) => {
                validate_files(&files)?;
                c.text = format!(
                    "Files: {}",
                    files
                        .iter()
                        .map(|s| objc2_foundation::NSURL::URLWithString(
                            &objc2_foundation::NSString::from_str(s)
                        )
                        .and_then(|u| u.lastPathComponent())
                        .map(|s| s.to_string())
                        .unwrap_or_default())
                        .collect::<Vec<_>>()
                        .join(", ")
                );
                if c.text.len() > settings.max_text_bytes {
                    return Err("Clipboard file list exceeds the text limit.".into());
                }
                c.content_type = Some("files".into());
                c.file_urls = Some(files)
            }
            Payload::Image(data) => {
                let max = settings.max_asset_bytes.unwrap_or(15_000_000);
                let png = crate::clipboard_image::png(&data, max)?;
                let dir = self.assets()?;
                sizes = self.image_sizes()?;
                needed = png.len() as u64;
                make_room(&self.load()?.1, &sizes, needed, settings)?;
                let name = format!("{}.png", c.id);
                dir.write(&name, &png)?;
                c.text = "Image".into();
                c.content_type = Some("image".into());
                c.data_file = Some(format!("clipboard-assets/{name}"));
            }
        }
        // Re-read under the history lock: concurrent delete/import is never replaced
        // with a stale capture base. Unpublished assets remain safe orphans for pruning.
        self.update_locked(settings, live, |base| {
            let base = if needed > 0 { make_room(base, &sizes, needed, settings)? } else { base.to_vec() };
            rustcast_core::history(&base, Some(c), settings, &now())
        })
    }
    /// The size of every stored image, by its path in a history item.
    pub fn image_sizes(&self) -> Result<ImageSizes> {
        let mut sizes = ImageSizes::new();
        if !self.root.join("clipboard-assets").try_exists().map_err(|e| e.to_string())? {
            return Ok(sizes);
        }
        let dir = self.assets()?;
        for name in dir.names()? {
            let path = format!("clipboard-assets/{name}");
            if asset_name(&path).is_ok() {
                if let Ok(file) = dir.open(&name) {
                    sizes.insert(path, file.metadata().map_err(|e| e.to_string())?.len());
                }
            }
        }
        Ok(sizes)
    }
    pub fn delete(
        &mut self,
        id: Option<&str>,
        settings: &ClipboardSettings,
        live: impl Fn() -> bool,
    ) -> Result<SaveReceipt> {
        let ids: Vec<_> = id.into_iter().map(str::to_owned).collect();
        let deleted = self.remove(if id.is_some() { Which::Ids(&ids) } else { Which::All { pinned: false } }, settings, live)?;
        Ok(SaveReceipt { durable: deleted.warning.is_none(), warning: deleted.warning })
    }
    /// Removes items as one step that `undo` can bring back.
    pub fn remove(&mut self, which: Which<'_>, settings: &ClipboardSettings, live: impl Fn() -> bool) -> Result<Deleted> {
        let _lock = Lock::acquire(&self.root)?;
        let now = epoch();
        let recent = |clip: &Clip, seconds: i64| chrono::DateTime::parse_from_rfc3339(&clip.date).is_ok_and(|date| now - date.timestamp() <= seconds);
        let sizes = self.image_sizes()?;
        let mut removed = vec![];
        let mut pins_kept = 0;
        let mut receipt = self.update_metadata_locked(&live, |base| {
            if let Which::Ids(ids) = which {
                if ids.is_empty() || ids.iter().any(|id| !base.iter().any(|clip| &clip.id == id)) {
                    return Err("Clipboard item not found.".into());
                }
            }
            let covers = |clip: &Clip| match which {
                Which::Ids(ids) => ids.contains(&clip.id),
                Which::Since(seconds) => recent(clip, seconds),
                Which::All { .. } => true,
            };
            let spared = |clip: &Clip| clip.pinned && matches!(which, Which::Since(_) | Which::All { pinned: false });
            pins_kept = base.iter().filter(|clip| covers(clip) && spared(clip)).count();
            let (gone, left) = crate::undo::split(base, |clip| image_size(clip, &sizes), |clip| covers(clip) && !spared(clip));
            removed = gone;
            Ok(left)
        }, self.warning.is_some())?;
        let items = removed.len();
        // Before the cleanup, which would drop the images of these items.
        let undo = (items > 0).then(|| self.undo.offer(format!("Delete {}", crate::clipboard_items::count(items)), crate::undo::Removed::Clips(removed))).flatten();
        self.finish_cleanup(&mut receipt, &live);
        let _ = settings;
        Ok(Deleted { items, pins_kept, undo, warning: receipt.warning })
    }
    /// Puts removed items back and tells how many really came back. One that
    /// was copied again is already there; one whose image is gone stays away.
    /// The limits are applied again by the next maintenance, not now.
    pub fn bring_back(&mut self, removed: &[crate::undo::RemovedClip], settings: &ClipboardSettings, live: impl Fn() -> bool) -> Result<usize> {
        let sizes = self.image_sizes()?;
        let whole: Vec<_> = removed.iter().filter(|r| r.clip.data_file.as_ref().is_none_or(|path| sizes.contains_key(path))).cloned().collect();
        let mut back = 0;
        self.update(settings, live, |base| {
            let next = crate::undo::merge(base, &whole);
            back = next.len() - base.len();
            Ok(next)
        })?;
        Ok(back)
    }
    /// Keeps two copies as one item in their place. Pinned items stay beside it.
    /// Returns the step that takes them apart, or nothing when history does not
    /// record now.
    pub fn join(&mut self, joined: &crate::clipboard_join::Joined, settings: &ClipboardSettings, live: impl Fn() -> bool) -> Result<Option<u64>> {
        if !settings.enabled || self.paused || settings.excluded_apps.contains(&joined.source) {
            return Ok(None);
        }
        let clip = Clip {
            id: objc2_foundation::NSUUID::UUID().UUIDString().to_string(),
            text: joined.text.clone(),
            date: now(),
            source: joined.source.clone(),
            ..Clip::default()
        };
        let id = clip.id.clone();
        let mut removed = vec![];
        self.update(settings, live, |base| {
            // An older item with the joined text would go too, so Undo has it.
            let part = |clip: &Clip| !clip.pinned && crate::clipboard_items::is_text(clip) && [&joined.before, &joined.piece, &joined.text].contains(&&clip.text);
            let (gone, left) = crate::undo::split(base, |_| 0, part);
            removed = gone;
            rustcast_core::history(&left, Some(clip), settings, &now())
        })?;
        Ok(self.undo.offer("Join Copies".into(), crate::undo::Removed::Joined { removed, id, text: joined.text.clone(), piece: joined.piece.clone() }))
    }
    /// Takes a joined item apart again. One that was pinned meanwhile stays.
    pub fn take_apart(&mut self, removed: &[crate::undo::RemovedClip], id: &str, settings: &ClipboardSettings, live: impl Fn() -> bool) -> Result<SaveReceipt> {
        self.update(settings, live, |base| {
            let left: Vec<_> = base.iter().filter(|clip| clip.id != id || clip.pinned).cloned().collect();
            Ok(crate::undo::merge(&left, removed))
        })
    }
    pub fn pin(&mut self, ids: &[String], pinned: bool, settings: &ClipboardSettings, live: impl Fn() -> bool) -> Result<SaveReceipt> {
        self.update(settings, live, |base| {
            let mut next = base.to_vec();
            for id in ids {
                let clip = next.iter_mut().find(|clip| &clip.id == id).ok_or("Clipboard item not found.")?;
                if pinned && settings.excluded_apps.contains(&clip.source) {
                    return Err("This item comes from an app you excluded, so it cannot be pinned.".into());
                }
                clip.pinned = pinned;
            }
            let kept = rustcast_core::history(&next, None, settings, &now())?;
            // An old item does not vanish with its pin: its time starts again.
            for clip in next.iter_mut().filter(|clip| ids.contains(&clip.id) && !kept.iter().any(|k| k.id == clip.id)) {
                clip.date = now();
            }
            next.sort_by_key(|clip| std::cmp::Reverse(chrono::DateTime::parse_from_rfc3339(&clip.date).map_or(i64::MIN, |date| date.timestamp())));
            rustcast_core::history(&next, None, settings, &now())
        })
    }
    /// Saves an edited text as a new item. The original stays as it was.
    pub fn edit(&mut self, id: &str, text: &str, settings: &ClipboardSettings, live: impl Fn() -> bool) -> Result<SaveReceipt> {
        if text.trim().is_empty() {
            return Err("Enter some text, or delete the item instead.".into());
        }
        if text.len() > settings.max_text_bytes {
            return Err("This text is longer than your clipboard text limit.".into());
        }
        self.update(settings, live, |base| {
            let original = base.iter().find(|clip| clip.id == id && crate::clipboard_items::is_text(clip)).ok_or("Clipboard item not found.")?;
            if settings.excluded_apps.contains(&original.source) {
                return Err("This item comes from an app you excluded, so it cannot be edited.".into());
            }
            if original.text == text {
                return Ok(base.to_vec());
            }
            let edited = Clip {
                id: objc2_foundation::NSUUID::UUID().UUIDString().to_string(),
                text: text.into(),
                date: now(),
                source: original.source.clone(),
                ..Clip::default()
            };
            // The clipboard may be switched off for new copies; an edit is not one.
            let settings = ClipboardSettings { enabled: true, ..settings.clone() };
            let kept = rustcast_core::history(base, Some(edited), &settings, &now())?;
            // The limits do not take the original away in the same step.
            let original = crate::undo::RemovedClip { clip: original.clone(), next: None, previous: None, image_bytes: 0 };
            Ok(crate::undo::merge(&kept, &[original]))
        })
    }
    /// Keeps the text that was found in an image. Nothing happens when the
    /// item is gone by now, or its app is excluded.
    pub fn recognized(&mut self, id: &str, text: String, settings: &ClipboardSettings, live: impl Fn() -> bool) -> Result<SaveReceipt> {
        self.update(settings, live, |base| {
            let mut next = base.to_vec();
            let read = |clip: &&mut Clip| clip.id == id && clip.content_type.as_deref() == Some("image") && !settings.excluded_apps.contains(&clip.source);
            if let Some(clip) = next.iter_mut().find(read) {
                clip.recognized_text = Some(text);
            }
            Ok(next)
        })
    }
    pub fn pause(&mut self, value: bool, live: impl Fn() -> bool) -> Result<SaveReceipt> {
        let _lock = Lock::acquire(&self.root)?;
        if !live() {
            return Err("Clipboard update cancelled before publication.".into());
        }
        let path = self.root.join("paused.json");
        // Invalid JSON in a safe owned file is recoverable explicitly. Unsafe
        // filesystem objects require the owner to repair the path first.
        let receipt = read(&path, 100)
            .and_then(|_| self.publish(&path, if value { b"true" } else { b"false" }, live));
        let receipt = match receipt {
            Ok(receipt) => receipt,
            Err(error) => {
                self.paused = true;
                self.pause_error = Some(format!("Clipboard capture is paused: {error}"));
                self.revision = self.revision.wrapping_add(1);
                return Err(error);
            }
        };
        // A published write with an unconfirmed sync is not authority to resume.
        let paused = value || !receipt.durable;
        if self.paused != paused || self.pause_error.is_some() {
            self.revision = self.revision.wrapping_add(1);
        }
        if self.paused != paused {
            self.paused_since = paused.then(std::time::Instant::now);
        }
        self.paused = paused;
        self.pause_error = if receipt.durable {
            None
        } else {
            Some(String::from("Clipboard capture is paused: pause state storage could not be confirmed. Resume to retry."))
        };
        Ok(receipt)
    }
    pub fn import(
        &mut self,
        raw: &Value,
        settings: &ClipboardSettings,
        live: impl Fn() -> bool,
    ) -> Result<Value> {
        let incoming: Vec<Clip> =
            serde_json::from_value(raw.clone()).map_err(|_| "Invalid imported clipboard items.")?;
        if incoming.len() > 100 {
            return Err("Import at most 100 clipboard items per batch.".into());
        }
        let (mut accepted, mut duplicated, mut excluded) = (0, 0, 0);
        let receipt = self.update(settings, live, |base| {
            let mut next = base.to_vec();
            for mut c in incoming.into_iter().rev() {
                c.recognized_text = None;
                if c.source.starts_with('/') {
                    if let Some(bundle) = objc2_foundation::NSBundle::bundleWithPath(
                        &objc2_foundation::NSString::from_str(&c.source),
                    ) {
                        if let Some(id) = bundle.bundleIdentifier() {
                            c.source = id.to_string();
                        }
                    }
                }
                if !c.id.starts_with("raycast-")
                    || !matches!(
                        c.content_type.as_deref().unwrap_or("text"),
                        "text" | "files"
                    )
                    || c.data_file.is_some()
                {
                    return Err("Invalid imported clipboard item.".into());
                }
                if c.content_type.as_deref() == Some("files") {
                    validate_files(
                        c.file_urls
                            .as_deref()
                            .ok_or("Invalid clipboard file list.")?,
                    )?;
                }
                if settings.excluded_apps.contains(&c.source) {
                    excluded += 1;
                    continue;
                }
                if next
                    .iter()
                    .any(|x| x.id == c.id || (x.text == c.text && x.file_urls == c.file_urls))
                {
                    duplicated += 1;
                    continue;
                }
                next.push(c);
                accepted += 1;
            }
            next.sort_by_key(|c| {
                std::cmp::Reverse(
                    chrono::DateTime::parse_from_rfc3339(&c.date)
                        .map(|d| d.timestamp())
                        .unwrap_or(i64::MIN),
                )
            });
            rustcast_core::history(&next, None, settings, &now())
        })?;
        Ok(
            json!({"ok":true,"result":{"accepted":accepted,"deduplicated":duplicated,"excluded":excluded,"retained":self.items.len()},"durabilityWarning":receipt.warning}),
        )
    }
    pub fn list(&self, query: &str) -> Value {
        let matcher = (!query.is_empty()).then(|| Matcher::new(query));
        json!(self
            .items
            .iter()
            .filter(|c| matcher.as_ref().is_none_or(|matcher| matcher.matches(&crate::clipboard_items::searchable(c))))
            .collect::<Vec<_>>())
    }
    pub fn prune(&self) -> Result<()> {
        if !self
            .root
            .join("clipboard-assets")
            .try_exists()
            .map_err(|e| e.to_string())?
        {
            return Ok(());
        }
        let dir = self.assets()?;
        let keep = self.needed_assets();
        for name in dir.names()? {
            if asset_name(&format!("clipboard-assets/{name}")).is_err()
                || keep.contains(&name)
            {
                continue;
            }
            if dir.open(&name).is_ok() {
                dir.remove(&name)?;
            }
        }
        Ok(())
    }
}

pub fn preview_asset(root: &Path, path: &str) -> Result<Vec<u8>> {
    let store = Store {
        root: root.into(),
        items: Arc::new(vec![]),
        paused: false,
        paused_since: None,
        revision: 0,
        cleanup_error: None,
        pause_error: None,
        recovery: None, set_aside_now: false,
        warning: None,
        publication: None,
        metadata_confirmed: false,
        retention_pending: None,
        undo: Default::default(),
    };
    store.image(path)
}
#[derive(Clone, Debug, PartialEq)]
pub struct Surface {
    pub enabled: bool,
    /// Waits for the welcome guide.
    pub held: bool,
    pub searching: bool,
    pub revision: u64,
    pub selected_id: Option<String>,
    pub text: String,
    pub source: String,
    pub date: String,
    pub kind: String,
    pub files: Vec<String>,
    pub paused: bool,
    pub loading: bool,
    pub preview: Option<Arc<crate::clipboard_image::Preview>>,
    pub error: Option<String>,
    pub pinned: bool,
    pub filter: crate::clipboard_items::Filter,
    /// Text in the image; empty when there is none, absent until it is read.
    pub recognized: Option<String>,
    /// How many items are chosen, and the place of this one among them.
    pub chosen: usize,
    pub place: Option<usize>,
}
impl Surface {
    /// Why the list is empty.
    pub fn empty(&self, query: &str) -> String {
        use crate::clipboard_items::Filter;
        match self.filter {
            _ if self.searching => "Searching…".into(),
            _ if !query.is_empty() => "No clipboard items found".into(),
            Filter::All => "Clipboard is empty".into(),
            Filter::Pinned => "Nothing is pinned".into(),
            filter => format!("No {} in your history", filter.title().to_lowercase()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "owned performance benchmark"]
    fn benchmark_owned_clipboard_search() {
        let texts: Vec<_> = (0..200).map(|i| format!("{} sample {i} résumé İstanbul", "abc def ghi ".repeat(340))).collect();
        let mut baseline = Vec::new();
        let mut prepared = Vec::new();
        for _ in 0..100 {
            let start = std::time::Instant::now();
            let count = texts.iter().filter(|text| objc2::rc::autoreleasepool(|_| objc2_foundation::NSString::from_str(text).localizedCaseInsensitiveContainsString(&objc2_foundation::NSString::from_str("not-present")))).count();
            std::hint::black_box(count);
            baseline.push(start.elapsed().as_micros());
            let start = std::time::Instant::now();
            let matcher = Matcher::new("not-present");
            let count = texts.iter().filter(|text| matcher.matches(text)).count();
            std::hint::black_box(count);
            prepared.push(start.elapsed().as_micros());
        }
        baseline.sort_unstable(); prepared.sort_unstable();
        eprintln!("owned clipboard 200x4KiB: baseline p50={}us p95={}us; prepared p50={}us p95={}us", baseline[49], baseline[94], prepared[49], prepared[94]);
    }
    #[test]
    #[ignore = "bounded owned performance benchmark"]
    fn benchmark_owned_clipboard_large_shared() {
        // One shared string models the maximum bytes scanned without allocating
        // a gigabyte of distinct user-machine memory.
        let text = "abcdefghij".repeat(100_000);
        let matcher = Matcher::new("not-present");
        let started = std::time::Instant::now();
        for _ in 0..1000 { std::hint::black_box(matcher.matches(&text)); }
        eprintln!("owned worst-case 1000 x shared 1MB miss: {}ms", started.elapsed().as_millis());
    }
    #[test]
    fn prepared_matcher_preserves_foundation_locale_and_full_text() {
        let values = ["Résumé", "re\u{301}sume\u{301}", "İstanbul", "Straße", "first\nsecond", "emoji 👩‍💻 tail", ""];
        for query in ["", "résumé", "RESUME", "istanbul", "STRASSE", "second", "👩‍💻", "missing"] {
            let matcher = Matcher::new(query);
            let expected: Vec<_> = values.iter().filter(|text| objc2::rc::autoreleasepool(|_| objc2_foundation::NSString::from_str(text).localizedCaseInsensitiveContainsString(&objc2_foundation::NSString::from_str(query)))).collect();
            let actual: Vec<_> = values.iter().filter(|text| matcher.matches(text)).collect();
            assert_eq!(actual, expected);
        }
    }
    struct Temp(PathBuf);
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    fn temp() -> Temp {
        let p = std::env::var_os("RUYCAST_NATIVE_TEST_FIXTURE_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| std::env::current_dir().unwrap().join(".build"))
            .join(format!(
                "clipboard-unit-{}-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos(),
                NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            ));
        fs::create_dir_all(&p).unwrap();
        Temp(p)
    }
    fn settings() -> ClipboardSettings {
        rustcast_core::validate(&rustcast_core::default_config())
            .unwrap()
            .clipboard
    }
    #[test]
    fn admitted_snapshot_is_immutable_across_confirmed_deletion() {
        let root = temp(); let settings = settings();
        let mut store = Store::open(&root.0, &settings).unwrap();
        store.capture(Payload::Text("owned snapshot".into()), "fixture".into(), now(), &settings, || true).unwrap();
        let snapshot = store.items.clone();
        let id = snapshot[0].id.clone();
        store.delete(Some(&id), &settings, || true).unwrap();
        assert_eq!(snapshot[0].text, "owned snapshot");
        assert!(store.items.is_empty());
        assert!(!Arc::ptr_eq(&snapshot, &store.items));
    }
    fn assert_extended_acl_entries(path: &Path, expected: bool) {
        use std::os::fd::AsRawFd;

        let file = fs::File::open(path).unwrap();
        unsafe {
            let acl = acl_get_fd_np(file.as_raw_fd(), 0x100);
            if acl.is_null() {
                assert!(!expected, "expected an extended ACL on {}", path.display());
                assert_eq!(
                    std::io::Error::last_os_error().raw_os_error(),
                    Some(libc::ENOENT),
                    "ACL inspection failed for {}",
                    path.display()
                );
                return;
            }

            let mut entry = std::ptr::null_mut();
            let result = acl_get_entry(acl, 0, &mut entry);
            assert_eq!(
                acl_valid(acl),
                0,
                "ACL validation failed for {}",
                path.display()
            );
            acl_free(acl);
            assert_ne!(
                result,
                -1,
                "ACL entry inspection failed for {}",
                path.display()
            );
            assert_eq!(
                result == 0,
                expected,
                "unexpected extended ACL entries on {}",
                path.display()
            );
        }
    }
    #[test]
    fn unchanged_history_open_without_pending_asset_deletion_keeps_metadata_inode() {
        let dir = temp();
        let settings = settings();
        let mut store = Store::open(&dir.0, &settings).unwrap();
        store.capture(Payload::Text("owned unchanged history".into()), "fixture".into(), now(), &settings, ||true).unwrap();
        let file = fs::File::open(dir.0.join("clipboard.json")).unwrap();
        let identity = file.metadata().unwrap().ino();
        let before = fs::read(dir.0.join("clipboard.json")).unwrap();
        drop(store);
        let reopened = Store::open(&dir.0, &settings).unwrap();
        assert_eq!(fs::metadata(dir.0.join("clipboard.json")).unwrap().ino(), identity);
        assert_eq!(fs::read(dir.0.join("clipboard.json")).unwrap(), before);
        assert_eq!(reopened.items[0].text, "owned unchanged history");
        assert!(!dir.0.join("clipboard-assets").exists());
    }
    #[test]
    fn accepted_image_reopens_with_identical_metadata_disk_and_decodable_asset() {
        let dir = temp();
        let settings = settings();
        let mut store = Store::open(&dir.0, &settings).unwrap();
        let png = vec![
            137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 2, 0, 0, 0, 2,
            8, 6, 0, 0, 0, 114, 182, 13, 36, 0, 0, 0, 17, 73, 68, 65, 84, 120, 156, 99, 104, 112,
            80, 248, 15, 194, 12, 48, 6, 0, 64, 180, 7, 125, 193, 185, 247, 76, 0, 0, 0, 0, 73, 69,
            78, 68, 174, 66, 96, 130,
        ];
        store
            .capture(
                Payload::Image(png),
                "fixture".into(),
                now(),
                &settings,
                || true,
            )
            .unwrap();
        let before = store.items.clone();
        let disk = fs::read(dir.0.join("clipboard.json")).unwrap();
        assert_eq!(
            serde_json::from_slice::<Value>(&disk).unwrap(),
            serde_json::to_value(&before).unwrap()
        );
        let asset = before[0].data_file.as_deref().unwrap();
        let bytes = store.image(asset).unwrap();
        let preview = crate::clipboard_image::preview(&bytes).unwrap();
        assert_eq!((preview.width, preview.height), (2, 2));
        drop(store);
        let reopened = Store::open(&dir.0, &settings).unwrap();
        assert_eq!(
            serde_json::to_value(&reopened.items).unwrap(),
            serde_json::to_value(&before).unwrap()
        );
        assert_eq!(fs::read(dir.0.join("clipboard.json")).unwrap(), disk);
        assert_eq!(reopened.image(asset).unwrap(), bytes);
        assert_eq!(reopened.items[0].content_type.as_deref(), Some("image"));
    }
    #[test]
    fn capture_cleanup_failure_keeps_published_text_and_reports_error() {
        let dir = temp();
        let settings = settings();
        let mut store = Store::open(&dir.0, &settings).unwrap();
        assert!(!dir.0.join("clipboard-assets").exists());
        fs::write(
            dir.0.join("clipboard-assets"),
            b"own unavailable directory fixture",
        )
        .unwrap();
        let receipt = store
            .capture(
                Payload::Text("saved despite cleanup failure".into()),
                "fixture".into(),
                now(),
                &settings,
                || true,
            )
            .unwrap();
        assert!(receipt.durable);
        assert_eq!(store.items[0].text, "saved despite cleanup failure");
        assert!(store
            .cleanup_error
            .as_deref()
            .is_some_and(|error| error.contains("asset directory")));
        assert_eq!(
            serde_json::from_slice::<Value>(&fs::read(dir.0.join("clipboard.json")).unwrap())
                .unwrap(),
            serde_json::to_value(&store.items).unwrap()
        );
        assert_eq!(
            fs::read(dir.0.join("clipboard-assets")).unwrap(),
            b"own unavailable directory fixture"
        );
    }
    #[test]
    fn legacy_schema_dedup_retention_exclusions_and_pause_survive_reopen() {
        let dir = temp();
        let mut settings = settings();
        let mut store = Store::open(&dir.0, &settings).unwrap();
        store
            .capture(
                Payload::Text("Synthetic Å\nSecond line".into()),
                "fixture.app".into(),
                now(),
                &settings,
                || true,
            )
            .unwrap();
        let original = store.items[0].id.clone();
        store
            .capture(
                Payload::Text("Synthetic Å\nSecond line".into()),
                "fixture.app".into(),
                now(),
                &settings,
                || true,
            )
            .unwrap();
        assert_eq!(store.items.len(), 1);
        assert_ne!(store.items[0].id, original);
        settings.excluded_apps.push("fixture.private".into());
        store
            .capture(
                Payload::Text("ignored".into()),
                "fixture.private".into(),
                now(),
                &settings,
                || true,
            )
            .unwrap();
        assert_eq!(store.items.len(), 1);
        assert_eq!(store.list("å\nsecond").as_array().unwrap().len(), 1);
        store.pause(true, || true).unwrap();
        store
            .capture(
                Payload::Text("paused".into()),
                "fixture.app".into(),
                now(),
                &settings,
                || true,
            )
            .unwrap();
        assert_eq!(store.items.len(), 1);
        let mut reopened = Store::open(&dir.0, &settings).unwrap();
        assert!(reopened.paused);
        assert_eq!(reopened.items[0].text, "Synthetic Å\nSecond line");
        reopened.pause(false, || true).unwrap();
        reopened
            .capture(
                Payload::Text("expired".into()),
                "fixture.app".into(),
                "2001-01-01T00:00:00Z".into(),
                &settings,
                || true,
            )
            .unwrap();
        assert_eq!(reopened.items.len(), 2); // newly captured date follows original core contract
        reopened
            .update(
                &settings,
                || true,
                |base| rustcast_core::history(base, None, &settings, &now()),
            )
            .unwrap();
        assert_eq!(reopened.items.len(), 1);
        assert_eq!(
            fs::metadata(dir.0.join("clipboard.json")).unwrap().mode() & 0o777,
            0o600
        );
    }
    #[test]
    fn imports_are_atomic_deduplicated_bounded_and_keep_existing_file_references() {
        let dir = temp();
        let settings = settings();
        let mut s = Store::open(&dir.0, &settings).unwrap();
        let values = json!([{"id":"raycast-a","text":"Files: absent.png","source":"fixture","date":now(),"contentType":"files","fileURLs":["file:///synthetic/absent.png"]}]);
        let r = s.import(&values, &settings, || true).unwrap();
        assert_eq!(r["result"]["accepted"], 1);
        assert!(matches!(s.payload("raycast-a").unwrap(), Payload::Files(_)));
        let r = s.import(&values, &settings, || true).unwrap();
        assert_eq!(r["result"]["deduplicated"], 1);
        let before = fs::read(dir.0.join("clipboard.json")).unwrap();
        let malicious = json!([{"id":"raycast-b","text":"valid first","date":now(),"source":"fixture"},{"id":"invalid","text":"bad","date":now(),"source":"fixture"}]);
        assert!(s.import(&malicious, &settings, || true).is_err());
        assert_eq!(fs::read(dir.0.join("clipboard.json")).unwrap(), before);
        assert!(s.delete(Some("raycast-a"), &settings, || false).is_err());
        assert_eq!(s.items.len(), 1);
        assert!(s.delete(Some("missing"), &settings, || true).is_err());
        s.delete(None, &settings, || true).unwrap();
        assert!(s.items.is_empty());
    }
    #[test]
    fn file_copy_payload_rejects_non_file_urls() {
        let dir = temp();
        let settings = settings();
        let mut store = Store::open(&dir.0, &settings).unwrap();
        let file_url = "file:///synthetic/missing%20file.txt";
        let values = json!([{"id":"raycast-file-copy","text":"Files: missing file.txt","source":"fixture","date":now(),"contentType":"files","fileURLs":[file_url]}]);
        assert_eq!(
            store.import(&values, &settings, || true).unwrap()["result"]["accepted"],
            1
        );
        assert_eq!(
            store.payload("raycast-file-copy").unwrap(),
            Payload::Files(vec![file_url.into()])
        );
        Arc::make_mut(&mut store.items)[0].file_urls = Some(vec!["https://example.com/fixture".into()]);
        assert!(store.payload("raycast-file-copy").is_err());
    }
    #[test]
    fn image_copy_payload_rejects_unsafe_asset_paths() {
        use std::os::unix::fs::symlink;

        let dir = temp();
        let settings = settings();
        let mut store = Store::open(&dir.0, &settings).unwrap();
        let png = vec![
            137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 2, 0, 0, 0, 2,
            8, 6, 0, 0, 0, 114, 182, 13, 36, 0, 0, 0, 17, 73, 68, 65, 84, 120, 156, 99, 104, 112,
            80, 248, 15, 194, 12, 48, 6, 0, 64, 180, 7, 125, 193, 185, 247, 76, 0, 0, 0, 0, 73, 69,
            78, 68, 174, 66, 96, 130,
        ];
        store
            .capture(
                Payload::Image(png),
                "fixture".into(),
                now(),
                &settings,
                || true,
            )
            .unwrap();
        let clip = store.items[0].clone();
        let id = clip.id.clone();
        let asset_path = clip.data_file.clone().unwrap();
        assert!(matches!(store.payload(&id).unwrap(), Payload::Image(_)));

        for unsafe_path in ["clipboard-assets/../outside.png", "/etc/passwd"] {
            Arc::make_mut(&mut store.items)[0].data_file = Some(unsafe_path.into());
            assert!(store.payload(&id).is_err(), "accepted {unsafe_path}");
        }

        let asset = dir.0.join(&asset_path);
        let outside = dir.0.join("outside.png");
        let outside_bytes = fs::read(&asset).unwrap();
        fs::write(&outside, &outside_bytes).unwrap();
        fs::remove_file(&asset).unwrap();
        symlink(&outside, &asset).unwrap();
            Arc::make_mut(&mut store.items)[0].data_file = Some(asset_path);
        assert!(store.payload(&id).is_err());
        assert_eq!(fs::read(&outside).unwrap(), outside_bytes);
    }
    #[test]
    fn external_edits_are_the_transaction_base_and_links_never_become_assets() {
        use std::os::unix::fs::symlink;
        let dir = temp();
        let settings = settings();
        let mut s = Store::open(&dir.0, &settings).unwrap();
        let external =
            json!([{"id":"external","text":"external edit","date":now(),"source":"fixture"}]);
        fs::write(
            dir.0.join("clipboard.json"),
            serde_json::to_vec(&external).unwrap(),
        )
        .unwrap();
        s.capture(
            Payload::Text("next".into()),
            "fixture".into(),
            now(),
            &settings,
            || true,
        )
        .unwrap();
        assert_eq!(s.items.len(), 2);
        assert!(s.items.iter().any(|c| c.id == "external"));
        let original_mode = fs::metadata(&dir.0).unwrap().mode() & 0o777;
        assert!(s.image("clipboard-assets/../outside.png").is_err());
        assert_eq!(fs::metadata(&dir.0).unwrap().mode() & 0o777, original_mode);
        let assets = s.assets().unwrap();
        let name = "11111111-1111-4111-8111-111111111111.png";
        let outside = dir.0.join("outside");
        fs::write(&outside, b"owned fixture").unwrap();
        symlink(&outside, dir.0.join("clipboard-assets").join(name)).unwrap();
        assert!(s.image(&format!("clipboard-assets/{name}")).is_err());
        s.prune().unwrap();
        assert!(
            fs::symlink_metadata(dir.0.join("clipboard-assets").join(name))
                .unwrap()
                .file_type()
                .is_symlink()
        );
        fs::remove_file(dir.0.join("clipboard-assets").join(name)).unwrap();
        fs::hard_link(&outside, dir.0.join("clipboard-assets").join(name)).unwrap();
        assert!(s.image(&format!("clipboard-assets/{name}")).is_err());
        s.prune().unwrap();
        assert_eq!(fs::read(&outside).unwrap(), b"owned fixture");
        assert!(dir.0.join("clipboard-assets").join(name).exists());
        drop(assets);
        fs::remove_dir_all(dir.0.join("clipboard-assets")).unwrap();
        symlink(&dir.0, dir.0.join("clipboard-assets")).unwrap();
        assert!(s.image(&format!("clipboard-assets/{name}")).is_err());
        assert!(s.prune().is_err());
    }
    #[test]
    fn capture_admission_is_single_flight_and_lease_drop_reopens_it() {
        let port = CapturePort::default();
        let lease = port.acquire().unwrap();
        assert!(port.acquire().is_none());
        drop(lease);
        assert!(port.acquire().is_some());
    }
    #[test]
    fn history_publication_retirement_preserves_storage_truth() {
        let dir = temp();
        let settings = settings();
        let mut store = Store::open(&dir.0, &settings).unwrap();
        let before = Arc::new(Publication::default());
        let response = before.retire();
        assert_eq!(response["clipboardWrite"]["published"], false);
        assert_eq!(response["clipboardWrite"]["outcomeUncertain"], false);
        store.bind_publication(Some(before));
        assert!(store.pause(true, || true).is_err());
        assert!(!dir.0.join("paused.json").exists());
        let during = Publication::default();
        during.enter(|| true).unwrap();
        let response = during.retire();
        assert_eq!(response["clipboardWrite"]["outcomeUncertain"], true);
        assert!(during.enter(|| true).is_err());
        let published = Arc::new(Publication::default());
        store.bind_publication(Some(published.clone()));
        store.pause(true, || true).unwrap();
        let response = published.retire();
        assert_eq!(response["clipboardWrite"]["published"], true);
        assert_eq!(response["clipboardWrite"]["outcomeUncertain"], false);
        assert_eq!(fs::read(dir.0.join("paused.json")).unwrap(), b"true");
        store.bind_publication(None);
        store.pause(false, || true).unwrap();
        assert!(!store.paused);
    }
    #[test]
    fn image_roundtrip_bounds_acl_and_owned_pruning() {
        let dir = temp();
        let mut settings = settings();
        let mut store = Store::open(&dir.0, &settings).unwrap();
        let bytes = vec![
            137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 2, 0, 0, 0, 2,
            8, 6, 0, 0, 0, 114, 182, 13, 36, 0, 0, 0, 17, 73, 68, 65, 84, 120, 156, 99, 104, 112,
            80, 248, 15, 194, 12, 48, 6, 0, 64, 180, 7, 125, 193, 185, 247, 76, 0, 0, 0, 0, 73, 69,
            78, 68, 174, 66, 96, 130,
        ];
        let assets = dir.0.join("clipboard-assets");
        fs::create_dir(&assets).unwrap();
        let status=std::process::Command::new("/bin/chmod").args(["+a","everyone allow read,execute,readattr,readextattr,readsecurity,file_inherit,directory_inherit"]).arg(&assets).status().unwrap();
        assert!(status.success());
        assert_extended_acl_entries(&assets, true);
        store
            .capture(
                Payload::Image(bytes.clone()),
                "fixture".into(),
                now(),
                &settings,
                || true,
            )
            .unwrap();
        let clip = store.items[0].clone();
        let path = clip.data_file.as_deref().unwrap();
        let image = store.image(path).unwrap();
        let bitmap=objc2_app_kit::NSBitmapImageRep::imageRepWithData(&objc2_foundation::NSData::with_bytes(&image)).unwrap();
        let original=objc2_app_kit::NSBitmapImageRep::imageRepWithData(&objc2_foundation::NSData::with_bytes(&bytes)).unwrap();
        let actual=bitmap.colorAtX_y(1,1).unwrap();let expected=original.colorAtX_y(1,1).unwrap();
        assert_eq!((bitmap.pixelsWide(),bitmap.pixelsHigh()),(2,2));
        assert!((actual.redComponent()-expected.redComponent()).abs()<0.005);
        assert!((actual.greenComponent()-expected.greenComponent()).abs()<0.005);
        assert!((actual.blueComponent()-expected.blueComponent()).abs()<0.005);
        assert_eq!(actual.alphaComponent(),1.);
        let preview = crate::clipboard_image::preview(&image).unwrap();
        assert_eq!((preview.width, preview.height), (2, 2));
        assert_eq!(
            fs::metadata(dir.0.join(path)).unwrap().mode() & 0o777,
            0o600
        );
        assert_eq!(fs::metadata(&assets).unwrap().mode() & 0o777, 0o700);
        assert_extended_acl_entries(&assets, false);
        assert_extended_acl_entries(&dir.0.join(path), false);
        let outside = dir.0.join("outside.png");
        fs::write(&outside, b"outside fixture").unwrap();
        let mut malicious = clip.clone();
        malicious.data_file = Some("clipboard-assets/../outside.png".into());
        Arc::make_mut(&mut store.items).push(malicious);
        store.prune().unwrap();
        assert!(dir.0.join(path).exists());
        assert_eq!(fs::read(&outside).unwrap(), b"outside fixture");
        Arc::make_mut(&mut store.items).pop();
        settings.max_asset_bytes = Some(1);
        assert!(store
            .capture(
                Payload::Image(bytes.clone()),
                "fixture".into(),
                now(),
                &settings,
                || true
            )
            .is_err());
        settings.max_asset_bytes = None;
        settings.max_total_asset_bytes = Some(image.len());
        let id = vec![clip.id.clone()];
        store.pin(&id, true, &settings, || true).unwrap();
        let refused = store.capture(Payload::Image(bytes), "fixture".into(), now(), &settings, || true).err().unwrap();
        assert!(refused.contains("Pinned images"), "{refused}");
        store.pin(&id, false, &settings, || true).unwrap();
        assert!(store
            .capture(
                Payload::Image(b"invalid".to_vec()),
                "fixture".into(),
                now(),
                &settings,
                || true
            )
            .is_err());
        fs::write(assets.join("unrelated.txt"), b"keep").unwrap();
        store.delete(None, &settings, || true).unwrap();
        assert!(dir.0.join(path).exists(), "undo still needs it");
        store.undo.clear();
        store.reconcile_settings(&settings, false, || true).unwrap();
        assert!(!dir.0.join(path).exists());
        assert!(assets.join("unrelated.txt").exists());
    }
    fn add(store: &mut Store, settings: &ClipboardSettings, payload: Payload) -> String {
        store.capture(payload, "fixture".into(), now(), settings, || true).unwrap();
        store.items[0].id.clone()
    }
    #[test]
    fn a_deleted_image_comes_back_with_its_file_and_leaves_when_undo_ends() {
        let root = temp(); let settings = settings();
        let mut store = Store::open(&root.0, &settings).unwrap();
        let image = add(&mut store, &settings, Payload::Image(include_bytes!("../../assets/app-icon.png").to_vec()));
        add(&mut store, &settings, Payload::Text("beside it".into()));
        let before = store.items.clone();
        let asset = root.0.join(before[1].data_file.as_deref().unwrap());
        let deleted = store.remove(Which::All { pinned: false }, &settings, || true).unwrap();
        assert_eq!((deleted.items, deleted.undo.is_some(), deleted.message().as_str()), (2, true, "2 items deleted."));
        assert!(store.items.is_empty() && asset.exists());
        // The minute sweep does not take the image while it can come back.
        store.reconcile_settings(&settings, false, || true).unwrap();
        assert!(asset.exists());
        let claim = store.undo.claim(None).unwrap();
        let crate::undo::Removed::Clips(removed) = claim.removed.clone() else { panic!("clips") };
        // Restored items win over a limit that is full by now.
        let tight = ClipboardSettings { limit: 1, ..settings.clone() };
        assert_eq!(store.bring_back(&removed, &tight, || true).unwrap(), 2);
        assert_eq!(store.bring_back(&removed, &tight, || true).unwrap(), 0, "nothing comes back twice");
        claim.done();
        assert_eq!(store.items, before);
        assert!(matches!(store.payload(&image).unwrap(), Payload::Image(_)));
        store.remove(Which::Ids(&[image]), &settings, || true).unwrap();
        store.undo.clear();
        store.reconcile_settings(&settings, false, || true).unwrap();
        assert!(!asset.exists());
        assert_eq!(store.bring_back(&removed[1..], &settings, || true).unwrap(), 0, "its image is gone");
    }
    #[test]
    fn room_is_made_by_the_oldest_images_that_are_not_pinned() {
        let mut settings = settings();
        settings.max_total_asset_bytes = Some(100);
        let image = |id: &str, pinned| Clip { id: id.into(), text: "Image".into(), source: "app".into(), content_type: Some("image".into()), data_file: Some(id.into()), pinned, ..Clip::default() };
        let items = [image("new", false), Clip { id: "text".into(), ..Clip::default() }, image("mid", false), image("pin", true), image("old", false)];
        // "undo" is a file that only a removed item needs.
        let sizes: ImageSizes = ["new", "mid", "pin", "old", "undo"].into_iter().map(|id| (id.to_owned(), 25)).collect();
        let left = |needed, settings: &ClipboardSettings| make_room(&items, &sizes, needed, settings).map(|items| items.iter().map(|clip| clip.id.clone()).collect::<Vec<_>>().join(" "));
        assert_eq!(left(0, &settings).unwrap(), "new text mid pin old");
        assert_eq!(left(25, &settings).unwrap(), "new text mid pin");
        assert_eq!(left(75, &settings).unwrap(), "text pin");
        assert!(left(76, &settings).unwrap_err().contains("Pinned images"));
        assert!(left(101, &settings).unwrap_err().contains("larger than"));
        settings.max_total_asset_bytes = Some(10);
        assert_eq!(left(0, &settings).unwrap(), "text pin", "a lower limit spares pins");
    }
    #[test]
    fn a_lower_image_limit_applies_without_a_new_capture() {
        let root = temp(); let mut settings = settings();
        let mut store = Store::open(&root.0, &settings).unwrap();
        let old = add(&mut store, &settings, Payload::Image(include_bytes!("../../assets/app-icon.png").to_vec()));
        let new = add(&mut store, &settings, Payload::Image(crate::clipboard_image::drawn_for_test("a newer image")));
        let sizes = store.image_sizes().unwrap();
        settings.max_total_asset_bytes = Some(*sizes.values().max().unwrap() as usize);
        Store::retain_metadata(&root.0, &settings, || true, None).unwrap();
        store.reconcile_settings(&settings, false, || true).unwrap();
        let ids: Vec<_> = store.items.iter().map(|c| c.id.as_str()).collect();
        assert!(ids.contains(&new.as_str()) && !ids.contains(&old.as_str()));
        assert_eq!(store.image_sizes().unwrap().len(), 1, "its file is gone too");
    }
    #[test]
    fn the_original_of_an_edit_survives_a_full_history() {
        let root = temp(); let mut settings = settings();
        settings.limit = 1;
        let mut store = Store::open(&root.0, &settings).unwrap();
        let id = add(&mut store, &settings, Payload::Text("original".into()));
        store.edit(&id, "changed", &settings, || true).unwrap();
        assert_eq!(store.items.iter().map(|c| c.text.as_str()).collect::<Vec<_>>(), ["changed", "original"]);
    }
    #[test]
    fn clearing_and_deleting_by_age_keep_pins_and_say_so() {
        let root = temp(); let settings = settings();
        let mut store = Store::open(&root.0, &settings).unwrap();
        let pinned = add(&mut store, &settings, Payload::Text("pinned".into()));
        add(&mut store, &settings, Payload::Text("recent".into()));
        store.capture(Payload::Text("yesterday".into()), "fixture".into(), chrono::DateTime::from_timestamp(epoch() - 72_000, 0).unwrap().to_rfc3339(), &settings, || true).unwrap();
        store.pin(std::slice::from_ref(&pinned), true, &settings, || true).unwrap();
        let deleted = store.remove(Which::Since(3600), &settings, || true).unwrap();
        assert_eq!(deleted.message(), "1 item deleted. 1 pinned item stays.");
        assert_eq!(store.items.iter().map(|c| c.text.as_str()).collect::<Vec<_>>(), ["pinned", "yesterday"]);
        store.remove(Which::All { pinned: false }, &settings, || true).unwrap();
        assert_eq!(store.items.len(), 1);
        // A named item goes, pinned or not, and reopening reads the pin back.
        assert!(Store::open(&root.0, &settings).unwrap().items[0].pinned);
        store.remove(Which::Ids(&[pinned]), &settings, || true).unwrap();
        assert!(store.items.is_empty());
    }
    #[test]
    fn an_edit_is_a_new_item_and_excluded_apps_get_neither_edits_nor_pins() {
        let root = temp(); let mut settings = settings();
        let mut store = Store::open(&root.0, &settings).unwrap();
        let id = add(&mut store, &settings, Payload::Text("first draft".into()));
        store.edit(&id, "second draft", &settings, || true).unwrap();
        assert_eq!(store.items.iter().map(|c| c.text.as_str()).collect::<Vec<_>>(), ["second draft", "first draft"]);
        assert!(store.edit(&id, "  ", &settings, || true).is_err());
        settings.excluded_apps.push("fixture".into());
        assert!(store.edit(&id, "third", &settings, || true).is_err());
        assert!(store.pin(std::slice::from_ref(&id), true, &settings, || true).is_err());
        assert_eq!(store.items.len(), 2);
    }
    #[test]
    fn joined_copies_are_one_item_and_come_apart_again() {
        let root = temp();
        let settings = settings();
        let mut store = Store::open(&root.0, &settings).unwrap();
        for text in ["one\ntwo", "older", "one", "two"] {
            add(&mut store, &settings, Payload::Text(text.into()));
        }
        let before = store.items.clone();
        let texts = |store: &Store| store.items.iter().map(|clip| clip.text.clone()).collect::<Vec<_>>();
        let joined = crate::clipboard_join::Joined { before: "one".into(), piece: "two".into(), text: "one\ntwo".into(), source: "own.app".into() };
        let take_apart = |store: &mut Store, id: u64| {
            let claim = store.undo.claim(Some(id)).unwrap();
            let crate::undo::Removed::Joined { removed, id, .. } = claim.removed.clone() else { panic!("joined") };
            store.take_apart(&removed, &id, &settings, || true).unwrap();
        };
        let id = store.join(&joined, &settings, || true).unwrap().unwrap();
        assert_eq!(texts(&store), ["one\ntwo", "older"]);
        take_apart(&mut store, id);
        assert_eq!(store.items, before);
        // A pin holds an item in place, before and after.
        let one = before.iter().find(|clip| clip.text == "one").unwrap().id.clone();
        store.pin(&[one], true, &settings, || true).unwrap();
        let id = store.join(&joined, &settings, || true).unwrap().unwrap();
        assert_eq!(texts(&store), ["one\ntwo", "one", "older"]);
        let whole = store.items[0].id.clone();
        store.pin(&[whole], true, &settings, || true).unwrap();
        take_apart(&mut store, id);
        assert_eq!(texts(&store).len(), 4);
        store.pause(true, || true).unwrap();
        assert!(store.join(&joined, &settings, || true).unwrap().is_none());
    }
    #[test]
    fn unpinning_an_old_item_does_not_delete_it_at_once() {
        let root = temp(); let settings = settings();
        let old = json!([{"id":"old","text":"old","date":"2020-01-01T10:00:00Z","source":"app","pinned":true}]);
        fs::write(root.0.join("clipboard.json"), old.to_string()).unwrap();
        let mut store = Store::open(&root.0, &settings).unwrap();
        store.pin(&["old".into()], false, &settings, || true).unwrap();
        assert_eq!(store.items.len(), 1);
        assert!(!store.items[0].pinned && !store.items[0].date.starts_with("2020"));
    }
    #[test]
    fn found_text_belongs_to_its_image_and_several_items_keep_their_order() {
        let root = temp(); let settings = settings();
        let mut store = Store::open(&root.0, &settings).unwrap();
        let image = add(&mut store, &settings, Payload::Image(include_bytes!("../../assets/app-icon.png").to_vec()));
        let one = add(&mut store, &settings, Payload::Text("one".into()));
        let two = add(&mut store, &settings, Payload::Text("two".into()));
        assert!(store.chosen(&image, &json!({"_text":true})).is_err());
        store.recognized(&image, "Total 42".into(), &settings, || true).unwrap();
        store.recognized("gone", "nothing".into(), &settings, || true).unwrap();
        let excluded = ClipboardSettings { excluded_apps: vec!["fixture".into()], ..settings.clone() };
        store.recognized(&image, "from an app excluded meanwhile".into(), &excluded, || true).unwrap();
        assert_eq!(store.chosen(&image, &json!({"_text":true})).unwrap(), Payload::Text("Total 42".into()));
        assert_eq!(store.list("total 42").as_array().unwrap().len(), 1);
        assert_eq!(store.chosen(&one, &json!({"_ids":format!("{two}\n{one}")})).unwrap(), Payload::Text("two\none".into()));
        let reopened = Store::open(&root.0, &settings).unwrap();
        assert_eq!(reopened.items, store.items);
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Preferences {
    pub count: usize,
    pub paused: bool,
    pub revision: u64,
    pub settings: Value,
    pub busy: bool,
}
