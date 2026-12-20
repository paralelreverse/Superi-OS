//! Plain-language formatting of sizes, times and durations.

use chrono::{DateTime, NaiveDateTime, TimeZone, Utc};
use std::fmt::Display;

/// Decimal sizes, as drive makers and the mockup use them: `920 GB`, `1.2 TB`.
pub fn human_bytes(bytes: u64) -> String {
    const UNITS: [(&str, f64); 4] = [("TB", 1e12), ("GB", 1e9), ("MB", 1e6), ("kB", 1e3)];
    let b = bytes as f64;
    for (unit, size) in UNITS {
        if b >= size {
            let v = b / size;
            return if v >= 100.0 {
                format!("{v:.0} {unit}")
            } else {
                format!("{v:.1} {unit}")
            };
        }
    }
    format!("{bytes} B")
}

const DISPLAY_FORMAT: &str = "%b %-d, %Y · %H:%M";

/// A Unix time in `tz`, e.g. `Dec 14, 2026 · 10:00`.
pub fn unix_to_display<Tz: TimeZone>(secs: i64, tz: &Tz) -> String
where
    Tz::Offset: Display,
{
    match Utc.timestamp_opt(secs, 0).single() {
        Some(t) => t.with_timezone(tz).format(DISPLAY_FORMAT).to_string(),
        None => "unknown time".to_string(),
    }
}

/// A Unix time as an RFC 3339 UTC string (rpm-ostree gives seconds, bootc gives RFC 3339).
pub fn unix_to_rfc3339(secs: i64) -> Option<String> {
    Utc.timestamp_opt(secs, 0)
        .single()
        .map(|t| t.to_rfc3339_opts(chrono::SecondsFormat::Secs, true))
}

/// Borg's local, zone-less times (`2026-12-14T10:00:03.000000`) or RFC 3339 times
/// (converted into `tz`), shown as `Dec 14, 2026 · 10:00`. Unknown formats are returned as is.
pub fn timestamp_to_display<Tz: TimeZone>(raw: &str, tz: &Tz) -> String
where
    Tz::Offset: Display,
{
    if let Ok(t) = DateTime::parse_from_rfc3339(raw) {
        return t.with_timezone(tz).format(DISPLAY_FORMAT).to_string();
    }
    for fmt in ["%Y-%m-%dT%H:%M:%S%.f", "%Y-%m-%dT%H:%M:%S", "%Y-%m-%d %H:%M:%S"] {
        if let Ok(t) = NaiveDateTime::parse_from_str(raw, fmt) {
            return t.format(DISPLAY_FORMAT).to_string();
        }
    }
    raw.to_string()
}

/// Just the day, e.g. `Dec 14`, for buttons like "Roll Back to Dec 14".
pub fn timestamp_to_day<Tz: TimeZone>(raw: &str, tz: &Tz) -> Option<String>
where
    Tz::Offset: Display,
{
    if let Ok(t) = DateTime::parse_from_rfc3339(raw) {
        return Some(t.with_timezone(tz).format("%b %-d").to_string());
    }
    for fmt in ["%Y-%m-%dT%H:%M:%S%.f", "%Y-%m-%dT%H:%M:%S"] {
        if let Ok(t) = NaiveDateTime::parse_from_str(raw, fmt) {
            return Some(t.format("%b %-d").to_string());
        }
    }
    None
}

/// How long until `target`, from `now` (both Unix seconds): `now`, `in 40 minutes`,
/// `in 3 hours`, `in 2 days`.
pub fn time_until(now: u64, target: u64) -> String {
    if target <= now {
        return "now".to_string();
    }
    let secs = target - now;
    let plural = |n: u64, unit: &str| {
        if n == 1 {
            format!("in 1 {unit}")
        } else {
            format!("in {n} {unit}s")
        }
    };
    if secs < 3600 {
        plural(secs.div_ceil(60).max(1), "minute")
    } else if secs < 2 * 86400 {
        plural(secs.div_ceil(3600), "hour")
    } else {
        plural(secs.div_ceil(86400), "day")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::FixedOffset;

    // 2026-12-14T10:00:00Z
    const DEC_14_10AM: i64 = 1_797_242_400;

    #[test]
    fn bytes() {
        assert_eq!(human_bytes(0), "0 B");
        assert_eq!(human_bytes(999), "999 B");
        assert_eq!(human_bytes(1_500), "1.5 kB");
        assert_eq!(human_bytes(512_000_000), "512 MB");
        assert_eq!(human_bytes(920_000_000_000), "920 GB");
        assert_eq!(human_bytes(1_234_000_000_000), "1.2 TB");
        assert_eq!(human_bytes(42_100_000_000), "42.1 GB");
    }

    #[test]
    fn unix_times() {
        assert_eq!(unix_to_display(DEC_14_10AM, &Utc), "Dec 14, 2026 · 10:00");
        let plus2 = FixedOffset::east_opt(2 * 3600).unwrap();
        assert_eq!(unix_to_display(DEC_14_10AM, &plus2), "Dec 14, 2026 · 12:00");
        assert_eq!(unix_to_rfc3339(DEC_14_10AM).as_deref(), Some("2026-12-14T10:00:00Z"));
    }

    #[test]
    fn timestamps() {
        assert_eq!(
            timestamp_to_display("2026-12-14T10:00:03.000000", &Utc),
            "Dec 14, 2026 · 10:00"
        );
        let minus5 = FixedOffset::west_opt(5 * 3600).unwrap();
        assert_eq!(
            timestamp_to_display("2026-12-14T03:00:00Z", &minus5),
            "Dec 13, 2026 · 22:00"
        );
        assert_eq!(timestamp_to_display("yesterday", &Utc), "yesterday");
        assert_eq!(timestamp_to_day("2026-12-14T10:00:00Z", &Utc).as_deref(), Some("Dec 14"));
        assert_eq!(timestamp_to_day("2026-12-04T10:00:00.5", &Utc).as_deref(), Some("Dec 4"));
        assert_eq!(timestamp_to_day("?", &Utc), None);
    }

    #[test]
    fn durations() {
        assert_eq!(time_until(100, 50), "now");
        assert_eq!(time_until(0, 30), "in 1 minute");
        assert_eq!(time_until(0, 40 * 60), "in 40 minutes");
        assert_eq!(time_until(0, 3600), "in 1 hour");
        assert_eq!(time_until(0, 6 * 3600 + 1), "in 7 hours");
        assert_eq!(time_until(0, 3 * 86400), "in 3 days");
    }
}
