//! Strictly whitelisted Rust tool registry & policy gate for Ultima Assistant.
//!
//! Built-in OS tools talk natively over `zbus` D-Bus (`org.ultima.Search`,
//! `org.ultima.Alarms`, `org.ultima.Hub`, `org.ultima.AppAutomation`, Evolution Data
//! Server) and verified non-shell system binaries. Optional user-enabled local MCP
//! servers are supported over stdio JSON-RPC 2.0 (`crate::mcp_stdio`, off by default).
//!
//! `search_tools_filtered()` ONLY shortlists JSON-Schema tool definitions to send to
//! the local model's `/v1/chat/completions` `tools` parameter so the 2B model's context
//! stays small. It NEVER executes any tool before the model explicitly emits `tool_calls`.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use thiserror::Error;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ToolDomain {
    FileSystem,
    Applications,
    MediaAndAudio,
    SystemControls,
    CalendarAndAlarms,
    McpExtensions,
}

impl ToolDomain {
    pub const ALL: &'static [ToolDomain] = &[
        ToolDomain::FileSystem,
        ToolDomain::Applications,
        ToolDomain::MediaAndAudio,
        ToolDomain::SystemControls,
        ToolDomain::CalendarAndAlarms,
        ToolDomain::McpExtensions,
    ];

    /// Built-in domains enabled by default. External stdio MCP extensions stay off by default.
    pub const DEFAULT_ENABLED: &'static [ToolDomain] = &[
        ToolDomain::FileSystem,
        ToolDomain::Applications,
        ToolDomain::MediaAndAudio,
        ToolDomain::SystemControls,
        ToolDomain::CalendarAndAlarms,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Self::FileSystem => "filesystem",
            Self::Applications => "applications",
            Self::MediaAndAudio => "audio",
            Self::SystemControls => "system",
            Self::CalendarAndAlarms => "calendar",
            Self::McpExtensions => "mcp_extensions",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        match id.trim().to_ascii_lowercase().as_str() {
            "filesystem" | "file_system" => Some(Self::FileSystem),
            "applications" | "apps" => Some(Self::Applications),
            "audio" | "media" | "media_and_audio" => Some(Self::MediaAndAudio),
            "system" | "system_controls" => Some(Self::SystemControls),
            "calendar" | "calendar_and_alarms" => Some(Self::CalendarAndAlarms),
            "mcp_extensions" | "mcp" => Some(Self::McpExtensions),
            _ => None,
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::FileSystem => "File System",
            Self::Applications => "Apps & Automation",
            Self::MediaAndAudio => "Audio & Media",
            Self::SystemControls => "System Controls",
            Self::CalendarAndAlarms => "Calendar & Alarms",
            Self::McpExtensions => "MCP Extensions",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct McpToolSpec {
    pub name: &'static str,
    pub domain: ToolDomain,
    pub description: &'static str,
    pub keywords: &'static [&'static str],
    pub always_confirm_by_default: bool,
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum McpHarnessError {
    #[error("Tool `{0}` is not in the locked-down Ultima OS whitelist")]
    ToolNotWhitelisted(String),
    #[error("Tool group `{0}` is disabled in the Assistant sidebar")]
    DomainDisabled(String),
    #[error("Action `{0}` changes system or user state and requires confirmation")]
    ConfirmationRequired(String),
}

/// Strictly whitelisted built-in OS tools (zero shell/bash execution, zero pixel clicking).
pub const WHITELISTED_TOOLS: &[McpToolSpec] = &[
    McpToolSpec {
        name: "files_search",
        domain: ToolDomain::FileSystem,
        description: "Search local files via org.ultima.Search metadata & FTS5 index",
        keywords: &[
            "file",
            "find",
            "search",
            "document",
            "doc",
            "pdf",
            "photo",
            "image",
            "picture",
            "video",
            "song",
            "audio",
            "draft",
            "downloads",
            "locate",
        ],
        always_confirm_by_default: false,
    },
    McpToolSpec {
        name: "files_tag",
        domain: ToolDomain::FileSystem,
        description: "Attach user.ultima.tags extended attributes to a local file",
        keywords: &["tag", "label", "organize", "xattr", "metadata", "#"],
        always_confirm_by_default: false,
    },
    McpToolSpec {
        name: "files_trash",
        domain: ToolDomain::FileSystem,
        description: "Move a file under the home directory to XDG Trash (requires confirmation)",
        keywords: &["delete", "trash", "remove", "erase"],
        always_confirm_by_default: true,
    },
    McpToolSpec {
        name: "app_open",
        domain: ToolDomain::Applications,
        description: "Open an installed application (native, Flatpak, or sandboxed Windows app) by name or desktop ID",
        keywords: &[
            "open",
            "launch",
            "start",
            "run",
            "focus",
            "app",
            "browser",
            "firefox",
            "freecad",
            "terminal",
            "files",
            "settings",
            "store",
            "music",
            "photos",
            "player",
            "calendar",
            "clock",
            "backup",
            "notepad",
        ],
        always_confirm_by_default: false,
    },
    McpToolSpec {
        name: "app_action",
        domain: ToolDomain::Applications,
        description: "Invoke a structured org.ultima.AppAutomation action on an Ultima app (Files, Music, Player, Photos, Clock, Calendar, Store, Backup)",
        keywords: &[
            "files",
            "music",
            "song",
            "album",
            "artist",
            "playlist",
            "lyric",
            "player",
            "video",
            "chapter",
            "caption",
            "photo",
            "favorite",
            "people",
            "place",
            "clock",
            "stopwatch",
            "calendar",
            "store",
            "update",
            "installed",
            "backup",
            "rollback",
            "tag",
            "show",
        ],
        always_confirm_by_default: false,
    },
    McpToolSpec {
        name: "media_control",
        domain: ToolDomain::MediaAndAudio,
        description: "Control MPRIS2 playback (play, pause, next, previous, stop) and PipeWire audio volume/mute",
        keywords: &[
            "music",
            "play",
            "pause",
            "resume",
            "skip",
            "next",
            "previous",
            "track",
            "volume",
            "louder",
            "quieter",
            "audio",
            "sound",
            "mute",
            "unmute",
        ],
        always_confirm_by_default: false,
    },
    McpToolSpec {
        name: "system_toggle",
        domain: ToolDomain::SystemControls,
        description: "Toggle Wi-Fi, Bluetooth, Do Not Disturb, or adjust screen brightness (requires confirmation)",
        keywords: &[
            "wifi",
            "wi-fi",
            "bluetooth",
            "brightness",
            "dim",
            "brighter",
            "screen",
            "dnd",
            "do not disturb",
            "toggle",
            "turn on",
            "turn off",
            "enable",
            "disable",
        ],
        always_confirm_by_default: true,
    },
    McpToolSpec {
        name: "calendar_events",
        domain: ToolDomain::CalendarAndAlarms,
        description: "List, create, or delete calendar events in Evolution Data Server (shared by Ultima Calendar, The Hub, and Clock)",
        keywords: &[
            "calendar",
            "schedule",
            "sync",
            "meeting",
            "appointment",
            "tomorrow",
            "today",
            "friday",
            "monday",
            "tuesday",
            "wednesday",
            "thursday",
            "saturday",
            "sunday",
            "week",
            "event",
            "reminder",
            "agenda",
            "free",
            "busy",
        ],
        always_confirm_by_default: false,
    },
    McpToolSpec {
        name: "alarm_timer",
        domain: ToolDomain::CalendarAndAlarms,
        description: "List, add, or remove persistent alarms, or start, list, or cancel countdown timers via ultima-alarmd",
        keywords: &[
            "alarm",
            "timer",
            "wake",
            "countdown",
            "remind",
            "snooze",
            "cancel",
            "minute",
            "minutes",
            "second",
            "seconds",
            "hour",
            "hours",
        ],
        always_confirm_by_default: false,
    },
];

/// Return every built-in whitelisted tool belonging to `domain`.
pub fn tools_in_domain(domain: ToolDomain) -> Vec<&'static McpToolSpec> {
    WHITELISTED_TOOLS
        .iter()
        .filter(|t| t.domain == domain)
        .collect()
}

