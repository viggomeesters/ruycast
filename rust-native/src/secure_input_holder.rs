//! Which app has secure input. The window server writes it with the session of
//! this user in the root of the I/O Registry, the place `ioreg` reads too. The
//! key is not documented, so whatever is missing or has another form is no
//! answer. It is only read while secure input is on, which takes microseconds.
use crate::hid_io::Ptr;
use objc2::rc::{autoreleasepool, Retained};
use objc2_app_kit::{NSApplicationActivationPolicy, NSRunningApplication};
use objc2_foundation::{NSArray, NSDictionary, NSNumber, NSString};
use rustcast_core::secure_input::Holder;

/// Plain bytes, because a test provider in another library fills it too.
#[repr(C)]
pub(crate) struct Raw {
    pub locked: bool,
    pub front: bool,
    /// The app has a Dock icon.
    pub dock: bool,
    /// Zero when macOS does not say.
    pub pid: i32,
    pub name: [u8; 256],
    pub path: [u8; 1024],
}
impl Default for Raw {
    fn default() -> Self {
        Self { locked: false, front: false, dock: false, pid: 0, name: [0; 256], path: [0; 1024] }
    }
}
impl Raw {
    pub fn holder(&self) -> Option<Holder> {
        let name = text(&self.name);
        (self.pid > 0).then(|| Holder::new(self.pid, Some(&*name).filter(|name| !name.is_empty()), self.front, self.dock, &text(&self.path)))
    }
}
fn text(bytes: &[u8]) -> std::borrow::Cow<'_, str> {
    String::from_utf8_lossy(bytes.split(|byte| *byte == 0).next().unwrap_or_default())
}
fn put(bytes: &mut [u8], text: &[u8]) {
    let length = text.len().min(bytes.len() - 1);
    bytes[..length].copy_from_slice(&text[..length]);
}

