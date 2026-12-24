use super::*;

/// Wednesday 23 December 2026, 12:00 UTC, in Amsterdam.
fn context(decimal: char) -> Context {
    let zoneinfo = PathBuf::from("/usr/share/zoneinfo");
    Context { now: 1_798_027_200, decimal, localtime: zoneinfo.join("Europe/Amsterdam"), zoneinfo }
}
fn text(query: &str) -> Option<String> {
    answer(query, &context('.')).map(|a| a.text)
}
#[track_caller]
fn check(cases: &[(&str, &str)]) {
    for (query, expected) in cases {
        assert_eq!(text(query).as_deref(), Some(*expected), "{query}");
    }
}

#[test]
fn arithmetic_follows_precedence_and_percentages() {
    check(&[
        ("2+2", "4"),
        ("2 + 3 * 4", "14"),
        ("(2 + 3) * 4", "20"),
        ("2^3^2", "512"),
        ("-2^2 + 0", "-4"),
        ("2 ** 10", "1024"),
        ("10 / 4", "2.5"),
        ("0.1 + 0.2", "0.3"),
        ("1/3*3", "1"),
        ("12 x 4", "48"),
        ("6 × 7", "42"),
        ("84 ÷ 2", "42"),
        ("10 mod 3", "1"),
        ("20% of 80", "16"),
        ("20% van 80", "16"),
        ("100 + 19%", "119"),
        ("100 - 10%", "90"),
        ("80 * 10%", "8"),
        ("sqrt(16)", "4"),
        ("√2", "1.4142135623731"),
        ("sin(30°)", "0.5"),
        ("max(1, 5, 3)", "5"),
        ("max(1,5; 0,5)", "1,5"),
        ("round(3.14159, 2)", "3.14"),
        ("2 * pi", "6.28318530717959"),
        ("0xff + 1", "256"),
        ("1200 - 350", "850"),
        ("100/4*2", "50"),
        // Whole numbers stay exact beyond what a float can hold.
        ("3^40", "12157665459056928801"),
        ("99999999999999999 + 1", "100000000000000000"),
    ]);
}

#[test]
fn separators_are_read_by_the_documented_rule() {
    for (query, decimal, expected) in [
        ("1,234.5 * 2", '.', "2469"),
        ("1.234,5 * 2", '.', "2469"),
        ("1.234,5 * 3", '.', "3703,5"),
        ("1.234.567 + 1", '.', "1234568"),
        ("3,5 + 1", '.', "4,5"),
        // Ambiguous on its own: the region decides.
        ("1.234 * 2", '.', "2.468"),
        ("1.234 * 2", ',', "2468"),
        ("1,234 * 2", '.', "2468"),
        ("1,234 * 2", ',', "2,468"),
        // The other number settles it, whatever the region.
        ("1.234 + 0,5", '.', "1234,5"),
        ("1,234 + 0.5", ',', "1234.5"),
        ("0.125 * 2", ',', "0.25"),
        ("10 / 4", ',', "2,5"),
    ] {
        assert_eq!(answer(query, &context(decimal)).map(|a| a.text).as_deref(), Some(expected), "{query} {decimal}");
    }
    // The reading shows how an ambiguous number was taken.
    assert_eq!(answer("1.234 * 2", &context(',')).unwrap().detail, "1234 × 2");
    for query in ["1.5 + 2,5", "1,23,456 + 1", "12.34.56 + 1", "1234,567.8 + 1", "1, + 2"] {
        assert_eq!(text(query), None, "{query}");
    }
}

#[test]
fn ordinary_searches_never_get_an_answer() {
    for query in [
        "", " ", "safari", "a", "notes", "x", "e", "pi", "sin", "max", "log", "today", "tomorrow", "march 1",
        "1 mar", "in", "time", "time in", "time zone", "time machine", "time in meeting", "days", "days until",
        "days until launch", "day one", "week", "to do", "deg",
        // Names and versions.
        "1password", "7zip", "7-zip", "windows 11", "iphone 15 pro", "time in center", "time in christmas", "3d", "c++", "c#", "f1", "4k", "mp3", "h264",
        "1.2.3", "v2.0", "3.11", "10.15.7", "2.0.1-beta", "0.9.0", "macos 26.1", "utf-8", "sha-256", "iso 8601",
        "covid-19", "gpt-4", "9-to-5", "24/7", "9/11", "50/50 club", "16/9", "1080p", "1920x1080", "4x4", "x2",
        "m1", "b2", "a4", "365", "2026", "42", "100%", "50% off", "20%", "5 stars", "7 days to die",
        // Dates, times, ranges.
        "2026-12-23", "23-12-2026", "23/12/2026", "12/23", "23/12", "23-12", "2026-12", "12/2026", "23.12.2026",
        "15:00", "9:30", "2020-2021", "10-20", "3pm", "1 january 2027", "q4 2026",
        // Phone numbers, addresses, codes.
        "0612345678", "06-12345678", "06 12345678", "020-1234567", "+31612345678", "+31 6 12345678",
        "+31-6-12345678", "555-1234", "555-123-4567", "(555) 123-4567", "1-800-555-1234", "0800-1234", "112",
        "192.168.1.1", "192.168.100.200/24", "10.0.0.1:8080", "1012 ab", "4111 1111 1111 1111", "978-3-16-148410-0",
        "0xdeadbeef", "007", "3 idiots", "ticket 1234-5678",
        "2023/2024", "2024/25", "9.30-17.00", "23.12-26.12", "1.0-2", "3.11-4", "747-400", "90210-1234",
        "192.168.100/24", "15 / 12 / 2026", "2026 - 12 - 15", "50/50", "31/12", "12/2026", "1200-350", "10-20 km in miles", "9-17 h in min",
        "100 mb in KB", "5 Mib in MB",
        // Unfinished or impossible sums and conversions.
        "5 *", "(2 + 3", "1 / 0", "sqrt(-1)", "5 km", "10 km in kg", "5 in", "2 in 1", "10 to dec", "1 to 1",
        "10 eur to usd", "$5 in eur", "10 km in km", "-500 c to f", "15:00 in meeting", "25:00 in tokyo", "a in b",
    ] {
        for decimal in ['.', ','] {
            assert_eq!(answer(query, &context(decimal)), None, "{query}");
        }
    }
}