/// Typed JSON-Schema parameters for each built-in tool.
pub fn tool_parameters_schema(tool_name: &str) -> Value {
    match tool_name {
        "files_search" => json!({
            "type": "object",
            "properties": {
                "query": {
                    "type": "string",
                    "description": "Search query text (keywords, filename, tag, transcript snippet, or scene description)"
                },
                "category": {
                    "type": "string",
                    "enum": ["all", "docs", "photos", "audio", "videos"],
                    "description": "Optional media category filter (default: all)"
                },
                "limit": {
                    "type": "integer",
                    "minimum": 1,
                    "maximum": 20,
                    "description": "Maximum number of results to return (default: 5)"
                }
            },
            "required": ["query"],
            "additionalProperties": false
        }),
        "files_tag" => json!({
            "type": "object",
            "properties": {
                "path": {
                    "type": "string",
                    "description": "Absolute or ~/ path of the file to tag"
                },
                "tags": {
                    "type": "array",
                    "items": { "type": "string" },
                    "minItems": 1,
                    "description": "List of tags to attach (without leading #)"
                }
            },
            "required": ["path", "tags"],
            "additionalProperties": false
        }),
        "files_trash" => json!({
            "type": "object",
            "properties": {
                "path": {
                    "type": "string",
                    "description": "Absolute or ~/ path inside the user's home directory to move to XDG Trash"
                }
            },
            "required": ["path"],
            "additionalProperties": false
        }),
        "app_open" => json!({
            "type": "object",
            "properties": {
                "app": {
                    "type": "string",
                    "description": "Application name (e.g. 'FreeCAD', 'Firefox', 'Notepad++') or desktop ID (e.g. 'org.ultima.Files')"
                },
                "target": {
                    "type": "string",
                    "description": "Optional file path or URI to open inside the application"
                }
            },
            "required": ["app"],
            "additionalProperties": false
        }),
        "app_action" => json!({
            "type": "object",
            "properties": {
                "app": {
                    "type": "string",
                    "description": "Ultima app slug or bus name: files, music, player, photos, clock, calendar, store, backup"
                },
                "action_id": {
                    "type": "string",
                    "description": "Action ID exposed by the app's org.ultima.AppAutomation GetCapabilities"
                },
                "params": {
                    "type": "object",
                    "description": "JSON object of parameters expected by the action (default: {})"
                }
            },
            "required": ["app", "action_id"],
            "additionalProperties": false
        }),
        "media_control" => json!({
            "type": "object",
            "properties": {
                "action": {
                    "type": "string",
                    "enum": [
                        "play",
                        "pause",
                        "play_pause",
                        "next",
                        "previous",
                        "stop",
                        "mute_toggle",
                        "volume_up",
                        "volume_down",
                        "set_volume"
                    ],
                    "description": "MPRIS2 playback or PipeWire audio action to perform"
                },
                "step_percent": {
                    "type": "integer",
                    "minimum": 1,
                    "maximum": 50,
                    "description": "Percentage delta for volume_up or volume_down (default: 5)"
                },
                "volume_percent": {
                    "type": "integer",
                    "minimum": 0,
                    "maximum": 100,
                    "description": "Absolute volume percentage for set_volume (0-100)"
                }
            },
            "required": ["action"],
            "additionalProperties": false
        }),
        "system_toggle" => json!({
            "type": "object",
            "properties": {
                "target": {
                    "type": "string",
                    "enum": ["wifi", "bluetooth", "dnd", "brightness"],
                    "description": "Hardware or desktop control to change"
                },
                "state": {
                    "type": "string",
                    "enum": ["on", "off"],
                    "description": "Desired state for wifi, bluetooth, or dnd"
                },
                "brightness_percent": {
                    "type": "integer",
                    "minimum": 1,
                    "maximum": 100,
                    "description": "Absolute screen brightness percentage (1-100) when target is brightness"
                },
                "brightness_delta_percent": {
                    "type": "integer",
                    "minimum": -100,
                    "maximum": 100,
                    "description": "Relative brightness change in percent (e.g. 10 or -10) when target is brightness"
                }
            },
            "required": ["target"],
            "additionalProperties": false
        }),
        "calendar_events" => json!({
            "type": "object",
            "properties": {
                "action": {
                    "type": "string",
                    "enum": ["list", "create", "delete"],
                    "description": "Read or modify events in Evolution Data Server"
                },
                "start": {
                    "type": "string",
                    "description": "Start date (YYYY-MM-DD) or RFC 3339 / local datetime (YYYY-MM-DDTHH:MM)"
                },
                "end": {
                    "type": "string",
                    "description": "End date (YYYY-MM-DD) or RFC 3339 / local datetime"
                },
                "summary": {
                    "type": "string",
                    "description": "Event title (required for create)"
                },
                "location": {
                    "type": "string",
                    "description": "Optional event location"
                },
                "description": {
                    "type": "string",
                    "description": "Optional event description"
                },
                "uid": {
                    "type": "string",
                    "description": "Event UID (required for delete)"
                },
                "calendar": {
                    "type": "string",
                    "description": "Optional EDS calendar source UID (defaults to system-calendar)"
                }
            },
            "required": ["action"],
            "additionalProperties": false
        }),
        "alarm_timer" => json!({
            "type": "object",
            "properties": {
                "action": {
                    "type": "string",
                    "enum": [
                        "list_alarms",
                        "add_alarm",
                        "remove_alarm",
                        "start_timer",
                        "list_timers",
                        "cancel_timer"
                    ],
                    "description": "Alarm or countdown timer operation on org.ultima.Alarms"
                },
                "time": {
                    "type": "string",
                    "description": "24-hour HH:MM time for add_alarm (e.g. '07:30')"
                },
                "hour": {
                    "type": "integer",
                    "minimum": 0,
                    "maximum": 23,
                    "description": "Hour (0-23) for add_alarm if time is omitted"
                },
                "minute": {
                    "type": "integer",
                    "minimum": 0,
                    "maximum": 59,
                    "description": "Minute (0-59) for add_alarm if time is omitted"
                },
                "repeat_weekdays": {
                    "type": "array",
                    "items": { "type": "integer", "minimum": 1, "maximum": 7 },
                    "description": "Optional ISO weekday numbers (1=Mon..7=Sun) for repeating alarms"
                },
                "seconds": {
                    "type": "integer",
                    "minimum": 1,
                    "maximum": 604800,
                    "description": "Countdown duration in seconds for start_timer"
                },
                "label": {
                    "type": "string",
                    "description": "Optional human label for the alarm or timer"
                },
                "id": {
                    "type": "string",
                    "description": "Alarm or timer ID for remove_alarm / cancel_timer"
                }
            },
            "required": ["action"],
            "additionalProperties": false
        }),
        _ => json!({
            "type": "object",
            "additionalProperties": true
        }),
    }
}

