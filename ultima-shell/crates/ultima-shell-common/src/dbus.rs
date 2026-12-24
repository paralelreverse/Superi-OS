//! D-Bus contracts consumed by `ultima-shell` applets:
//! - `org.ultima.Search` (inline Start Menu search cards)
//! - `org.ultima.Assistant` (natural-language Start Menu Enter handoff)
//! - `org.freedesktop.login1` (Start Menu footer Power & Lock controls)

use serde::{Deserialize, Serialize};

pub const SEARCH_BUS_NAME: &str = "org.ultima.Search";
pub const SEARCH_OBJECT_PATH: &str = "/org/ultima/Search";

pub const ASSISTANT_BUS_NAME: &str = "org.ultima.Assistant";
pub const ASSISTANT_OBJECT_PATH: &str = "/org/ultima/Assistant";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SearchCategory {
    All,
    Docs,
    Photos,
    Audio,
    Videos,
}

impl SearchCategory {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Docs => "docs",
            Self::Photos => "photos",
            Self::Audio => "audio",
            Self::Videos => "videos",
        }
    }

    pub fn display_label(&self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Docs => "Docs",
            Self::Photos => "Photos",
            Self::Audio => "Audio / Songs",
            Self::Videos => "Videos",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HitAction {
    pub id: String,
    pub label: String,
    /// Optional playback jump offset in seconds (e.g. `Play from 0:28`).
    pub start_sec: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SearchHit {
    pub path: String,
    pub filename: String,
    pub category: SearchCategory,
    pub match_label: String,
    pub confidence_pct: u8,
    pub size_display: String,
    pub modified_display: String,
    pub snippet: String,
    pub start_sec: Option<u32>,
    pub end_sec: Option<u32>,
    pub tags: Vec<String>,
    pub people: Vec<String>,
    pub location: Option<String>,
    pub summary: Option<String>,
    pub thumbnail_path: Option<String>,
    pub actions: Vec<HitAction>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CategoryCounts {
    pub all: u32,
    pub docs: u32,
    pub photos: u32,
    pub audio: u32,
    pub videos: u32,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SearchResponse {
    pub query: String,
    pub counts: CategoryCounts,
    pub hits: Vec<SearchHit>,
    pub latency_ms: u32,
    /// The search model is still being loaded: asking again in a moment finds more.
    #[serde(default)]
    pub more_coming: bool,
}

/// D-Bus proxy to `ultima-searchd` (`org.ultima.Search`).
#[zbus::proxy(
    interface = "org.ultima.Search",
    default_service = "org.ultima.Search",
    default_path = "/org/ultima/Search"
)]
pub trait UltimaSearch {
    /// Returns JSON-serialized `SearchResponse` for low-overhead cross-language IPC.
    fn search(&self, query: &str, category: &str, limit: u32) -> zbus::Result<String>;
    fn set_tags(&self, path: &str, tags: Vec<String>) -> zbus::Result<bool>;
}

/// D-Bus proxy to `ultima-assistant` (`org.ultima.Assistant`).
#[zbus::proxy(
    interface = "org.ultima.Assistant",
    default_service = "org.ultima.Assistant",
    default_path = "/org/ultima/Assistant"
)]
pub trait UltimaAssistant {
    fn open_with_prompt(&self, prompt: &str) -> zbus::Result<()>;
}

/// Systemd logind session power/lock actions triggered strictly from the Start Menu footer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FooterPowerAction {
    Lock,
    Suspend,
    Reboot,
    PowerOff,
    /// Restart, and start Windows once.
    Windows,
}

/// Heuristic determining whether a Start Menu query is a natural-language question
/// that should hand off to Ultima Assistant on `Enter` when no direct app launch matches.
pub fn is_conversational_query(query: &str) -> bool {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return false;
    }
    if q.ends_with('?') {
        return true;
    }
    let prefixes = [
        "what ", "when ", "where ", "who ", "why ", "how ", "can you ", "please ", "find ",
        "tag ", "summarize ", "remind ", "schedule ", "set ", "ask ",
    ];
    prefixes.iter().any(|p| q.starts_with(p))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_conversational_queries_for_assistant_handoff() {
        assert!(is_conversational_query("what time is my sync tomorrow?"));
        assert!(is_conversational_query("tag chassis_bracket_v2.fcstd #engineering"));
        assert!(!is_conversational_query("firefox"));
        assert!(!is_conversational_query("chassis bracket design document"));
    }
}
