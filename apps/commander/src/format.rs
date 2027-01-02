//! Sizes, dates and counts as text (format.ts).
use std::sync::LazyLock;

use jiff::{Timestamp, civil::Date, tz::TimeZone};

static TZ: LazyLock<TimeZone> = LazyLock::new(TimeZone::system);

pub fn format_size(bytes: u64) -> String {
    const UNITS: [&str; 6] = ["B", "KB", "MB", "GB", "TB", "PB"];
    let mut n = bytes as f64;
    let mut unit = 0;
    while n >= 1024. && unit < UNITS.len() - 1 {
        n /= 1024.;
        unit += 1;
    }
    let digits = if unit == 0 || n >= 100. { 0 } else { 1 };
    format!("{n:.digits$} {}", UNITS[unit])
}

/// Local time, fixed width so that the date column lines up.
pub fn format_date(ms: Option<i64>) -> String {
    format_date_in(ms, &TZ)
}

fn format_date_in(ms: Option<i64>, tz: &TimeZone) -> String {
    let Some(time) = ms.and_then(|ms| Timestamp::from_millisecond(ms).ok()) else {
        return String::new();
    };
    let t = tz.to_datetime(time);
    format!("{}-{:02}-{:02} {:02}:{:02}", t.year(), t.month(), t.day(), t.hour(), t.minute())
}

/// The day in local time.
pub fn local_day(ms: i64) -> Option<Date> {
    Some(TZ.to_datetime(Timestamp::from_millisecond(ms).ok()?).date())
}

/// The first moment of a day in local time, in milliseconds.
pub fn day_start(day: Date) -> Option<i64> {
    Some(day.to_zoned(TZ.clone()).ok()?.timestamp().as_millisecond())
}

/// 12345 -> "12,345"
pub fn group(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats() {
        assert_eq!(format_size(0), "0 B");
        assert_eq!(format_size(1536), "1.5 KB");
        assert_eq!(format_size(150 * 1024), "150 KB");
        assert_eq!(group(100000), "100,000");
        assert_eq!(group(12), "12");
        assert_eq!(format_date_in(Some(0), &TimeZone::UTC), "1970-01-01 00:00");
        assert_eq!(format_date(None), "");
    }
}
