//! Urgency ranking + time-decay engine for The Hub (`org.ultima.Hub`).
//!
//! Every notification is ranked instantly by deterministic rules that read the
//! freedesktop hints (`urgency`, `category`, `desktop-entry`) and the text. When
//! `ultima-ai`'s `org.ultima.AI.RankNotification` answers in time, its verdict
//! refines the score afterwards; it never delays or drops a notification.

use crate::capture::{HubAction, IncomingNotification};
use chrono::{Datelike, Duration, Local, NaiveDate, NaiveTime, Timelike};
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
    /// Real-time events: a ride arriving, an incoming call, a critical alarm.
    Live,
    /// Human messages that may need a reply or a calendar confirmation.
    Action,
    /// OS and hardware notices.
    System,
    /// Everything else: deliveries, sync results, promotions.
    Passive,
}

impl NotificationClass {
    pub fn category(self) -> HubCategory {
        match self {
            NotificationClass::Action => HubCategory::Messages,
            NotificationClass::Live | NotificationClass::Passive => HubCategory::Alerts,
            NotificationClass::System => HubCategory::System,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum NotificationSource {
    #[default]
    Native,
    Flatpak,
    BottlesWine,
    Browser,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProposedCalendarEvent {
    pub title: String,
    /// `HH:MM`, 24-hour.
    pub time_label: String,
    pub button_label: String,
    /// `YYYY-MM-DD`. Missing when the proposal came from an older ranker; the
    /// daemon then picks today, or tomorrow if the time has already passed.
    #[serde(default)]
    pub date: Option<String>,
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
    /// True only when the sending app offered the `inline-reply` action.
    pub inline_reply_supported: bool,
    pub proposed_event: Option<ProposedCalendarEvent>,
    pub source: NotificationSource,
    /// Icon name or file path: `app_icon`, else `image-path`, else `desktop-entry`.
    #[serde(default)]
    pub app_icon: String,
    #[serde(default)]
    pub desktop_entry: Option<String>,
    /// freedesktop urgency: 0 low, 1 normal, 2 critical.
    #[serde(default = "default_urgency")]
    pub urgency: u8,
    /// Actions the app offered, without `default` and `inline-reply`.
    #[serde(default)]
    pub actions: Vec<HubAction>,
    #[serde(default)]
    pub has_default_action: bool,
    #[serde(default)]
    pub reply_placeholder: Option<String>,
    /// The user invoked one of the app's actions.
    #[serde(default)]
    pub actioned: bool,
    #[serde(default)]
    pub resident: bool,
    #[serde(default)]
    pub transient: bool,
    /// The AI ranker has refined this item.
    #[serde(default)]
    pub ai_ranked: bool,
}

fn default_urgency() -> u8 {
    1
}

impl HubNotification {
    pub fn completed(&self) -> bool {
        self.replied || self.confirmed || self.actioned
    }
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

/// How long the AI ranker may take before its answer is ignored.
pub const AI_RANK_TIMEOUT: std::time::Duration = std::time::Duration::from_millis(1500);

/// Ask `ultima-ai` for a ranking. Returns `None` when it is not running, too slow
/// or answers with something unreadable.
pub async fn query_ai_ranker(
    conn: &zbus::Connection,
    app_name: &str,
    summary: &str,
    body: &str,
) -> Option<AiRankingPayload> {
    let call = async {
        let proxy = AiNotificationRankerProxy::new(conn).await.ok()?;
        let json = proxy.rank(app_name, summary, body).await.ok()?;
        serde_json::from_str::<AiRankingPayload>(&json).ok()
    };
    tokio::time::timeout(AI_RANK_TIMEOUT, call).await.ok().flatten()
}

/// Kept for callers that only have text (the Bottles bridge inbox).
pub async fn rank_notification_with_fallback(
    app_name: &str,
    summary: &str,
    body: &str,
) -> AiRankingPayload {
    if let Ok(conn) = zbus::Connection::session().await {
        if let Some(ai) = query_ai_ranker(&conn, app_name, summary, body).await {
            return ai;
        }
    }
    deterministic_fallback_rank(app_name, summary, body)
}

const MESSAGING_APPS: &[&str] = &[
    "messages", "signal", "telegram", "discord", "slack", "whatsapp", "element", "fractal",
    "thunderbird", "geary", "evolution", "mail", "teams", "skype", "matrix", "chatty", "dino",
    "gajim", "zulip", "mattermost", "kdeconnect", "kde connect", "beeper", "nheko", "tuba",
];

const SYSTEM_APPS: &[&str] = &[
    "system", "cosmic-settings", "cosmic-store", "networkmanager", "network", "bluetooth",
    "power", "upower", "software", "updates", "bootc", "greenboot", "ultima os", "udisks", "disks",
    "printer", "cups", "pipewire", "flatpak",
];

fn has_word(haystack: &str, needles: &[&str]) -> bool {
    needles.iter().any(|n| haystack.contains(n))
}

/// Rank with the freedesktop hints taken into account. Pure; used for the
/// instant first ranking of every captured notification.
pub fn rank_incoming(n: &IncomingNotification) -> AiRankingPayload {
    let app = format!(
        "{} {}",
        n.app_name.to_lowercase(),
        n.desktop_entry.as_deref().unwrap_or("").to_lowercase()
    );
    let category = n.category.as_deref().unwrap_or("").to_lowercase();
    let text = format!("{} {}", n.summary, n.body).to_lowercase();

    let mut ranking = if category.starts_with("call") || text.contains("incoming call") {
        AiRankingPayload {
            class: NotificationClass::Live,
            urgency_score: 98,
            suggested_reply: false,
            proposed_event: None,
        }
    } else if category.starts_with("im") || category.starts_with("email") || has_word(&app, MESSAGING_APPS) {
        AiRankingPayload {
            class: NotificationClass::Action,
            urgency_score: 80,
            suggested_reply: true,
            proposed_event: None,
        }
    } else if category.starts_with("device")
        || category.starts_with("network")
        || category.starts_with("presence")
        || has_word(&app, SYSTEM_APPS)
        || app.contains("com.system76.cosmic")
    {
        AiRankingPayload {
            class: NotificationClass::System,
            urgency_score: 55,
            suggested_reply: false,
            proposed_event: None,
        }
    } else {
        deterministic_fallback_rank(&n.app_name, &n.summary, &n.body)
    };

    if ranking.class != NotificationClass::System && ranking.class != NotificationClass::Live {
        if ranking.proposed_event.is_none() {
            ranking.proposed_event = detect_meeting_proposal(&text, &n.summary, Local::now().naive_local());
        }
        if ranking.proposed_event.is_some() {
            ranking.class = NotificationClass::Action;
            ranking.urgency_score = ranking.urgency_score.max(92);
        }
    }

    match n.urgency {
        2 => ranking.urgency_score = ranking.urgency_score.max(95),
        0 => ranking.urgency_score = ranking.urgency_score.min(40),
        _ => {}
    }
    ranking
}

/// Text-only rules, shared with the bridge inbox. Unknown senders are passive
/// alerts, never messages, so the Messages pill only holds real conversations.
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

    if app == "system"
        || combined.contains("atomic os update")
        || combined.contains("battery")
        || combined.contains("update ready")
    {
        return AiRankingPayload {
            class: NotificationClass::System,
            urgency_score: 55,
            suggested_reply: false,
            proposed_event: None,
        };
    }

    let proposed_event = detect_meeting_proposal(&combined, summary, Local::now().naive_local());
    if proposed_event.is_some() || has_word(&app, MESSAGING_APPS) {
        return AiRankingPayload {
            class: NotificationClass::Action,
            urgency_score: if proposed_event.is_some() { 92 } else { 80 },
            suggested_reply: true,
            proposed_event,
        };
    }

    AiRankingPayload {
        class: NotificationClass::Passive,
        urgency_score: 60,
        suggested_reply: false,
        proposed_event: None,
    }
}

/// Merge the AI verdict into the instant ranking. Hints the app sent explicitly
/// (critical urgency, a call or message category) keep their class; the AI may
/// still move the score and add a calendar proposal.
pub fn merge_ai_ranking(instant: &AiRankingPayload, ai: &AiRankingPayload, n: &IncomingNotification) -> AiRankingPayload {
    let explicit = n.urgency == 2 || n.category.as_deref().is_some_and(|c| !c.is_empty());
    let mut merged = if explicit {
        AiRankingPayload {
            class: instant.class,
            urgency_score: ai.urgency_score.clamp(
                instant.urgency_score.saturating_sub(15),
                instant.urgency_score.saturating_add(15).min(100),
            ),
            suggested_reply: instant.suggested_reply,
            proposed_event: instant.proposed_event.clone(),
        }
    } else {
        ai.clone()
    };
    if merged.proposed_event.is_none() {
        merged.proposed_event = ai.proposed_event.clone().or_else(|| instant.proposed_event.clone());
    }
    if n.urgency == 2 {
        merged.urgency_score = merged.urgency_score.max(95);
    }
    merged
}

const WEEKDAYS: &[(&str, chrono::Weekday)] = &[
    ("monday", chrono::Weekday::Mon),
    ("tuesday", chrono::Weekday::Tue),
    ("wednesday", chrono::Weekday::Wed),
    ("thursday", chrono::Weekday::Thu),
    ("friday", chrono::Weekday::Fri),
    ("saturday", chrono::Weekday::Sat),
    ("sunday", chrono::Weekday::Sun),
];

/// Parse a clock time that follows "at"/"@": `8`, `8pm`, `8 pm`, `8:30`, `20:00`.
fn parse_time_token(token: &str, next: Option<&str>, text_lower: &str) -> Option<NaiveTime> {
    let cleaned: String = token
        .trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != ':')
        .to_string();
    let (digits, suffix) = match cleaned.find(|c: char| c.is_ascii_alphabetic()) {
        Some(i) => (cleaned[..i].to_string(), cleaned[i..].to_string()),
        None => (cleaned.clone(), String::new()),
    };
    let next_clean = next
        .map(|w| w.trim_matches(|c: char| !c.is_ascii_alphabetic()).to_string())
        .unwrap_or_default();
    let meridiem = if suffix == "pm" || suffix == "p" || (suffix.is_empty() && next_clean == "pm") {
        Some(true)
    } else if suffix == "am" || suffix == "a" || (suffix.is_empty() && next_clean == "am") {
        Some(false)
    } else if suffix.is_empty() || suffix == "h" {
        None
    } else {
        return None;
    };

    let (h, m) = match digits.split_once(':') {
        Some((h, m)) => (h.parse::<u32>().ok()?, m.parse::<u32>().ok()?),
        None => (digits.parse::<u32>().ok()?, 0),
    };
    if h > 23 || m > 59 {
        return None;
    }
    let h24 = match meridiem {
        Some(true) if h < 12 => h + 12,
        Some(false) if h == 12 => 0,
        Some(_) => h,
        None if h == 0 || h >= 12 => h,
        None => {
            let evening = ["tonight", "evening", "dinner", "drinks", "meet"]
                .iter()
                .any(|w| text_lower.contains(w));
            if h <= 7 || evening {
                h + 12
            } else {
                h
            }
        }
    };
    NaiveTime::from_hms_opt(h24 % 24, m, 0)
}

/// Spot "let's meet at 8" style proposals and turn them into a dated event.
pub fn detect_meeting_proposal(
    text_lower: &str,
    sender: &str,
    now: chrono::NaiveDateTime,
) -> Option<ProposedCalendarEvent> {
    let triggers = ["meet", "sync", "call", "dinner", "lunch", "appointment", "see you"];
    if !triggers.iter().any(|t| text_lower.contains(t)) {
        return None;
    }
    let words: Vec<&str> = text_lower.split_whitespace().collect();
    let mut time = None;
    for (i, w) in words.iter().enumerate() {
        if *w == "at" || *w == "@" {
            if let Some(tok) = words.get(i + 1) {
                if let Some(t) = parse_time_token(tok, words.get(i + 2).copied(), text_lower) {
                    time = Some(t);
                    break;
                }
            }
        }
    }
    let time = time?;

    let today = now.date();
    let date = if text_lower.contains("tomorrow") {
        today + Duration::days(1)
    } else if let Some((_, wd)) = WEEKDAYS.iter().find(|(name, _)| text_lower.contains(name)) {
        let ahead = (wd.num_days_from_monday() as i64 - today.weekday().num_days_from_monday() as i64 + 7) % 7;
        today + Duration::days(if ahead == 0 && time <= now.time() { 7 } else { ahead })
    } else if time <= now.time() && !text_lower.contains("today") && !text_lower.contains("tonight") {
        today + Duration::days(1)
    } else {
        today
    };

    let time_label = format!("{:02}:{:02}", time.hour(), time.minute());
    let when = if date == today {
        time_label.clone()
    } else if date == today + Duration::days(1) {
        format!("tomorrow {time_label}")
    } else {
        format!("{} {time_label}", date.format("%a"))
    };
    let who = sender.trim();
    Some(ProposedCalendarEvent {
        title: if who.is_empty() { "Meeting".into() } else { format!("Meet {who}") },
        button_label: format!("Confirm (Add {when} to Future)"),
        time_label,
        date: Some(date.format("%Y-%m-%d").to_string()),
    })
}

/// Resolve the proposal's date, for proposals without one (older rankers).
pub fn proposal_date(p: &ProposedCalendarEvent, now: chrono::NaiveDateTime) -> NaiveDate {
    if let Some(d) = p.date.as_deref().and_then(|d| NaiveDate::parse_from_str(d, "%Y-%m-%d").ok()) {
        return d;
    }
    match NaiveTime::parse_from_str(&p.time_label, "%H:%M") {
        Ok(t) if t <= now.time() => now.date() + Duration::days(1),
        _ => now.date(),
    }
}

/// Time-decayed urgency score: live items fade fast, messages slowly; completed
/// items (replied, confirmed, acted on) drop sharply.
pub fn compute_effective_score(n: &HubNotification, now_unix: i64) -> f32 {
    let age_mins = ((now_unix - n.created_at_unix).max(0) as f32) / 60.0;
    let decay_per_hour = match n.class {
        NotificationClass::Live => 20.0,
        NotificationClass::Action => 6.0,
        NotificationClass::System => 8.0,
        NotificationClass::Passive => 12.0,
    };
    let mut score = (n.base_urgency as f32) - (age_mins / 60.0) * decay_per_hour;
    if n.completed() {
        score -= 45.0;
    }
    score.clamp(0.0, 100.0)
}

/// `NOW · TODAY` versus `EARLIER`: decided by the decayed score, not by the clock,
/// except that nothing from a previous day stays in `NOW · TODAY`.
pub fn classify_section(n: &HubNotification, now_unix: i64) -> HubSection {
    if n.completed() {
        return HubSection::Earlier;
    }
    let age_secs = (now_unix - n.created_at_unix).max(0);
    if n.urgency == 2 && age_secs < 24 * 3600 {
        return HubSection::NowToday;
    }
    let score = compute_effective_score(n, now_unix);
    if score < 50.0 || (n.class == NotificationClass::Passive && age_secs >= 7200) || age_secs >= 18 * 3600 {
        HubSection::Earlier
    } else {
        HubSection::NowToday
    }
}

/// Sort by decayed urgency, newest first on ties; never purely chronological.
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

/// Short age label for cards: `now`, `3m`, `2h`, `Mon`.
pub fn age_label(created_at_unix: i64, now_unix: i64) -> String {
    let secs = (now_unix - created_at_unix).max(0);
    if secs < 60 {
        "now".into()
    } else if secs < 3600 {
        format!("{}m", secs / 60)
    } else if secs < 24 * 3600 {
        format!("{}h", secs / 3600)
    } else {
        chrono::DateTime::from_timestamp(created_at_unix, 0)
            .map(|d| d.with_timezone(&Local).format("%a").to_string())
            .unwrap_or_else(|| format!("{}d", secs / 86400))
    }
}

#[cfg(test)]
pub(crate) fn test_notification(id: u32, class: NotificationClass, urgency: u8, age_secs: i64, now: i64) -> HubNotification {
    HubNotification {
        id,
        app_name: "App".into(),
        summary: "Summary".into(),
        body: "Body".into(),
        class,
        base_urgency: urgency,
        effective_score: 0.0,
        created_at_unix: now - age_secs,
        replied: false,
        confirmed: false,
        dismissed: false,
        inline_reply_supported: false,
        proposed_event: None,
        source: NotificationSource::Native,
        app_icon: String::new(),
        desktop_entry: None,
        urgency: 1,
        actions: Vec::new(),
        has_default_action: false,
        reply_placeholder: None,
        actioned: false,
        resident: false,
        transient: false,
        ai_ranked: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveDateTime;

    fn at(s: &str) -> NaiveDateTime {
        NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M").unwrap()
    }

    #[test]
    fn ranks_live_and_action_above_newer_passive_and_decays_confirmed_items() {
        let now = 1_700_010_000;
        let uber = test_notification(1, NotificationClass::Live, 98, 180, now);
        let mut alex = test_notification(2, NotificationClass::Action, 92, 480, now);
        alex.proposed_event = detect_meeting_proposal("sure, let's meet at 8.", "Alex M.", at("2026-12-20 10:00"));
        let ali = test_notification(3, NotificationClass::Passive, 42, 30, now);

        let mut list = vec![ali, alex.clone(), uber];
        sort_hub_notifications(&mut list, now);
        assert_eq!(list.iter().map(|n| n.id).collect::<Vec<_>>(), vec![1, 2, 3]);
        assert_eq!(classify_section(&list[0], now), HubSection::NowToday);
        assert_eq!(classify_section(&list[2], now), HubSection::Earlier);

        alex.confirmed = true;
        assert_eq!(classify_section(&alex, now), HubSection::Earlier);
    }

    #[test]
    fn critical_items_stay_in_now_and_old_items_decay_to_earlier() {
        let now = 1_700_010_000;
        let mut crit = test_notification(1, NotificationClass::System, 55, 5 * 3600, now);
        crit.urgency = 2;
        assert_eq!(classify_section(&crit, now), HubSection::NowToday);
        let old_msg = test_notification(2, NotificationClass::Action, 95, 20 * 3600, now);
        assert_eq!(classify_section(&old_msg, now), HubSection::Earlier);
    }

    #[test]
    fn proposal_parses_times_and_dates() {
        let p = detect_meeting_proposal("sure, let's meet at 8.", "Alex M.", at("2026-12-20 10:00")).unwrap();
        assert_eq!(p.time_label, "20:00");
        assert_eq!(p.date.as_deref(), Some("2026-12-20"));
        assert_eq!(p.button_label, "Confirm (Add 20:00 to Future)");

        let p = detect_meeting_proposal("call tomorrow at 9:30am?", "Sam", at("2026-12-20 10:00")).unwrap();
        assert_eq!(p.time_label, "09:30");
        assert_eq!(p.date.as_deref(), Some("2026-12-21"));
        assert_eq!(p.button_label, "Confirm (Add tomorrow 09:30 to Future)");

        // 2026-12-20 is a Sunday; "friday" is five days ahead.
        let p = detect_meeting_proposal("lunch on friday at 12:15", "Kim", at("2026-12-20 10:00")).unwrap();
        assert_eq!(p.date.as_deref(), Some("2026-12-25"));

        // The time has passed today, so it means tomorrow.
        let p = detect_meeting_proposal("sync at 9 am", "Ops", at("2026-12-20 10:00")).unwrap();
        assert_eq!(p.date.as_deref(), Some("2026-12-21"));

        assert!(detect_meeting_proposal("your parcel arrives at 8", "DHL", at("2026-12-20 10:00")).is_none());
        assert!(detect_meeting_proposal("let's meet at noonish", "X", at("2026-12-20 10:00")).is_none());
    }

    #[test]
    fn hints_drive_the_class() {
        let mut n = IncomingNotification::test("Firefox", "GitHub", "Build passed");
        assert_eq!(rank_incoming(&n).class, NotificationClass::Passive);
        n.category = Some("im.received".into());
        assert_eq!(rank_incoming(&n).class, NotificationClass::Action);
        n.category = Some("device.added".into());
        assert_eq!(rank_incoming(&n).class, NotificationClass::System);
        n.category = None;
        n.urgency = 2;
        assert!(rank_incoming(&n).urgency_score >= 95);

        let signal = IncomingNotification::test("Signal", "Alex", "hey");
        let r = rank_incoming(&signal);
        assert_eq!(r.class, NotificationClass::Action);
        assert!(r.suggested_reply);
    }

    #[test]
    fn ai_cannot_override_explicit_hints() {
        let mut n = IncomingNotification::test("Phone", "Mum", "Incoming call");
        n.category = Some("call.incoming".into());
        let instant = rank_incoming(&n);
        let ai = AiRankingPayload {
            class: NotificationClass::Passive,
            urgency_score: 10,
            suggested_reply: false,
            proposed_event: None,
        };
        let merged = merge_ai_ranking(&instant, &ai, &n);
        assert_eq!(merged.class, NotificationClass::Live);
        assert_eq!(merged.urgency_score, instant.urgency_score - 15);

        let plain = IncomingNotification::test("Some App", "Hello", "World");
        let merged = merge_ai_ranking(&rank_incoming(&plain), &ai, &plain);
        assert_eq!(merged.class, NotificationClass::Passive);
        assert_eq!(merged.urgency_score, 10);
    }

    #[test]
    fn age_labels() {
        assert_eq!(age_label(1000, 1030), "now");
        assert_eq!(age_label(1000, 1000 + 180), "3m");
        assert_eq!(age_label(1000, 1000 + 7300), "2h");
    }
}
