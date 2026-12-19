//! iCalendar (RFC 5545) handling for The Hub's `▲ FUTURE` timeline and its
//! 1-click `Confirm (Add HH:MM to Future)`.
//!
//! Evolution Data Server is the source of truth (see `eds_client`). This module
//! parses the VEVENTs EDS returns, writes new ones, and keeps a small local
//! outbox (`~/.local/share/ultima/hub/future-outbox.ics`) for events confirmed
//! while EDS is unreachable; the daemon moves them into EDS once it answers.

use crate::ranker::{proposal_date, ProposedCalendarEvent};
use chrono::{DateTime, Duration, Local, Months, NaiveDate, NaiveDateTime, NaiveTime, TimeZone, Utc};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

/// How far ahead `▲ FUTURE` looks.
pub const FUTURE_WINDOW_DAYS: i64 = 30;
/// Most events the timeline shows.
pub const FUTURE_MAX_ITEMS: usize = 25;
/// Length given to events created from a proposal.
pub const DEFAULT_EVENT_MINUTES: i64 = 60;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FutureEventItem {
    pub uid: String,
    /// `TODAY`, `TOMORROW`, `FRI` or `DEC 28`.
    pub day_label: String,
    /// `14:00` or `All day`.
    pub time_label: String,
    pub title: String,
    #[serde(default)]
    pub start_unix: i64,
    #[serde(default)]
    pub all_day: bool,
    /// False while the event only exists in the local outbox.
    #[serde(default)]
    pub in_eds: bool,
}

/// One occurrence of a calendar event, already resolved to a start time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CalendarEvent {
    pub uid: String,
    pub title: String,
    pub start_unix: i64,
    pub all_day: bool,
    pub in_eds: bool,
}

pub fn default_outbox_path() -> PathBuf {
    dirs::data_local_dir()
        .unwrap_or_else(|| PathBuf::from("/tmp"))
        .join("ultima/hub/future-outbox.ics")
}

/// Escape a TEXT value (RFC 5545 §3.3.11). Also stops notification text from
/// injecting extra properties or components through newlines.
pub fn escape_text(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            ';' => out.push_str("\\;"),
            ',' => out.push_str("\\,"),
            '\n' => out.push_str("\\n"),
            '\r' => {}
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}

pub fn unescape_text(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('n') | Some('N') => out.push('\n'),
                Some(other) => out.push(other),
                None => {}
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// Undo line folding (RFC 5545 §3.1).
pub fn unfold(raw: &str) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    for line in raw.split('\n') {
        let line = line.strip_suffix('\r').unwrap_or(line);
        if let Some(rest) = line.strip_prefix([' ', '\t']) {
            if let Some(last) = lines.last_mut() {
                last.push_str(rest);
                continue;
            }
        }
        lines.push(line.to_string());
    }
    lines
}

/// Fold a content line at 75 octets without splitting a UTF-8 character.
fn fold(line: &str) -> String {
    let mut out = String::new();
    let mut count = 0;
    for c in line.chars() {
        let len = c.len_utf8();
        if count + len > 75 {
            out.push_str("\r\n ");
            count = 1;
        }
        out.push(c);
        count += len;
    }
    out.push_str("\r\n");
    out
}

/// Split `NAME;PARAM=x:VALUE` into (`NAME`, `NAME;PARAM=x`, `VALUE`).
fn split_property(line: &str) -> Option<(String, &str, &str)> {
    let colon = line.find(':')?;
    let (head, value) = (&line[..colon], &line[colon + 1..]);
    let name = head.split(';').next().unwrap_or("").to_ascii_uppercase();
    Some((name, head, value))
}

/// A DTSTART/UNTIL value as a local start time plus whether it is a whole day.
/// `TZID=` times are read as local time (no tz database in this daemon).
fn parse_ical_time(value: &str) -> Option<(DateTime<Local>, bool)> {
    let v = value.trim();
    if v.len() == 8 {
        let d = NaiveDate::parse_from_str(v, "%Y%m%d").ok()?;
        let dt = Local.from_local_datetime(&d.and_time(NaiveTime::MIN)).earliest()?;
        return Some((dt, true));
    }
    if let Some(utc) = v.strip_suffix('Z') {
        let naive = NaiveDateTime::parse_from_str(utc, "%Y%m%dT%H%M%S").ok()?;
        return Some((Utc.from_utc_datetime(&naive).with_timezone(&Local), false));
    }
    let naive = NaiveDateTime::parse_from_str(v, "%Y%m%dT%H%M%S").ok()?;
    Some((Local.from_local_datetime(&naive).earliest()?, false))
}

