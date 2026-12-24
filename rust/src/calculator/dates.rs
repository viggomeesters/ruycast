//! Date sums in English and Dutch: `today + 45 days`, `dagen tot 1 maart`.
//! A date on its own never answers; people search for those.
use super::{units::label, zones, Answer, Context};
use chrono::{DateTime, Datelike, Days, Months, NaiveDate};

#[derive(Clone, Copy)]
enum Unit {
    Day,
    Week,
    Month,
    Year,
}
fn unit(name: &str) -> Option<Unit> {
    Some(match name {
        "day" | "days" | "dag" | "dagen" => Unit::Day,
        "week" | "weeks" | "weken" => Unit::Week,
        "month" | "months" | "maand" | "maanden" => Unit::Month,
        "year" | "years" | "jaar" | "jaren" => Unit::Year,
        _ => return None,
    })
}
/// Months and years keep the day and end on the last day of a shorter month.
fn shift(date: NaiveDate, count: i32, unit: Unit) -> Option<NaiveDate> {
    let size = count.unsigned_abs();
    match unit {
        Unit::Day | Unit::Week => {
            let days = Days::new(u64::from(size) * if matches!(unit, Unit::Week) { 7 } else { 1 });
            if count < 0 { date.checked_sub_days(days) } else { date.checked_add_days(days) }
        }
        Unit::Month | Unit::Year => {
            let months = Months::new(size.checked_mul(if matches!(unit, Unit::Year) { 12 } else { 1 })?);
            if count < 0 { date.checked_sub_months(months) } else { date.checked_add_months(months) }
        }
    }
    .filter(|date| (1..=9999).contains(&date.year()))
}

fn month(name: &str) -> Option<u32> {
    const MONTHS: [&[&str]; 12] = [
        &["jan", "january", "januari"],
        &["feb", "february", "februari"],
        &["mar", "march", "mrt", "maart"],
        &["apr", "april"],
        &["may", "mei"],
        &["jun", "june", "juni"],
        &["jul", "july", "juli"],
        &["aug", "august", "augustus"],
        &["sep", "sept", "september"],
        &["oct", "october", "okt", "oktober"],
        &["nov", "november"],
        &["dec", "december"],
    ];
    let name = name.trim_end_matches('.');
    MONTHS.iter().position(|names| names.contains(&name)).map(|index| index as u32 + 1)
}
fn weekday(name: &str) -> Option<u32> {
    const DAYS: [[&str; 2]; 7] = [
        ["monday", "maandag"],
        ["tuesday", "dinsdag"],
        ["wednesday", "woensdag"],
        ["thursday", "donderdag"],
        ["friday", "vrijdag"],
        ["saturday", "zaterdag"],
        ["sunday", "zondag"],
    ];
    DAYS.iter().position(|names| names.contains(&name)).map(|index| index as u32)
}
/// Without a year, a date is its next occurrence, or its last one for `since`.
fn date(text: &str, today: NaiveDate, past: bool) -> Option<NaiveDate> {
    let day = |count| shift(today, count, Unit::Day);
    match text {
        "today" | "vandaag" | "now" | "nu" => return Some(today),
        "tomorrow" | "morgen" => return day(1),
        "overmorgen" | "day after tomorrow" => return day(2),
        "yesterday" | "gisteren" => return day(-1),
        _ => {}
    }
    if let Some(weekday) = weekday(text) {
        // Today's own weekday means a week from now, or a week ago.
        let ahead = (weekday + 6 - today.weekday().num_days_from_monday()) % 7 + 1;
        return day(if past { ahead as i32 % 7 - 7 } else { ahead as i32 });
    }
    let parts: Vec<_> = text.split('-').collect();
    if let [a, b, c] = parts[..] {
        if !parts.iter().all(|p| p.bytes().all(|b| b.is_ascii_digit())) {
            return None;
        }
        let (year, day) = if a.len() == 4 { (a, c) } else if c.len() == 4 { (c, a) } else { return None };
        return NaiveDate::from_ymd_opt(year.parse().ok()?, b.parse().ok()?, day.parse().ok()?);
    }
    let words: Vec<_> = text.split(' ').collect();
    let (day, month, year) = match words[..] {
        [a, b] | [a, b, _] if month(a).is_some() => (b, month(a)?, words.get(2)),
        [a, b] | [a, b, _] => (a, month(b)?, words.get(2)),
        _ => return None,
    };
    let day = day.trim_end_matches([',', '.']).parse().ok()?;
    if let Some(year) = year {
        return (year.len() == 4).then(|| NaiveDate::from_ymd_opt(year.parse().ok()?, month, day))?;
    }
    // 29 February may be up to eight years away.
    (0..=8).find_map(|step| {
        let year = today.year() + if past { -step } else { step };
        NaiveDate::from_ymd_opt(year, month, day).filter(|d| if past { *d <= today } else { *d >= today })
    })
}