/// Convert a whitelisted tool spec into an OpenAI `/v1/chat/completions` `tools` entry.
pub fn to_openai_tool_schema(spec: &McpToolSpec) -> Value {
    json!({
        "type": "function",
        "function": {
            "name": spec.name,
            "description": spec.description,
            "parameters": tool_parameters_schema(spec.name),
        }
    })
}

/// Shortlist at most `max_tools` relevant whitelisted tool specs from `enabled_domains`
/// so the local 2B model's context stays compact. NEVER executes any tool.
pub fn search_tools_filtered(
    query: &str,
    enabled_domains: &[ToolDomain],
    max_tools: usize,
) -> Vec<&'static McpToolSpec> {
    let lower = query.to_lowercase();
    let mut scored: Vec<(usize, &'static McpToolSpec)> = WHITELISTED_TOOLS
        .iter()
        .filter(|tool| enabled_domains.contains(&tool.domain))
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

    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.name.cmp(b.1.name)));
    scored.into_iter().take(max_tools).map(|(_, t)| t).collect()
}

/// Convenience wrapper shortlisting across all default built-in domains.
pub fn search_tools(query: &str, max_tools: usize) -> Vec<&'static McpToolSpec> {
    search_tools_filtered(query, ToolDomain::DEFAULT_ENABLED, max_tools)
}