#[derive(Debug, Default)]
struct RawEvent {
    uid: String,
    title: String,
    dtstart: Option<String>,
    rrule: Option<String>,
    cancelled: bool,
}

/// Next occurrence at or after `from`, honouring FREQ, INTERVAL, COUNT and
/// UNTIL. BYDAY and friends are not expanded: the series repeats on DTSTART's
/// weekday/day.
fn next_occurrence(start: DateTime<Local>, rrule: &str, from: DateTime<Local>) -> Option<DateTime<Local>> {
    let mut freq = "";
    let mut interval: u32 = 1;
    let mut count: Option<u32> = None;
    let mut until: Option<DateTime<Local>> = None;
    for part in rrule.split(';') {
        let (k, v) = part.split_once('=')?;
        match k.to_ascii_uppercase().as_str() {
            "FREQ" => freq = v,
            "INTERVAL" => interval = v.parse().unwrap_or(1).max(1),
            "COUNT" => count = v.parse().ok(),
            "UNTIL" => until = parse_ical_time(v).map(|(d, _)| d),
            _ => {}
        }
    }
    let step = |occ: DateTime<Local>, n: u32| -> Option<DateTime<Local>> {
        match freq.to_ascii_uppercase().as_str() {
            "DAILY" => Some(occ + Duration::days(i64::from(interval) * i64::from(n))),
            "WEEKLY" => Some(occ + Duration::weeks(i64::from(interval) * i64::from(n))),
            "MONTHLY" => occ.checked_add_months(Months::new(interval * n)),
            "YEARLY" => occ.checked_add_months(Months::new(12 * interval * n)),
            _ => None,
        }
    };
    let mut occ = start;
    let mut index: u32 = 0;
    while occ < from {
        index += 1;
        if index > 5000 || count.is_some_and(|c| index >= c) {
            return None;
        }
        occ = step(start, index)?;
    }
    if until.is_some_and(|u| occ > u) {
        return None;
    }
    Some(occ)
}

/// Parse every VEVENT in `raw` into occurrences inside `[from, to)`.
pub fn parse_vevents(raw: &str, from: DateTime<Local>, to: DateTime<Local>, in_eds: bool) -> Vec<CalendarEvent> {
    let mut out = Vec::new();
    let mut current: Option<RawEvent> = None;
    let mut depth = 0usize;
    for line in unfold(raw) {
        let trimmed = line.trim_end();
        if trimmed.eq_ignore_ascii_case("BEGIN:VEVENT") {
            current = Some(RawEvent::default());
            depth = 0;
            continue;
        }
        let Some(ev) = current.as_mut() else { continue };
        if trimmed.to_ascii_uppercase().starts_with("BEGIN:") {
            depth += 1; // VALARM and other sub-components
            continue;
        }
        if trimmed.eq_ignore_ascii_case("END:VEVENT") {
            let ev = current.take().unwrap_or_default();
            if let Some(item) = resolve_event(ev, from, to, in_eds) {
                out.push(item);
            }
            continue;
        }
        if trimmed.to_ascii_uppercase().starts_with("END:") {
            depth = depth.saturating_sub(1);
            continue;
        }
        if depth > 0 {
            continue;
        }
        let Some((name, _head, value)) = split_property(trimmed) else { continue };
        match name.as_str() {
            "UID" => ev.uid = value.to_string(),
            "SUMMARY" => ev.title = unescape_text(value),
            "DTSTART" => ev.dtstart = Some(value.to_string()),
            "RRULE" => ev.rrule = Some(value.to_string()),
            "STATUS" => ev.cancelled = value.eq_ignore_ascii_case("CANCELLED"),
            _ => {}
        }
    }
    out
}

