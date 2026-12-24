//! Times between zones, read from the system time zone database (TZif, RFC
//! 8536). The database is part of macOS, so nothing is bundled or fetched.
use super::{conversions, Answer, Context};
use chrono::{DateTime, Datelike, NaiveDate};
use std::path::Path;

/// One zone's offsets: the listed transitions, then the rule for later years.
pub struct Zone {
    transitions: Vec<(i64, i32)>,
    first: i32,
    rule: Option<Rule>,
}
impl Zone {
    pub fn load(path: &Path) -> Option<Self> {
        use std::io::Read;
        let mut bytes = vec![];
        std::fs::File::open(path).ok()?.take(1 << 20).read_to_end(&mut bytes).ok()?;
        Self::parse(&bytes)
    }
    pub fn utc() -> Self {
        Self { transitions: vec![], first: 0, rule: None }
    }
    fn parse(bytes: &[u8]) -> Option<Self> {
        let header = |at: usize| -> Option<[usize; 6]> {
            let header = bytes.get(at..at + 44)?;
            (&header[..4] == b"TZif").then_some(())?;
            let mut counts = [0; 6];
            for (index, count) in counts.iter_mut().enumerate() {
                let at = 20 + index * 4;
                *count = u32::from_be_bytes(header[at..at + 4].try_into().ok()?) as usize;
            }
            Some(counts)
        };
        // Version 1 holds 32-bit times; the 64-bit copy follows it.
        let [utc, standard, leaps, times, types, names] = header(0)?;
        let (mut at, wide) = if bytes[4] >= b'2' {
            (44 + times * 5 + types * 6 + names + leaps * 8 + standard + utc, true)
        } else {
            (0, false)
        };
        let [utc, standard, leaps, times, types, names] = header(at)?;
        at += 44;
        let size = if wide { 8 } else { 4 };
        let time = |index: usize| -> Option<i64> {
            let raw = bytes.get(at + index * size..at + (index + 1) * size)?;
            Some(if wide {
                i64::from_be_bytes(raw.try_into().ok()?)
            } else {
                i32::from_be_bytes(raw.try_into().ok()?).into()
            })
        };
        let kinds = at + times * size;
        let offset = |kind: usize| -> Option<i32> {
            let at = kinds + times + kind * 6;
            (kind < types).then_some(())?;
            Some(i32::from_be_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
        };
        let transitions = (0..times)
            .map(|index| Some((time(index)?, offset((*bytes.get(kinds + index)?).into())?)))
            .collect::<Option<Vec<_>>>()?;
        let end = kinds + times + types * 6 + names + leaps * (size + 4) + standard + utc;
        let footer = wide
            .then(|| std::str::from_utf8(bytes.get(end..)?).ok()?.trim_matches('\n').to_owned().into())
            .flatten();
        Some(Self { transitions, first: offset(0)?, rule: footer.and_then(|f: String| Rule::parse(&f)) })
    }
    /// Seconds east of UTC at a UTC time.
    pub fn offset(&self, utc: i64) -> i32 {
        let after = self.transitions.partition_point(|(at, _)| *at <= utc);
        if after == self.transitions.len() {
            if let Some(rule) = &self.rule {
                return rule.offset(utc);
            }
        }
        after.checked_sub(1).map_or(self.first, |index| self.transitions[index].1)
    }
    /// The UTC time of a wall clock reading; a skipped hour moves forward.
    fn utc_of(&self, wall: i64) -> i64 {
        let before = wall - i64::from(self.offset(wall - 86_400));
        let after = wall - i64::from(self.offset(wall + 86_400));
        if before + i64::from(self.offset(before)) == wall { before } else if after + i64::from(self.offset(after)) == wall { after } else { before }
    }
}

/// The POSIX TZ string after the last transition: `CET-1CEST,M3.5.0,M10.5.0/3`.
struct Rule {
    standard: i32,
    summer: Option<(i32, Change, Change)>,
}
struct Change {
    day: Day,
    time: i32,
}
enum Day {
    /// Month, week (5 is the last) and weekday.
    Month(u32, u32, u32),
    /// 1–365, never counting 29 February.
    Julian(u32),
    /// 0–365.
    Ordinal(u32),
}
impl Rule {
    fn parse(text: &str) -> Option<Self> {
        let mut parts = text.split(',');
        let mut names = parts.next()?;
        zone_name(&mut names)?;
        let standard = -clock(&mut names)?;
        if names.is_empty() {
            return Some(Self { standard, summer: None });
        }
        zone_name(&mut names)?;
        let summer = if names.is_empty() { standard + 3600 } else { -clock(&mut names)? };
        Some(Self { standard, summer: Some((summer, Change::parse(parts.next()?)?, Change::parse(parts.next()?)?)) })
    }
    fn offset(&self, utc: i64) -> i32 {
        let Some((summer, start, end)) = &self.summer else { return self.standard };
        let Some(year) = DateTime::from_timestamp(utc + i64::from(self.standard), 0).map(|d| d.year()) else {
            return self.standard;
        };
        let (Some(start), Some(end)) = (start.wall(year), end.wall(year)) else { return self.standard };
        let (start, end) = (start - i64::from(self.standard), end - i64::from(*summer));
        let active = if start < end { (start..end).contains(&utc) } else { !(end..start).contains(&utc) };
        if active { *summer } else { self.standard }
    }
}
impl Change {
    fn parse(text: &str) -> Option<Self> {
        let (day, mut time) = text.split_once('/').unwrap_or((text, "2"));
        let day = if let Some(rule) = day.strip_prefix('M') {
            let mut parts = rule.split('.').map(str::parse);
            Day::Month(parts.next()?.ok()?, parts.next()?.ok()?, parts.next()?.ok()?)
        } else if let Some(day) = day.strip_prefix('J') {
            Day::Julian(day.parse().ok()?)
        } else {
            Day::Ordinal(day.parse().ok()?)
        };
        Some(Self { day, time: clock(&mut time)? })
    }
    fn wall(&self, year: i32) -> Option<i64> {
        let first = NaiveDate::from_ymd_opt(year, 1, 1)?;
        let day = match self.day {
            Day::Month(month, week, weekday) => {
                let first = NaiveDate::from_ymd_opt(year, month, 1)?;
                let skip = (weekday + 7 - first.weekday().num_days_from_sunday()) % 7;
                let day = 1 + skip + 7 * week.checked_sub(1)?;
                NaiveDate::from_ymd_opt(year, month, day)
                    .or_else(|| NaiveDate::from_ymd_opt(year, month, day - 7))?
            }
            Day::Julian(day) => NaiveDate::from_yo_opt(year, day + u32::from(first.leap_year() && day > 59))?,
            Day::Ordinal(day) => NaiveDate::from_yo_opt(year, day + 1)?,
        };
        Some(day.and_hms_opt(0, 0, 0)?.and_utc().timestamp() + i64::from(self.time))
    }
}
fn zone_name(text: &mut &str) -> Option<()> {
    let length = if text.starts_with('<') {
        text.find('>')? + 1
    } else {
        text.find(|c: char| !c.is_ascii_alphabetic()).unwrap_or(text.len())
    };
    *text = &text[length..];
    (length > 0).then_some(())
}
/// `[+-]hh[:mm[:ss]]` in seconds.
fn clock(text: &mut &str) -> Option<i32> {
    let length = text.find(|c: char| !(c.is_ascii_digit() || matches!(c, ':' | '+' | '-'))).unwrap_or(text.len());
    let (value, rest) = text.split_at(length);
    *text = rest;
    let sign = if value.starts_with('-') { -1 } else { 1 };
    let mut total = 0;
    for (index, part) in value.trim_start_matches(['+', '-']).split(':').enumerate() {
        total += part.parse::<i32>().ok()? * [3600, 60, 1].get(index)?;
    }
    Some(sign * total)
}

/// Places the database does not name, in English and Dutch.
#[rustfmt::skip]
const PLACES: &[(&str, &[&str])] = &[
    ("America/New_York", &["nyc", "est", "edt", "boston", "washington", "miami", "atlanta", "philadelphia"]),
    ("America/Chicago", &["dallas", "houston", "austin", "new orleans"]),
    ("America/Los_Angeles", &["la", "pst", "pdt", "san francisco", "seattle", "las vegas", "san diego", "california", "californië"]),
    ("America/Toronto", &["montreal", "ottawa"]),
    ("America/Sao_Paulo", &["rio de janeiro"]),
    ("Europe/Amsterdam", &["netherlands", "the netherlands", "nederland", "rotterdam", "utrecht", "den haag", "the hague", "eindhoven", "cet", "cest"]),
    ("Europe/Brussels", &["brussel", "belgium", "belgië", "antwerp", "antwerpen", "gent"]),
    ("Europe/Paris", &["parijs", "france", "frankrijk", "lyon", "nice"]),
    ("Europe/Berlin", &["berlijn", "germany", "duitsland", "munich", "münchen", "hamburg", "frankfurt", "cologne", "keulen"]),
    ("Europe/London", &["londen", "uk", "england", "engeland", "bst", "manchester", "edinburgh"]),
    ("Europe/Madrid", &["spain", "spanje", "barcelona", "valencia"]),
    ("Europe/Rome", &["italy", "italië", "milan", "milaan"]),
    ("Europe/Vienna", &["wenen"]),
    ("Europe/Zurich", &["zürich", "geneva", "genève"]),
    ("Europe/Lisbon", &["lissabon", "portugal", "porto"]),
    ("Europe/Copenhagen", &["kopenhagen"]),
    ("Europe/Prague", &["praag"]),
    ("Europe/Athens", &["athene"]),
    ("Europe/Moscow", &["moskou"]),
    ("Asia/Tokyo", &["japan", "osaka", "kyoto", "jst"]),
    ("Asia/Shanghai", &["china", "beijing", "peking", "shenzhen"]),
    ("Asia/Kolkata", &["india", "mumbai", "delhi", "new delhi", "bangalore", "bengaluru"]),
    ("Asia/Seoul", &["south korea", "zuid-korea"]),
    ("Asia/Dubai", &["abu dhabi"]),
    ("Asia/Jakarta", &["indonesia", "indonesië"]),
    ("Asia/Ho_Chi_Minh", &["hanoi", "vietnam"]),
    ("Australia/Sydney", &["canberra", "aest", "aedt"]),
    ("Africa/Johannesburg", &["cape town", "kaapstad"]),
];

const ORDINARY_WORDS: &[&str] = &["easter", "christmas", "midway", "wake", "reunion", "troll", "casey", "davis", "palmer", "marengo", "knox"];

/// A city, or its zone (`europe/amsterdam`), with the name to show.
fn place(name: &str, context: &Context) -> Option<(String, Zone)> {
    if matches!(name, "utc" | "gmt") {
        return Some((name.to_uppercase(), Zone::utc()));
    }
    let alias = PLACES.iter().find(|(_, names)| names.contains(&name)).map(|(zone, _)| (*zone).to_owned());
    let known = alias.is_some();
    let zone = alias.or_else(|| {
        let table = std::fs::read_to_string(context.zoneinfo.join("zone.tab")).ok()?;
        let key = name.replace(' ', "_");
        table
            .lines()
            .filter(|line| !line.starts_with('#'))
            .filter_map(|line| line.split('\t').nth(2))
            .find(|zone| {
                let zone = zone.to_lowercase();
                // `time in center` and `time in christmas` ask for something else.
                if zone.contains("north_dakota") || ORDINARY_WORDS.contains(&name) {
                    return zone == key;
                }
                zone == key || zone.rsplit('/').next() == Some(&key)
            })
            .map(str::to_owned)
    })?;
    let label = if known && name.len() <= 4 {
        name.to_uppercase()
    } else if known {
        capitalized(name)
    } else {
        zone.rsplit('/').next()?.replace('_', " ")
    };
    Some((label, Zone::load(&context.zoneinfo.join(zone))?))
}
fn capitalized(text: &str) -> String {
    text.split(' ')
        .map(|word| {
            let mut chars = word.chars();
            chars.next().map_or(String::new(), |c| c.to_uppercase().chain(chars).collect())
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// `15:00`, `3pm` or `3:30 pm` as seconds of the day. A bare number is not a time.
fn time_of_day(text: &str) -> Option<i64> {
    let (body, half) = if let Some(body) = text.strip_suffix("am") {
        (body.trim_end(), Some(0))
    } else if let Some(body) = text.strip_suffix("pm") {
        (body.trim_end(), Some(12))
    } else {
        (text.strip_suffix(" uur").unwrap_or(text), None)
    };
    let (hour, minute) = match body.split_once(':') {
        Some((hour, minute)) if minute.len() == 2 => (hour, minute),
        None if half.is_some() => (body, "0"),
        _ => return None,
    };
    if hour.len() > 2 || !(hour.to_owned() + minute).bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let (hour, minute) = (hour.parse::<i64>().ok()?, minute.parse::<i64>().ok()?);
    let hour = match half {
        Some(half) if (1..=12).contains(&hour) => hour % 12 + half,
        None if hour < 24 => hour,
        _ => return None,
    };
    (minute < 60).then_some(hour * 3600 + minute * 60)
}

pub fn answer(text: &str, context: &Context) -> Option<Answer> {
    let text = text.trim_end_matches('?').trim_end();
    let dutch = text.contains(" naar ") || text.starts_with("tijd ") || text.starts_with("hoe laat ");
    for prefix in ["time in ", "current time in ", "what time is it in ", "tijd in ", "hoe laat is het in "] {
        if let Some(name) = text.strip_prefix(prefix) {
            let (label, zone) = place(name.trim(), context)?;
            return clock_answer(context.now, &label, &zone, context, dutch);
        }
    }
    conversions(text).find_map(|(left, right)| {
        // Read the time first: it is cheap and rules out almost every query.
        let words: Vec<_> = left.split(' ').collect();
        let (seconds, source) = (1..=words.len().min(3))
            .rev()
            .find_map(|count| Some((time_of_day(&words[..count].join(" "))?, words[count..].join(" "))))?;
        let (label, target) = place(right, context)?;
        let source = if source.is_empty() { local(context)? } else { place(&source, context)?.1 };
        let today = (context.now + i64::from(source.offset(context.now))).div_euclid(86_400);
        clock_answer(source.utc_of(today * 86_400 + seconds), &label, &target, context, dutch)
    })
}
pub fn local(context: &Context) -> Option<Zone> {
    Zone::load(&context.localtime)
}
fn clock_answer(utc: i64, label: &str, zone: &Zone, context: &Context, dutch: bool) -> Option<Answer> {
    let offset = i64::from(zone.offset(utc));
    let wall = DateTime::from_timestamp(utc + offset, 0)?;
    let here = context.now + i64::from(local(context)?.offset(context.now));
    // The day matters as much as the time, so it is part of the result.
    let days = (utc + offset).div_euclid(86_400) - here.div_euclid(86_400);
    let shift = match days {
        0 => String::new(),
        _ => format!(" ({days:+} {})", super::units::label("days", days.abs() == 1, dutch)),
    };
    let (hours, minutes) = (offset.abs() / 3600, offset.abs() / 60 % 60);
    let sign = if offset < 0 { '−' } else { '+' };
    let minutes = if minutes == 0 { String::new() } else { format!(":{minutes:02}") };
    Some(Answer {
        text: format!("{}{shift}", wall.format("%H:%M")),
        detail: format!("{label} · {} · UTC{sign}{hours}{minutes}", wall.format("%A %-d %B")),
    })
}
