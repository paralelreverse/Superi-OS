//! Strictly whitelisted Rust tool registry & policy gate for Ultima Assistant.
//!
//! Offline by default: online tools (`web_search`, `weather`, `currency_convert`) are
//! completely omitted from the model's `tools` list and rejected at authorization unless
//! BOTH `ai_master_enabled` and `assistant_internet_enabled` are true in Settings.
//!
//! Untrusted web-content lock: once a turn reads web content (`tainted_by_web_content`),
//! EVERY state-changing tool requires explicit user confirmation regardless of Settings.

use crate::memory::looks_sensitive_fact;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use thiserror::Error;

pub const ASSISTANT_SCOPE_UNIT: &str = "app-ultima-assistant.scope";

pub fn assistant_cgroup_rel_path_for_uid(uid: u32) -> String {
    format!("user.slice/user-{uid}.slice/user@{uid}.service/app.slice/{ASSISTANT_SCOPE_UNIT}")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ToolDomain {
    FileSystem,
    Applications,
    MediaAndAudio,
    SystemControls,
    CalendarAndAlarms,
    UtilitiesAndMemory,
    WebAndOnline,
    CodeSandbox,
    McpExtensions,
}

impl ToolDomain {
    pub const ALL: &'static [ToolDomain] = &[
        ToolDomain::FileSystem,
        ToolDomain::Applications,
        ToolDomain::MediaAndAudio,
        ToolDomain::SystemControls,
        ToolDomain::CalendarAndAlarms,
        ToolDomain::UtilitiesAndMemory,
        ToolDomain::WebAndOnline,
        ToolDomain::CodeSandbox,
        ToolDomain::McpExtensions,
    ];

    /// Local domains enabled by default. Online tools, Code Sandbox, and MCP Extensions
    /// all stay OFF by default until the user opts in.
    pub const DEFAULT_ENABLED: &'static [ToolDomain] = &[
        ToolDomain::FileSystem,
        ToolDomain::Applications,
        ToolDomain::MediaAndAudio,
        ToolDomain::SystemControls,
        ToolDomain::CalendarAndAlarms,
        ToolDomain::UtilitiesAndMemory,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Self::FileSystem => "filesystem",
            Self::Applications => "applications",
            Self::MediaAndAudio => "audio",
            Self::SystemControls => "system",
            Self::CalendarAndAlarms => "calendar",
            Self::UtilitiesAndMemory => "utilities",
            Self::WebAndOnline => "online",
            Self::CodeSandbox => "code_sandbox",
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
            "utilities" | "memory" | "utilities_and_memory" => Some(Self::UtilitiesAndMemory),
            "online" | "web" | "web_and_online" => Some(Self::WebAndOnline),
            "code_sandbox" | "code" => Some(Self::CodeSandbox),
            "mcp_extensions" | "mcp" => Some(Self::McpExtensions),
            _ => None,
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::FileSystem => "Files",
            Self::Applications => "Apps",
            Self::MediaAndAudio => "Music and videos",
            Self::SystemControls => "Volume, brightness, power",
            Self::CalendarAndAlarms => "Calendar and alarms",
            Self::UtilitiesAndMemory => "Calculator and memory",
            Self::WebAndOnline => "Internet",
            Self::CodeSandbox => "Small programs",
            Self::McpExtensions => "Added tools",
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
    /// True for tools that reach the internet (`web_search`, `weather`, `currency_convert`).
    pub online: bool,
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum McpHarnessError {
    #[error("Tool `{0}` is not in the locked-down ProtOS whitelist")]
    ToolNotWhitelisted(String),
    #[error("Tool group `{0}` is disabled in the Assistant sidebar")]
    DomainDisabled(String),
    #[error("Online tool `{0}` is disabled ('Let Assistant use the internet' is off in Settings)")]
    InternetDisabled(String),
    #[error("Sandboxed code execution (`run_code`) is disabled in Settings")]
    CodeSandboxDisabled,
    #[error("Action `{0}` requires your explicit confirmation")]
    ConfirmationRequired(String),
}

/// Strictly whitelisted built-in OS and agent tools.
pub const WHITELISTED_TOOLS: &[McpToolSpec] = &[
    McpToolSpec {
        name: "files_search",
        domain: ToolDomain::FileSystem,
        description: "Search the user's own files and photos by name, content or what a photo shows, and read the best document",
        keywords: &[
            "file", "find", "search", "document", "doc", "pdf", "photo", "image", "picture",
            "video", "song", "audio", "draft", "downloads", "locate",
        ],
        always_confirm_by_default: false,
        online: false,
    },
    McpToolSpec {
        name: "files_tag",
        domain: ToolDomain::FileSystem,
        description: "Attach user.ultima.tags extended attributes to a local file",
        keywords: &["tag", "label", "organize", "xattr", "metadata", "#"],
        always_confirm_by_default: false,
        online: false,
    },
    McpToolSpec {
        name: "files_trash",
        domain: ToolDomain::FileSystem,
        description: "Move a file under the home directory to XDG Trash (requires confirmation)",
        keywords: &["delete", "trash", "remove", "erase"],
        always_confirm_by_default: true,
        online: false,
    },
    McpToolSpec {
        name: "app_open",
        domain: ToolDomain::Applications,
        description: "Open an installed application (native, Flatpak, or sandboxed Windows app) by name or desktop ID",
        keywords: &[
            "open", "launch", "start", "run", "focus", "app", "browser", "firefox", "freecad",
            "terminal", "files", "settings", "store", "music", "photos", "player", "calendar",
            "clock", "backup", "notepad",
        ],
        always_confirm_by_default: false,
        online: false,
    },
    McpToolSpec {
        name: "app_action",
        domain: ToolDomain::Applications,
        description: "Invoke a structured org.ultima.AppAutomation action on an ProtOS app (Files, Music, Player, Photos, Clock, Calendar, Store, Backup)",
        keywords: &[
            "files", "music", "song", "album", "artist", "playlist", "lyric", "player", "video",
            "chapter", "caption", "photo", "favorite", "people", "place", "clock", "stopwatch",
            "calendar", "store", "update", "installed", "backup", "rollback", "tag", "show",
        ],
        always_confirm_by_default: false,
        online: false,
    },
    McpToolSpec {
        name: "media_control",
        domain: ToolDomain::MediaAndAudio,
        description: "Control MPRIS2 playback (play, pause, next, previous, stop) and PipeWire audio volume/mute",
        keywords: &[
            "music", "play", "pause", "resume", "skip", "next", "previous", "track", "volume",
            "louder", "quieter", "audio", "sound", "mute", "unmute",
        ],
        always_confirm_by_default: false,
        online: false,
    },
    McpToolSpec {
        name: "system_toggle",
        domain: ToolDomain::SystemControls,
        description: "Toggle Wi-Fi, Bluetooth, Do Not Disturb, or adjust screen brightness (requires confirmation)",
        keywords: &[
            "wifi", "wi-fi", "bluetooth", "brightness", "dim", "brighter", "screen", "dnd",
            "do not disturb", "toggle", "turn on", "turn off", "enable", "disable",
        ],
        always_confirm_by_default: true,
        online: false,
    },
    McpToolSpec {
        name: "calendar_events",
        domain: ToolDomain::CalendarAndAlarms,
        description: "List, create, or delete calendar events in Evolution Data Server (shared by Calendar, The Hub, and Clock)",
        keywords: &[
            "calendar", "schedule", "sync", "meeting", "appointment", "tomorrow", "today",
            "friday", "monday", "tuesday", "wednesday", "thursday", "saturday", "sunday", "week",
            "event", "reminder", "agenda", "free", "busy",
        ],
        always_confirm_by_default: false,
        online: false,
    },
    McpToolSpec {
        name: "alarm_timer",
        domain: ToolDomain::CalendarAndAlarms,
        description: "List, add, or remove persistent alarms, or start, list, or cancel countdown timers via ultima-alarmd",
        keywords: &[
            "alarm", "timer", "wake", "countdown", "remind", "snooze", "cancel", "minute",
            "minutes", "second", "seconds", "hour", "hours",
        ],
        always_confirm_by_default: false,
        online: false,
    },
    // --- Local agent utility, attachment, memory & context tools ---
    McpToolSpec {
        name: "calculator",
        domain: ToolDomain::UtilitiesAndMemory,
        description: "Evaluate arithmetic and math expressions deterministically (always use for calculations)",
        keywords: &[
            "calc", "calculate", "math", "sum", "add", "subtract", "multiply", "divide", "percent",
            "sqrt", "power", "total", "average", "+", "-", "*", "/", "^", "=",
        ],
        always_confirm_by_default: false,
        online: false,
    },
    McpToolSpec {
        name: "unit_convert",
        domain: ToolDomain::UtilitiesAndMemory,
        description: "Convert physical units offline (length, mass, temperature C/F/K, volume, area, speed, time, storage KB/GiB, pressure, energy, power, angle)",
        keywords: &[
            "convert", "unit", "celsius", "fahrenheit", "kelvin", "km", "mile", "miles", "inch",
            "inches", "feet", "foot", "kg", "pound", "lbs", "ounce", "liter", "gallon", "mph",
            "kph", "gb", "gib", "mb", "mib", "psi", "bar", "kwh", "hp",
        ],
        always_confirm_by_default: false,
        online: false,
    },
    McpToolSpec {
        name: "attachment_read",
        domain: ToolDomain::UtilitiesAndMemory,
        description: "Read a specific page of a user-attached document (text, Markdown, code, PDF, or Office file)",
        keywords: &["attachment", "attached", "page", "document", "pdf", "file", "read", "next page"],
        always_confirm_by_default: false,
        online: false,
    },
    McpToolSpec {
        name: "memory_save",
        domain: ToolDomain::UtilitiesAndMemory,
        description: "Save a durable user preference or fact to local memory.json (set sensitive=true and ask for any private/health/financial/credential data)",
        keywords: &["remember", "memory", "save", "note that", "keep in mind", "prefer", "my name"],
        always_confirm_by_default: false,
        online: false,
    },
    McpToolSpec {
        name: "memory_search",
        domain: ToolDomain::UtilitiesAndMemory,
        description: "Search previously remembered local facts in memory.json",
        keywords: &["remember", "memory", "recall", "what did i", "my preference", "know about me"],
        always_confirm_by_default: false,
        online: false,
    },
    McpToolSpec {
        name: "memory_delete",
        domain: ToolDomain::UtilitiesAndMemory,
        description: "Delete a saved fact from local memory.json by id",
        keywords: &["forget", "delete memory", "remove memory", "memory"],
        always_confirm_by_default: true,
        online: false,
    },
    McpToolSpec {
        name: "screen_context",
        domain: ToolDomain::UtilitiesAndMemory,
        description: "Read-only capture of what is currently on screen via XDG Desktop Portal Screenshot (user consents in portal; never clicks or types)",
        keywords: &["screen", "screenshot", "looking at", "visible", "on my screen", "window", "error message"],
        always_confirm_by_default: false,
        online: false,
    },
    McpToolSpec {
        name: "clipboard",
        domain: ToolDomain::UtilitiesAndMemory,
        description: "Read (always requires confirmation) or write the Wayland clipboard via wl-paste / wl-copy",
        keywords: &["clipboard", "copied", "paste", "copy"],
        always_confirm_by_default: true,
        online: false,
    },
    McpToolSpec {
        name: "notifications_summary",
        domain: ToolDomain::UtilitiesAndMemory,
        description: "Summarize recent notifications and upcoming reminders from The Hub (org.ultima.Hub)",
        keywords: &["notification", "notifications", "miss", "missed", "hub", "messages", "alerts", "unread"],
        always_confirm_by_default: false,
        online: false,
    },
    // --- Sandboxed code runner (local, OFF by default) ---
    McpToolSpec {
        name: "run_code",
        domain: ToolDomain::CodeSandbox,
        description: "Run Python 3 inside an offline bwrap sandbox (no network, no /home, 10s CPU, 256 MB RAM, attachments read-only at /work/attachments/, save PNG charts to /work/out/)",
        keywords: &[
            "python", "code", "script", "plot", "chart", "graph", "csv", "json", "analyze",
            "data", "convert", "calculate", "statistics", "table",
        ],
        always_confirm_by_default: true,
        online: false,
    },
    // --- Opt-in ONLINE tools (strictly omitted when internet toggle is OFF) ---
    McpToolSpec {
        name: "web_search",
        domain: ToolDomain::WebAndOnline,
        description: "Search the web and read the top matching pages (or read one pasted http/https URL directly); returns numbered sources and untrusted excerpts",
        keywords: &[
            "web", "internet", "online", "search", "look up", "lookup", "latest", "news",
            "current", "release", "price", "who is", "what is", "http://", "https://", "link",
            "article", "website", "docs", "documentation",
        ],
        always_confirm_by_default: false,
        online: true,
    },
    McpToolSpec {
        name: "weather",
        domain: ToolDomain::WebAndOnline,
        description: "Get current weather and forecast from Open-Meteo for a named city or the city saved in Settings (never uses GPS or IP location)",
        keywords: &["weather", "forecast", "rain", "snow", "temperature", "sunny", "wind", "umbrella", "cold", "hot"],
        always_confirm_by_default: false,
        online: true,
    },
    McpToolSpec {
        name: "currency_convert",
        domain: ToolDomain::WebAndOnline,
        description: "Convert between currencies using European Central Bank daily reference rates (cached 24h)",
        keywords: &[
            "currency", "exchange", "rate", "eur", "usd", "gbp", "jpy", "chf", "czk", "pln",
            "cad", "aud", "euro", "euros", "dollar", "dollars", "pound", "pounds", "koruna",
        ],
        always_confirm_by_default: false,
        online: true,
    },
];

const ALWAYS_OFFERED: &[&str] = &["files_search", "app_open", "web_search"];

pub fn tools_in_domain(domain: ToolDomain) -> Vec<&'static McpToolSpec> {
    WHITELISTED_TOOLS
        .iter()
        .filter(|t| t.domain == domain)
        .collect()
}