extern "C" {
    fn IORegistryGetRootEntry(port: u32) -> u32;
    fn IORegistryEntryCreateCFProperty(entry: u32, key: &NSString, allocator: Ptr, options: u32) -> *mut NSArray;
    fn IOObjectRelease(object: u32) -> i32;
}
/// The dictionary of the login session of this user, and whether its screen is
/// locked. Every value is checked for its type.
fn session(user: u32) -> (Option<i32>, bool) {
    // SAFETY: the property is an owned object or null, and its class is checked
    // before use. NSString is toll-free bridged with the CFString it asks for.
    let sessions = unsafe {
        let root = IORegistryGetRootEntry(0);
        if root == 0 {
            return (None, false);
        }
        let value = IORegistryEntryCreateCFProperty(root, &NSString::from_str("IOConsoleUsers"), std::ptr::null_mut(), 0);
        IOObjectRelease(root);
        Retained::from_raw(value.cast::<objc2::runtime::NSObject>())
    };
    sessions.map_or((None, false), |value| read(&value, user))
}
fn read(value: &objc2::runtime::NSObject, user: u32) -> (Option<i32>, bool) {
    let Some(sessions) = value.downcast_ref::<NSArray>() else { return (None, false) };
    let number = |session: &NSDictionary, key: &str| {
        // SAFETY: a lookup with a string key, whatever the types in it are.
        let value: Option<Retained<objc2::runtime::AnyObject>> = unsafe { objc2::msg_send![session, objectForKey: &*NSString::from_str(key)] };
        value?.downcast::<NSNumber>().ok().map(|number| number.as_i64())
    };
    sessions
        .iter()
        .filter_map(|session| session.downcast::<NSDictionary>().ok())
        .find(|session| number(session, "kCGSSessionUserIDKey") == Some(user.into()))
        .map_or((None, false), |session| {
            let pid = number(&session, "kCGSSessionSecureInputPID").and_then(|pid| i32::try_from(pid).ok()).filter(|pid| *pid > 0);
            (pid, number(&session, "CGSSessionScreenIsLocked").is_some_and(|locked| locked != 0))
        })
}
pub(crate) unsafe extern "C" fn look(raw: *mut Raw) {
    let raw = &mut *raw;
    autoreleasepool(|_| {
        let (pid, locked) = session(libc::getuid());
        raw.locked = locked;
        if let Some(pid) = pid { describe(raw, pid) }
    });
}
/// The app of this process, for as far as it has one.
fn describe(raw: &mut Raw, pid: i32) {
    raw.pid = pid;
    // macOS refuses a buffer that is smaller than a longest path.
    let mut path = [0_u8; 4096];
    // SAFETY: the buffer has this length.
    let length = unsafe { libc::proc_pidpath(pid, path.as_mut_ptr().cast(), path.len() as u32) };
    put(&mut raw.path, &path[..usize::try_from(length).unwrap_or(0).min(path.len())]);
    let Some(app) = NSRunningApplication::runningApplicationWithProcessIdentifier(pid) else { return };
    // A password for Ruycast itself is typed in the launcher, which does not
    // become the app in front.
    raw.front = app.isActive() || pid == std::process::id() as i32;
    raw.dock = app.activationPolicy() == NSApplicationActivationPolicy::Regular;
    if let Some(name) = app.localizedName() { put(&mut raw.name, name.to_string().as_bytes()) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use objc2::runtime::{AnyObject, NSObject};
    fn number(value: i64) -> Retained<AnyObject> {
        Retained::into_super(Retained::into_super(Retained::into_super(NSNumber::new_i64(value))))
    }
    fn word(value: &str) -> Retained<AnyObject> {
        Retained::into_super(Retained::into_super(NSString::from_str(value)))
    }
    fn session_of(user: i64, more: &[(&str, Retained<AnyObject>)]) -> Retained<AnyObject> {
        let names: Vec<_> = std::iter::once("kCGSSessionUserIDKey").chain(more.iter().map(|(name, _)| *name)).map(NSString::from_str).collect();
        let user = number(user);
        let values: Vec<&AnyObject> = std::iter::once(&*user).chain(more.iter().map(|(_, value)| &**value)).collect();
        let names: Vec<&NSString> = names.iter().map(|name| &**name).collect();
        let map = NSDictionary::<NSString, AnyObject>::from_slices(&names, &values);
        // SAFETY: every object is an AnyObject.
        unsafe { Retained::cast_unchecked(map) }
    }
    fn look_at(sessions: &[Retained<AnyObject>]) -> (Option<i32>, bool) {
        let list = NSArray::from_retained_slice(sessions);
        // SAFETY: every array is an NSObject.
        read(&*unsafe { Retained::cast_unchecked::<NSObject>(list) }, 501)
    }
    #[test]
    fn only_a_good_answer_about_this_user_counts() {
        let pid = |value| ("kCGSSessionSecureInputPID", value);
        assert_eq!(look_at(&[session_of(502, &[pid(number(9))]), session_of(501, &[pid(number(7)), ("CGSSessionScreenIsLocked", number(1))])]), (Some(7), true));
        // macOS can write it as a Boolean too.
        for locked in [true, false] {
            let value = Retained::into_super(Retained::into_super(Retained::into_super(NSNumber::new_bool(locked))));
            assert_eq!(look_at(&[session_of(501, &[pid(number(7)), ("CGSSessionScreenIsLocked", value)])]), (Some(7), locked));
        }
        assert_eq!(look_at(&[session_of(502, &[pid(number(9)), ("CGSSessionScreenIsLocked", number(1))])]), (None, false));
        for wrong in [number(0), number(-1), number(i64::MAX), word("7")] {
            assert_eq!(look_at(&[session_of(501, &[pid(wrong)])]), (None, false));
        }
        assert_eq!(look_at(&[session_of(501, &[])]), (None, false));
        assert_eq!(look_at(&[word("session")]), (None, false));
        assert_eq!(look_at(&[]), (None, false));
        assert_eq!(read(&*unsafe { Retained::cast_unchecked::<NSObject>(word("sessions")) }, 501), (None, false));
    }
    #[test]
    fn long_and_broken_bytes_are_still_text() {
        let mut raw = Raw { pid: 7, ..Default::default() };
        assert_eq!(raw.holder().unwrap().name, None);
        put(&mut raw.name, "é".repeat(400).as_bytes());
        assert!(raw.holder().unwrap().name.unwrap().starts_with("éé"));
        for (front, dock, behind) in [(false, true, true), (true, true, false), (false, false, false), (true, false, false)] {
            (raw.front, raw.dock) = (front, dock);
            assert_eq!(raw.holder().unwrap().behind, behind, "front {front}, Dock {dock}");
        }
        raw.pid = 0;
        assert_eq!(raw.holder(), None);
    }
    /// Reads the real registry, which asks for no permission. Nothing here
    /// turns secure input on.
    #[test]
    fn the_real_question_is_answered() {
        let mut raw = Raw::default();
        unsafe { look(&mut raw) };
        let _ = raw.holder();
        // This test and the first process of macOS, which both have no app.
        for pid in [std::process::id() as i32, 1] {
            let mut raw = Raw::default();
            describe(&mut raw, pid);
            assert!(!raw.holder().unwrap().behind && text(&raw.path).starts_with('/'), "{pid}");
            assert_eq!((raw.pid, raw.holder().unwrap().system), (pid, false));
        }
        // One that ended.
        let mut raw = Raw::default();
        describe(&mut raw, i32::MAX);
        assert_eq!(raw.holder().map(|holder| (holder.name, holder.behind)), Some((None, false)));
    }
}
