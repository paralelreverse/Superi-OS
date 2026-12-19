//! Urgency ranking + time-decay engine for The Hub (`org.ultima.Hub`), integrating
//! with `ultima-ai`'s `org.ultima.AI.RankNotification` D-Bus service.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum HubCategory {
    All,
    Future,
    Messages,
    Alerts,
    System,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum HubSection {
    NowToday,
    Earlier,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum NotificationClass {
    Live,
    Action,
    System,
    Passive,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum NotificationSource {
    Native,
    Flatpak,
    BottlesWine,
    Browser,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProposedCalendarEvent {
    pub title: String,
    pub time_label: String,
    pub button_label: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AiRankingPayload {
    pub class: NotificationClass,
    pub urgency_score: u8,
    pub suggested_reply: bool,
    pub proposed_event: Option<ProposedCalendarEvent>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HubNotification {
    pub id: u32,
    pub app_name: String,
    pub summary: String,
    pub body: String,
    pub class: NotificationClass,
    pub base_urgency: u8,
    pub effective_score: f32,
    pub created_at_unix: i64,
    pub replied: bool,
    pub confirmed: bool,
    pub dismissed: bool,
    pub inline_reply_supported: bool,
    pub proposed_event: Option<ProposedCalendarEvent>,
    pub source: NotificationSource,
}

/// D-Bus proxy to `ultima-ai`'s `org.ultima.AI.RankNotification`.
#[zbus::proxy(
    interface = "org.ultima.AI.RankNotification",
    default_service = "org.ultima.AI.RankNotification",
    default_path = "/org/ultima/AI/RankNotification"
)]
pub trait AiNotificationRanker {
    fn rank(&self, app_name: &str, summary: &str, body: &str) -> zbus::Result<String>;
}

/// Query `ultima-ai` over D-Bus; if offline/restarting, fall back immediately to
/// deterministic local rules so notifications are never dropped or delayed.
pub async fn rank_notification_with_fallback(
    app_name: &str,
    summary: &str,
    body: &str,
) -> AiRankingPayload {
    if let Ok(conn) = zbus::Connection::session().await {
        if let Ok(proxy) = AiNotificationRankerProxy::new(&conn).await {
            if let Ok(json) = proxy.rank(app_name, summary, body).await {
                if let Ok(parsed) = serde_json::from_str::<AiRankingPayload>(&json) {
                    return parsed;
                }
            }
        }
    }
    deterministic_fallback_rank(app_name, summary, body)
}

pub fn deterministic_fallback_rank(app_name: &str, summary: &str, body: &str) -> AiRankingPayload {
    let app = app_name.to_lowercase();
    let combined = format!("{summary} {body}").to_lowercase();

    if combined.contains("arriving in") || combined.contains("incoming call") || app.contains("uber") {
        return AiRankingPayload {
            class: NotificationClass::Live,
            urgency_score: 98,
            suggested_reply: false,
            proposed_event: None,
        };
    }

    if combined.contains("out for delivery")
        || combined.contains("order delivered")
        || app.contains("aliexpress")
        || app.contains("deliveroo")
    {
        return AiRankingPayload {
            class: NotificationClass::Passive,
            urgency_score: 42,
            suggested_reply: false,
            proposed_event: None,
        };
    }

    if app == "system" || combined.contains("atomic os update") || combined.contains("battery") {
        return AiRankingPayload {
            class: NotificationClass::System,
            urgency_score: 55,
            suggested_reply: false,
            proposed_event: None,
        };
    }

    let proposed_event = detect_meeting_proposal(&combined, summary);
    let urgency_score = if proposed_event.is_some() { 92 } else { 80 };
    AiRankingPayload {
        class: NotificationClass::Action,
        urgency_score,
        suggested_reply: true,
        proposed_event,
    }
}

fn detect_meeting_proposal(text_lower: &str, sender: &str) -> Option<ProposedCalendarEvent> {
    if !(text_lower.contains("meet") || text_lower.contains("sync") || text_lower.contains("call")) {
        return None;
    }
    let words: Vec<&str> = text_lower.split_whitespace().collect();
    for pair in words.windows(2) {
        if pair[0] == "at" {
            let cleaned = pair[1].trim_matches(|c: char| !c.is_ascii_digit() && c != ':');
            if !cleaned.is_empty() {
                let time_label = if cleaned.contains(':') {
                    cleaned.to_string()
                } else if let Ok(h) = cleaned.parse::<u32>() {
                    let h24 = if h <= 11 && text_lower.contains("meet") { h + 12 } else { h };
                    format!("{h24:02}:00")
                } else {
                    continue;
                };
                return Some(ProposedCalendarEvent {
                    title: format!("Meet {sender}"),
                    button_label: format!("Confirm (Add {time_label} to Future)"),
                    time_label,
                });
            }
        }
    }
    None
}

/// Time-decayed urgency score: Live/Action stay elevated; completed or aged items decay smoothly.
pub fn compute_effective_score(n: &HubNotification, now_unix: i64) -> f32 {
    let age_mins = ((now_unix - n.created_at_unix).max(0) as f32) / 60.0;
    let decay_per_hour = match n.class {
        NotificationClass::Live => 20.0,
        NotificationClass::Action => 6.0,
        NotificationClass::System => 8.0,
        NotificationClass::Passive => 12.0,
    };
    let mut score = (n.base_urgency as f32) - (age_mins / 60.0) * decay_per_hour;
    if n.replied || n.confirmed {
        score -= 45.0;
    }
    score.clamp(0.0, 100.0)
}

/// Partition notifications into `NOW · TODAY` vs `EARLIER` (non-chronological semantic decay).
pub fn classify_section(n: &HubNotification, now_unix: i64) -> HubSection {
    if n.replied || n.confirmed {
        return HubSection::Earlier;
    }
    let age_secs = (now_unix - n.created_at_unix).max(0);
    let score = compute_effective_score(n, now_unix);
    if score < 50.0 || (n.class == NotificationClass::Passive && age_secs >= 7200) {
        HubSection::Earlier
    } else {
        HubSection::NowToday
    }
}

/// Sort notifications by semantic urgency score descending (never pure chronological order).
pub fn sort_hub_notifications(items: &mut [HubNotification], now_unix: i64) {
    for item in items.iter_mut() {
        item.effective_score = compute_effective_score(item, now_unix);
    }
    items.sort_by(|a, b| {
        b.effective_score
            .partial_cmp(&a.effective_score)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| b.created_at_unix.cmp(&a.created_at_unix))
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranks_live_and_action_above_newer_passive_and_decays_confirmed_items() {
        let now = 1_700_010_000;
        let uber = HubNotification {
            id: 1,
            app_name: "Uber".into(),
            summary: "Uber".into(),
            body: "Driver arriving in 2 mins".into(),
            class: NotificationClass::Live,
            base_urgency: 98,
            effective_score: 0.0,
            created_at_unix: now - 180,
            replied: false,
            confirmed: false,
            dismissed: false,
            inline_reply_supported: false,
            proposed_event: None,
            source: NotificationSource::Flatpak,
        };
        let alex = HubNotification {
            id: 2,
            app_name: "Messages".into(),
            summary: "Alex M.".into(),
            body: "Sure, let's meet at 8.".into(),
            class: NotificationClass::Action,
            base_urgency: 92,
            effective_score: 0.0,
            created_at_unix: now - 480,
            replied: false,
            confirmed: false,
            dismissed: false,
            inline_reply_supported: true,
            proposed_event: deterministic_fallback_rank("Messages", "Alex M.", "Sure, let's meet at 8.").proposed_event,
            source: NotificationSource::Native,
        };
        let ali = HubNotification {
            id: 3,
            app_name: "AliExpress".into(),
            summary: "AliExpress".into(),
            body: "Package out for delivery".into(),
            class: NotificationClass::Passive,
            base_urgency: 42,
            effective_score: 0.0,
            created_at_unix: now - 30, // Newer than Uber & Alex, yet ranks lower!
            replied: false,
            confirmed: false,
            dismissed: false,
            inline_reply_supported: false,
            proposed_event: None,
            source: NotificationSource::Browser,
        };

        let mut list = vec![ali.clone(), alex.clone(), uber.clone()];
        sort_hub_notifications(&mut list, now);
        assert_eq!(list[0].id, 1);
        assert_eq!(list[1].id, 2);
        assert_eq!(list[2].id, 3);
        assert_eq!(classify_section(&list[0], now), HubSection::NowToday);
        assert_eq!(classify_section(&list[2], now), HubSection::Earlier);

        let mut confirmed_alex = alex;
        confirmed_alex.confirmed = true;
        assert_eq!(classify_section(&confirmed_alex, now), HubSection::Earlier);
    }
}
