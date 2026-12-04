use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::payload::MessageTimestamp;
use software_core::model::ShortTimestamp;

/// Converts a [`SystemTime`] into a UTC [`MessageTimestamp`].
pub(super) fn from_system_time(at: SystemTime) -> MessageTimestamp {
    // Clamp timestamps before 1970-01-01 to the Unix epoch rather than panicking.
    let dur = at.duration_since(UNIX_EPOCH).unwrap_or(Duration::ZERO);
    let total_secs = dur.as_secs();
    // 86,400 seconds per UTC day (POSIX/Unix time ignores leap seconds).
    let days = i64::try_from(total_secs / 86_400).unwrap_or(0);
    let secs_of_day = total_secs % 86_400;

    let (year, month, day) = civil_from_days(days);
    // Use fallible `try_from` instead of `as` casts to avoid silent truncation.
    let hour = u8::try_from(secs_of_day / 3_600).unwrap_or(0);
    let minute = u8::try_from((secs_of_day % 3_600) / 60).unwrap_or(0);
    let second = u8::try_from(secs_of_day % 60).unwrap_or(0);
    // Backend-originated messages use millisecond subsecond ticks (0–999) as the RTC counter.
    let counter = u16::try_from(dur.subsec_millis()).unwrap_or(0);

    MessageTimestamp {
        counter,
        second,
        minute,
        hour,
        day,
        month,
        year,
    }
}

/// Combines the reception calendar date from `received_at` with the board's
/// [`ShortTimestamp`] time of day and raw subsecond byte.
pub(super) fn from_short(received_at: SystemTime, short: ShortTimestamp) -> MessageTimestamp {
    let date = from_system_time(received_at);
    MessageTimestamp {
        counter: u16::from(short.subsecond),
        second: short.second,
        minute: short.minute,
        hour: short.hour,
        day: date.day,
        month: date.month,
        year: date.year,
    }
}

/// Converts days since 1970-01-01 (UTC) to `(year, month, day)` using
/// Howard Hinnant's civil calendar algorithm.
fn civil_from_days(days_since_epoch: i64) -> (u16, u8, u8) {
    // Shift epoch from 1970-01-01 to 0000-03-01 so leap day (Feb 29) falls at
    // the very end of the year, simplifying leap-year arithmetic.
    let z = days_since_epoch + 719_468;
    // Split into 400-year Gregorian eras (exactly 146,097 days each).
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = u64::try_from(z - era * 146_097).unwrap_or(0); // day of era [0, 146096]
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365; // year of era [0, 399]
    let y = i64::try_from(yoe).unwrap_or(0) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100); // day of year from Mar 1 [0, 365]
    let mp = (5 * doy + 2) / 153; // shifted month index [0, 11] (Mar = 0 .. Feb = 11)
    let d = doy - (153 * mp + 2) / 5 + 1; // day of month [1, 31]
    let m = if mp < 10 { mp + 3 } else { mp - 9 }; // calendar month [1, 12]
    // Months Jan and Feb belong to the following calendar year relative to the Mar 1 base.
    let year = y + i64::from(m <= 2);

    (
        u16::try_from(year).unwrap_or(0),
        u8::try_from(m).unwrap_or(1),
        u8::try_from(d).unwrap_or(1),
    )
}
