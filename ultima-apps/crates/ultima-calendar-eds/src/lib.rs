//! Evolution Data Server (EDS) calendar access for Ultima OS.
//!
//! EDS is the single source of truth for calendar data. Ultima Calendar, the clock
//! popover, The Hub's `▲ FUTURE` timeline and the Assistant's calendar tools all read
//! and write the same EDS calendars through this crate; none keeps a private store.
//!
//! - [`ical`], [`keyfile`] and [`query`]: pure helpers (iCalendar text, EDS source
//!   key files, EDS query expressions).
//! - [`client::EdsClient`] (feature `dbus`, on by default): async D-Bus client for the
//!   EDS source registry and calendar factory.
//! - [`worker::EdsHandle`]: the same client on a background thread, for synchronous
//!   callers such as an iced `update()`.
//! - [`legacy`]: one-time import of the `.ics` file the shell used before EDS.

pub mod ical;
pub mod keyfile;
pub mod query;

#[cfg(feature = "dbus")]
pub mod client;
#[cfg(feature = "dbus")]
pub mod legacy;
#[cfg(feature = "dbus")]
pub mod worker;

#[cfg(feature = "dbus")]
pub use client::{CalendarSnapshot, CalendarSource, EdsClient, Error};
#[cfg(feature = "dbus")]
pub use worker::EdsHandle;

use serde::{Deserialize, Serialize};

/// UID of the "Personal" calendar every EDS installation has.
pub const SYSTEM_CALENDAR_UID: &str = "system-calendar";

/// A simple, single (non-expanded) event, for consumers that only need a summary and
/// a time: the clock popover, The Hub and the Assistant.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CalendarEvent {
    pub uid: String,
    pub summary: String,
    /// `DTSTART` value: `YYYYMMDDTHHMMSSZ` (UTC), `YYYYMMDDTHHMMSS` (local to
    /// [`Self::tzid`] or floating) or `YYYYMMDD` (all-day).
    pub dtstart_utc: String,
    /// `DTEND` value in the same form as `dtstart_utc`; may be empty.
    pub dtend_utc: String,
    pub location: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    /// `TZID` of `DTSTART`/`DTEND`, if any.
    #[serde(default)]
    pub tzid: Option<String>,
    /// `DTSTART;VALUE=DATE`.
    #[serde(default)]
    pub all_day: bool,
    /// Raw `RRULE` value of a recurring event.
    #[serde(default)]
    pub rrule: Option<String>,
}

impl CalendarEvent {
    /// A timed event in UTC.
    pub fn new(uid: impl Into<String>, summary: impl Into<String>, start: &str, end: &str) -> Self {
        Self {
            uid: uid.into(),
            summary: summary.into(),
            dtstart_utc: start.into(),
            dtend_utc: end.into(),
            location: None,
            description: None,
            tzid: None,
            all_day: false,
            rrule: None,
        }
    }
}

fn time_property(name: &str, value: &str, ev: &CalendarEvent) -> String {
    let mut line = name.to_string();
    if ev.all_day {
        line.push_str(";VALUE=DATE");
    } else if let Some(tzid) = &ev.tzid {
        line.push_str(";TZID=");
        line.push_str(tzid);
    }
    line.push(':');
    line.push_str(value);
    line
}

/// Serialize an event as a bare `VEVENT` component (the form EDS `CreateObjects` takes).
pub fn serialize_vevent(ev: &CalendarEvent) -> String {
    let stamp = query::ical_utc(chrono::Utc::now());
    let mut lines = vec![
        "BEGIN:VEVENT".to_string(),
        format!("UID:{}", ev.uid),
        format!("DTSTAMP:{stamp}"),
        format!("SUMMARY:{}", ical::escape_text(&ev.summary)),
        time_property("DTSTART", &ev.dtstart_utc, ev),
    ];
    if !ev.dtend_utc.is_empty() {
        lines.push(time_property("DTEND", &ev.dtend_utc, ev));
    }
    if let Some(location) = &ev.location {
        lines.push(format!("LOCATION:{}", ical::escape_text(location)));
    }
    if let Some(description) = &ev.description {
        lines.push(format!("DESCRIPTION:{}", ical::escape_text(description)));
    }
    if let Some(rrule) = &ev.rrule {
        lines.push(format!("RRULE:{rrule}"));
    }
    lines.push("END:VEVENT".to_string());
    lines.iter().map(|line| ical::fold_line(line) + "\r\n").collect()
}

/// Serialize a `CalendarEvent` as a complete `.ics` document.
pub fn serialize_ics_event(ev: &CalendarEvent) -> String {
    ical::wrap_calendar([serialize_vevent(ev).as_str()])
}

/// Parse the `VEVENT`s of an `.ics` document (or of bare components from EDS).
/// Detached instances (`RECURRENCE-ID`) are skipped.
pub fn parse_ics_events(ics: &str) -> Vec<CalendarEvent> {
    ical::components(ics)
        .iter()
        .filter(|component| component.kind == "VEVENT" && component.recurrence_id().is_none())
        .filter_map(event_from_component)
        .collect()
}

fn event_from_component(component: &ical::Component) -> Option<CalendarEvent> {
    let text = |name: &str| component.property(name).map(|p| ical::unescape_text(&p.value));
    let summary = text("SUMMARY").filter(|summary| !summary.is_empty())?;
    let start = component.property("DTSTART")?;
    let end = component.property("DTEND");
    Some(CalendarEvent {
        uid: component.uid().unwrap_or_default(),
        summary,
        all_day: start.param("VALUE").is_some_and(|v| v.eq_ignore_ascii_case("DATE"))
            || start.value.len() == 8,
        tzid: start.param("TZID").map(str::to_string),
        dtstart_utc: start.value,
        dtend_utc: end.map(|end| end.value).unwrap_or_default(),
        location: text("LOCATION"),
        description: text("DESCRIPTION"),
        rrule: component.property("RRULE").map(|p| p.value),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrips_rfc5545_vevent() {
        let mut ev = CalendarEvent::new(
            "evt-1@ultima.local",
            "Team Sync; weekly, with notes",
            "20261217T123000Z",
            "20261217T131500Z",
        );
        ev.location = Some("Prague Office".into());
        ev.description = Some("Line one\nLine two".into());
        let ics = serialize_ics_event(&ev);
        let parsed = parse_ics_events(&ics);
        assert_eq!(parsed, vec![ev]);
    }

    #[test]
    fn reads_all_day_and_zoned_events() {
        let ics = "BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nUID:a\r\nSUMMARY:Holiday\r\n\
                   DTSTART;VALUE=DATE:20261224\r\nDTEND;VALUE=DATE:20261227\r\nEND:VEVENT\r\n\
                   BEGIN:VEVENT\r\nUID:b\r\nSUMMARY:Standup\r\n\
                   DTSTART;TZID=Europe/Prague:20261221T091500\r\nRRULE:FREQ=DAILY\r\nEND:VEVENT\r\n\
                   BEGIN:VEVENT\r\nUID:b\r\nSUMMARY:Moved\r\nRECURRENCE-ID;TZID=Europe/Prague:20261222T091500\r\n\
                   DTSTART;TZID=Europe/Prague:20261222T100000\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
        let events = parse_ics_events(ics);
        assert_eq!(events.len(), 2);
        assert!(events[0].all_day);
        assert_eq!(events[0].dtend_utc, "20261227");
        assert_eq!(events[1].tzid.as_deref(), Some("Europe/Prague"));
        assert_eq!(events[1].rrule.as_deref(), Some("FREQ=DAILY"));
    }
}
