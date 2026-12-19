//! Conversation state, collapsible local tool-execution trace, and quick-action models
//! matching the Ultima Assistant reference mockup (Screenshot 4).

use serde::{Deserialize, Serialize};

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