#[test]
fn an_equals_sign_says_a_compact_form_is_a_sum() {
    check(&[("100/4", "25"), ("360/12", "30"), ("1/2=", "0.5"), ("=24/7", "3.42857142857143"), ("9-5=", "4"), ("1 / 2", "0.5"), ("23 - 12", "11")]);
    assert_eq!(text("5="), None);
}

#[test]
fn units_and_bases_convert_to_an_explicit_target() {
    check(&[
        ("10 km in miles", "6.21371192237334 mi"),
        ("10km to mi", "6.21371192237334 mi"),
        ("12 in in cm", "30.48 cm"),
        ("3,5 kg naar lb", "7,71617917647072 lb"),
        ("100 c to f", "212 °F"),
        ("-40 f in c", "-40 °C"),
        ("0 °C in kelvin", "273.15 K"),
        ("2 ha in m2", "20000 m²"),
        ("1 gallon in l", "3.785411784 l"),
        ("100 km/h in m/s", "27.7777777777778 m/s"),
        ("1 GiB in MB", "1073.741824 MB"),
        ("90 min in hours", "1.5 h"),
        ("1 kwh to kj", "3600 kJ"),
        ("2 bar in psi", "29.0075475460434 psi"),
        ("2 * 5 km in m", "10000 m"),
        ("255 in hex", "0xFF"),
        ("10 to binary", "0b1010"),
        ("0xff in decimal", "255"),
    ]);
}

#[test]
fn dates_shift_with_month_ends_in_english_and_dutch() {
    check(&[
        ("today + 45 days", "2027-02-06"),
        ("vandaag + 2 weken", "2027-01-06"),
        ("31 jan 2027 + 1 month", "2027-02-28"),
        ("29 feb 2028 + 1 year", "2029-02-28"),
        ("2026-12-23 - 1 week + 1 day", "2026-12-17"),
        ("friday + 1 week", "2027-01-01"),
        ("3 weeks from now", "2027-01-13"),
        ("2 weken geleden", "2026-12-09"),
        ("days until 1 mar", "68 days"),
        ("dagen tot 1 maart", "68 dagen"),
        ("dagen tot morgen", "1 dag"),
        ("weken tot 7 januari", "2 weken 1 dag"),
        ("how many days until march 1 2027?", "68 days"),
        ("weeks until 6 january", "2 weeks"),
        ("days since 1 december", "22 days"),
        ("days between 1 mar and 5 apr", "35 days"),
        ("days until tomorrow", "1 day"),
    ]);
    assert_eq!(answer("today + 45 days", &context('.')).unwrap().detail, "Saturday 6 February 2027");
}

#[test]
fn times_convert_between_zones_with_the_day_and_summer_time() {
    check(&[
        ("time in Tokyo", "21:00"),
        ("tijd in new york", "07:00"),
        ("15:00 in Tokyo", "23:00"),
        ("18:00 in tokyo", "02:00 (+1 day)"),
        ("3pm in new york", "09:00"),
        ("9:30 pst to cet", "18:30"),
        ("08:00 sydney in amsterdam", "22:00 (-1 day)"),
        ("12:00 utc in delhi", "17:30"),
        ("time in san francisco", "04:00"),
    ]);
    assert!(answer("time in Tokyo", &context('.')).unwrap().detail.contains("UTC+9"));
}