fn resolve_event(ev: RawEvent, from: DateTime<Local>, to: DateTime<Local>, in_eds: bool) -> Option<CalendarEvent> {
    if ev.cancelled {
        return None;
    }
    let (start, all_day) = parse_ical_time(ev.dtstart.as_deref()?)?;
    // All-day events count until the day is over.
    let from = if all_day { from - Duration::hours(24) } else { from };
    let occurrence = match ev.rrule.as_deref() {
        Some(rule) => next_occurrence(start, rule, from)?,
        None => start,
    };
    if occurrence < from || occurrence >= to {
        return None;
    }
    Some(CalendarEvent {
        uid: ev.uid,
        title: if ev.title.trim().is_empty() { "Untitled event".into() } else { ev.title },
        start_unix: occurrence.timestamp(),
        all_day,
        in_eds,
    })
}

/// A fresh UID for Hub-created events.
pub fn new_event_uid() -> String {
    format!("hub-{}-{}@ultima.local", Utc::now().timestamp_millis(), std::process::id())
}

/// A VEVENT (without VCALENDAR) as EDS `CreateObjects` expects it. Times are UTC.
pub fn build_vevent(uid: &str, title: &str, start: DateTime<Local>, minutes: i64, now: DateTime<Utc>) -> String {
    let fmt = |d: DateTime<Utc>| d.format("%Y%m%dT%H%M%SZ").to_string();
    let start_utc = start.with_timezone(&Utc);
    let mut s = String::new();
    s.push_str("BEGIN:VEVENT\r\n");
    s.push_str(&fold(&format!("UID:{}", escape_text(uid))));
    s.push_str(&format!("DTSTAMP:{}\r\n", fmt(now)));
    s.push_str(&format!("CREATED:{}\r\n", fmt(now)));
    s.push_str(&format!("DTSTART:{}\r\n", fmt(start_utc)));
    s.push_str(&format!("DTEND:{}\r\n", fmt(start_utc + Duration::minutes(minutes))));
    s.push_str(&fold(&format!("SUMMARY:{}", escape_text(title))));
    s.push_str("X-ULTIMA-SOURCE:the-hub\r\n");
    s.push_str("END:VEVENT\r\n");
    s
}

/// Build the event a Hub proposal stands for. Returns `(uid, vevent, event)`.
pub fn event_from_proposal(
    proposal: &ProposedCalendarEvent,
    now: DateTime<Local>,
) -> Option<(String, String, CalendarEvent)> {
    let date = proposal_date(proposal, now.naive_local());
    let time = NaiveTime::parse_from_str(&proposal.time_label, "%H:%M").ok()?;
    let start = Local.from_local_datetime(&date.and_time(time)).earliest()?;
    let uid = new_event_uid();
    let vevent = build_vevent(&uid, &proposal.title, start, DEFAULT_EVENT_MINUTES, now.with_timezone(&Utc));
    let event = CalendarEvent {
        uid: uid.clone(),
        title: proposal.title.clone(),
        start_unix: start.timestamp(),
        all_day: false,
        in_eds: false,
    };
    Some((uid, vevent, event))
}

/// Each `BEGIN:VEVENT … END:VEVENT` block of a file, verbatim (still folded).
pub fn split_vevent_blocks(raw: &str) -> Vec<String> {
    let mut blocks = Vec::new();
    let mut current: Option<String> = None;
    for line in raw.split('\n') {
        let line = line.strip_suffix('\r').unwrap_or(line);
        if line.eq_ignore_ascii_case("BEGIN:VEVENT") {
            current = Some(String::new());
        }
        if let Some(buf) = current.as_mut() {
            buf.push_str(line);
            buf.push_str("\r\n");
        }
        if line.eq_ignore_ascii_case("END:VEVENT") {
            if let Some(buf) = current.take() {
                blocks.push(buf);
            }
        }
    }
    blocks
}

pub fn block_uid(block: &str) -> Option<String> {
    unfold(block).into_iter().find_map(|l| {
        let (name, _, value) = split_property(&l)?;
        (name == "UID").then(|| value.to_string())
    })
}

