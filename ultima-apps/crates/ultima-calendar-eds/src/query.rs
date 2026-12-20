//! EDS calendar query expressions (the S-expressions `GetObjectList` takes).

use chrono::{DateTime, Utc};

/// Matches every object.
pub const ALL: &str = "#t";

/// Quote a string for an S-expression.
pub fn quote(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for ch in text.chars() {
        if ch == '"' || ch == '\\' {
            out.push('\\');
        }
        out.push(ch);
    }
    out.push('"');
    out
}

/// iCalendar UTC time, the form `make-time` takes.
pub fn ical_utc(time: DateTime<Utc>) -> String {
    time.format("%Y%m%dT%H%M%SZ").to_string()
}

/// Objects with an occurrence in `[start, end)` (recurring events included: EDS
/// expands them for the match but returns the series objects).
pub fn occur_in_time_range(start: DateTime<Utc>, end: DateTime<Utc>) -> String {
    format!(
        "(occur-in-time-range? (make-time {}) (make-time {}))",
        quote(&ical_utc(start)),
        quote(&ical_utc(end))
    )
}

/// The object(s) with this UID.
pub fn uid_is(uid: &str) -> String {
    format!("(uid? {})", quote(uid))
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn builds_time_range_queries() {
        let start = Utc.with_ymd_and_hms(2026, 12, 20, 0, 0, 0).unwrap();
        let end = Utc.with_ymd_and_hms(2026, 12, 22, 0, 0, 0).unwrap();
        assert_eq!(
            occur_in_time_range(start, end),
            r#"(occur-in-time-range? (make-time "20261220T000000Z") (make-time "20261222T000000Z"))"#
        );
        assert_eq!(uid_is(r#"a"b"#), r#"(uid? "a\"b")"#);
    }
}