#[test]
fn zone_offsets_follow_the_database_and_its_rule_for_later_years() {
    let zone = |name: &str| zones::Zone::load(&Path::new("/usr/share/zoneinfo").join(name)).unwrap();
    let at = |year, month, day, hour| {
        chrono::NaiveDate::from_ymd_opt(year, month, day).unwrap().and_hms_opt(hour, 0, 0).unwrap().and_utc().timestamp()
    };
    let amsterdam = zone("Europe/Amsterdam");
    for (time, hours) in [
        (at(2026, 7, 1, 12), 2),
        (at(2026, 12, 1, 12), 1),
        // Summer time starts at 01:00 UTC on the last Sunday of March.
        (at(2060, 3, 28, 0), 1),
        (at(2060, 3, 28, 1), 2),
        (at(2060, 10, 31, 0), 2),
        (at(2060, 10, 31, 1), 1),
    ] {
        assert_eq!(amsterdam.offset(time), hours * 3600, "{time}");
    }
    // The southern summer spans the new year.
    let sydney = zone("Australia/Sydney");
    assert_eq!((sydney.offset(at(2060, 1, 1, 0)), sydney.offset(at(2060, 7, 1, 0))), (39_600, 36_000));
    assert!(zones::Zone::load(Path::new("/etc/hosts")).is_none());
}

#[test]
fn decimals_stay_exact_and_functions_carry_no_noise() {
    check(&[
        ("0.1 + 0.2 - 0.3", "0"),
        ("1,1 * 1,1 - 1,21", "0"),
        ("1 mod 0.1", "0"),
        ("-7 mod 3", "2"),
        ("cos(90°)", "0"),
        ("1 - 2 * sin(30°)", "0"),
        ("tan(45°)", "1"),
        ("sin(pi)", "0"),
        ("sqrt(0.25)", "0.5"),
        ("sqrt(2)^2 - 2", "0"),
        ("log(1000)", "3"),
        ("27^(1/3)", "3"),
        ("floor(0.29 * 100)", "29"),
        ("ceil(-1.5)", "-1"),
        ("round(1.005, 2)", "1.01"),
        ("round(-2.5)", "-3"),
        ("1 / 3 + 1 / 3 + 1 / 3", "1"),
        ("2^-2", "0.25"),
        ("1 / 3", "0.333333333333333"),
        ("1234567890.123456789 * 1", "1234567890.123456789"),
        ("0.0000001 * 1", "0.0000001"),
        ("5 tib in bytes", "5497558138880 bytes"),
        ("123456789 mm in cm", "12345678.9 cm"),
        ("0.1 c to f", "32.18 °F"),
    ]);
    assert_eq!(text("tan(90°)"), None);
}

#[test]
fn data_units_follow_the_typed_case() {
    check(&[
        ("100 Mb in KB", "12500 kB"),
        ("100 Mb in MB", "12.5 MB"),
        ("100 mb in gb", "0.1 GB"),
        ("1 Gb in Mbit", "1000 Mbit"),
        ("100 Mbit in MB", "12.5 MB"),
        ("10 KM in Miles", "6.21371192237334 mi"),
    ]);
}

#[test]
fn readings_and_units_are_worded_properly() {
    let detail = |query: &str| answer(query, &context('.')).unwrap().detail;
    assert_eq!(detail("sqrt 16"), "√16");
    assert_eq!(detail("sqrt(16) + 1"), "sqrt(16) + 1");
    assert_eq!(detail("10 mod -3"), "10 mod −3");
    assert_eq!(detail("1.10 * 2"), "1.10 × 2");
    assert_eq!(detail("24 h to days"), "24 h");
    check(&[("24 h to days", "1 day"), ("7 dagen naar weken", "1 week"), ("2 weken naar dagen", "14 dagen"), ("1 day in hours", "24 h"), ("4 cups in pints", "2 pints")]);
}

#[test]
fn odd_input_never_panics() {
    check(&[("(-2)^127 / 1", "-170141183460469231731687303715884105728")]);
    assert!(text("(-2)^127 / -1").is_some());
    let parts = [
        "(-2)^127", "-1", "0", "170141183460469231731687303715884105727", "99999999999999999999999999999999999999999999", "0.000000000000000000000000000000000000001",
        "1e5", "+", "-", "*", "/", "^", "%", "mod", "(", ")", "round(", "floor(", "abs(", "sqrt", "max(", ",", ";", "°", "of", "=", " in ", " to ", "hex",
        "km", "Mb", "days", "until", "1 mar", "today", "15:00", "tokyo", "99:99", "é", "İ", "🙂", "٣", "x", "\u{0}", " ", "99999", "weeks", "29 feb", "9999-12-31", "+ 99999 years",
    ];
    // A small fixed generator: the same odd sentences on every run.
    let mut seed = 0x2545_f491_4f6c_dd1d_u64;
    let mut next = || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed as usize
    };
    for _ in 0..40_000 {
        let count = 1 + next() % 7;
        let query: String = (0..count).map(|_| parts[next() % parts.len()]).collect::<Vec<_>>().join(["", " "][next() % 2]);
        let _ = answer(&query, &context(['.', ','][next() % 2]));
    }
}