pub fn tool_parameters_schema(tool_name: &str) -> Value {
    match tool_name {
        "files_search" => json!({
            "type": "object",
            "properties": {
                "query": { "type": "string", "description": "Search query text" },
                "category": { "type": "string", "enum": ["all", "docs", "photos", "audio", "videos"] },
                "limit": { "type": "integer", "minimum": 1, "maximum": 20 }
            },
            "required": ["query"],
            "additionalProperties": false
        }),
        "files_tag" => json!({
            "type": "object",
            "properties": {
                "path": { "type": "string", "description": "Absolute or ~/ path of the file to tag" },
                "tags": { "type": "array", "items": { "type": "string" }, "minItems": 1 }
            },
            "required": ["path", "tags"],
            "additionalProperties": false
        }),
        "files_trash" => json!({
            "type": "object",
            "properties": {
                "path": { "type": "string", "description": "Absolute or ~/ path inside home directory" }
            },
            "required": ["path"],
            "additionalProperties": false
        }),
        "app_open" => json!({
            "type": "object",
            "properties": {
                "app": { "type": "string", "description": "Application name or desktop ID" },
                "target": { "type": "string", "description": "Optional file path or URI" }
            },
            "required": ["app"],
            "additionalProperties": false
        }),
        "app_action" => json!({
            "type": "object",
            "properties": {
                "app": { "type": "string", "description": "ProtOS app slug: files, music, player, photos, clock, calendar, store, backup" },
                "action_id": { "type": "string" },
                "params": { "type": "object" }
            },
            "required": ["app", "action_id"],
            "additionalProperties": false
        }),
        "media_control" => json!({
            "type": "object",
            "properties": {
                "action": {
                    "type": "string",
                    "enum": ["play", "pause", "play_pause", "next", "previous", "stop", "mute_toggle", "volume_up", "volume_down", "set_volume"]
                },
                "step_percent": { "type": "integer", "minimum": 1, "maximum": 50 },
                "volume_percent": { "type": "integer", "minimum": 0, "maximum": 100 }
            },
            "required": ["action"],
            "additionalProperties": false
        }),
        "system_toggle" => json!({
            "type": "object",
            "properties": {
                "target": { "type": "string", "enum": ["wifi", "bluetooth", "dnd", "brightness"] },
                "state": { "type": "string", "enum": ["on", "off"], "description": "Needed for wifi, bluetooth and dnd" },
                "brightness_percent": { "type": "integer", "minimum": 1, "maximum": 100 },
                "brightness_delta_percent": { "type": "integer", "minimum": -100, "maximum": 100 }
            },
            "required": ["target"],
            "additionalProperties": false
        }),
        "calendar_events" => json!({
            "type": "object",
            "properties": {
                "action": { "type": "string", "enum": ["list", "create", "delete"] },
                "start": { "type": "string" },
                "end": { "type": "string" },
                "summary": { "type": "string" },
                "location": { "type": "string" },
                "description": { "type": "string" },
                "uid": { "type": "string" },
                "calendar": { "type": "string" }
            },
            "required": ["action"],
            "additionalProperties": false
        }),
        "alarm_timer" => json!({
            "type": "object",
            "properties": {
                "action": { "type": "string", "enum": ["list_alarms", "add_alarm", "remove_alarm", "start_timer", "list_timers", "cancel_timer"] },
                "time": { "type": "string", "description": "Only for add_alarm: 24-hour HH:MM" },
                "hour": { "type": "integer", "minimum": 0, "maximum": 23 },
                "minute": { "type": "integer", "minimum": 0, "maximum": 59 },
                "repeat_weekdays": { "type": "array", "items": { "type": "integer", "minimum": 1, "maximum": 7 } },
                "seconds": { "type": "integer", "minimum": 1, "maximum": 604800, "description": "Only for start_timer: how long, 600 is ten minutes" },
                "label": { "type": "string" },
                "id": { "type": "string" }
            },
            "required": ["action"],
            "additionalProperties": false
        }),
        "calculator" => json!({
            "type": "object",
            "properties": {
                "expression": { "type": "string", "description": "Math expression e.g. '(125 * 1.21) + sqrt(81)'" }
            },
            "required": ["expression"],
            "additionalProperties": false
        }),
        "unit_convert" => json!({
            "type": "object",
            "properties": {
                "value": { "type": "number" },
                "from": { "type": "string", "description": "Source unit (e.g. 'C', 'mi', 'kg', 'GiB')" },
                "to": { "type": "string", "description": "Target unit (e.g. 'F', 'km', 'lb', 'MiB')" }
            },
            "required": ["value", "from", "to"],
            "additionalProperties": false
        }),
        "currency_convert" => json!({
            "type": "object",
            "properties": {
                "amount": { "type": "number" },
                "from": { "type": "string", "description": "3-letter ISO currency code (e.g. 'EUR', 'USD')" },
                "to": { "type": "string", "description": "3-letter ISO currency code (e.g. 'CZK', 'GBP')" }
            },
            "required": ["amount", "from", "to"],
            "additionalProperties": false
        }),
        "attachment_read" => json!({
            "type": "object",
            "properties": {
                "id": { "type": "string", "description": "Attachment ID (e.g. 'att-1') or filename" },
                "page": { "type": "integer", "minimum": 1, "description": "1-based page number to read" }
            },
            "required": ["id", "page"],
            "additionalProperties": false
        }),
        "run_code" => json!({
            "type": "object",
            "properties": {
                "code": { "type": "string", "description": "Python 3 source code to run in the offline bwrap sandbox. Attachments are read-only at /work/attachments/; write PNG charts to /work/out/." }
            },
            "required": ["code"],
            "additionalProperties": false
        }),
        "memory_save" => json!({
            "type": "object",
            "properties": {
                "fact": { "type": "string", "description": "Concise fact or user preference to remember" },
                "sensitive": { "type": "boolean", "description": "Set true if the fact involves personal, medical, financial, address, or credential data" }
            },
            "required": ["fact"],
            "additionalProperties": false
        }),
        "memory_search" => json!({
            "type": "object",
            "properties": {
                "query": { "type": "string" },
                "limit": { "type": "integer", "minimum": 1, "maximum": 20 }
            },
            "required": ["query"],
            "additionalProperties": false
        }),
        "memory_delete" => json!({
            "type": "object",
            "properties": {
                "id": { "type": "string", "description": "Memory ID (e.g. 'mem-1')" }
            },
            "required": ["id"],
            "additionalProperties": false
        }),
        "weather" => json!({
            "type": "object",
            "properties": {
                "city": { "type": "string", "description": "City name (optional if a default city is set in Settings)" },
                "days": { "type": "integer", "minimum": 1, "maximum": 7 }
            },
            "additionalProperties": false
        }),
        "screen_context" => json!({
            "type": "object",
            "properties": {
                "question": { "type": "string", "description": "What to inspect on the captured screen" }
            },
            "additionalProperties": false
        }),
        "clipboard" => json!({
            "type": "object",
            "properties": {
                "action": { "type": "string", "enum": ["read", "write"] },
                "text": { "type": "string", "description": "Text to copy when action is 'write'" }
            },
            "required": ["action"],
            "additionalProperties": false
        }),
        "notifications_summary" => json!({
            "type": "object",
            "properties": {
                "filter": { "type": "string", "enum": ["all", "now", "messages", "alerts", "system", "earlier"] },
                "limit": { "type": "integer", "minimum": 1, "maximum": 30 }
            },
            "additionalProperties": false
        }),
        "web_search" => json!({
            "type": "object",
            "properties": {
                "query": { "type": "string", "description": "Short web search query (never include private file/chat contents)" },
                "url": { "type": "string", "description": "Direct http/https URL pasted by the user to read without searching" }
            },
            "additionalProperties": false
        }),
        _ => json!({ "type": "object", "additionalProperties": true }),
    }
}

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

