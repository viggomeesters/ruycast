//! When to say that another app keeps shortcuts from working, and how. macOS
//! has secure input for typing a password. Ruycast then pauses the shortcuts
//! that listen to the keyboard. An app can also forget to end it.
//!
//! The clock is passed in, in seconds that do not count while the Mac sleeps.

/// Nobody types a password in an app with a Dock icon that is not in front.
const BEHIND: f64 = 30.;
/// Elsewhere it can be somebody who types or looks for a password. An app
/// without a Dock icon can ask for it in a panel above the app in front.
const ANYWHERE: f64 = 60.;
/// A question of macOS itself can wait for an answer. So long it is no longer
/// that, but for instance a login window that stayed on after unlocking.
const SYSTEM: f64 = 300.;
/// So long the shortcuts have to work before another pause is a new one.
const WORKED: f64 = 60.;

/// The app that has secure input, as far as macOS tells.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Holder {
    pub pid: i32,
    /// As macOS shows it, without anything that is invisible.
    pub name: Option<String>,
    /// Certainly not where somebody types: an app with a name and a Dock icon
    /// that is not in front.
    pub behind: bool,
    /// The login window or a question of macOS itself. An app of macOS with a
    /// Dock icon, such as Finder, is an app like any other.
    pub system: bool,
}
impl Holder {
    /// `path` is that of its program. When the process has no app, there is no
    /// name either: the name of a program would be a guess.
    pub fn new(pid: i32, name: Option<&str>, front: bool, dock: bool, path: &str) -> Self {
        let system = !dock && ["/System/Library/", "/usr/libexec/", "/usr/sbin/"].iter().any(|folder| path.starts_with(folder));
        let name = name.and_then(clean);
        Self { pid, behind: dock && !front && name.is_some(), name, system }
    }
}
fn clean(name: &str) -> Option<String> {
    let name = crate::script_folder::without_hidden(name).replace(['“', '”'], "");
    Some(crate::weekly_errors::line(&name, 32)).filter(|name| !name.is_empty())
}

/// What one look at the keyboard found.
#[derive(Clone, Copy, Debug)]
pub enum Seen<'a> {
    /// The shortcuts work.
    Working,
    /// Secure input pauses them.
    Paused { holder: Option<&'a Holder>, locked: bool },
    /// They do not work, or are off, for another reason.
    Other,
}
#[derive(Clone, Copy, Debug)]
struct Held {
    pid: Option<i32>,
    system: bool,
    since: f64,
    behind: Option<f64>,
}
/// Decides when a pause is worth a notice: once, and not for a password.
#[derive(Debug)]
pub struct Watch {
    pause: u64,
    told: bool,
    working: Option<f64>,
    held: Option<Held>,
}
impl Default for Watch {
    fn default() -> Self {
        Self { pause: 1, told: false, working: None, held: None }
    }
}
impl Watch {
    /// The number of this pause, or of the next one while the shortcuts work.
    pub fn pause(&self) -> u64 {
        self.pause
    }
    /// Nothing to remember, so a look that finds no pause changes nothing.
    pub fn idle(&self) -> bool {
        !self.told && self.held.is_none()
    }
    /// The notice about this pause was on screen.
    pub fn told(&mut self, pause: u64) {
        self.told |= pause == self.pause;
    }
    /// Whether it is time for the notice now. True again on every look until
    /// it was told or the reason is gone.
    pub fn observe(&mut self, seen: Seen, now: f64) -> bool {
        if !now.is_finite() {
            return false;
        }
        if self.told && self.working.is_some_and(|since| now - since >= WORKED) {
            (self.told, self.pause) = (false, self.pause + 1);
        }
        self.working = match seen {
            Seen::Working => self.working.or(Some(now)),
            _ => None,
        };
        let holder = match seen {
            Seen::Paused { holder, locked: false } => holder,
            _ => {
                self.held = None;
                return false;
            }
        };
        let pid = holder.map(|holder| holder.pid);
        let mut held = self.held.filter(|held| held.pid.is_none() || pid.is_none() || held.pid == pid).unwrap_or(Held { pid, system: false, since: now, behind: None });
        // One look without an answer is not another app.
        held.pid = pid.or(held.pid);
        held.system = holder.map_or(held.system, |holder| holder.system);
        held.behind = holder.filter(|holder| holder.behind).and(held.behind.or(Some(now)));
        self.held = Some(held);
        !self.told && (now - held.since >= if held.system { SYSTEM } else { ANYWHERE } || held.behind.is_some_and(|since| now - since >= BEHIND))
    }
}

