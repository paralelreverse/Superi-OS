//! Conversation state, collapsible local tool-execution trace, pending confirmation
//! state, and persistent thread storage (`~/.local/share/ultima/assistant/threads.json`).

use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use ultima_ai_harness::executor::{QuickActionSpec, ToolExecutionContext};
use ultima_ai_harness::thinking::SuspendedToolLoop;
use ultima_ai_harness::web_search::WebSource;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuickAction {
    pub id: String,
    pub label: String,
    pub target: String,
    #[serde(default)]
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action_id: Option<String>,
    #[serde(default)]
    pub params_json: String,
}

impl QuickAction {
    pub fn from_spec(spec: QuickActionSpec) -> Self {
        let id = spec
            .action_id
            .clone()
            .or_else(|| spec.app.clone())
            .unwrap_or_else(|| spec.kind.clone());
        Self {
            id,
            label: spec.label,
            target: spec.target,
            kind: spec.kind,
            app: spec.app,
            action_id: spec.action_id,
            params_json: spec.params_json,
        }
    }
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
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sources: Vec<WebSource>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub images: Vec<PathBuf>,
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

/// Paused model-requested state-changing tool call awaiting explicit user approval in the UI.
#[derive(Debug, Clone)]
pub struct PendingDestructiveCall {
    pub tool_name: String,
    pub summary: String,
    pub suspended: SuspendedToolLoop,
    pub context: ToolExecutionContext,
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
        let path = std::env::temp_dir().join(format!(
            "ultima_assistant_threads_{}.json",
            std::process::id()
        ));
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
                kind: "open_app".into(),
                app: Some("FreeCAD".into()),
                action_id: None,
                params_json: String::new(),
            }],
            sources: vec![WebSource {
                index: 1,
                title: "FreeCAD Docs".into(),
                url: "https://wiki.freecad.org".into(),
            }],
            images: vec![PathBuf::from("/tmp/chart.png")],
        });
        save_threads(&path, &[t]).unwrap();
        let loaded = load_threads(&path);
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].title, "Assembly Draft");
        assert_eq!(loaded[0].messages[0].actions[0].label, "Open in FreeCAD");
        assert_eq!(loaded[0].messages[0].sources.len(), 1);
        assert_eq!(loaded[0].messages[0].images.len(), 1);
        let _ = fs::remove_file(&path);
    }

    #[test]
    fn loads_legacy_threads_without_quick_action_automation_fields() {
        let legacy = r#"[{
            "id": "t1",
            "title": "Old",
            "date_label": "Yesterday",
            "messages": [{
                "is_user": false,
                "text": "Found it",
                "trace": null,
                "actions": [{"id": "files_search", "label": "Show in Files", "target": "/home/u"}]
            }]
        }]"#;
        let parsed: Vec<ChatThread> = serde_json::from_str(legacy).unwrap();
        assert_eq!(parsed[0].messages[0].actions[0].label, "Show in Files");
        assert_eq!(parsed[0].messages[0].actions[0].kind, "");
        assert!(parsed[0].messages[0].sources.is_empty());
        assert!(parsed[0].messages[0].images.is_empty());
    }
}