/// Canonical path to `~/.config/ultima/settings.json`.
pub fn default_settings_path() -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| dirs::config_dir())
        .unwrap_or_else(|| PathBuf::from("/tmp"))
        .join("ultima/settings.json")
}

/// Read `assistant_confirm_state_changes` from `settings_path` (defaults to `true`).
pub fn read_confirm_state_changes_setting_from(settings_path: &Path) -> bool {
    fs::read_to_string(settings_path)
        .ok()
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .and_then(|v| v.get("assistant_confirm_state_changes")?.as_bool())
        .unwrap_or(true)
}

pub fn read_confirm_state_changes_setting() -> bool {
    read_confirm_state_changes_setting_from(&default_settings_path())
}

/// Load enabled tool domains from `settings.json` (`assistant_enabled_domains`).
/// Defaults to the 5 built-in domains (`McpExtensions` stays off until opted in).
pub fn load_enabled_tool_domains(settings_path: &Path) -> Vec<ToolDomain> {
    let parsed = fs::read_to_string(settings_path)
        .ok()
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .and_then(|v| v.get("assistant_enabled_domains").cloned());
    let Some(Value::Array(arr)) = parsed else {
        return ToolDomain::DEFAULT_ENABLED.to_vec();
    };
    let mut domains = Vec::new();
    for item in arr {
        if let Some(id) = item.as_str() {
            if let Some(d) = ToolDomain::from_id(id) {
                if !domains.contains(&d) {
                    domains.push(d);
                }
            }
        }
    }
    domains
}

