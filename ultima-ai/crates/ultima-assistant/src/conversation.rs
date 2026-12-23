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
    /// When the chat was started, in seconds since 1970. Older chats do not have it.
    #[serde(default)]
    pub started: i64,
    pub messages: Vec<ConversationMessage>,
}

impl ChatThread {
    pub fn new_empty(id: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            title: "New Chat".into(),
            date_label: String::new(),
            started: chrono::Local::now().timestamp(),
            messages: Vec::new(),
        }
    }

    /// Today, Yesterday, or the date.
    pub fn when(&self) -> String {
        use chrono::TimeZone;
        let Some(day) = chrono::Local.timestamp_opt(self.started, 0).single().filter(|_| self.started > 0) else {
            return self.date_label.clone();
        };
        match (chrono::Local::now().date_naive() - day.date_naive()).num_days() {
            0 => "Today".into(),
            1 => "Yesterday".into(),
            _ => day.format("%-d %B %Y").to_string(),
        }
    }
}

/// The first words of the question as the name of the chat.
pub fn title_for(question: &str) -> String {
    const LONGEST: usize = 40;
    let line = question.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.chars().count() <= LONGEST {
        return line;
    }
    let start: String = line.chars().take(LONGEST).collect();
    let whole_words = start.rsplit_once(' ').map_or(start.as_str(), |(words, _)| words);
    format!("{}…", whole_words.trim_end_matches([',', '.', ';', ':']))
}

/// The model writes Markdown, the window shows plain text. Without web pages there is nothing that
/// numbers such as [1] could point to.
pub fn plain_text(answer: &str, has_sources: bool) -> String {
    let mut out = Vec::new();
    let mut in_code = false;
    for line in answer.trim().lines() {
        if line.trim_start().starts_with("```") {
            in_code = !in_code;
            continue;
        }
        if in_code {
            out.push(line.to_string());
            continue;
        }
        let indent = &line[..line.len() - line.trim_start().len()];
        let body = line.trim_start();
        let heading = body.trim_start_matches('#');
        let body = if heading.len() < body.len() && heading.starts_with(' ') { heading.trim_start() } else { body };
        let mut body = match body.strip_prefix("- ").or_else(|| body.strip_prefix("* ")) {
            Some(point) => format!("• {point}"),
            None => body.to_string(),
        };
        body = body.replace("**", "").replace('`', "");
        if !has_sources {
            for n in 1..=9 {
                body = body.replace(&format!(" [{n}]"), "").replace(&format!("[{n}]"), "");
            }
        }
        out.push(format!("{indent}{body}"));
    }
    out.join("\n")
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
    fn names_a_chat_after_whole_words() {
        assert_eq!(title_for("Find my electricity bill"), "Find my electricity bill");
        assert_eq!(title_for("How much is my electricity bill and until when must I pay it?"), "How much is my electricity bill and…");
    }

    #[test]
    fn shows_markdown_as_plain_text() {
        let answer = "## Bill\n- **Total:** 84.20 EUR [1]\n  - `scan.txt`\n```\na = 2 ** 3  # x[1]\n```\nDone [2].";
        assert_eq!(plain_text(answer, false), "Bill\n• Total: 84.20 EUR\n  • scan.txt\na = 2 ** 3  # x[1]\nDone.");
        assert!(plain_text("Rain [1].", true).contains("[1]"));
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