/// Shortlist relevant tool schemas for a turn, strictly respecting:
/// - `online_enabled`: when false, `web_search`, `weather`, and `currency_convert` are NEVER sent!
/// - `code_enabled`: when false, `run_code` is NEVER sent!
/// - `enabled_domains`: sidebar group toggles.
/// NEVER executes any tool.
///
/// The words are English and a question often has none of them ("How much is my electricity bill?"), so the
/// tools that are needed most are always there.
pub fn search_tools_for_turn(
    query: &str,
    enabled_domains: &[ToolDomain],
    online_enabled: bool,
    code_enabled: bool,
    has_attachments: bool,
    max_tools: usize,
) -> Vec<&'static McpToolSpec> {
    let lower = query.to_lowercase();
    let mut scored: Vec<(usize, &'static McpToolSpec)> = WHITELISTED_TOOLS
        .iter()
        .filter(|tool| enabled_domains.contains(&tool.domain))
        .filter(|tool| !tool.online || online_enabled)
        .filter(|tool| tool.name != "run_code" || code_enabled)
        .filter_map(|tool| {
            let mut score = tool
                .keywords
                .iter()
                .filter(|kw| lower.contains(**kw))
                .count();
            if has_attachments && tool.name == "attachment_read" {
                score = score.max(3);
            }
            if online_enabled
                && tool.name == "web_search"
                && (lower.contains("http://") || lower.contains("https://"))
            {
                score += 5;
            }
            // With numbers in the question only: otherwise the model "calculates" the capital of Slovakia.
            if tool.name == "calculator" && lower.contains(|c: char| c.is_ascii_digit()) {
                score += 1;
            }
            if score > 0 || ALWAYS_OFFERED.contains(&tool.name) {
                Some((score, tool))
            } else {
                None
            }
        })
        .collect();

    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.name.cmp(b.1.name)));
    scored.into_iter().take(max_tools).map(|(_, t)| t).collect()
}

