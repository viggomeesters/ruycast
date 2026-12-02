//! Day sections for the Search Snippets list: rows arrive sorted by most
//! recent use or change, and each run of rows on the same calendar day gets
//! one non-selectable heading.
use objc2::rc::{autoreleasepool, Retained};
use objc2_foundation::{NSCalendar, NSCalendarUnit, NSDate, NSDateFormatter, NSLocale, NSString};

pub const OTHER: &str = "Other Snippets";

/// For each row, the heading to insert before it (when the day changes).
pub fn headings(stamps: &[Option<f64>], mut day: impl FnMut(f64) -> String) -> Vec<Option<String>> {
    let mut previous: Option<String> = None;
    stamps
        .iter()
        .map(|stamp| {
            let title = stamp.map_or_else(|| OTHER.to_string(), &mut day);
            (previous.as_deref() != Some(title.as_str())).then(|| {
                previous = Some(title.clone());
                title
            })
        })
        .collect()
}

/// Titles rows with the Mac's current calendar, time zone and locale.
pub fn current(stamps: &[Option<f64>], now: f64) -> Vec<Option<String>> {
    autoreleasepool(|_| {
        // Follow time-zone and locale changes made while Ruycast runs.
        objc2_foundation::NSTimeZone::resetSystemTimeZone();
        let calendar = NSCalendar::autoupdatingCurrentCalendar();
        labelled(stamps, now, &calendar, &NSLocale::autoupdatingCurrentLocale())
    })
}

fn labelled(stamps: &[Option<f64>], now: f64, calendar: &NSCalendar, locale: &NSLocale) -> Vec<Option<String>> {
    let date = |t: f64| NSDate::dateWithTimeIntervalSince1970(t);
    let start = |t: f64| calendar.startOfDayForDate(&date(t)).timeIntervalSince1970();
    let year = |t: f64| calendar.component_fromDate(NSCalendarUnit::Year, &date(t));
    let today = start(now);
    let yesterday = calendar
        .dateByAddingUnit_value_toDate_options(
            NSCalendarUnit::Day,
            -1,
            &calendar.startOfDayForDate(&date(now)),
            objc2_foundation::NSCalendarOptions::empty(),
        )
        .map(|d| d.timeIntervalSince1970());
    let formatter: Retained<NSDateFormatter> = NSDateFormatter::new();
    formatter.setCalendar(Some(calendar));
    formatter.setTimeZone(Some(&calendar.timeZone()));
    formatter.setLocale(Some(locale));
    let pattern = |template: &str| {
        NSDateFormatter::dateFormatFromTemplate_options_locale(&NSString::from_str(template), 0, Some(locale))
    };
    let this_year = pattern("EEEEdMMMM");
    let other_year = pattern("EEEEdMMMMy");
    let this = year(now);
    headings(stamps, |stamp| {
        let day = start(stamp);
        if day >= today {
            "Today".into()
        } else if Some(day) == yesterday {
            "Yesterday".into()
        } else {
            match if year(stamp) == this { &this_year } else { &other_year } {
                Some(format) => formatter.setDateFormat(Some(format)),
                None => formatter.setDateStyle(objc2_foundation::NSDateFormatterStyle::FullStyle),
            }
            formatter.stringFromDate(&date(stamp)).to_string()
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use objc2::AnyThread;
    use objc2_foundation::NSTimeZone;

    #[test]
    fn runs_of_the_same_day_share_one_heading_and_unused_rows_come_last() {
        let titles = headings(&[Some(3.), Some(3.5), Some(2.), None, None], |t| format!("d{}", t as i64));
        assert_eq!(
            titles,
            vec![Some("d3".into()), None, Some("d2".into()), Some(OTHER.into()), None]
        );
        assert!(headings(&[], |_| unreachable!()).is_empty());
    }

    #[test]
    fn calendar_days_follow_the_time_zone_and_name_today_and_yesterday() {
        autoreleasepool(|_| {
            let calendar = NSCalendar::initWithCalendarIdentifier(
                NSCalendar::alloc(),
                &NSString::from_str("gregorian"),
            )
            .unwrap();
            calendar.setTimeZone(&NSTimeZone::timeZoneWithName(&NSString::from_str("Europe/Amsterdam")).unwrap());
            let locale = NSLocale::initWithLocaleIdentifier(NSLocale::alloc(), &NSString::from_str("en_US"));
            // 2026-12-02 10:00 CET.
            let now = 1_796_202_000.;
            let stamps = [
                Some(now + 30.),             // small clock skew still counts as today
                Some(now - 10. * 3600. - 60.), // 2026-12-01 23:59 local
                Some(now - 2. * 86400.),     // Monday 30 November
                Some(now - 340. * 86400.),   // previous year
                None,
            ];
            let titles: Vec<_> = labelled(&stamps, now, &calendar, &locale).into_iter().flatten().collect();
            assert_eq!(titles[0], "Today");
            assert_eq!(titles[1], "Yesterday");
            assert_eq!(titles[2], "Monday, November 30");
            assert!(titles[3].contains("2025"), "{}", titles[3]);
            assert_eq!(titles[4], OTHER);
        });
    }
}
