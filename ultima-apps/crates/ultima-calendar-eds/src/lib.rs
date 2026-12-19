//! Unified Evolution Data Server (EDS) + local RFC 5545 `.ics` Calendar datastore.
//! Single source of truth for the Calendar app, standalone Clock popover, Hub `FUTURE`
//! timeline, and Ultima Assistant MCP calendar tools.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CalendarEvent {
    pub uid: String,
    pub summary: String,
    pub dtstart_utc: String,
    pub dtend_utc: String,
    pub location: Option<String>,
}

/// Serialize a `CalendarEvent` into an RFC 5545 `VEVENT` block suitable for EDS / `.ics`.
pub fn serialize_ics_event(ev: &CalendarEvent) -> String {
    let mut out = String::new();
    out.push_str("BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//Ultima OS//Calendar EDS//EN\r\n");
    out.push_str("BEGIN:VEVENT\r\n");
    out.push_str(&format!("UID:{}\r\n", ev.uid));
    out.push_str(&format!("SUMMARY:{}\r\n", ev.summary));
    out.push_str(&format!("DTSTART:{}\r\n", ev.dtstart_utc));
    out.push_str(&format!("DTEND:{}\r\n", ev.dtend_utc));
    if let Some(loc) = &ev.location {
        out.push_str(&format!("LOCATION:{loc}\r\n"));
    }
    out.push_str("END:VEVENT\r\nEND:VCALENDAR\r\n");
    out
}

/// Parse `VEVENT` entries from an `.ics` string.
pub fn parse_ics_events(ics: &str) -> Vec<CalendarEvent> {
    let mut events = Vec::new();
    let mut in_event = false;
    let mut uid = String::new();
    let mut summary = String::new();
    let mut dtstart = String::new();
    let mut dtend = String::new();
    let mut location: Option<String> = None;

    for raw in ics.lines() {
        let line = raw.trim();
        if line == "BEGIN:VEVENT" {
            in_event = true;
            uid.clear();
            summary.clear();
            dtstart.clear();
            dtend.clear();
            location = None;
        } else if line == "END:VEVENT" && in_event {
            in_event = false;
            if !summary.is_empty() {
                events.push(CalendarEvent {
                    uid: uid.clone(),
                    summary: summary.clone(),
                    dtstart_utc: dtstart.clone(),
                    dtend_utc: dtend.clone(),
                    location: location.clone(),
                });
            }
        } else if in_event {
            if let Some(v) = line.strip_prefix("UID:") {
                uid = v.to_string();
            } else if let Some(v) = line.strip_prefix("SUMMARY:") {
                summary = v.to_string();
            } else if let Some(v) = line.strip_prefix("DTSTART:") {
                dtstart = v.to_string();
            } else if let Some(v) = line.strip_prefix("DTEND:") {
                dtend = v.to_string();
            } else if let Some(v) = line.strip_prefix("LOCATION:") {
                location = Some(v.to_string());
            }
        }
    }
    events
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrips_rfc5545_vevent() {
        let ev = CalendarEvent {
            uid: "evt-1@ultima.local".into(),
            summary: "Team Sync".into(),
            dtstart_utc: "20261217T123000Z".into(),
            dtend_utc: "20261217T131500Z".into(),
            location: Some("Prague Office".into()),
        };
        let ics = serialize_ics_event(&ev);
        let parsed = parse_ics_events(&ics);
        assert_eq!(parsed, vec![ev]);
    }
}
