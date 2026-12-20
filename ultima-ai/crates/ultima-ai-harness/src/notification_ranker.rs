//! `org.ultima.AI.RankNotification` — Semantic notification importance & urgency
//! classifier combining fast deterministic rules with optional local `LFM3-VL`
//! (`--reasoning off`, 600 ms timeout) refinement for ambiguous `Action` items and
//! predictive calendar confirmation (`Confirm (Add HH:MM to Future)`).

use serde::{Deserialize, Serialize};
use std::fs;
use std::time::Duration;
use zbus::interface;

pub const LLM_RANK_TIMEOUT: Duration = Duration::from_millis(600);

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
    if combined.contains("arriving in")
        || combined.contains("incoming call")
        || app.contains("uber")
    {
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
    let words: Vec<&str> = text_lower.split_whitespace().collect();
    for pair in words.windows(2) {
        if pair[0] == "at" {
            let cleaned = pair[1].trim_matches(|c: char| !c.is_ascii_digit() && c != ':');
            if !cleaned.is_empty() {
                let formatted = if cleaned.contains(':') {
                    cleaned.to_string()
                } else if let Ok(h) = cleaned.parse::<u32>() {
                    let h24 = if h <= 11 && text_lower.contains("meet") {
                        h + 12
                    } else {
                        h
                    };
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

#[derive(Debug, Deserialize)]
struct LlmRankingPatch {
    class: Option<NotificationClass>,
    urgency_score: Option<u8>,
    suggested_reply: Option<bool>,
}

/// Parse an optional JSON classification refinement emitted by local `LFM3-VL`.
pub fn parse_llm_ranking_json(raw: &str, base: &NotificationRanking) -> Option<NotificationRanking> {
    let start = raw.find('{')?;
    let end = raw.rfind('}')?;
    let slice = raw.get(start..=end)?;
    let patch: LlmRankingPatch = serde_json::from_str(slice).ok()?;
    Some(NotificationRanking {
        class: patch.class.unwrap_or(base.class),
        urgency_score: patch.urgency_score.map(|s| s.min(100)).unwrap_or(base.urgency_score),
        suggested_reply: patch.suggested_reply.unwrap_or(base.suggested_reply),
        proposed_event: base.proposed_event.clone(),
    })
}

fn is_ai_master_enabled() -> bool {
    dirs::config_dir()
        .map(|c| c.join("ultima/settings.json"))
        .and_then(|p| fs::read_to_string(p).ok())
        .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
        .and_then(|v| v.get("ai_master_enabled")?.as_bool())
        .unwrap_or(true)
}

#[derive(Serialize)]
struct RankChatRequest<'a> {
    model: &'a str,
    messages: Vec<serde_json::Value>,
    max_tokens: u32,
    temperature: f32,
    reasoning: bool,
}

#[derive(Deserialize)]
struct RankChatResponse {
    choices: Vec<RankChoice>,
}

#[derive(Deserialize)]
struct RankChoice {
    message: RankMsg,
}

#[derive(Deserialize)]
struct RankMsg {
    content: String,
}

async fn refine_with_local_llm(
    endpoint: &str,
    app_name: &str,
    summary: &str,
    body: &str,
    base: &NotificationRanking,
) -> Option<NotificationRanking> {
    let client = reqwest::Client::builder()
        .timeout(LLM_RANK_TIMEOUT)
        .build()
        .ok()?;
    let prompt = format!(
        "Classify notification JSON only {{\"class\":\"Live|Action|System|Passive\",\"urgency_score\":0..100,\"suggested_reply\":true|false}}.\nApp: {app_name}\nTitle: {summary}\nBody: {body}"
    );
    let req = RankChatRequest {
        model: "lfm3-vl",
        messages: vec![serde_json::json!({"role": "user", "content": prompt})],
        max_tokens: 64,
        temperature: 0.0,
        reasoning: false,
    };
    let resp = client
        .post(format!("{endpoint}/v1/chat/completions"))
        .json(&req)
        .send()
        .await
        .ok()?;
    let parsed: RankChatResponse = resp.json().await.ok()?;
    let content = parsed.choices.first()?.message.content.as_str();
    parse_llm_ranking_json(content, base)
}

/// Rank with fast deterministic rules, optionally refining ambiguous `Action` items via local
/// `LFM3-VL` within a strict 600 ms timeout when `ai_master_enabled` is true.
pub async fn rank_notification_hybrid(
    endpoint: &str,
    app_name: &str,
    summary: &str,
    body: &str,
) -> NotificationRanking {
    let base = rank_notification_fast(app_name, summary, body);
    if base.class == NotificationClass::Action
        && base.proposed_event.is_none()
        && is_ai_master_enabled()
    {
        if let Ok(Some(refined)) = tokio::time::timeout(
            LLM_RANK_TIMEOUT,
            refine_with_local_llm(endpoint, app_name, summary, body, &base),
        )
        .await
        {
            return refined;
        }
    }
    base
}

/// D-Bus service object exposing `org.ultima.AI.RankNotification` for `The Hub`.
pub struct NotificationRankerService {
    ai_endpoint: String,
}

impl Default for NotificationRankerService {
    fn default() -> Self {
        Self {
            ai_endpoint: std::env::var("ULTIMA_AI_ENDPOINT")
                .unwrap_or_else(|_| "http://127.0.0.1:11435".to_string()),
        }
    }
}

#[interface(name = "org.ultima.AI.RankNotification")]
impl NotificationRankerService {
    async fn rank(&self, app_name: &str, summary: &str, body: &str) -> String {
        let ranking = rank_notification_hybrid(&self.ai_endpoint, app_name, summary, body).await;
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

    #[test]
    fn parses_llm_ranking_json_patch_safely() {
        let base = rank_notification_fast("Mail", "Newsletter", "Weekly digest");
        let refined = parse_llm_ranking_json(
            "Sure! {\"class\":\"Passive\",\"urgency_score\":25,\"suggested_reply\":false}",
            &base,
        )
        .unwrap();
        assert_eq!(refined.class, NotificationClass::Passive);
        assert_eq!(refined.urgency_score, 25);
        assert!(!refined.suggested_reply);
        assert!(parse_llm_ranking_json("not json", &base).is_none());
    }
}