fn sum(text: &str, today: NaiveDate) -> Option<NaiveDate> {
    let split = [" + ", " - "].iter().filter_map(|mark| text.find(mark)).min()?;
    let mut result = date(text[..split].trim(), today, false)?;
    let words: Vec<_> = text[split..].split_whitespace().collect();
    if words.len() % 3 != 0 {
        return None;
    }
    for step in words.chunks(3) {
        let sign = match step[0] {
            "+" => 1,
            "-" => -1,
            _ => return None,
        };
        result = shift(result, sign * count(step[1])?, unit(step[2])?)?;
    }
    Some(result)
}
fn count(text: &str) -> Option<i32> {
    (text.len() <= 5 && text.bytes().all(|b| b.is_ascii_digit())).then(|| text.parse().ok())?
}
/// `45 days from now`, `3 weken geleden`.
fn relative(text: &str, today: NaiveDate) -> Option<NaiveDate> {
    let mut words = text.splitn(3, ' ');
    let (amount, unit) = (count(words.next()?)?, unit(words.next()?)?);
    let sign = match words.next()? {
        "from now" | "from today" | "vanaf nu" | "vanaf vandaag" => 1,
        "ago" | "geleden" => -1,
        _ => return None,
    };
    shift(today, sign * amount, unit)
}
/// `days until 1 mar`, `weken sinds 1 januari`, `days between 1 mar and 5 apr`.
fn distance(text: &str, today: NaiveDate) -> Option<Answer> {
    let text = ["how many ", "hoeveel "].iter().find_map(|p| text.strip_prefix(p)).unwrap_or(text);
    let (first, rest) = text.split_once(' ')?;
    let weeks = match unit(first)? {
        Unit::Day => false,
        Unit::Week => true,
        _ => return None,
    };
    let (word, rest) = rest.split_once(' ')?;
    let (from, to) = match word {
        "until" | "till" | "to" | "tot" => (today, date(rest, today, false)?),
        "since" | "sinds" => (date(rest, today, true)?, today),
        "between" | "tussen" => {
            let (from, to) = rest.split_once(" and ").or_else(|| rest.split_once(" en "))?;
            let from = date(from, today, false)?;
            (from, date(to, from, false)?)
        }
        _ => return None,
    };
    let days = (to - from).num_days();
    let dutch = ["dag", "dagen", "weken"].contains(&first) || ["tot", "sinds", "tussen"].contains(&word);
    let plural = |count: i64, name: &str| format!("{count} {}", label(name, count.abs() == 1, dutch));
    let text = if weeks && days % 7 == 0 {
        plural(days / 7, "weeks")
    } else if weeks {
        format!("{} {}", plural(days / 7, "weeks"), plural(days % 7, "days"))
    } else {
        plural(days, "days")
    };
    Some(Answer { text, detail: format!("{} → {}", from.format("%-d %b %Y"), to.format("%A %-d %B %Y")) })
}

pub fn answer(text: &str, context: &Context) -> Option<Answer> {
    let text = text.trim_end_matches('?').split_whitespace().collect::<Vec<_>>().join(" ");
    let last = text.rsplit(' ').next()?;
    // Only read the clock for text that can be one of the forms.
    if !(unit(last).is_some() || matches!(last, "now" | "today" | "nu" | "vandaag" | "ago" | "geleden")
        || ["until ", "till ", "to ", "tot ", "since ", "sinds ", "between ", "tussen "].iter().any(|w| text.contains(w)))
    {
        return None;
    }
    let now = context.now + i64::from(zones::local(context)?.offset(context.now));
    let today = DateTime::from_timestamp(now, 0)?.date_naive();
    if let Some(date) = sum(&text, today).or_else(|| relative(&text, today)) {
        return Some(Answer {
            text: date.format("%Y-%m-%d").to_string(),
            detail: date.format("%A %-d %B %Y").to_string(),
        });
    }
    distance(&text, today)
}
