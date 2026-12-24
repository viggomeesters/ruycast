//! What the usage counts mean to the user: this week, what is used most, how
//! it is started, the time it saves and what could be quicker. Computed from
//! the counts that analytics already keeps; nothing extra is stored.
use crate::analytics::{command_key, CommandActivity, Document};
use rustcast_core::Command;
use serde::Serialize;
use std::collections::{BTreeMap, HashMap};

/// The assumption behind "time saved", in seconds per successful use compared
/// with doing the same by hand. The dashboard and the CLI show this table.
pub const SECONDS_SAVED: [(&str, i64); 6] = [
    ("script", 10),
    ("snippet", 8),
    ("link or file", 4),
    ("window action", 3),
    ("app", 2),
    ("other command", 2),
];
fn seconds(kind: &str) -> i64 {
    let name = match kind {
        "script" => "script",
        "snippet" => "snippet",
        "url" | "path" => "link or file",
        "window" => "window action",
        "app" => "app",
        _ => "other command",
    };
    SECONDS_SAVED.iter().find(|(label, _)| *label == name).map_or(0, |(_, seconds)| *seconds)
}
/// A week, and what counts as often enough to suggest a shortcut.
const WEEK: usize = 7;
const OFTEN: i64 = 5;
/// A shorter period says little about what is never used.
const UNUSED_AFTER_DAYS: f64 = 7.;

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Week {
    /// Uses in the last seven days, today included.
    pub uses: i64,
    /// Uses in the seven days before, when all of them were recorded.
    pub previous: Option<i64>,
    /// Recording was off for a part of these two weeks.
    pub paused: bool,
}
/// The uses of one day.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Day {
    /// `None` when nothing was recorded.
    pub uses: Option<i64>,
    /// Recorded from its start: not the day that recording began.
    pub whole: bool,
    /// Recording was off for a part of it.
    pub paused: bool,
}
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Share {
    pub name: String,
    pub uses: i64,
    /// Of all uses, from 0 to 1.
    pub share: f64,
}
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Suggestion {
    pub id: String,
    pub name: String,
    /// Times it was started by searching in the launcher.
    pub launches: i64,
}
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    pub week: Week,
    pub top_commands: Vec<Share>,
    pub started_with: Vec<Share>,
    pub seconds_saved: i64,
    pub seconds_per_use: BTreeMap<&'static str, i64>,
    pub shortcut_suggestions: Vec<Suggestion>,
    pub unused_commands: usize,
}
impl Report {
    /// `days` is oldest first, with today last. `saved` are the commands of the configuration
    /// and `all` also has the ones Ruycast adds by itself, such as apps.
    pub fn build(document: &Document, days: &[Day], saved: &[Command], all: &[Command], now: f64) -> Self {
        let known: HashMap<_, _> = all.iter().chain(saved).map(|c| (command_key(&c.id), c)).collect();
        let total = document.total_attempts.saturating_add(document.prior_successes);
        let share = |uses: i64, total: i64| if total > 0 { uses as f64 / total as f64 } else { 0. };
        let mut top: Vec<_> = document
            .commands
            .iter()
            .filter(|(_, activity)| uses(activity) > 0)
            .filter_map(|(key, activity)| known.get(key).map(|command| (uses(activity), command)))
            .collect();
        top.sort_by(|(a, x), (b, y)| b.cmp(a).then_with(|| x.title.cmp(&y.title)).then_with(|| x.id.cmp(&y.id)));
        let mut sources = BTreeMap::<&str, i64>::new();
        for (source, count) in document.commands.values().flat_map(|activity| &activity.sources) {
            *sources.entry(source).or_default() += count;
        }
        let started = sources.values().sum();
        let mut started_with: Vec<_> = [("hotkey", "Hotkey"), ("launcher", "Launcher"), ("snippet", "Snippet keyword"), ("cli", "Command line")]
            .into_iter()
            .map(|(source, name)| (name, sources.get(source).copied().unwrap_or(0)))
            .filter(|(_, uses)| *uses > 0)
            .map(|(name, uses)| Share { name: name.into(), uses, share: share(uses, started) })
            .collect();
        started_with.sort_by_key(|row| std::cmp::Reverse(row.uses));
        let mut shortcuts: Vec<_> = document
            .commands
            .iter()
            .filter_map(|(key, activity)| Some((*activity.sources.get("launcher")?, *known.get(key)?)))
            .filter(|(launches, command)| {
                *launches >= OFTEN && command.enabled != Some(false) && command.hotkey.is_none()
                    && command.imported_hotkey.is_none() && command.keyword.is_none()
                    // Clipboard History has a shortcut of its own in Settings.
                    && rustcast_core::builtins::of(command).is_none_or(|builtin| builtin.hotkey.is_none())
            })
            .collect();
        shortcuts.sort_by(|(a, x), (b, y)| b.cmp(a).then_with(|| x.title.cmp(&y.title)).then_with(|| x.id.cmp(&y.id)));
        Self {
            week: week(days),
            top_commands: top
                .iter()
                .take(5)
                .map(|(uses, command)| Share { name: command.title.clone(), uses: *uses, share: share(*uses, total) })
                .collect(),
            started_with,
            seconds_saved: document
                .commands
                .iter()
                .map(|(key, activity)| {
                    let kind = known.get(key).map_or("", |command| command.kind.as_str());
                    activity.successes.saturating_add(activity.prior_successes).saturating_mul(seconds(kind))
                })
                .fold(0, i64::saturating_add),
            seconds_per_use: SECONDS_SAVED.into_iter().collect(),
            shortcut_suggestions: shortcuts
                .into_iter()
                .take(3)
                .map(|(launches, command)| Suggestion { id: command.id.clone(), name: command.title.clone(), launches })
                .collect(),
            unused_commands: unused(document, saved, now).len(),
        }
    }
}
fn uses(activity: &CommandActivity) -> i64 {
    activity.attempts.saturating_add(activity.prior_successes)
}
fn week(days: &[Day]) -> Week {
    let sum = |days: &[Day]| days.iter().filter_map(|day| day.uses).sum();
    let recent = days.len().saturating_sub(WEEK);
    let both = &days[recent.saturating_sub(WEEK)..];
    let paused = both.iter().any(|day| day.paused);
    let complete = both.len() == 2 * WEEK && !paused && both.iter().all(|day| day.whole && day.uses.is_some());
    Week {
        uses: sum(&days[recent..]),
        previous: complete.then(|| sum(&both[..WEEK])),
        paused,
    }
}
/// Enabled commands of the configuration without any recorded use. Empty while
/// the recording is too short, has a pause in it, or is too full to be sure.
pub fn unused(document: &Document, saved: &[Command], now: f64) -> Vec<String> {
    if now - document.started_at < UNUSED_AFTER_DAYS * 86_400. || document.omitted_commands > 0
        || !document.enabled || document.paused_between(document.started_at, now)
    {
        return vec![];
    }
    saved
        .iter()
        .filter(|c| c.enabled != Some(false))
        .filter(|c| document.commands.get(&command_key(&c.id)).is_none_or(|activity| uses(activity) == 0))
        .map(|c| c.id.clone())
        .collect()
}

