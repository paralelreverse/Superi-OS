//! Conversation state, collapsible local tool-execution trace, pending destructive-call
//! confirmation, and persistent thread storage (`~/.local/share/ultima/assistant/threads.json`).

use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuickAction {
    pub id: String,
    pub label: String,
    pub target: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolTrace {
    pub duration_display: String,
    pub expanded: bool,
    pub steps: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConversationMessage {
    pub is_user: bool,
    pub text: String,
    pub trace: Option<ToolTrace>,
    pub actions: Vec<QuickAction>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatThread {
    pub id: String,
    pub title: String,
    pub date_label: String,
    pub messages: Vec<ConversationMessage>,
}

impl ChatThread {
    pub fn new_empty(id: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            title: "New Chat".into(),
            date_label: "Today".into(),
            messages: Vec::new(),
        }
    }
}

/// Queued destructive MCP tool call awaiting explicit user approval in the UI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingDestructiveCall {
    pub tool_name: String,
    pub prompt: String,
}

pub fn default_threads_path() -> PathBuf {
    let base = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
        .unwrap_or_else(|| PathBuf::from("/tmp"));
    base.join("ultima/assistant/threads.json")
}

pub fn load_threads(path: &Path) -> Vec<ChatThread> {
    let parsed: Vec<ChatThread> = fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();
    if parsed.is_empty() {
        vec![ChatThread::new_empty("thread-1")]
    } else {
        parsed
    }
}

pub fn save_threads(path: &Path, threads: &[ChatThread]) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("json.tmp");
    let json = serde_json::to_string_pretty(threads).unwrap_or_else(|_| "[]".into());
    fs::write(&tmp, json)?;
    fs::rename(&tmp, path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrips_persistent_chat_threads_atomically() {
        let path = std::env::temp_dir().join(format!("ultima_assistant_threads_{}.json", std::process::id()));
        let _ = fs::remove_file(&path);
        let mut t = ChatThread::new_empty("thread-9");
        t.title = "Assembly Draft".into();
        t.messages.push(ConversationMessage {
            is_user: true,
            text: "Find bracket".into(),
            trace: None,
            actions: vec![QuickAction {
                id: "open_freecad".into(),
                label: "Open in FreeCAD".into(),
                target: "/tmp/bracket.fcstd".into(),
            }],
        });
        save_threads(&path, &[t]).unwrap();
        let loaded = load_threads(&path);
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].title, "Assembly Draft");
        assert_eq!(loaded[0].messages[0].actions[0].label, "Open in FreeCAD");
        let _ = fs::remove_file(&path);
    }
}
