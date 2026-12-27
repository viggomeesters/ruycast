//! The weekly notice about failed commands: when it is time to look at the
//! command log, and what it then says. The log itself stays the only record.
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// In the profile of this Mac; it only holds when the next look is.
pub const FILE: &str = "weekly-errors.json";
pub const DAYS: i64 = 7;
const WEEK: i64 = DAYS * 86400;
/// A difference that no clock gets from running a little fast or slow.
const CHANGED: i64 = 600;

/// The clocks at one moment.
#[derive(Clone, Debug)]
pub struct Clock {
    /// Seconds since 1970 in UTC, so a time zone does not matter.
    pub wall: i64,
    /// Seconds since this Mac started, asleep or not. Nobody can set it.
    pub up: i64,
    /// Which start that was.
    pub boot: String,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Next {
    schema: u32,
    wall: i64,
    up: i64,
    boot: String,
}
/// When to look again. Within one start of the Mac only `up` counts; `wall`
/// carries the wait over a restart, and follows a clock that somebody sets.
#[derive(Clone, Debug, Default)]
pub struct Schedule {
    next: Option<Next>,
    /// Not in the file yet.
    unsaved: bool,
}
impl Schedule {
    /// What was saved. Without a file nobody was told anything yet. A damaged
    /// one may hide that, so it waits a week, and has to be saved: a start of
    /// the app in between would otherwise begin that week again.
    pub fn read(saved: Option<&[u8]>, clock: &Clock) -> Self {
        let Some(saved) = saved else { return Self::default() };
        let next = serde_json::from_slice::<Next>(saved).ok().filter(|next| next.schema == 1);
        let unsaved = next.is_none();
        Self { next: next.or_else(|| Some(Next::after(WEEK, clock))), unsaved }
    }
    fn left(&self, clock: &Clock) -> i64 {
        self.next.as_ref().map_or(0, |next| {
            let left = if next.boot == clock.boot && !clock.boot.is_empty() { next.up.saturating_sub(clock.up) } else { next.wall.saturating_sub(clock.wall) };
            // More than a week means that the clock went back while the Mac was off.
            left.clamp(0, WEEK)
        })
    }
    pub fn due(&self, clock: &Clock) -> bool {
        self.left(clock) == 0
    }
    /// Keeps the wait as long as it was after a restart or a clock that was
    /// set. True while something has to be saved.
    pub fn follow(&mut self, clock: &Clock) -> bool {
        let left = self.left(clock);
        let Some(next) = self.next.as_mut().filter(|_| left > 0) else { return self.unsaved };
        let now = Next::after(left, clock);
        let changed = now.boot != next.boot || now.wall.abs_diff(next.wall) > CHANGED as u64;
        if changed {
            *next = now;
            self.unsaved = true;
        }
        self.unsaved
    }
    pub fn saved(&mut self) {
        self.unsaved = false;
    }
    /// What to save before somebody looks now; the next time is in a week,
    /// however long ago the last one was.
    pub fn looked(clock: &Clock) -> Self {
        Self { next: Some(Next::after(WEEK, clock)), unsaved: false }
    }
    pub fn bytes(&self) -> Vec<u8> {
        serde_json::to_vec(&self.next).unwrap_or_default()
    }
}
impl Next {
    fn after(left: i64, clock: &Clock) -> Self {
        Self { schema: 1, wall: clock.wall.saturating_add(left), up: clock.up.saturating_add(left), boot: clock.boot.clone() }
    }
}

/// What the notice says about a summary of the command log; nothing without a
/// failure. `title` knows the commands that are there now. The ID of another
/// one is not shown: it can be a path or the name of something private.
pub fn message(summary: &Value, title: impl Fn(&str) -> Option<String>, error_text: bool) -> Option<String> {
    // Days count whole in the log, so a failure from just before the period
    // is in the numbers. Only a command that also failed within it counts.
    let failed: Vec<_> = summary["commands"].as_array()?.iter()
        .filter(|command| command["failures"].as_i64().unwrap_or(0) > 0 && command["lastFailure"].is_object())
        .collect();
    let total: i64 = failed.iter().filter_map(|command| command["failures"].as_i64()).sum();
    let error = failed.first().filter(|_| error_text).and_then(|command| command["lastFailure"]["message"].as_str())
        .map(|text| line(text, 160)).filter(|text| !text.is_empty());
    let names: Vec<_> = failed.iter().take(if error.is_some() { 1 } else { 2 })
        .map_while(|command| title(command["commandID"].as_str()?))
        .map(|name| line(&name, 28)).take_while(|name| !name.is_empty()).map(|name| format!("“{name}”"))
        .collect();
    let count = if total == 1 { "1 failure".into() } else { format!("{total} failures") };
    let listed = names.join(" and ");
    let mut text = match (total, names.len()) {
        (0, _) => return None,
        (_, 0) => format!("{count} this week."),
        (1, _) => format!("{listed} failed once this week."),
        (_, 1) if failed.len() == 1 => format!("{listed} failed {total} times this week."),
        (_, all) if failed.len() == all => format!("{count} this week: {listed}."),
        _ => format!("{count} this week, most often {listed}."),
    };
    if let Some(error) = error.filter(|_| !names.is_empty()) {
        text.push_str(if failed.len() == 1 { " Last error: " } else { " Its last error: " });
        text.push_str(&error);
    }
    Some(text)
}
/// One line of at most `limit` characters.
pub(crate) fn line(text: &str, limit: usize) -> String {
    let text = text.split_whitespace().map(|word| word.chars().filter(|c| !c.is_control()).collect::<String>()).filter(|word| !word.is_empty()).collect::<Vec<_>>().join(" ");
    if text.chars().count() <= limit {
        return text;
    }
    format!("{}…", text.chars().take(limit - 1).collect::<String>().trim_end())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    const DAY: i64 = 86400;
    const START: i64 = 1_800_000_000;
    /// A Mac with clocks that the test moves.
    struct Mac {
        clock: Clock,
        /// The file, as a restart of the app finds it.
        saved: Option<Vec<u8>>,
        schedule: Schedule,
        /// Real seconds, which no clock shows.
        real: i64,
        shown: Vec<i64>,
    }
    impl Mac {
        fn new() -> Self {
            Self { clock: Clock { wall: START, up: 100, boot: "one".into() }, saved: None, schedule: Schedule::default(), real: 0, shown: vec![] }
        }
        fn pass(&mut self) {
            if self.schedule.follow(&self.clock) {
                self.saved = Some(self.schedule.bytes());
                self.schedule.saved();
            }
            if self.schedule.due(&self.clock) {
                self.schedule = Schedule::looked(&self.clock);
                self.saved = Some(self.schedule.bytes());
                self.shown.push(self.real);
            }
        }
        /// The app runs, also while the Mac sleeps in between.
        fn wait(&mut self, seconds: i64) {
            for _ in 0..seconds / 3600 {
                self.advance(3600);
                self.pass();
            }
        }
        fn advance(&mut self, seconds: i64) {
            self.real += seconds;
            self.clock.wall += seconds;
            self.clock.up += seconds;
        }
        fn restart_app(&mut self) {
            self.schedule = Schedule::read(self.saved.as_deref(), &self.clock);
            self.pass();
        }
        fn restart_mac(&mut self, off: i64) {
            self.advance(off);
            self.clock.up = 5;
            self.clock.boot.push('+');
            self.restart_app();
        }
        fn never_two_in_a_week(&self) {
            assert!(self.shown.windows(2).all(|pair| pair[1] - pair[0] >= WEEK - CHANGED), "{:?}", self.shown);
        }
    }
    #[test]
    fn it_looks_once_a_week_and_again_a_week_later() {
        let mut mac = Mac::new();
        mac.pass();
        mac.wait(22 * DAY);
        assert_eq!(mac.shown, [0, WEEK, 2 * WEEK, 3 * WEEK]);
    }
    #[test]
    fn restarts_do_not_repeat_or_postpone_it() {
        let mut mac = Mac::new();
        mac.pass();
        for _ in 0..13 {
            mac.wait(6 * 3600);
            mac.restart_app();
            mac.wait(5 * 3600);
            mac.restart_mac(3600);
        }
        assert_eq!(mac.shown, [0]);
        mac.wait(DAY);
        assert_eq!(mac.shown, [0, WEEK]);
    }
    #[test]
    fn a_long_absence_gives_one_and_not_a_pile() {
        for off in [true, false] {
            let mut mac = Mac::new();
            mac.pass();
            if off { mac.restart_mac(100 * DAY) } else { mac.advance(100 * DAY); mac.pass() }
            mac.wait(DAY);
            assert_eq!(mac.shown, [0, 100 * DAY]);
        }
    }
    #[test]
    fn a_clock_that_is_set_changes_nothing() {
        for jump in [-400 * DAY, -DAY, -3600, 3600, 8 * DAY, 400 * DAY] {
            for restart in [false, true] {
                let mut mac = Mac::new();
                mac.pass();
                mac.wait(DAY);
                mac.clock.wall += jump;
                mac.wait(2 * 3600);
                if restart {
                    mac.restart_mac(3600);
                }
                mac.wait(3 * DAY);
                // Corrected again, with another restart of the Mac.
                mac.clock.wall -= jump;
                mac.wait(2 * 3600);
                if restart {
                    mac.restart_mac(3600);
                }
                mac.wait(4 * DAY);
                mac.never_two_in_a_week();
                assert_eq!(mac.shown.len(), 2, "{jump} {restart} {:?}", mac.shown);
                assert!(mac.shown[1] <= WEEK + 3600, "{jump} {restart} {:?}", mac.shown);
            }
        }
    }
    #[test]
    fn a_clock_that_went_back_while_the_mac_was_off_waits_at_most_a_week() {
        let mut mac = Mac::new();
        mac.pass();
        mac.wait(DAY);
        mac.clock.wall -= 5000 * DAY;
        mac.restart_mac(60);
        mac.wait(6 * DAY);
        assert_eq!(mac.shown, [0]);
        mac.wait(2 * DAY);
        assert_eq!(mac.shown.len(), 2);
        mac.never_two_in_a_week();
    }
    #[test]
    fn a_damaged_file_waits_and_a_mac_without_a_start_number_uses_its_clock() {
        for damage in ["", "{", "null", "[]", r#"{"schema":2,"wall":0,"up":0,"boot":"one"}"#] {
            let mut mac = Mac::new();
            mac.saved = Some(damage.into());
            mac.restart_app();
            mac.wait(6 * DAY);
            assert!(mac.shown.is_empty(), "{damage}");
            mac.wait(DAY);
            assert_eq!(mac.shown, [WEEK]);
        }
        // Somebody who starts it anew every day waits a week too, not forever.
        let mut mac = Mac::new();
        mac.saved = Some("{".into());
        mac.restart_app();
        assert!(mac.saved.as_ref().is_some_and(|saved| saved.len() > 2), "saved at once");
        for _ in 0..8 {
            mac.wait(DAY);
            mac.restart_app();
        }
        assert_eq!(mac.shown, [WEEK]);
        let mut mac = Mac::new();
        mac.clock.boot.clear();
        mac.pass();
        assert!(!mac.schedule.follow(&mac.clock), "nothing to save");
        mac.wait(8 * DAY);
        assert_eq!(mac.shown, [0, WEEK]);
    }
    #[test]
    fn it_only_saves_after_a_restart_or_a_clock_that_was_set() {
        let mut mac = Mac::new();
        mac.pass();
        mac.advance(DAY);
        assert!(!mac.schedule.follow(&mac.clock));
        mac.clock.wall += CHANGED + 1;
        assert!(mac.schedule.follow(&mac.clock) && mac.schedule.follow(&mac.clock), "until it was saved");
        mac.schedule.saved();
        assert!(!mac.schedule.follow(&mac.clock));
        mac.clock.boot.push('+');
        assert!(mac.schedule.follow(&mac.clock));
        mac.schedule.saved();
        assert!(!mac.schedule.follow(&mac.clock));
        assert!(!String::from_utf8(mac.schedule.bytes()).unwrap().contains("deploy"));
    }
    fn failed(id: &str, failures: i64) -> Value {
        json!({"commandID":id,"runs":failures + 2,"failures":failures,"lastFailure":{"date":"2026-01-01T00:00:00Z","code":"action-failed","message":"cp: ~/Secret plans.txt:\n No such file"}})
    }
    fn say(commands: &[Value], error_text: bool) -> Option<String> {
        let title = |id: &str| match id {
            "deploy" => Some("Deploy".to_owned()),
            "backup" => Some("Back Up".to_owned()),
            "long" => Some("A name\nthat is much longer than a notice has room for".into()),
            _ => None,
        };
        message(&json!({"runs":9,"failures":99,"commands":commands}), title, error_text)
    }
    #[test]
    fn it_names_the_number_and_the_commands_that_fail_most() {
        let text = |commands: &[Value]| say(commands, false).unwrap();
        assert_eq!(text(&[failed("deploy", 1)]), "“Deploy” failed once this week.");
        assert_eq!(text(&[failed("deploy", 3)]), "“Deploy” failed 3 times this week.");
        assert_eq!(text(&[failed("deploy", 3), failed("backup", 1)]), "4 failures this week: “Deploy” and “Back Up”.");
        assert_eq!(text(&[failed("deploy", 3), failed("backup", 2), failed("long", 1)]), "6 failures this week, most often “Deploy” and “Back Up”.");
        assert_eq!(text(&[failed("long", 2)]), "“A name that is much longer…” failed 2 times this week.");
    }
    #[test]
    fn nothing_is_said_without_a_failure_in_the_period() {
        assert_eq!(say(&[], false), None);
        assert_eq!(message(&json!({}), |_| None, true), None);
        let fine = json!({"commandID":"deploy","runs":4,"failures":0});
        // Earlier on the first day, which last week's notice already had.
        let earlier = json!({"commandID":"backup","runs":4,"failures":2});
        assert_eq!(say(&[earlier.clone(), fine.clone()], true), None);
        assert_eq!(say(&[earlier, failed("deploy", 1), fine], false).unwrap(), "“Deploy” failed once this week.");
    }
    #[test]
    fn an_id_is_never_shown_and_an_error_only_when_that_was_asked() {
        let gone = "/Users/someone/Secret plans.app";
        assert_eq!(say(&[failed(gone, 1)], true).unwrap(), "1 failure this week.");
        assert_eq!(say(&[failed(gone, 4), failed("deploy", 1)], true).unwrap(), "5 failures this week.");
        assert_eq!(say(&[failed("deploy", 4), failed(gone, 1)], false).unwrap(), "5 failures this week, most often “Deploy”.");
        assert_eq!(say(&[failed("deploy", 2)], true).unwrap(), "“Deploy” failed 2 times this week. Last error: cp: ~/Secret plans.txt: No such file");
        assert_eq!(say(&[failed("deploy", 2), failed("backup", 2)], true).unwrap(), "4 failures this week, most often “Deploy”. Its last error: cp: ~/Secret plans.txt: No such file");
        let mut silent = failed("deploy", 2);
        silent["lastFailure"].as_object_mut().unwrap().remove("message");
        assert_eq!(say(&[silent], true).unwrap(), "“Deploy” failed 2 times this week.");
    }
}