pub fn plural(count: i64, one: &str, many: &str) -> String {
    format!("{count} {}", if count == 1 { one } else { many })
}
pub fn uses_text(count: i64) -> String {
    plural(count, "use", "uses")
}
/// This week against the week before, in one sentence.
pub fn week_text(week: &Week) -> String {
    match week.previous {
        None if week.paused => "Recording was off for a part of these two weeks, so there is nothing to compare.".into(),
        None if week.uses == 0 => "Run a command to see your week here.".into(),
        None => "The week before was not fully recorded, so there is nothing to compare yet.".into(),
        Some(previous) if previous == week.uses => "The same as in the 7 days before.".into(),
        Some(previous) => {
            let word = if week.uses > previous { "more" } else { "fewer" };
            format!("{} {word} than in the 7 days before, which had {previous}.", (week.uses - previous).abs())
        }
    }
}
/// Rounded to what an estimate can carry: minutes, then half hours, then hours.
pub fn saved_text(seconds: i64) -> String {
    let minutes = seconds / 60;
    match minutes {
        ..1 => "Less than a minute".into(),
        1..10 => format!("About {}", plural(minutes, "minute", "minutes")),
        10..55 => format!("About {} minutes", (minutes + 2) / 5 * 5),
        55..600 => {
            let halves = (minutes + 15) / 30;
            match (halves / 2, halves % 2) {
                (hours, 0) => format!("About {}", plural(hours, "hour", "hours")),
                (hours, _) => format!("About {hours}½ hours"),
            }
        }
        _ => format!("About {} hours", (minutes + 30) / 60),
    }
}
pub fn assumption_text() -> String {
    let parts: Vec<_> = SECONDS_SAVED.iter().map(|(kind, seconds)| format!("{seconds} per {kind}")).collect();
    format!("An estimate. It assumes these seconds saved for each successful use: {}.", parts.join(", "))
}
/// One line for the parts that have nothing, instead of a card for each.
pub fn nothing_recorded(parts: &[(&str, bool)]) -> Option<String> {
    let empty: Vec<_> = parts.iter().filter(|(_, empty)| *empty).map(|(name, _)| *name).collect();
    let (last, rest) = empty.split_last()?;
    Some(if rest.is_empty() { format!("Nothing recorded: {last}.") } else { format!("Nothing recorded: {} and {last}.", rest.join(", ")) })
}
pub fn percent(share: f64) -> String {
    match (share * 100.).round() as i64 {
        0 if share > 0. => "<1%".into(),
        value => format!("{value}%"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const DAY: f64 = 86_400.;
    fn command(id: &str, kind: &str) -> Command {
        serde_json::from_value(serde_json::json!({"id":id,"title":id.to_uppercase(),"kind":kind,"target":"t"})).unwrap()
    }
    fn used(document: &mut Document, id: &str, source: &str, attempts: i64, successes: i64) {
        let row = document.commands.entry(command_key(id)).or_default();
        row.attempts += attempts;
        row.successes += successes;
        *row.sources.entry(source.into()).or_default() += attempts;
        document.total_attempts += attempts;
    }
    #[test]
    fn a_week_is_compared_only_with_a_fully_recorded_one() {
        let day = |uses| Day { uses: Some(uses), whole: true, paused: false };
        let none = |uses| Week { uses, previous: None, paused: false };
        assert_eq!(week(&[]), none(0));
        assert_eq!(week(&[day(3)]), none(3));
        let mut days = vec![day(1); 14];
        assert_eq!(week(&days), Week { previous: Some(7), ..none(7) });
        days[0] = Day::default();
        assert_eq!(week(&days), none(7));
        // The day that recording began, or began again, is not a whole day.
        days[0] = Day { whole: false, ..day(1) };
        assert_eq!(week(&days), none(7));
        days[0] = day(1);
        for paused in [2, 13] {
            let mut days = days.clone();
            days[paused].paused = true;
            assert_eq!(week(&days), Week { paused: true, ..none(7) });
            assert!(week_text(&week(&days)).contains("Recording was off"));
        }
        days.splice(0..0, vec![Day { paused: true, ..day(9) }; 76]);
        days[76] = day(5);
        assert_eq!(week(&days), Week { previous: Some(11), ..none(7) });
        assert_eq!(week_text(&Week { previous: Some(4), ..none(9) }), "5 more than in the 7 days before, which had 4.");
        assert_eq!(week_text(&Week { previous: Some(4), ..none(0) }), "4 fewer than in the 7 days before, which had 4.");
        assert!(week_text(&Week { previous: Some(4), ..none(4) }).contains("same"));
        assert!(week_text(&none(4)).contains("nothing to compare"));
    }
    #[test]
    fn shares_and_time_saved_use_successes_and_every_way_to_start() {
        let commands = [command("mail", "app"), command("sig", "snippet"), command("left", "window")];
        let mut document = Document::new(0.);
        used(&mut document, "mail", "launcher", 6, 6);
        used(&mut document, "sig", "snippet", 3, 2);
        used(&mut document, "left", "hotkey", 10, 10);
        used(&mut document, "removed", "cli", 1, 1);
        let report = Report::build(&document, &[Day { uses: Some(20), whole: true, paused: false }], &commands, &commands, DAY);
        let names: Vec<_> = report.top_commands.iter().map(|row| row.name.as_str()).collect();
        assert_eq!(names, ["LEFT", "MAIL", "SIG"]);
        assert_eq!(percent(report.top_commands[0].share), "50%");
        let sources: Vec<_> = report.started_with.iter().map(|row| (row.name.as_str(), row.uses)).collect();
        assert_eq!(sources, [("Hotkey", 10), ("Launcher", 6), ("Snippet keyword", 3), ("Command line", 1)]);
        assert_eq!(report.seconds_saved, 6 * 2 + 2 * 8 + 10 * 3 + 2);
        for (kind, seconds) in SECONDS_SAVED {
            assert!(assumption_text().contains(&format!("{seconds} per {kind}")));
        }
    }
    #[test]
    fn earlier_imported_uses_count_but_have_no_way_to_start() {
        let commands = [command("mail", "app")];
        let mut document = Document::new(0.);
        document.commands.entry(command_key("mail")).or_default().prior_successes = 40;
        document.prior_successes = 40;
        let report = Report::build(&document, &[], &commands, &commands, 30. * DAY);
        assert_eq!((report.top_commands[0].uses, report.seconds_saved), (40, 80));
        assert!(report.started_with.is_empty() && report.shortcut_suggestions.is_empty());
        assert_eq!(report.unused_commands, 0);
    }
    #[test]
    fn suggestions_skip_what_already_has_a_quick_way_or_is_rarely_launched() {
        let mut commands: Vec<_> = ["often", "rare", "bound", "off", "keyword", "app"].iter().map(|id| command(id, "app")).collect();
        commands[2].hotkey = Some("cmd+k".into());
        commands[3].enabled = Some(false);
        commands[4].kind = "snippet".into();
        commands[4].keyword = Some(";k".into());
        let mut document = Document::new(0.);
        for id in ["often", "bound", "off", "keyword", "removed"] {
            used(&mut document, id, "launcher", OFTEN, OFTEN);
        }
        used(&mut document, "rare", "launcher", OFTEN - 1, 0);
        used(&mut document, "rare", "hotkey", 50, 50);
        used(&mut document, "app", "launcher", 30, 30);
        let report = Report::build(&document, &[], &commands[..5], &commands, 0.);
        let names: Vec<_> = report.shortcut_suggestions.iter().map(|row| (row.id.as_str(), row.launches)).collect();
        assert_eq!(names, [("app", 30), ("often", OFTEN)]);
    }
    #[test]
    fn never_used_needs_a_week_of_complete_recording() {
        let mut commands = vec![command("used", "url"), command("never", "url"), command("off", "url")];
        commands[2].enabled = Some(false);
        let mut document = Document::new(0.);
        used(&mut document, "used", "launcher", 1, 0);
        assert!(unused(&document, &commands, 6. * DAY).is_empty());
        assert_eq!(unused(&document, &commands, 7. * DAY), ["never"]);
        document.pauses = vec![crate::analytics::Pause { from: DAY, to: Some(2. * DAY) }];
        assert!(unused(&document, &commands, 90. * DAY).is_empty(), "it may have been used while recording was off");
        document.pauses.clear();
        document.omitted_commands = 1;
        assert!(unused(&document, &commands, 90. * DAY).is_empty());
    }
    #[test]
    fn empty_parts_share_one_line() {
        assert_eq!(nothing_recorded(&[("a", false)]), None);
        assert_eq!(nothing_recorded(&[("a", true), ("b", false)]).unwrap(), "Nothing recorded: a.");
        assert_eq!(nothing_recorded(&[("a", true), ("b", true), ("c", true)]).unwrap(), "Nothing recorded: a, b and c.");
    }
    #[test]
    fn estimates_are_rounded_and_never_look_exact() {
        for (seconds, text) in [
            (0, "Less than a minute"), (60, "About 1 minute"), (9 * 60, "About 9 minutes"), (22 * 60, "About 20 minutes"),
            (54 * 60, "About 55 minutes"), (57 * 60, "About 1 hour"), (100 * 60, "About 1½ hours"), (125 * 60, "About 2 hours"),
            (2500 * 60, "About 42 hours"),
        ] {
            assert_eq!(saved_text(seconds), text);
        }
        assert_eq!((percent(0.), percent(0.001), percent(0.274), percent(1.)), ("0%".into(), "<1%".into(), "27%".into(), "100%".into()));
    }
}
