//! Displays by an identity that survives reconnecting and reordering them.
use objc2::MainThreadMarker;
use objc2_app_kit::NSScreen;
use objc2_foundation::{NSNumber, NSString};
use std::ffi::c_void;

#[derive(Clone, Debug, PartialEq)]
pub struct Display {
    pub area: rustcast_core::Frame,
    pub id: Option<String>,
}
#[link(name = "ApplicationServices", kind = "framework")]
extern "C" {
    fn CGDisplayCreateUUIDFromDisplayID(display: u32) -> *mut c_void;
}
#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    fn CFUUIDCreateString(allocator: *mut c_void, uuid: *mut c_void) -> *mut c_void;
    fn CFRelease(value: *mut c_void);
}
/// One entry per screen, in the order of `NSScreen.screens`. Main thread only.
pub fn identities() -> Vec<Option<String>> {
    let Some(main) = MainThreadMarker::new() else { return vec![] };
    objc2::rc::autoreleasepool(|_| {
        let key = NSString::from_str("NSScreenNumber");
        let identity = |screen: &NSScreen| {
            let number = screen.deviceDescription().objectForKey(&key)?.downcast::<NSNumber>().ok()?;
            uuid(number.unsignedIntValue())
        };
        NSScreen::screens(main).iter().map(|screen| identity(&screen)).collect()
    })
}
fn uuid(display: u32) -> Option<String> {
    // SAFETY: both create functions return an owned object or null, and a
    // CFString is toll-free bridged to NSString while it is alive.
    unsafe {
        let uuid = CGDisplayCreateUUIDFromDisplayID(display);
        if uuid.is_null() {
            return None;
        }
        let text = CFUUIDCreateString(std::ptr::null_mut(), uuid);
        CFRelease(uuid);
        if text.is_null() {
            return None;
        }
        let id = (*text.cast::<NSString>()).to_string();
        CFRelease(text);
        Some(id)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_connected_display_has_the_same_identity_twice() {
        // Reads the main display's number only; nothing is shown or changed.
        #[link(name = "CoreGraphics", kind = "framework")]
        extern "C" {
            fn CGMainDisplayID() -> u32;
        }
        let display = unsafe { CGMainDisplayID() };
        let id = super::uuid(display);
        assert_eq!(id, super::uuid(display));
        assert!(id.is_none_or(|id| id.len() == 36));
    }
}
