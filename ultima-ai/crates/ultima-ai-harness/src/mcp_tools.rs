//! Locked-down Siri-class Rust MCP tool harness (`rmcp` + `zbus` + `ashpd`).
//! Strictly whitelists ONLY 5 safe OS domains with deferred tool loading (`search_tools`)
//! so only 2-3 schemas enter the 2B model's context per turn, and enforces an explicit
//! UI confirmation gate before any destructive file action.

use serde::{Deserialize, Serialize};
use thiserror::Error;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ToolDomain {
    FileSystem,
    Applications,
    MediaAndAudio,
    SystemControls,
    CalendarAndAlarms,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct McpToolSpec {
    pub name: &'static str,
    pub domain: ToolDomain,
    pub description: &'static str,
    pub keywords: &'static [&'static str],
    pub destructive: bool,
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum McpHarnessError {
    #[error("Tool `{0}` is not in the locked-down Ultima OS whitelist")]
    ToolNotWhitelisted(String),
    #[error("Destructive action `{0}` requires explicit user confirmation in the UI")]
    ConfirmationRequired(String),
}

/// Strictly whitelisted Siri-class OS tools (zero shell/bash execution, zero GUI pixel clicking).
pub const WHITELISTED_TOOLS: &[McpToolSpec] = &[
    McpToolSpec {
        name: "files_search",
        domain: ToolDomain::FileSystem,
        description: "Search local files via org.ultima.Search metadata & FTS5 index",
        keywords: &["file", "find", "search", "document", "photo", "video", "song", "downloads"],
        destructive: false,
    },
    McpToolSpec {
        name: "files_tag",
        domain: ToolDomain::FileSystem,
        description: "Attach user.ultima.tags extended attributes to a local file",
        keywords: &["tag", "label", "organize", "xattr", "metadata", "file"],
        destructive: false,
    },
    McpToolSpec {
        name: "files_trash",
        domain: ToolDomain::FileSystem,
        description: "Move a file to XDG Trash (requires explicit UI confirmation)",
        keywords: &["delete", "trash", "remove", "file"],
        destructive: true,
    },
    McpToolSpec {
        name: "app_open",
        domain: ToolDomain::Applications,
        description: "Open or focus an installed application via desktop ID or org.ultima.AppAutomation",
        keywords: &["open", "launch", "focus", "app", "freecad", "firefox", "files"],
        destructive: false,
    },
    McpToolSpec {
        name: "media_control",
        domain: ToolDomain::MediaAndAudio,
        description: "Control MPRIS2 playback (play, pause, next, previous) and PipeWire volume",
        keywords: &["music", "play", "pause", "skip", "volume", "audio", "mute"],
        destructive: false,
    },
    McpToolSpec {
        name: "system_toggle",
        domain: ToolDomain::SystemControls,
        description: "Toggle Wi-Fi, Bluetooth, Brightness, or Do Not Disturb",
        keywords: &["wifi", "bluetooth", "brightness", "dnd", "do not disturb", "toggle"],
        destructive: false,
    },
    McpToolSpec {
        name: "calendar_events",
        domain: ToolDomain::CalendarAndAlarms,
        description: "Read or create events in Evolution Data Server (EDS)",
        keywords: &["calendar", "schedule", "sync", "meeting", "tomorrow", "event", "reminder"],
        destructive: false,
    },
    McpToolSpec {
        name: "alarm_timer",
        domain: ToolDomain::CalendarAndAlarms,
        description: "Schedule persistent alarms or timers via ultima-alarmd",
        keywords: &["alarm", "timer", "wake", "countdown"],
        destructive: false,
    },
];

/// Deferred tool loading (`search_tools`): returns at most `max_tools` (typically 2-3)
/// relevant whitelisted tool schemas for the current user prompt.
pub fn search_tools(query: &str, max_tools: usize) -> Vec<&'static McpToolSpec> {
    let lower = query.to_lowercase();
    let mut scored: Vec<(usize, &'static McpToolSpec)> = WHITELISTED_TOOLS
        .iter()
        .filter_map(|tool| {
            let score = tool
                .keywords
                .iter()
                .filter(|kw| lower.contains(**kw))
                .count();
            if score > 0 {
                Some((score, tool))
            } else {
                None
            }
        })
        .collect();

    scored.sort_by(|a, b| b.0.cmp(&a.0));
    scored.into_iter().take(max_tools).map(|(_, t)| t).collect()
}

/// Gatekeeper enforcing whitelist membership and explicit UI confirmation for destructive actions.
pub fn authorize_tool_call(
    tool_name: &str,
    user_confirmed: bool,
) -> Result<&'static McpToolSpec, McpHarnessError> {
    let spec = WHITELISTED_TOOLS
        .iter()
        .find(|t| t.name == tool_name)
        .ok_or_else(|| McpHarnessError::ToolNotWhitelisted(tool_name.to_string()))?;

    if spec.destructive && !user_confirmed {
        return Err(McpHarnessError::ConfirmationRequired(tool_name.to_string()));
    }
    Ok(spec)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deferred_search_returns_top_3_matching_tools() {
        let tools = search_tools(
            "Find that assembly draft, tag it #engineering, and check my sync tomorrow",
            3,
        );
        assert!(!tools.is_empty() && tools.len() <= 3);
        let names: Vec<&str> = tools.iter().map(|t| t.name).collect();
        assert!(names.contains(&"files_search") || names.contains(&"files_tag"));
    }

    #[test]
    fn rejects_shell_execution_and_gates_destructive_file_actions() {
        assert_eq!(
            authorize_tool_call("bash_exec", true),
            Err(McpHarnessError::ToolNotWhitelisted("bash_exec".into()))
        );
        assert_eq!(
            authorize_tool_call("files_trash", false),
            Err(McpHarnessError::ConfirmationRequired("files_trash".into()))
        );
        assert!(authorize_tool_call("files_trash", true).is_ok());
    }
}