/// The shortcuts that are switched on, by the name that people know.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Shortcuts {
    CapsLock,
    Command,
    #[default]
    Some,
}
impl Shortcuts {
    pub fn of<'a>(hyper: bool, mut sided: impl Iterator<Item = &'a str>) -> Self {
        if hyper {
            Self::CapsLock
        } else if sided.any(|key| key.contains("left-cmd") || key.contains("right-cmd")) {
            Self::Command
        } else {
            Self::Some
        }
    }
    fn title(self) -> &'static str {
        match self {
            Self::CapsLock => "Caps Lock shortcuts",
            Self::Command => "L⌘ and R⌘ hotkeys",
            Self::Some => "Some hotkeys",
        }
    }
}
/// The notice.
pub fn message(shortcuts: Shortcuts, name: Option<&str>, system: bool) -> String {
    format!("{} are paused by {}", shortcuts.title(), reason(name, system))
}
/// The line in Settings, below “Paused during secure input”.
pub fn explanation(name: Option<&str>, system: bool) -> String {
    format!("By {}", reason(name, system))
}
/// Who it is and what helps.
fn reason(name: Option<&str>, system: bool) -> String {
    match name {
        // Nobody should quit that.
        Some(name) if system => format!("“{name}”, a part of macOS. Answer its question, or log out and back in."),
        None if system => "a part of macOS. Answer its question, or log out and back in.".into(),
        Some(name) => format!("“{name}”. Leave its password field, or quit and reopen the app."),
        None => "an app that macOS does not name. Leave any password field, or quit and reopen the app that has one.".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn app(pid: i32, front: bool) -> Holder {
        Holder::new(pid, Some("Own App"), front, true, "/Applications/Own App.app/Contents/MacOS/Own App")
    }
    fn login() -> Holder {
        Holder::new(9, Some("loginwindow"), false, false, "/System/Library/CoreServices/loginwindow.app/Contents/MacOS/loginwindow")
    }
    /// Looks every two seconds, as the app does, and gives when it was time.
    struct Mac {
        now: f64,
        watch: Watch,
        /// Times at which a notice came on screen.
        told: Vec<f64>,
        /// Nothing can be shown now, for instance in full screen.
        held_back: bool,
    }
    impl Mac {
        fn new() -> Self {
            Self { now: 0., watch: Watch::default(), told: vec![], held_back: false }
        }
        fn look(&mut self, seconds: u32, seen: Seen) -> &mut Self {
            for _ in 0..seconds / 2 {
                self.now += 2.;
                if self.watch.observe(seen, self.now) && !self.held_back {
                    self.told.push(self.now);
                    self.watch.told(self.watch.pause());
                }
            }
            self
        }
        fn held(&mut self, seconds: u32, holder: &Holder) -> &mut Self {
            self.look(seconds, Seen::Paused { holder: Some(holder), locked: false })
        }
        fn works(&mut self, seconds: u32) -> &mut Self {
            self.look(seconds, Seen::Working)
        }
    }
    #[test]
    fn a_stuck_app_gets_one_notice_however_long_it_takes() {
        for (front, wait) in [(false, 30.), (true, 60.)] {
            let mut mac = Mac::new();
            mac.works(2).held(6 * 3600, &app(7, front));
            assert_eq!(mac.told, [4. + wait], "front: {front}");
        }
    }
    #[test]
    fn typing_a_password_is_silent() {
        let mut mac = Mac::new();
        for _ in 0..50 {
            mac.held(58, &app(7, true)).works(2);
        }
        // Somebody looks something up elsewhere and the app does not let go at once.
        mac.held(40, &app(7, true)).held(16, &app(7, false)).works(4);
        assert_eq!(mac.told, [0.; 0]);
    }
    #[test]
    fn leaving_the_app_counts_from_that_moment_and_coming_back_stops_it() {
        let mut mac = Mac::new();
        mac.held(10, &app(7, true)).held(20, &app(7, false)).held(2, &app(7, true)).held(26, &app(7, false));
        assert_eq!(mac.told, [0.; 0]);
        let mut mac = Mac::new();
        mac.held(20, &app(7, true)).held(40, &app(7, false));
        assert_eq!(mac.told, [52.]);
    }
    #[test]
    fn only_an_app_with_a_name_can_be_behind() {
        let unnamed = Holder::new(7, None, false, true, "");
        assert!(!unnamed.behind && app(7, false).behind && !app(7, true).behind);
        let mut mac = Mac::new();
        mac.held(300, &unnamed);
        assert_eq!(mac.told, [62.]);
    }
    #[test]
    fn another_holder_has_its_own_time_and_the_pause_still_one_notice() {
        let mut mac = Mac::new();
        mac.held(50, &app(7, true)).held(50, &app(8, true));
        assert_eq!(mac.told, [0.; 0], "two passwords");
        mac.held(20, &app(8, true));
        assert_eq!(mac.told, [112.]);
        mac.held(600, &app(9, false));
        assert_eq!(mac.told.len(), 1);
    }
    #[test]
    fn a_holder_that_macos_does_not_name_waits_as_long_as_one_in_front() {
        let mut mac = Mac::new();
        mac.look(300, Seen::Paused { holder: None, locked: false });
        assert_eq!(mac.told, [62.]);
        // A look without an answer in between starts nothing again.
        let mut mac = Mac::new();
        mac.held(40, &app(7, true)).look(2, Seen::Paused { holder: None, locked: false }).held(40, &app(7, true));
        assert_eq!(mac.told, [62.]);
    }
    #[test]
    fn a_new_pause_needs_shortcuts_that_really_worked() {
        let mut mac = Mac::new();
        let stuck = app(7, false);
        mac.held(40, &stuck);
        // On and off for an hour.
        for _ in 0..60 {
            mac.works(30).held(40, &stuck);
        }
        assert_eq!(mac.told.len(), 1);
        // Asleep, or paused by another app: they did not work then.
        mac.works(40).look(600, Seen::Other).works(40).held(40, &stuck);
        assert_eq!(mac.told.len(), 1);
        // The app was quit, and works for longer.
        mac.works(62).held(40, &stuck);
        assert_eq!(mac.told.len(), 2);
    }
    #[test]
    fn a_locked_screen_and_sleep_are_silent_and_count_for_nothing() {
        let stuck = app(7, false);
        for seen in [Seen::Paused { holder: Some(&stuck), locked: true }, Seen::Paused { holder: Some(&login()), locked: true }, Seen::Other] {
            let mut mac = Mac::new();
            mac.held(28, &stuck).look(3600, seen);
            assert_eq!(mac.told, [0.; 0], "{seen:?}");
            mac.held(30, &stuck);
            assert_eq!(mac.told, [0.; 0], "{seen:?}");
            mac.held(2, &stuck);
            assert_eq!(mac.told, [3660.], "{seen:?}");
            // Told already: the screen locks and somebody comes back.
            mac.look(600, seen).held(600, &stuck);
            assert_eq!(mac.told.len(), 1, "{seen:?}");
        }
    }
    #[test]
    fn a_part_of_macos_gets_five_minutes_of_an_unlocked_screen() {
        let unknown = Seen::Paused { holder: None, locked: false };
        let mut mac = Mac::new();
        mac.held(298, &login()).works(2).held(298, &login()).look(2, Seen::Paused { holder: Some(&login()), locked: true }).held(298, &login());
        assert_eq!(mac.told, [0.; 0], "answered or locked in between");
        // A look without an answer does not make it an app.
        let mut mac = Mac::new();
        mac.held(200, &login()).look(2, unknown).held(3600, &login());
        assert_eq!(mac.told, [302.]);
        // An app that takes over has its own time.
        let mut mac = Mac::new();
        mac.held(200, &login()).held(600, &app(7, true));
        assert_eq!(mac.told, [262.]);
    }
    #[test]
    fn it_stays_time_until_it_was_told_or_the_reason_is_gone() {
        let mut mac = Mac::new();
        mac.held_back = true;
        mac.held(600, &app(7, false));
        mac.held_back = false;
        mac.held(2, &app(7, false));
        assert_eq!(mac.told, [602.]);
        let mut mac = Mac::new();
        mac.held_back = true;
        mac.held(600, &app(7, false)).works(2);
        mac.held_back = false;
        mac.works(100);
        assert_eq!(mac.told, [0.; 0]);
    }
    #[test]
    fn an_answer_about_an_older_pause_and_a_broken_clock_change_nothing() {
        let mut watch = Watch::default();
        assert!(watch.idle());
        watch.told(9);
        assert!(watch.idle());
        let stuck = app(7, false);
        let seen = Seen::Paused { holder: Some(&stuck), locked: false };
        for now in [f64::NAN, f64::INFINITY] {
            assert!(!watch.observe(seen, now) && watch.idle());
        }
        assert!(!watch.observe(seen, 100.) && !watch.idle());
        assert!(!watch.observe(seen, 50.), "a clock that goes back");
        assert!(watch.observe(seen, 130.));
    }
    #[test]
    fn parts_of_macos_are_known_by_their_place() {
        let system = |path| Holder::new(1, Some("Name"), false, false, path).system;
        assert!(system("/System/Library/Frameworks/Security.framework/Versions/A/MachServices/SecurityAgent.bundle/Contents/MacOS/SecurityAgent"));
        assert!(system("/usr/libexec/own"));
        assert!(!system("/System/Applications/Utilities/Terminal.app/Contents/MacOS/Terminal"));
        assert!(!system("/Users/own/System/Library/own") && !system(""));
        // It has a Dock icon.
        let finder = Holder::new(1, Some("Finder"), false, true, "/System/Library/CoreServices/Finder.app/Contents/MacOS/Finder");
        assert!(!finder.system && finder.behind);
    }
    #[test]
    fn a_name_is_one_plain_short_line_or_none() {
        let name = |name| Holder::new(1, Some(name), false, true, "").name;
        assert_eq!(name("\u{200e}Own\u{202e}\n App\u{7}\u{a0}2").as_deref(), Some("Own App 2"));
        assert_eq!(name("Own” app. Call “us").as_deref(), Some("Own app. Call us"));
        assert_eq!(name("日本語 👩\u{200d}💻").as_deref(), Some("日本語 👩\u{200d}💻"));
        let long = Holder::new(1, Some(&"long ".repeat(50)), false, true, "").name.unwrap();
        assert!(long.ends_with('…') && long.chars().count() <= 32, "{long}");
        for empty in ["", " \n", "\u{200e}", "“”"] {
            assert_eq!(name(empty), None);
        }
        assert_eq!(Holder::new(1, None, false, false, "/opt/own/tool").name, None);
    }
    #[test]
    fn the_texts_name_the_shortcuts_the_app_and_the_way_out() {
        let of = |hyper, sided: &[&'static str]| Shortcuts::of(hyper, sided.iter().copied());
        assert_eq!(message(of(true, &["right-cmd+a"]), Some("Own App"), false), "Caps Lock shortcuts are paused by “Own App”. Leave its password field, or quit and reopen the app.");
        assert_eq!(message(of(false, &["fn+a", "left-cmd+a"]), Some("Own App"), false), "L⌘ and R⌘ hotkeys are paused by “Own App”. Leave its password field, or quit and reopen the app.");
        assert_eq!(message(of(false, &["right-alt+a"]), None, false), "Some hotkeys are paused by an app that macOS does not name. Leave any password field, or quit and reopen the app that has one.");
        assert_eq!(message(of(true, &[]), Some("loginwindow"), true), "Caps Lock shortcuts are paused by “loginwindow”, a part of macOS. Answer its question, or log out and back in.");
        assert_eq!(explanation(None, true), "By a part of macOS. Answer its question, or log out and back in.");
        assert_eq!(explanation(Some("Own App"), false), "By “Own App”. Leave its password field, or quit and reopen the app.");
        assert_eq!(explanation(Some("loginwindow"), true), "By “loginwindow”, a part of macOS. Answer its question, or log out and back in.");
        assert_eq!(explanation(None, false), "By an app that macOS does not name. Leave any password field, or quit and reopen the app that has one.");
    }
}
