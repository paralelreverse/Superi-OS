//! Evolution Data Server (EDS) + local RFC 5545 `.ics` timeline sync for The Hub's
//! `▲ FUTURE` section and 1-click `Confirm (Add HH:MM to Future)` event injection.

use crate::ranker::ProposedCalendarEvent;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FutureEventItem {
    pub uid: String,
    pub day_label: String,
    pub time_label: String,
    pub title: String,
}

pub fn default_eds_ics_path() -> PathBuf {
    dirs::data_local_dir()
        .unwrap_or_else(|| PathBuf::from("/tmp"))
        .join("ultima/calendar/ultima-eds.ics")
}

/// Inject a confirmed Hub proposal straight into the unified EDS `.ics` store so it
/// appears live in `▲ FUTURE` and the standalone Clock Calendar Popover.
pub fn confirm_and_inject_event(
    ics_path: &Path,
    proposal: &ProposedCalendarEvent,
) -> std::io::Result<FutureEventItem> {
    if let Some(parent) = ics_path.parent() {
        fs::create_dir_all(parent)?;
    }

    let uid = format!("hub-{}@ultima.local", chrono::Utc::now().timestamp_millis());
    let today = chrono::Local::now().format("%Y%m%d").to_string();
    let hhmm = proposal.time_label.replace(':', "");
    let dtstart = format!("{today}T{hhmm}00");

    let mut existing = fs::read_to_string(ics_path).unwrap_or_default();
    if !existing.contains("BEGIN:VCALENDAR") {
        existing = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//Ultima OS//The Hub EDS//EN\r\nEND:VCALENDAR\r\n".into();
    }

    let vevent = format!(
        "BEGIN:VEVENT\r\nUID:{uid}\r\nSUMMARY:{}\r\nDTSTART:{dtstart}\r\nX-ULTIMA-TIME:{}\r\nEND:VEVENT\r\n",
        proposal.title, proposal.time_label
    );
    let updated = existing.replacen("END:VCALENDAR", &format!("{vevent}END:VCALENDAR"), 1);
    fs::write(ics_path, updated)?;

    Ok(FutureEventItem {
        uid,
        day_label: "TODAY".into(),
        time_label: proposal.time_label.clone(),
        title: proposal.title.clone(),
    })
}

/// Load upcoming `▲ FUTURE` events from the unified EDS `.ics` store.
pub fn load_future_events(ics_path: &Path) -> Vec<FutureEventItem> {
    let Ok(raw) = fs::read_to_string(ics_path) else {
        return Vec::new();
    };
    let mut events = Vec::new();
    let mut in_event = false;
    let mut uid = String::new();
    let mut title = String::new();
    let mut time_label = String::new();

    for line in raw.lines().map(str::trim) {
        if line == "BEGIN:VEVENT" {
            in_event = true;
            uid.clear();
            title.clear();
            time_label.clear();
        } else if line == "END:VEVENT" && in_event {
            in_event = false;
            if !title.is_empty() {
                events.push(FutureEventItem {
                    uid: uid.clone(),
                    day_label: "UPCOMING".into(),
                    time_label: if time_label.is_empty() { "All day".into() } else { time_label.clone() },
                    title: title.clone(),
                });
            }
        } else if in_event {
            if let Some(v) = line.strip_prefix("UID:") {
                uid = v.to_string();
            } else if let Some(v) = line.strip_prefix("SUMMARY:") {
                title = v.to_string();
            } else if let Some(v) = line.strip_prefix("X-ULTIMA-TIME:") {
                time_label = v.to_string();
            }
        }
    }
    events
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn confirm_injects_event_into_eds_ics_and_reloads_in_future() {
        let tmp = std::env::temp_dir().join("ultima_hub_eds_test.ics");
        let _ = fs::remove_file(&tmp);
        let prop = ProposedCalendarEvent {
            title: "Meet Alex M.".into(),
            time_label: "20:00".into(),
            button_label: "Confirm (Add 20:00 to Future)".into(),
        };
        let injected = confirm_and_inject_event(&tmp, &prop).unwrap();
        assert_eq!(injected.time_label, "20:00");
        let loaded = load_future_events(&tmp);
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].title, "Meet Alex M.");
        let _ = fs::remove_file(&tmp);
    }
}
