//! Canonical `org.ultima.Search` D-Bus response DTOs shared with `ultima-shell`
//! and `ultima-ai` MCP tools.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SearchCategory {
    All,
    Docs,
    Photos,
    Audio,
    Videos,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HitAction {
    pub id: String,
    pub label: String,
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

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct IndexStats {
    pub total_files: u64,
    pub total_chunks: u64,
    pub vec_enabled: bool,
}
