//! How often the clipboard is looked at. macOS does not announce a copy, so
//! Ruycast has to ask. A missed copy is worse than a wakeup: the pace drops only
//! when nobody can copy, behind the lock screen or with the display asleep.
use objc2::rc::{autoreleasepool, Retained};
use objc2_foundation::{NSDictionary, NSNumber, NSString};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pace {
    Active,
    Away,
}
impl Pace {
    /// The pause of `Away` is shorter than unlocking and copying takes.
    pub fn seconds(self) -> f64 {
        match self {
            Self::Active => 0.4,
            Self::Away => 2.,
        }
    }
    /// Input makes the Mac active again, also on the lock screen.
    fn of(since_input: f64, away: impl FnOnce() -> bool) -> Self {
        if since_input >= 30. && away() { Self::Away } else { Self::Active }
    }
}
/// Asks whether the user is away, which costs macOS some work, only every ten
/// seconds as long as the answer is no.
#[derive(Default)]
pub struct Presence(std::cell::Cell<Option<std::time::Instant>>);
impl Presence {
    pub fn pace(&self) -> Pace {
        Pace::of(since_input(), || {
            if self.0.get().is_some_and(|at| at.elapsed().as_secs() < 10) {
                return false;
            }
            let away = display_asleep() || locked();
            self.0.set((!away).then(std::time::Instant::now));
            away
        })
    }
}
/// Whether somebody most likely looks at the screen: the display is on and the
/// keyboard, mouse or trackpad was used in the last ten seconds.
pub fn somebody_there() -> bool {
    there(since_input(), display_asleep)
}
fn there(since_input: f64, asleep: impl FnOnce() -> bool) -> bool {
    since_input < 10. && !asleep()
}
#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGEventSourceSecondsSinceLastEventType(state: i32, event: u32) -> f64;
    fn CGSessionCopyCurrentDictionary() -> *mut NSDictionary<NSString>;
    fn CGMainDisplayID() -> u32;
    fn CGDisplayIsAsleep(display: u32) -> u32;
}
fn since_input() -> f64 {
    const COMBINED_SESSION: i32 = 0;
    const ANY_INPUT: u32 = u32::MAX;
    // SAFETY: a plain query without ownership or permission.
    unsafe { CGEventSourceSecondsSinceLastEventType(COMBINED_SESSION, ANY_INPUT) }
}
fn display_asleep() -> bool {
    // SAFETY: plain queries on a display number.
    unsafe { CGDisplayIsAsleep(CGMainDisplayID()) != 0 }
}
pub fn locked() -> bool {
    autoreleasepool(|_| {
        // SAFETY: the function returns an owned dictionary, or null.
        unsafe { Retained::from_raw(CGSessionCopyCurrentDictionary()) }
            .and_then(|session| session.objectForKey(&NSString::from_str("CGSSessionScreenIsLocked")))
            .and_then(|value| value.downcast::<NSNumber>().ok())
            .is_some_and(|value| value.boolValue())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn slows_down_only_when_nobody_can_copy() {
        assert_eq!(Pace::of(0., || panic!("asked while in use")), Pace::Active);
        assert_eq!(Pace::of(f64::NAN, || true), Pace::Active);
        assert_eq!(Pace::of(9000., || false), Pace::Active, "reading is not away");
        assert_eq!(Pace::of(31., || true), Pace::Away);
        assert!(there(0., || false) && !there(0., || true));
        for since in [10., 9000., f64::NAN] {
            assert!(!there(since, || panic!("asked without anybody there")));
        }
        // The real questions answer without a permission prompt.
        assert!(since_input() >= 0.);
        let _ = (display_asleep(), locked(), Presence::default().pace(), somebody_there());
    }
}