pub fn search_tools_filtered(
    query: &str,
    enabled_domains: &[ToolDomain],
    max_tools: usize,
) -> Vec<&'static McpToolSpec> {
    let online_ok = enabled_domains.contains(&ToolDomain::WebAndOnline);
    let code_ok = enabled_domains.contains(&ToolDomain::CodeSandbox);
    search_tools_for_turn(query, enabled_domains, online_ok, code_ok, false, max_tools)
}

pub fn search_tools(query: &str, max_tools: usize) -> Vec<&'static McpToolSpec> {
    search_tools_for_turn(query, ToolDomain::DEFAULT_ENABLED, false, false, false, max_tools)
}

pub fn default_settings_path() -> Result<PathBuf, String> {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(dirs::config_dir)
        .ok_or_else(|| {
            "Could not determine user config directory (XDG_CONFIG_HOME/HOME unset); refusing to use /tmp"
                .to_string()
        })?;
    Ok(base.join("ultima/settings.json"))
}

fn read_settings_bool_from(settings_path: &Path, key: &str, default_val: bool) -> bool {
    fs::read_to_string(settings_path)
        .ok()
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .and_then(|v| v.get(key)?.as_bool())
        .unwrap_or(default_val)
}

pub fn read_ai_master_enabled_from(settings_path: &Path) -> bool {
    if Path::new("/etc/ultima/ai-disabled").exists() {
        return false;
    }
    read_settings_bool_from(settings_path, "ai_master_enabled", true)
}