/// Persist enabled tool domains into `settings.json` without clobbering sibling keys.
pub fn save_enabled_tool_domains(
    settings_path: &Path,
    enabled: &[ToolDomain],
) -> std::io::Result<()> {
    let mut root = fs::read_to_string(settings_path)
        .ok()
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .unwrap_or_else(|| json!({}));
    if !root.is_object() {
        root = json!({});
    }
    let ids: Vec<&str> = enabled.iter().map(|d| d.id()).collect();
    if let Some(obj) = root.as_object_mut() {
        obj.insert("assistant_enabled_domains".into(), json!(ids));
    }
    if let Some(parent) = settings_path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = settings_path.with_extension("json.tmp");
    fs::write(&tmp, serde_json::to_string_pretty(&root).unwrap_or_default())?;
    fs::rename(&tmp, settings_path)?;
    Ok(())
}

/// Determine whether a specific model tool call modifies state and requires explicit user
/// confirmation (unless the user disabled `assistant_confirm_state_changes` in Settings).
pub fn tool_call_needs_confirmation(
    tool_name: &str,
    args: &Value,
    app_cap_requires_confirm: bool,
    confirm_setting_enabled: bool,
) -> bool {
    if !confirm_setting_enabled {
        return false;
    }
    if tool_name.starts_with("mcp__") {
        return true;
    }
    if tool_name == "app_action" || tool_name.starts_with("app__") {
        return app_cap_requires_confirm;
    }
    match tool_name {
        "files_trash" | "system_toggle" => true,
        "calendar_events" => matches!(
            args.get("action").and_then(Value::as_str),
            Some("create" | "delete")
        ),
        "alarm_timer" => matches!(
            args.get("action").and_then(Value::as_str),
            Some("remove_alarm")
        ),
        _ => false,
    }
}

/// Resolve the `ToolDomain` for a built-in, dynamic `app__*`, or external `mcp__*` tool name.
pub fn domain_for_tool_name(tool_name: &str) -> Option<ToolDomain> {
    if tool_name.starts_with("app__") {
        return Some(ToolDomain::Applications);
    }
    if tool_name.starts_with("mcp__") {
        return Some(ToolDomain::McpExtensions);
    }
    WHITELISTED_TOOLS
        .iter()
        .find(|t| t.name == tool_name)
        .map(|t| t.domain)
}

/// Full authorization check: whitelist membership, enabled domain toggle, and state-change confirmation.
pub fn authorize_tool_call_in_domains(
    tool_name: &str,
    args: &Value,
    enabled_domains: &[ToolDomain],
    app_cap_requires_confirm: bool,
    confirm_setting_enabled: bool,
    user_confirmed: bool,
) -> Result<ToolDomain, McpHarnessError> {
    let domain = domain_for_tool_name(tool_name)
        .ok_or_else(|| McpHarnessError::ToolNotWhitelisted(tool_name.to_string()))?;

    if !enabled_domains.contains(&domain) {
        return Err(McpHarnessError::DomainDisabled(
            domain.display_name().to_string(),
        ));
    }

    if !user_confirmed
        && tool_call_needs_confirmation(
            tool_name,
            args,
            app_cap_requires_confirm,
            confirm_setting_enabled,
        )
    {
        return Err(McpHarnessError::ConfirmationRequired(tool_name.to_string()));
    }

    Ok(domain)
}

