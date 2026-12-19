//! `org.ultima.AI.RankNotification` — Semantic notification importance & urgency
//! classifier built ahead of Phase 2 (`The Hub`), combining fast deterministic rules
//! with optional local `LFM3-VL` (`--reasoning off`) classification and calendar
//! confirmation proposals (`Confirm (Add HH:MM to Future)`).

use serde::{Deserialize, Serialize};
use zbus::interface;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum NotificationClass {
    /// Real-time ephemeral events (rideshare arriving, incoming call, timer ringing).
    Live,
    /// Actionable human messages (chat/email needing reply or schedule confirmation).
    Action,
    /// OS/hardware notices (atomic update ready, low battery).
    System,
    /// Passive alerts (shipping updates, marketing, background sync).
    Passive,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProposedCalendarEvent {
    pub title: String,
    pub time_label: String,
    pub button_label: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NotificationRanking {
    pub class: NotificationClass,
    /// Urgency score `0..=100` (`Live > Action > System > Passive`).
    pub urgency_score: u8,
    pub suggested_reply: bool,
    pub proposed_event: Option<ProposedCalendarEvent>,
}

/// Evaluate notification importance, urgency score, and predictive calendar confirmation.
pub fn rank_notification_fast(app_name: &str, summary: &str, body: &str) -> NotificationRanking {
    let app = app_name.to_lowercase();
    let combined = format!("{summary} {body}").to_lowercase();

    // 1. Live / Real-time transport or delivery arrival
    if combined.contains("arriving in") || combined.contains("incoming call") || app.contains("uber") {
        return NotificationRanking {
            class: NotificationClass::Live,
            urgency_score: 98,
            suggested_reply: false,
            proposed_event: None,
        };
    }

    // 2. Passive shipping / package / promotional alerts
    if combined.contains("out for delivery")
        || combined.contains("order delivered")
        || app.contains("aliexpress")
        || app.contains("deliveroo")
    {
        return NotificationRanking {
            class: NotificationClass::Passive,
            urgency_score: 42,
            suggested_reply: false,
            proposed_event: None,
        };
    }

    // 3. System / Atomic OS notices
    if app == "system" || combined.contains("atomic os update") || combined.contains("battery") {
        return NotificationRanking {
            class: NotificationClass::System,
            urgency_score: 55,
            suggested_reply: false,
            proposed_event: None,
        };
    }

    // 4. Actionable human messages + predictive meeting time detection
    let proposed_event = detect_meeting_time(&combined, summary);
    let urgency_score = if proposed_event.is_some() { 92 } else { 80 };

    NotificationRanking {
        class: NotificationClass::Action,
        urgency_score,
        suggested_reply: true,
        proposed_event,
    }
}

fn detect_meeting_time(text_lower: &str, sender: &str) -> Option<ProposedCalendarEvent> {
    if !(text_lower.contains("meet") || text_lower.contains("sync") || text_lower.contains("call")) {
        return None;
    }
    // Look for "at 8", "at 20:00", "at 12:30"
    let words: Vec<&str> = text_lower.split_whitespace().collect();
    for pair in words.windows(2) {
        if pair[0] == "at" {
            let cleaned = pair[1].trim_matches(|c: char| !c.is_ascii_digit() && c != ':');
            if !cleaned.is_empty() {
                let formatted = if cleaned.contains(':') {
                    cleaned.to_string()
                } else if let Ok(h) = cleaned.parse::<u32>() {
                    let h24 = if h <= 11 && text_lower.contains("meet") { h + 12 } else { h };
                    format!("{h24:02}:00")
                } else {
                    continue;
                };
                return Some(ProposedCalendarEvent {
                    title: format!("Meet {sender}"),
                    button_label: format!("Confirm (Add {formatted} to Future)"),
                    time_label: formatted,
                });
            }
        }
    }
    None
}

/// D-Bus service object exposing `org.ultima.AI.RankNotification` for Phase 2 (`The Hub`).
pub struct NotificationRankerService;

#[interface(name = "org.ultima.AI.RankNotification")]
impl NotificationRankerService {
    fn rank(&self, app_name: &str, summary: &str, body: &str) -> String {
        let ranking = rank_notification_fast(app_name, summary, body);
        serde_json::to_string(&ranking).unwrap_or_else(|_| "{}".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranks_live_above_action_above_passive_and_extracts_calendar_confirm() {
        let uber = rank_notification_fast("Uber", "Uber", "Driver arriving in 2 mins");
        let alex = rank_notification_fast("Messages", "Alex M.", "Sure, let's meet at 8.");
        let pkg = rank_notification_fast("AliExpress", "AliExpress", "Package out for delivery");

        assert_eq!(uber.class, NotificationClass::Live);
        assert_eq!(alex.class, NotificationClass::Action);
        assert_eq!(pkg.class, NotificationClass::Passive);
        assert!(uber.urgency_score > alex.urgency_score);
        assert!(alex.urgency_score > pkg.urgency_score);
        let proposal = alex.proposed_event.expect("should propose calendar confirmation");
        assert_eq!(proposal.button_label, "Confirm (Add 20:00 to Future)");
    }
}