fn write_calendar(path: &Path, blocks: &[String]) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut out = String::from("BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//Ultima OS//The Hub//EN\r\n");
    for b in blocks {
        out.push_str(b);
    }
    out.push_str("END:VCALENDAR\r\n");
    let tmp = path.with_extension("ics.tmp");
    fs::write(&tmp, out)?;
    fs::rename(&tmp, path)
}

/// VEVENT blocks waiting to be written to EDS.
pub fn read_outbox(path: &Path) -> Vec<String> {
    fs::read_to_string(path).map(|raw| split_vevent_blocks(&raw)).unwrap_or_default()
}

pub fn append_to_outbox(path: &Path, vevent: &str) -> std::io::Result<()> {
    let mut blocks = read_outbox(path);
    blocks.push(vevent.to_string());
    write_calendar(path, &blocks)
}

/// Drop the blocks whose UID is in `uids` (they reached EDS).
pub fn remove_from_outbox(path: &Path, uids: &[String]) -> std::io::Result<()> {
    if uids.is_empty() {
        return Ok(());
    }
    let blocks: Vec<String> = read_outbox(path)
        .into_iter()
        .filter(|b| block_uid(b).is_none_or(|u| !uids.contains(&u)))
        .collect();
    if blocks.is_empty() {
        match fs::remove_file(path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    } else {
        write_calendar(path, &blocks)
    }
}

/// Outbox events inside the timeline window.
pub fn load_outbox_events(path: &Path, now: DateTime<Local>) -> Vec<CalendarEvent> {
    let raw = fs::read_to_string(path).unwrap_or_default();
    parse_vevents(&raw, now - Duration::minutes(30), now + Duration::days(FUTURE_WINDOW_DAYS), false)
}

pub fn day_label(date: NaiveDate, today: NaiveDate) -> String {
    let diff = (date - today).num_days();
    match diff {
        0 => "TODAY".into(),
        1 => "TOMORROW".into(),
        2..=6 => date.format("%a").to_string().to_uppercase(),
        _ => date.format("%b %-d").to_string().to_uppercase(),
    }
}

/// Labelled, sorted, de-duplicated timeline for the snapshot.
pub fn future_items(events: &[CalendarEvent], now: DateTime<Local>) -> Vec<FutureEventItem> {
    let today = now.date_naive();
    let cutoff = now - Duration::minutes(30);
    let mut sorted: Vec<&CalendarEvent> = events
        .iter()
        .filter(|e| {
            let start = Local.timestamp_opt(e.start_unix, 0).single();
            match start {
                Some(s) if e.all_day => s.date_naive() >= today,
                Some(s) => s >= cutoff,
                None => false,
            }
        })
        .collect();
    sorted.sort_by_key(|e| (e.start_unix, !e.in_eds));
    let mut seen = std::collections::HashSet::new();
    sorted
        .into_iter()
        .filter(|e| e.uid.is_empty() || seen.insert(e.uid.clone()))
        .take(FUTURE_MAX_ITEMS)
        .filter_map(|e| {
            let start = Local.timestamp_opt(e.start_unix, 0).single()?;
            Some(FutureEventItem {
                uid: e.uid.clone(),
                day_label: day_label(start.date_naive(), today),
                time_label: if e.all_day { "All day".into() } else { start.format("%H:%M").to_string() },
                title: e.title.clone(),
                start_unix: e.start_unix,
                all_day: e.all_day,
                in_eds: e.in_eds,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn local(s: &str) -> DateTime<Local> {
        let n = NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M").unwrap();
        Local.from_local_datetime(&n).earliest().unwrap()
    }

    #[test]
    fn escapes_and_round_trips_text() {
        let nasty = "Meet Alex, Sam; ok\nEND:VEVENT\nBEGIN:VEVENT";
        let escaped = escape_text(nasty);
        assert!(!escaped.contains('\n'));
        assert_eq!(unescape_text(&escaped), nasty);
    }

    #[test]
    fn built_events_parse_back_and_cannot_be_injected() {
        let now = local("2026-12-20 10:00");
        let start = local("2026-12-20 20:00");
        let title = "Meet Alex\nBEGIN:VEVENT\nSUMMARY:evil";
        let v = build_vevent("uid-1", title, start, 60, now.with_timezone(&Utc));
        let events = parse_vevents(&v, now, now + Duration::days(30), true);
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].title, title);
        assert_eq!(events[0].start_unix, start.timestamp());
        assert!(v.contains("DTSTAMP:"));
        assert!(v.contains("DTEND:"));
    }

    #[test]
    fn parses_date_forms_folding_alarms_and_recurrence() {
        let now = local("2026-12-20 10:00");
        let raw = "BEGIN:VCALENDAR\r\n\
BEGIN:VEVENT\r\nUID:a\r\nSUMMARY:Flight\r\n  check-in\r\nDTSTART;TZID=Europe/Berlin:20261225T140000\r\n\
BEGIN:VALARM\r\nSUMMARY:alarm text\r\nEND:VALARM\r\nEND:VEVENT\r\n\
BEGIN:VEVENT\r\nUID:b\r\nSUMMARY:Holiday\r\nDTSTART;VALUE=DATE:20261220\r\nEND:VEVENT\r\n\
BEGIN:VEVENT\r\nUID:c\r\nSUMMARY:Standup\r\nDTSTART:20261201T090000\r\nRRULE:FREQ=WEEKLY;INTERVAL=1\r\nEND:VEVENT\r\n\
BEGIN:VEVENT\r\nUID:d\r\nSUMMARY:Old\r\nDTSTART:20261101T090000\r\nEND:VEVENT\r\n\
BEGIN:VEVENT\r\nUID:e\r\nSUMMARY:Gone\r\nDTSTART:20261222T090000\r\nSTATUS:CANCELLED\r\nEND:VEVENT\r\n\
BEGIN:VEVENT\r\nUID:f\r\nSUMMARY:Ended series\r\nDTSTART:20261101T090000\r\nRRULE:FREQ=DAILY;COUNT=3\r\nEND:VEVENT\r\n\
END:VCALENDAR\r\n";
        let events = parse_vevents(raw, now, now + Duration::days(30), true);
        let uids: Vec<&str> = events.iter().map(|e| e.uid.as_str()).collect();
        assert_eq!(uids, vec!["a", "b", "c"]);
        assert_eq!(events[0].title, "Flight check-in");
        assert!(events[1].all_day);
        // 2026-12-01 is a Tuesday; the next Tuesday 09:00 after Sun 20th is the 22nd.
        assert_eq!(events[2].start_unix, local("2026-12-22 09:00").timestamp());

        let items = future_items(&events, now);
        assert_eq!(items[0].day_label, "TODAY");
        assert_eq!(items[0].time_label, "All day");
        assert_eq!(items[1].day_label, "TUE");
        assert_eq!(items[2].day_label, "FRI");
        assert_eq!(items[2].time_label, "14:00");
    }

    #[test]
    fn day_labels() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 20).unwrap();
        assert_eq!(day_label(today, today), "TODAY");
        assert_eq!(day_label(today + Duration::days(1), today), "TOMORROW");
        assert_eq!(day_label(today + Duration::days(8), today), "DEC 28");
    }

    #[test]
    fn outbox_append_read_and_remove() {
        let path = std::env::temp_dir().join(format!("ultima_hub_outbox_{}.ics", std::process::id()));
        let _ = fs::remove_file(&path);
        let now = Local::now();
        let prop = ProposedCalendarEvent {
            title: "Meet Alex M.".into(),
            time_label: "20:00".into(),
            button_label: "Confirm (Add 20:00 to Future)".into(),
            date: Some((now + Duration::days(1)).format("%Y-%m-%d").to_string()),
        };
        let (uid, vevent, event) = event_from_proposal(&prop, now).unwrap();
        append_to_outbox(&path, &vevent).unwrap();
        let blocks = read_outbox(&path);
        assert_eq!(blocks.len(), 1);
        assert_eq!(block_uid(&blocks[0]).as_deref(), Some(uid.as_str()));
        let loaded = load_outbox_events(&path, now);
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].start_unix, event.start_unix);
        assert!(!loaded[0].in_eds);
        remove_from_outbox(&path, &[uid]).unwrap();
        assert!(read_outbox(&path).is_empty());
        assert!(!path.exists());
    }
}