/// Gatekeeper enforcing built-in whitelist membership and confirmation with default domains.
pub fn authorize_tool_call(
    tool_name: &str,
    user_confirmed: bool,
) -> Result<&'static McpToolSpec, McpHarnessError> {
    let spec = WHITELISTED_TOOLS
        .iter()
        .find(|t| t.name == tool_name)
        .ok_or_else(|| McpHarnessError::ToolNotWhitelisted(tool_name.to_string()))?;

    if spec.always_confirm_by_default && !user_confirmed {
        return Err(McpHarnessError::ConfirmationRequired(tool_name.to_string()));
    }
    Ok(spec)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deferred_search_returns_relevant_schemas_without_executing() {
        let tools = search_tools(
            "Find that assembly draft, tag it #engineering, and check my sync tomorrow",
            5,
        );
        assert!(!tools.is_empty() && tools.len() <= 5);
        let names: Vec<&str> = tools.iter().map(|t| t.name).collect();
        assert!(names.contains(&"files_search"));
        assert!(names.contains(&"files_tag"));
        assert!(names.contains(&"calendar_events"));
    }

    #[test]
    fn filtered_search_respects_disabled_domains() {
        let only_fs = &[ToolDomain::FileSystem];
        let tools = search_tools_filtered("Turn off Wi-Fi and find draft", only_fs, 5);
        assert!(tools.iter().all(|t| t.domain == ToolDomain::FileSystem));
        assert!(tools.iter().any(|t| t.name == "files_search"));
        assert!(!tools.iter().any(|t| t.name == "system_toggle"));
    }

    #[test]
    fn rejects_shell_execution_and_gates_state_changes() {
        assert_eq!(
            authorize_tool_call("bash_exec", true),
            Err(McpHarnessError::ToolNotWhitelisted("bash_exec".into()))
        );
        assert_eq!(
            authorize_tool_call("files_trash", false),
            Err(McpHarnessError::ConfirmationRequired("files_trash".into()))
        );
        assert_eq!(
            authorize_tool_call("system_toggle", false),
            Err(McpHarnessError::ConfirmationRequired("system_toggle".into()))
        );
        assert!(authorize_tool_call("files_trash", true).is_ok());

        // calendar_events list is read-only; create/delete require confirmation when enabled
        assert!(!tool_call_needs_confirmation(
            "calendar_events",
            &json!({"action": "list"}),
            false,
            true
        ));
        assert!(tool_call_needs_confirmation(
            "calendar_events",
            &json!({"action": "create", "summary": "Sync"}),
            false,
            true
        ));
        // Turning off confirmation in Settings bypasses the prompt
        assert!(!tool_call_needs_confirmation(
            "system_toggle",
            &json!({"target": "wifi", "state": "off"}),
            false,
            false
        ));
        // AppAutomation honours the app's requires_confirmation flag
        assert!(tool_call_needs_confirmation(
            "app__files__set_tags",
            &json!({}),
            true,
            true
        ));
        assert!(!tool_call_needs_confirmation(
            "app__music__play",
            &json!({}),
            false,
            true
        ));
    }

    #[test]
    fn openai_tool_schemas_have_valid_function_structure() {
        for spec in WHITELISTED_TOOLS {
            let schema = to_openai_tool_schema(spec);
            assert_eq!(schema["type"], "function");
            assert_eq!(schema["function"]["name"], spec.name);
            assert_eq!(schema["function"]["parameters"]["type"], "object");
        }
    }

    #[test]
    fn persists_enabled_domains_and_preserves_other_settings() {
        let path = std::env::temp_dir().join(format!(
            "ultima_mcp_domains_test_{}.json",
            std::process::id()
        ));
        let _ = fs::remove_file(&path);
        fs::write(&path, r#"{"ai_master_enabled":true,"assistant_confirm_state_changes":false}"#)
            .unwrap();
        assert!(!read_confirm_state_changes_setting_from(&path));

        save_enabled_tool_domains(&path, &[ToolDomain::FileSystem, ToolDomain::CalendarAndAlarms])
            .unwrap();
        let loaded = load_enabled_tool_domains(&path);
        assert_eq!(
            loaded,
            vec![ToolDomain::FileSystem, ToolDomain::CalendarAndAlarms]
        );
        // Preserves sibling keys
        assert!(!read_confirm_state_changes_setting_from(&path));
        let _ = fs::remove_file(&path);
    }
}