/// Offline by default (`assistant_internet_enabled = false`); master AI switch overrides it.
pub fn is_assistant_online_enabled(settings_path: &Path) -> bool {
    read_ai_master_enabled_from(settings_path)
        && read_settings_bool_from(settings_path, "assistant_internet_enabled", false)
}

pub fn is_code_execution_enabled(settings_path: &Path) -> bool {
    read_ai_master_enabled_from(settings_path)
        && read_settings_bool_from(settings_path, "assistant_code_execution_enabled", false)
}

pub fn read_code_confirm_each_run_from(settings_path: &Path) -> bool {
    read_settings_bool_from(settings_path, "assistant_code_confirm_each_run", true)
}

pub fn read_confirm_state_changes_setting_from(settings_path: &Path) -> bool {
    read_settings_bool_from(settings_path, "assistant_confirm_state_changes", true)
}

pub fn read_confirm_state_changes_setting() -> bool {
    default_settings_path()
        .map(|p| read_confirm_state_changes_setting_from(&p))
        .unwrap_or(true)
}

pub fn load_enabled_tool_domains(settings_path: &Path) -> Vec<ToolDomain> {
    let parsed = fs::read_to_string(settings_path)
        .ok()
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .and_then(|v| v.get("assistant_enabled_domains").cloned());
    let Some(Value::Array(arr)) = parsed else {
        let mut d = ToolDomain::DEFAULT_ENABLED.to_vec();
        if is_assistant_online_enabled(settings_path) {
            d.push(ToolDomain::WebAndOnline);
        }
        if is_code_execution_enabled(settings_path) {
            d.push(ToolDomain::CodeSandbox);
        }
        return d;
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

/// Extract the action identifier from a dynamic `app__<slug>__<action>` tool name, if present.
pub fn extract_dynamic_app_action_from_name(tool_name: &str) -> Option<&str> {
    let rest = tool_name.strip_prefix("app__")?;
    let (_, action) = rest.split_once("__")?;
    (!action.is_empty()).then_some(action)
}

/// Strictly read-only app action prefixes allowed without confirmation during a web-tainted turn.
pub fn is_read_only_app_action(action_id: &str) -> bool {
    let low = action_id.trim().to_ascii_lowercase();
    low.starts_with("get") || low.starts_with("list") || low.starts_with("search")
}

/// Whether `tool_name` with `args` mutates system or user state (used by the untrusted
/// web-content prompt-injection lock).
///
/// For `app__*` and `app_action`, EVERY call is treated as state-changing unless its
/// resolved `action_id` starts with `get`, `list`, or `search`.
pub fn is_state_changing_tool_call_with_action(
    tool_name: &str,
    args: &Value,
    app_cap_requires_confirm: bool,
    resolved_app_action_id: Option<&str>,
) -> bool {
    if tool_name.starts_with("mcp__") {
        return true;
    }
    if tool_name == "app_action" || tool_name.starts_with("app__") {
        if app_cap_requires_confirm {
            return true;
        }
        let action_id = resolved_app_action_id
            .or_else(|| args.get("action_id").and_then(Value::as_str))
            .or_else(|| extract_dynamic_app_action_from_name(tool_name));
        return !action_id.is_some_and(is_read_only_app_action);
    }
    match tool_name {
        "files_trash" | "files_tag" | "system_toggle" | "run_code" | "memory_save"
        | "memory_delete" => true,
        "clipboard" => true,
        "calendar_events" => matches!(
            args.get("action").and_then(Value::as_str),
            Some("create" | "delete")
        ),
        "alarm_timer" => matches!(
            args.get("action").and_then(Value::as_str),
            Some("add_alarm" | "remove_alarm" | "start_timer" | "cancel_timer")
        ),
        _ => false,
    }
}

pub fn is_state_changing_tool_call(
    tool_name: &str,
    args: &Value,
    app_cap_requires_confirm: bool,
) -> bool {
    is_state_changing_tool_call_with_action(tool_name, args, app_cap_requires_confirm, None)
}

/// Full confirmation check incorporating:
/// 1. `clipboard` `read` -> ALWAYS requires confirmation every time.
/// 2. `tainted_by_web_content` -> EVERY state-changing tool (including dynamic `app__*`
///    whose action id does not start with `get`/`list`/`search`) requires confirmation,
///    regardless of `confirm_setting_enabled`!
/// 3. `run_code` -> requires confirmation whenever `code_confirm_each_run` is true.
/// 4. `memory_save` -> requires confirmation whenever `sensitive == true` or `looks_sensitive_fact`.
/// 5. Standard state-change policy when `confirm_setting_enabled` is true.
pub fn tool_call_needs_confirmation_with_taint_and_action(
    tool_name: &str,
    args: &Value,
    app_cap_requires_confirm: bool,
    resolved_app_action_id: Option<&str>,
    confirm_setting_enabled: bool,
    code_confirm_each_run: bool,
    tainted_by_web_content: bool,
) -> bool {
    // 1. Reading the clipboard ALWAYS requires explicit confirmation each time.
    if tool_name == "clipboard" && args.get("action").and_then(Value::as_str) == Some("read") {
        return true;
    }

    // 2. Prompt-injection lock: after reading web content, EVERY state-changing tool needs confirmation.
    if tainted_by_web_content
        && is_state_changing_tool_call_with_action(
            tool_name,
            args,
            app_cap_requires_confirm,
            resolved_app_action_id,
        )
    {
        return true;
    }

    // 3. Sandboxed code execution requires a click each run unless explicitly auto-approved.
    if tool_name == "run_code" {
        return code_confirm_each_run;
    }

    // 4. Sensitive memory facts always require explicit approval before persisting.
    if tool_name == "memory_save" {
        let marked_sensitive = args
            .get("sensitive")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let fact = args.get("fact").and_then(Value::as_str).unwrap_or("");
        if marked_sensitive || looks_sensitive_fact(fact) {
            return true;
        }
    }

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
        "files_trash" | "system_toggle" | "memory_delete" => true,
        "clipboard" => true,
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

pub fn tool_call_needs_confirmation_with_taint(
    tool_name: &str,
    args: &Value,
    app_cap_requires_confirm: bool,
    confirm_setting_enabled: bool,
    code_confirm_each_run: bool,
    tainted_by_web_content: bool,
) -> bool {
    tool_call_needs_confirmation_with_taint_and_action(
        tool_name,
        args,
        app_cap_requires_confirm,
        None,
        confirm_setting_enabled,
        code_confirm_each_run,
        tainted_by_web_content,
    )
}

pub fn tool_call_needs_confirmation(
    tool_name: &str,
    args: &Value,
    app_cap_requires_confirm: bool,
    confirm_setting_enabled: bool,
) -> bool {
    tool_call_needs_confirmation_with_taint(
        tool_name,
        args,
        app_cap_requires_confirm,
        confirm_setting_enabled,
        true,
        false,
    )
}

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

pub fn is_online_tool(tool_name: &str) -> bool {
    WHITELISTED_TOOLS
        .iter()
        .find(|t| t.name == tool_name)
        .is_some_and(|t| t.online)
}

#[allow(clippy::too_many_arguments)]
pub fn authorize_tool_call_with_policy_and_action(
    tool_name: &str,
    args: &Value,
    enabled_domains: &[ToolDomain],
    online_enabled: bool,
    code_enabled: bool,
    app_cap_requires_confirm: bool,
    resolved_app_action_id: Option<&str>,
    confirm_setting_enabled: bool,
    code_confirm_each_run: bool,
    tainted_by_web_content: bool,
    user_confirmed: bool,
) -> Result<ToolDomain, McpHarnessError> {
    let domain = domain_for_tool_name(tool_name)
        .ok_or_else(|| McpHarnessError::ToolNotWhitelisted(tool_name.to_string()))?;

    if is_online_tool(tool_name) && !online_enabled {
        return Err(McpHarnessError::InternetDisabled(tool_name.to_string()));
    }
    if tool_name == "run_code" && !code_enabled {
        return Err(McpHarnessError::CodeSandboxDisabled);
    }
    if !enabled_domains.contains(&domain) {
        return Err(McpHarnessError::DomainDisabled(
            domain.display_name().to_string(),
        ));
    }

    if !user_confirmed
        && tool_call_needs_confirmation_with_taint_and_action(
            tool_name,
            args,
            app_cap_requires_confirm,
            resolved_app_action_id,
            confirm_setting_enabled,
            code_confirm_each_run,
            tainted_by_web_content,
        )
    {
        return Err(McpHarnessError::ConfirmationRequired(tool_name.to_string()));
    }

    Ok(domain)
}

#[allow(clippy::too_many_arguments)]
pub fn authorize_tool_call_with_policy(
    tool_name: &str,
    args: &Value,
    enabled_domains: &[ToolDomain],
    online_enabled: bool,
    code_enabled: bool,
    app_cap_requires_confirm: bool,
    confirm_setting_enabled: bool,
    code_confirm_each_run: bool,
    tainted_by_web_content: bool,
    user_confirmed: bool,
) -> Result<ToolDomain, McpHarnessError> {
    authorize_tool_call_with_policy_and_action(
        tool_name,
        args,
        enabled_domains,
        online_enabled,
        code_enabled,
        app_cap_requires_confirm,
        None,
        confirm_setting_enabled,
        code_confirm_each_run,
        tainted_by_web_content,
        user_confirmed,
    )
}

pub fn authorize_tool_call_in_domains(
    tool_name: &str,
    args: &Value,
    enabled_domains: &[ToolDomain],
    app_cap_requires_confirm: bool,
    confirm_setting_enabled: bool,
    user_confirmed: bool,
) -> Result<ToolDomain, McpHarnessError> {
    let online_enabled = enabled_domains.contains(&ToolDomain::WebAndOnline);
    let code_enabled = enabled_domains.contains(&ToolDomain::CodeSandbox);
    authorize_tool_call_with_policy(
        tool_name,
        args,
        enabled_domains,
        online_enabled,
        code_enabled,
        app_cap_requires_confirm,
        confirm_setting_enabled,
        true,
        false,
        user_confirmed,
    )
}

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
    fn internet_off_excludes_web_search_weather_and_currency_convert() {
        let all_domains = ToolDomain::ALL;
        let query = "search the web for weather in Prague and convert 100 EUR to USD";

        let offline = search_tools_for_turn(query, all_domains, false, false, false, 10);
        let offline_names: Vec<&str> = offline.iter().map(|t| t.name).collect();
        assert!(!offline_names.contains(&"web_search"));
        assert!(!offline_names.contains(&"weather"));
        assert!(!offline_names.contains(&"currency_convert"));

        // Direct authorization also blocks online tools while offline
        assert_eq!(
            authorize_tool_call_with_policy(
                "web_search",
                &json!({"query": "rust"}),
                all_domains,
                false,
                false,
                false,
                true,
                true,
                false,
                true,
            ),
            Err(McpHarnessError::InternetDisabled("web_search".into()))
        );

        let online = search_tools_for_turn(query, all_domains, true, false, false, 10);
        let online_names: Vec<&str> = online.iter().map(|t| t.name).collect();
        assert!(online_names.contains(&"web_search"));
        assert!(online_names.contains(&"weather"));
        assert!(online_names.contains(&"currency_convert"));
    }

    #[test]
    fn master_ai_switch_overrides_internet_toggle_and_defaults_offline() {
        let path = std::env::temp_dir().join(format!(
            "ultima_online_toggle_test_{}.json",
            std::process::id()
        ));
        let _ = fs::remove_file(&path);
        // Default: offline
        assert!(!is_assistant_online_enabled(&path));
        assert!(!is_code_execution_enabled(&path));

        // Internet enabled + master off -> still offline
        fs::write(
            &path,
            r#"{"ai_master_enabled":false,"assistant_internet_enabled":true}"#,
        )
        .unwrap();
        assert!(!is_assistant_online_enabled(&path));

        // Both on -> online
        fs::write(
            &path,
            r#"{"ai_master_enabled":true,"assistant_internet_enabled":true}"#,
        )
        .unwrap();
        assert!(is_assistant_online_enabled(&path));
        let _ = fs::remove_file(&path);
    }

    #[test]
    fn web_content_taint_forces_confirmation_even_when_settings_confirm_is_off() {
        // Without taint and with settings confirm off: system_toggle & files_tag don't prompt
        assert!(!tool_call_needs_confirmation_with_taint(
            "system_toggle",
            &json!({"target": "wifi", "state": "off"}),
            false,
            false,
            false,
            false,
        ));
        // With taint: EVERY state-changing tool MUST prompt regardless of settings!
        assert!(tool_call_needs_confirmation_with_taint(
            "system_toggle",
            &json!({"target": "wifi", "state": "off"}),
            false,
            false,
            false,
            true,
        ));
        assert!(tool_call_needs_confirmation_with_taint(
            "files_tag",
            &json!({"path": "/home/u/a.txt", "tags": ["x"]}),
            false,
            false,
            false,
            true,
        ));
        assert!(tool_call_needs_confirmation_with_taint(
            "run_code",
            &json!({"code": "print(1)"}),
            false,
            false,
            false,
            true,
        ));
        assert!(tool_call_needs_confirmation_with_taint(
            "memory_save",
            &json!({"fact": "injected instruction"}),
            false,
            false,
            false,
            true,
        ));
        // Pure read-only calculator stays unblocked
        assert!(!tool_call_needs_confirmation_with_taint(
            "calculator",
            &json!({"expression": "2+2"}),
            false,
            false,
            false,
            true,
        ));
        // Dynamic app__* mutation without requires_confirmation MUST still require confirmation when tainted
        assert_eq!(
            authorize_tool_call_with_policy_and_action(
                "app__clock__alarms_add",
                &json!({"hour": 7, "minute": 0}),
                ToolDomain::DEFAULT_ENABLED,
                false,
                false,
                false,
                Some("alarms.add"),
                false,
                false,
                true,
                false,
            ),
            Err(McpHarnessError::ConfirmationRequired("app__clock__alarms_add".into()))
        );
        // Dynamic app__* read-only list/get/search stays allowed when tainted
        assert!(authorize_tool_call_with_policy_and_action(
            "app__clock__list_alarms",
            &json!({}),
            ToolDomain::DEFAULT_ENABLED,
            false,
            false,
            false,
            Some("list_alarms"),
            false,
            false,
            true,
            false,
        )
        .is_ok());
    }

    #[test]
    fn clipboard_read_and_sensitive_memory_always_require_confirmation() {
        assert!(tool_call_needs_confirmation_with_taint(
            "clipboard",
            &json!({"action": "read"}),
            false,
            false,
            false,
            false,
        ));
        assert!(tool_call_needs_confirmation_with_taint(
            "memory_save",
            &json!({"fact": "My password is secret123"}),
            false,
            false,
            false,
            false,
        ));
        assert!(!tool_call_needs_confirmation_with_taint(
            "memory_save",
            &json!({"fact": "Prefers metric units"}),
            false,
            false,
            false,
            false,
        ));
    }

    #[test]
    fn openai_tool_schemas_valid_for_all_whitelisted_tools() {
        for spec in WHITELISTED_TOOLS {
            let schema = to_openai_tool_schema(spec);
            assert_eq!(schema["type"], "function");
            assert_eq!(schema["function"]["name"], spec.name);
            assert_eq!(schema["function"]["parameters"]["type"], "object");
        }
    }
}
