//! The wall-clock time a write records. Ruycast passes its admission time
//! (UTC, RFC 3339) for the same invocation UUID; that time wins over the
//! process clock, so a retried invocation writes the same bubble. The
//! profile's `activity.timezone` decides the wall clock, as in `bvault`.
use crate::Result;
use bubble_vault_core::Profile;
use bubble_vault_core::date::{Date, DateTime, Time};
use bubble_vault_core::zone::{self, SourceTime};
use std::env;
use std::time::{SystemTime, UNIX_EPOCH};

pub const INVOCATION_ID: &str = "VIGGOBSIDIAN_INVOCATION_ID";
pub const INVOCATION_AT: &str = "VIGGOBSIDIAN_INVOCATION_AT";

/// The time to write for invocation `id`.
pub fn at(id: &str, profile: &Profile) -> Result<DateTime> {
    let bound = env::var(INVOCATION_ID).ok().filter(|value| value == id);
    let source = match (bound, env::var(INVOCATION_AT).ok()) {
        (Some(_), Some(stamp)) if stamp.trim_end().ends_with('Z') => {
            SourceTime::parse(&stamp).map_err(|_| "Ongeldige invocation-tijd")?
        }
        (Some(_), Some(_)) => return Err("Ongeldige invocation-tijd".into()),
        _ => {
            let seconds = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_err(|e| e.to_string())?
                .as_secs() as i64;
            let wall = zone::from_minutes(seconds.div_euclid(60));
            SourceTime::Instant { wall, offset: 0 }
        }
    };
    let local: &dyn Fn(i64) -> Option<DateTime> = &local_at;
    let stamp =
        zone::resolve(source, &profile.zone(), Some(local), None).map_err(|e| e.to_string())?;
    if !stamp.known {
        return Err("Ongeldige invocation-tijd".into());
    }
    Ok(stamp.at)
}

/// `YYYY-MM-DDTHH:MM`, the wall-clock form `bvault --at` takes as is.
pub fn wall(at: DateTime) -> String {
    format!("{}T{}", at.date, at.time)
}

/// The local wall clock at `utc` minutes since the epoch.
fn local_at(utc: i64) -> Option<DateTime> {
    let time: libc::time_t = utc.checked_mul(60)?;
    let mut out = std::mem::MaybeUninit::<libc::tm>::uninit();
    // SAFETY: localtime_r fills `out` completely or returns null.
    let tm = unsafe {
        if libc::localtime_r(&time, out.as_mut_ptr()).is_null() {
            return None;
        }
        out.assume_init()
    };
    let date = Date::new(
        tm.tm_year + 1900,
        u32::try_from(tm.tm_mon + 1).ok()?,
        u32::try_from(tm.tm_mday).ok()?,
    )
    .ok()?;
    let time = Time::new(
        u32::try_from(tm.tm_hour).ok()?,
        u32::try_from(tm.tm_min).ok()?,
    )
    .ok()?;
    Some(DateTime { date, time })
}

pub fn next_day(date: Date) -> Date {
    let midnight = DateTime {
        date,
        time: Time { hour: 0, minute: 0 },
    };
    zone::from_minutes(zone::to_minutes(midnight) + 1_440).date
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn calendar_arithmetic_crosses_years_and_leap_days() {
        let last = Date::parse("2026-12-31").unwrap();
        assert_eq!(next_day(last).to_string(), "2027-01-01");
        let leap = Date::parse("2028-02-28").unwrap();
        assert_eq!(next_day(leap).to_string(), "2028-02-29");
    }

    #[test]
    fn invocation_time_needs_utc_and_follows_the_profile_zone() {
        let _guard = crate::test_env::lock();
        let profile = Profile::from_toml("[activity]\ntimezone = \"+01:00\"\n").unwrap();
        // SAFETY: test_env::lock serializes environment access in tests.
        unsafe {
            env::set_var(INVOCATION_ID, "id-1");
            env::set_var(INVOCATION_AT, "2026-12-02T10:15:30.123Z");
        }
        assert_eq!(wall(at("id-1", &profile).unwrap()), "2026-12-02T11:15");
        unsafe { env::set_var(INVOCATION_AT, "2026-12-02T10:15:30") };
        assert!(at("id-1", &profile).is_err());
        // Another invocation takes the clock instead of the bound time.
        assert!(at("id-2", &profile).is_ok());
        unsafe {
            env::remove_var(INVOCATION_ID);
            env::remove_var(INVOCATION_AT);
        }
    }
}
