//! Strictly whitelisted, typed-argument OS & agent tool executor for Ultima Assistant.
//!
//! Every tool takes structured JSON arguments chosen by the model (via OpenAI `tool_calls`),
//! enforces online opt-in, code-sandbox opt-in, untrusted web-content confirmation lock,
//! D-Bus reply checking, and CLI exit-status checking.

use crate::app_automation::{invoke_app_automation, resolve_dynamic_app_tool, DiscoveredApp};
use crate::attachments::{read_attachment_page, LoadedAttachment};
use crate::calc::{
    convert_currency_ecb, convert_physical_units, default_ecb_cache_path, evaluate_expression,
    format_clean_number,
};
use crate::clipboard::{build_clipboard_plan, execute_clipboard_plan};
use crate::code_sandbox::{run_python_in_bwrap, CodeSandboxLimits};
use crate::desktop_apps::{find_desktop_app, launch_desktop_app, scan_installed_apps};
use crate::eds::execute_calendar_tool;
use crate::mcp_stdio::{
    call_stdio_mcp_tool, default_mcp_config_path, load_mcp_config, McpServersConfig, RemoteMcpTool,
};
use crate::mcp_tools::{
    authorize_tool_call_with_policy_and_action, default_settings_path, is_assistant_online_enabled,
    is_code_execution_enabled, load_enabled_tool_domains, read_code_confirm_each_run_from,
    read_confirm_state_changes_setting_from, McpHarnessError, ToolDomain,
};
use crate::memory::{
    add_memory, default_memory_path, delete_memory, load_memories, search_memories, try_embed_256d,
};
use crate::notifications::execute_notifications_summary;
use crate::screen_context::capture_screen_context_via_portal;
use crate::weather::execute_weather;
use crate::web_search::{
    execute_web_search, is_web_search_not_configured_err, validate_outbound_query, OutboundCheck,
    WebSource, WEB_SEARCH_NOT_CONFIGURED_MSG,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

pub const ALARMS_BUS_NAME: &str = "org.ultima.Alarms";
pub const ALARMS_OBJECT_PATH: &str = "/org/ultima/Alarms";
pub const ALARMS_INTERFACE: &str = "org.ultima.Alarms";
pub const MAX_TIMER_SECONDS: u32 = 7 * 24 * 60 * 60;

pub const SEARCH_BUS_NAME: &str = "org.ultima.Search";
pub const SEARCH_OBJECT_PATH: &str = "/org/ultima/Search";
pub const SEARCH_INTERFACE: &str = "org.ultima.Search";

pub const HUB_BUS_NAME: &str = "org.ultima.Hub";
pub const HUB_OBJECT_PATH: &str = "/org/ultima/Hub";
pub const HUB_INTERFACE: &str = "org.ultima.Hub";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuickActionSpec {
    /// `"app_automation"` | `"open_app"` | `"open_path"`
    pub kind: String,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action_id: Option<String>,
    #[serde(default)]
    pub params_json: String,
    #[serde(default)]
    pub target: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolExecutionResult {
    pub tool_name: String,
    pub ok: bool,
    pub trace_summary: String,
    pub observation: String,
    pub suggested_actions: Vec<QuickActionSpec>,
    /// True when the tool reached the internet (rendered with a `🌐` trace icon).
    #[serde(default)]
    pub is_online: bool,
    /// True when `observation` contains untrusted web text (locks all subsequent state
    /// changes in this turn behind mandatory user confirmation).
    #[serde(default)]
    pub untrusted_web_content: bool,
    /// True when local private data (files, attachments, clipboard, memory) entered the turn.
    #[serde(default)]
    pub read_local_sensitive_data: bool,
    /// Clickable web sources displayed below the answer.
    #[serde(default)]
    pub sources: Vec<WebSource>,
    /// Pictures to show under the answer: charts made by `run_code`, photos that were found.
    #[serde(default)]
    pub generated_images: Vec<PathBuf>,
    /// Optional `data:image/png;base64,...` screenshot from `screen_context` for LFM3-VL.
    #[serde(default)]
    pub vision_image_data_url: Option<String>,
    /// Optional direct user-facing reply (e.g. one-sentence setup hint when web search isn't
    /// configured yet) that short-circuits the tool loop instead of surfacing a raw error.
    #[serde(default)]
    pub direct_user_reply: Option<String>,
}

impl ToolExecutionResult {
    pub fn ok(
        tool_name: impl Into<String>,
        trace_summary: impl Into<String>,
        observation: impl Into<String>,
        suggested_actions: Vec<QuickActionSpec>,
    ) -> Self {
        Self {
            tool_name: tool_name.into(),
            ok: true,
            trace_summary: trace_summary.into(),
            observation: observation.into(),
            suggested_actions,
            is_online: false,
            untrusted_web_content: false,
            read_local_sensitive_data: false,
            sources: Vec::new(),
            generated_images: Vec::new(),
            vision_image_data_url: None,
            direct_user_reply: None,
        }
    }

    pub fn err(
        tool_name: impl Into<String>,
        trace_summary: impl Into<String>,
        error: impl Into<String>,
    ) -> Self {
        let msg = error.into();
        Self {
            tool_name: tool_name.into(),
            ok: false,
            trace_summary: trace_summary.into(),
            observation: json!({ "ok": false, "error": msg }).to_string(),
            suggested_actions: Vec::new(),
            is_online: false,
            untrusted_web_content: false,
            read_local_sensitive_data: false,
            sources: Vec::new(),
            generated_images: Vec::new(),
            vision_image_data_url: None,
            direct_user_reply: None,
        }
    }
}

/// Runtime policy & discovery snapshot passed to `execute_tool_call_with_state`.
#[derive(Debug, Clone)]
pub struct ToolExecutionContext {
    pub enabled_domains: Vec<ToolDomain>,
    pub online_enabled: bool,
    pub code_execution_enabled: bool,
    pub code_confirm_each_run: bool,
    pub confirm_state_changes: bool,
    pub user_prompt: String,
    pub attachments: Vec<LoadedAttachment>,
    pub discovered_apps: Vec<DiscoveredApp>,
    pub mcp_config: McpServersConfig,
    pub mcp_tools: Vec<RemoteMcpTool>,
    pub settings_path: PathBuf,
    pub memory_path: PathBuf,
    pub ai_endpoint: String,
}

impl ToolExecutionContext {
    pub fn load_default() -> Result<Self, String> {
        let settings_path = default_settings_path()?;
        let memory_path = default_memory_path()?;
        Ok(Self {
            enabled_domains: load_enabled_tool_domains(&settings_path),
            online_enabled: is_assistant_online_enabled(&settings_path),
            code_execution_enabled: is_code_execution_enabled(&settings_path),
            code_confirm_each_run: read_code_confirm_each_run_from(&settings_path),
            confirm_state_changes: read_confirm_state_changes_setting_from(&settings_path),
            user_prompt: String::new(),
            attachments: Vec::new(),
            discovered_apps: Vec::new(),
            mcp_config: load_mcp_config(&default_mcp_config_path()),
            mcp_tools: Vec::new(),
            settings_path,
            memory_path,
            ai_endpoint: std::env::var("ULTIMA_AI_ENDPOINT")
                .unwrap_or_else(|_| "http://127.0.0.1:11435".into()),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CliCommandPlan {
    pub program: &'static str,
    pub args: Vec<String>,
    pub summary: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchDbusPlan {
    pub bus_name: &'static str,
    pub object_path: &'static str,
    pub interface: &'static str,
    pub method: &'static str,
    pub signature: &'static str,
    pub query: String,
    pub category: String,
    pub limit: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TagDbusPlan {
    pub bus_name: &'static str,
    pub object_path: &'static str,
    pub interface: &'static str,
    pub method: &'static str,
    pub signature: &'static str,
    pub path: String,
    pub tags: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SystemTogglePlan {
    Cli(CliCommandPlan),
    HubDnd {
        bus_name: &'static str,
        object_path: &'static str,
        interface: &'static str,
        method: &'static str,
        signature: &'static str,
        enable: bool,
        summary: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AlarmDbusPlan {
    ListAlarms {
        bus_name: &'static str,
        object_path: &'static str,
        interface: &'static str,
        method: &'static str,
        signature: &'static str,
    },
    AddAlarm {
        bus_name: &'static str,
        object_path: &'static str,
        interface: &'static str,
        method: &'static str,
        signature: &'static str,
        alarm_json: String,
        display_time: String,
        label: String,
    },
    RemoveAlarm {
        bus_name: &'static str,
        object_path: &'static str,
        interface: &'static str,
        method: &'static str,
        signature: &'static str,
        id: String,
    },
    StartTimer {
        bus_name: &'static str,
        object_path: &'static str,
        interface: &'static str,
        method: &'static str,
        signature: &'static str,
        label: String,
        seconds: u32,
    },
    ListTimers {
        bus_name: &'static str,
        object_path: &'static str,
        interface: &'static str,
        method: &'static str,
        signature: &'static str,
    },
    CancelTimer {
        bus_name: &'static str,
        object_path: &'static str,
        interface: &'static str,
        method: &'static str,
        signature: &'static str,
        id: Option<String>,
    },
}

pub fn expand_user_path(raw: &str) -> PathBuf {
    let trimmed = raw.trim();
    if let Some(rest) = trimmed.strip_prefix("~/") {
        if let Some(home) = dirs::home_dir() {
            return home.join(rest);
        }
    }
    PathBuf::from(trimmed)
}

pub fn is_safe_trash_target(path: &Path, home_dir: &Path) -> bool {
    if path
        .components()
        .any(|c| matches!(c, std::path::Component::ParentDir))
    {
        return false;
    }
    path.starts_with(home_dir) && path != home_dir
}

pub fn move_to_xdg_trash(path: &Path) -> std::io::Result<PathBuf> {
    let trash_root = dirs::data_local_dir()
        .unwrap_or_else(|| PathBuf::from("/tmp"))
        .join("Trash");
    let files_dir = trash_root.join("files");
    let info_dir = trash_root.join("info");
    fs::create_dir_all(&files_dir)?;
    fs::create_dir_all(&info_dir)?;

    let base_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("trashed_item");
    let mut fname = base_name.to_string();
    let mut dest = files_dir.join(&fname);
    if dest.exists() {
        let stamp = chrono::Utc::now().timestamp_millis();
        fname = format!("{base_name}.{stamp}");
        dest = files_dir.join(&fname);
    }
    let info_path = info_dir.join(format!("{fname}.trashinfo"));
    let deletion_date = chrono::Local::now().format("%Y-%m-%dT%H:%M:%S");
    let info_body = format!(
        "[Trash Info]\nPath={}\nDeletionDate={deletion_date}\n",
        path.display()
    );
    fs::write(info_path, info_body)?;
    fs::rename(path, &dest)?;
    Ok(dest)
}

pub fn run_checked_command(program: &str, args: &[String]) -> Result<String, String> {
    let output = Command::new(program)
        .args(args)
        .output()
        .map_err(|e| format!("Failed to run `{program}`: {e}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
        let detail = if !stderr.is_empty() {
            stderr
        } else if !stdout.is_empty() {
            stdout
        } else {
            format!("exited with {}", output.status)
        };
        return Err(format!("`{program}` failed: {detail}"));
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

pub fn build_files_search_plan(args: &Value) -> Result<SearchDbusPlan, String> {
    let query = args
        .get("query")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "files_search requires non-empty `query`".to_string())?
        .to_string();
    let category = match args.get("category").and_then(Value::as_str).unwrap_or("all") {
        c @ ("all" | "docs" | "photos" | "audio" | "videos") => c.to_string(),
        other => {
            return Err(format!(
                "Invalid files_search category `{other}` (expected all|docs|photos|audio|videos)"
            ));
        }
    };
    let limit = args
        .get("limit")
        .and_then(Value::as_u64)
        .unwrap_or(5)
        .clamp(1, 20) as u32;
    Ok(SearchDbusPlan {
        bus_name: SEARCH_BUS_NAME,
        object_path: SEARCH_OBJECT_PATH,
        interface: SEARCH_INTERFACE,
        method: "Search",
        signature: "ssu",
        query,
        category,
        limit,
    })
}

pub fn build_files_tag_plan(args: &Value) -> Result<TagDbusPlan, String> {
    let raw_path = args
        .get("path")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "files_tag requires non-empty `path`".to_string())?;
    let path = expand_user_path(raw_path).to_string_lossy().into_owned();
    let arr = args
        .get("tags")
        .and_then(Value::as_array)
        .ok_or_else(|| "files_tag requires array `tags`".to_string())?;
    let mut tags = Vec::new();
    for item in arr {
        if let Some(raw) = item.as_str() {
            let clean = raw.trim().trim_start_matches('#').to_lowercase();
            if !clean.is_empty() && !tags.contains(&clean) {
                tags.push(clean);
            }
        }
    }
    if tags.is_empty() {
        return Err("files_tag requires at least one non-empty tag".into());
    }
    Ok(TagDbusPlan {
        bus_name: SEARCH_BUS_NAME,
        object_path: SEARCH_OBJECT_PATH,
        interface: SEARCH_INTERFACE,
        method: "SetTags",
        signature: "sas",
        path,
        tags,
    })
}

pub fn build_media_control_command(args: &Value) -> Result<CliCommandPlan, String> {
    let action = args
        .get("action")
        .and_then(Value::as_str)
        .ok_or_else(|| "media_control requires `action`".to_string())?;
    match action {
        "play" => Ok(CliCommandPlan {
            program: "playerctl",
            args: vec!["play".into()],
            summary: "Resumed MPRIS2 playback".into(),
        }),
        "pause" => Ok(CliCommandPlan {
            program: "playerctl",
            args: vec!["pause".into()],
            summary: "Paused MPRIS2 playback".into(),
        }),
        "play_pause" => Ok(CliCommandPlan {
            program: "playerctl",
            args: vec!["play-pause".into()],
            summary: "Toggled MPRIS2 play/pause".into(),
        }),
        "next" => Ok(CliCommandPlan {
            program: "playerctl",
            args: vec!["next".into()],
            summary: "Skipped to next track".into(),
        }),
        "previous" => Ok(CliCommandPlan {
            program: "playerctl",
            args: vec!["previous".into()],
            summary: "Switched to previous track".into(),
        }),
        "stop" => Ok(CliCommandPlan {
            program: "playerctl",
            args: vec!["stop".into()],
            summary: "Stopped MPRIS2 playback".into(),
        }),
        "mute_toggle" => Ok(CliCommandPlan {
            program: "wpctl",
            args: vec!["set-mute".into(), "@DEFAULT_AUDIO_SINK@".into(), "toggle".into()],
            summary: "Toggled PipeWire audio mute".into(),
        }),
        "volume_up" => {
            let step = args
                .get("step_percent")
                .and_then(Value::as_u64)
                .unwrap_or(5)
                .clamp(1, 50);
            Ok(CliCommandPlan {
                program: "wpctl",
                args: vec![
                    "set-volume".into(),
                    "-l".into(),
                    "1.0".into(),
                    "@DEFAULT_AUDIO_SINK@".into(),
                    format!("{step}%+"),
                ],
                summary: format!("Raised audio volume by {step}%"),
            })
        }
        "volume_down" => {
            let step = args
                .get("step_percent")
                .and_then(Value::as_u64)
                .unwrap_or(5)
                .clamp(1, 50);
            Ok(CliCommandPlan {
                program: "wpctl",
                args: vec![
                    "set-volume".into(),
                    "@DEFAULT_AUDIO_SINK@".into(),
                    format!("{step}%-"),
                ],
                summary: format!("Lowered audio volume by {step}%"),
            })
        }
        "set_volume" => {
            let vol = args
                .get("volume_percent")
                .and_then(Value::as_u64)
                .ok_or_else(|| "media_control set_volume requires `volume_percent` (0-100)".to_string())?;
            if vol > 100 {
                return Err(format!("volume_percent {vol} is out of range 0..=100"));
            }
            Ok(CliCommandPlan {
                program: "wpctl",
                args: vec![
                    "set-volume".into(),
                    "@DEFAULT_AUDIO_SINK@".into(),
                    format!("{vol}%"),
                ],
                summary: format!("Set audio volume to {vol}%"),
            })
        }
        other => Err(format!("Unsupported media_control action `{other}`")),
    }
}

pub fn build_system_toggle_plan(args: &Value) -> Result<SystemTogglePlan, String> {
    let target = args
        .get("target")
        .and_then(Value::as_str)
        .ok_or_else(|| "system_toggle requires `target` (wifi|bluetooth|dnd|brightness)".to_string())?;

    let require_state = || -> Result<&'static str, String> {
        match args.get("state").and_then(Value::as_str) {
            Some("on") => Ok("on"),
            Some("off") => Ok("off"),
            _ => Err(format!(
                "system_toggle target `{target}` requires `state`: 'on' or 'off'"
            )),
        }
    };

    match target {
        "wifi" => {
            let state = require_state()?;
            Ok(SystemTogglePlan::Cli(CliCommandPlan {
                program: "nmcli",
                args: vec!["radio".into(), "wifi".into(), state.into()],
                summary: format!("Set Wi-Fi radio {state}"),
            }))
        }
        "bluetooth" => {
            let state = require_state()?;
            Ok(SystemTogglePlan::Cli(CliCommandPlan {
                program: "bluetoothctl",
                args: vec!["power".into(), state.into()],
                summary: format!("Set Bluetooth power {state}"),
            }))
        }
        "dnd" => {
            let state = require_state()?;
            let enable = state == "on";
            Ok(SystemTogglePlan::HubDnd {
                bus_name: HUB_BUS_NAME,
                object_path: HUB_OBJECT_PATH,
                interface: HUB_INTERFACE,
                method: "SetDnd",
                signature: "b",
                enable,
                summary: format!("Set Do Not Disturb {state}"),
            })
        }
        "brightness" => {
            if let Some(pct) = args.get("brightness_percent").and_then(Value::as_u64) {
                if !(1..=100).contains(&pct) {
                    return Err(format!("brightness_percent {pct} is out of range 1..=100"));
                }
                return Ok(SystemTogglePlan::Cli(CliCommandPlan {
                    program: "brightnessctl",
                    args: vec!["set".into(), format!("{pct}%")],
                    summary: format!("Set screen brightness to {pct}%"),
                }));
            }
            if let Some(delta) = args.get("brightness_delta_percent").and_then(Value::as_i64) {
                if delta == 0 || !(-100..=100).contains(&delta) {
                    return Err(format!(
                        "brightness_delta_percent {delta} must be non-zero in -100..=100"
                    ));
                }
                let arg = if delta > 0 {
                    format!("{delta}%+")
                } else {
                    format!("{}%-", delta.unsigned_abs())
                };
                return Ok(SystemTogglePlan::Cli(CliCommandPlan {
                    program: "brightnessctl",
                    args: vec!["set".into(), arg.clone()],
                    summary: format!("Adjusted screen brightness ({arg})"),
                }));
            }
            Err("system_toggle brightness requires `brightness_percent` or `brightness_delta_percent`".into())
        }
        other => Err(format!(
            "Unsupported system_toggle target `{other}` (expected wifi|bluetooth|dnd|brightness)"
        )),
    }
}

fn parse_strict_hhmm(raw: &str) -> Result<(u32, u32), String> {
    let trimmed = raw.trim();
    let Some((h_s, m_s)) = trimmed.split_once(':') else {
        return Err(format!("Invalid HH:MM time `{trimmed}`"));
    };
    let hour: u32 = h_s
        .parse()
        .map_err(|_| format!("Invalid hour in `{trimmed}`"))?;
    let minute: u32 = m_s
        .parse()
        .map_err(|_| format!("Invalid minute in `{trimmed}`"))?;
    if hour >= 24 || minute >= 60 {
        return Err(format!("Time `{trimmed}` is out of 24-hour range 00:00..23:59"));
    }
    Ok((hour, minute))
}

pub fn build_alarm_timer_plan(args: &Value) -> Result<AlarmDbusPlan, String> {
    let action = args
        .get("action")
        .and_then(Value::as_str)
        .ok_or_else(|| {
            "alarm_timer requires `action`: list_alarms|add_alarm|remove_alarm|start_timer|list_timers|cancel_timer".to_string()
        })?;

    match action {
        "list_alarms" => Ok(AlarmDbusPlan::ListAlarms {
            bus_name: ALARMS_BUS_NAME,
            object_path: ALARMS_OBJECT_PATH,
            interface: ALARMS_INTERFACE,
            method: "ListAlarms",
            signature: "",
        }),
        "add_alarm" => {
            let (hour, minute) = if let Some(t) = args.get("time").and_then(Value::as_str) {
                parse_strict_hhmm(t)?
            } else {
                let h = args
                    .get("hour")
                    .and_then(Value::as_u64)
                    .ok_or_else(|| "add_alarm requires `time` (HH:MM) or `hour` + `minute`".to_string())?;
                let m = args.get("minute").and_then(Value::as_u64).unwrap_or(0);
                if h >= 24 || m >= 60 {
                    return Err(format!("Alarm time {h}:{m} is out of range"));
                }
                (h as u32, m as u32)
            };

            let mut repeat_weekdays: Vec<u32> = Vec::new();
            if let Some(arr) = args.get("repeat_weekdays").and_then(Value::as_array) {
                for item in arr {
                    let day = item
                        .as_u64()
                        .ok_or_else(|| "repeat_weekdays items must be integers 1..=7".to_string())?
                        as u32;
                    if !(1..=7).contains(&day) {
                        return Err(format!("weekday {day} is out of range 1..=7"));
                    }
                    if !repeat_weekdays.contains(&day) {
                        repeat_weekdays.push(day);
                    }
                }
                repeat_weekdays.sort_unstable();
            }

            let label = args
                .get("label")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("Alarm")
                .to_string();

            let alarm_json = json!({
                "id": "",
                "label": label,
                "hour": hour,
                "minute": minute,
                "repeat_weekdays": repeat_weekdays,
                "enabled": true,
                "snooze_enabled": true,
                "snooze_minutes": 5u32,
                "ringtone": "",
                "wake_system": true,
            })
            .to_string();

            Ok(AlarmDbusPlan::AddAlarm {
                bus_name: ALARMS_BUS_NAME,
                object_path: ALARMS_OBJECT_PATH,
                interface: ALARMS_INTERFACE,
                method: "AddAlarm",
                signature: "s",
                alarm_json,
                display_time: format!("{hour:02}:{minute:02}"),
                label,
            })
        }
        "remove_alarm" => {
            let id = args
                .get("id")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| "remove_alarm requires non-empty `id`".to_string())?
                .to_string();
            Ok(AlarmDbusPlan::RemoveAlarm {
                bus_name: ALARMS_BUS_NAME,
                object_path: ALARMS_OBJECT_PATH,
                interface: ALARMS_INTERFACE,
                method: "RemoveAlarm",
                signature: "s",
                id,
            })
        }
        "start_timer" => {
            let secs = args
                .get("seconds")
                .and_then(Value::as_u64)
                .ok_or_else(|| "start_timer requires positive integer `seconds`".to_string())?;
            if secs == 0 || secs > u64::from(MAX_TIMER_SECONDS) {
                return Err(format!(
                    "Timer duration {secs}s is out of range 1..={MAX_TIMER_SECONDS}"
                ));
            }
            let label = args
                .get("label")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("Timer")
                .to_string();
            Ok(AlarmDbusPlan::StartTimer {
                bus_name: ALARMS_BUS_NAME,
                object_path: ALARMS_OBJECT_PATH,
                interface: ALARMS_INTERFACE,
                method: "StartTimer",
                signature: "su",
                label,
                seconds: secs as u32,
            })
        }
        "list_timers" => Ok(AlarmDbusPlan::ListTimers {
            bus_name: ALARMS_BUS_NAME,
            object_path: ALARMS_OBJECT_PATH,
            interface: ALARMS_INTERFACE,
            method: "ListTimers",
            signature: "",
        }),
        "cancel_timer" => {
            let id = args
                .get("id")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            Ok(AlarmDbusPlan::CancelTimer {
                bus_name: ALARMS_BUS_NAME,
                object_path: ALARMS_OBJECT_PATH,
                interface: ALARMS_INTERFACE,
                method: "CancelTimer",
                signature: "s",
                id,
            })
        }
        other => Err(format!("Unsupported alarm_timer action `{other}`")),
    }
}

fn format_mm_ss(sec: u32) -> String {
    format!("{}:{:02}", sec / 60, sec % 60)
}

/// Asks the file search, and again while its model is still being loaded.
async fn search_files(conn: &zbus::Connection, plan: &SearchDbusPlan) -> Result<Value, String> {
    let mut tries = 0;
    loop {
        let reply = conn
            .call_method(
                Some(plan.bus_name),
                plan.object_path,
                Some(plan.interface),
                plan.method,
                &(plan.query.as_str(), plan.category.as_str(), plan.limit),
            )
            .await
            .map_err(|e| e.to_string())?;
        let json = reply.body().deserialize::<String>().map_err(|e| e.to_string())?;
        let found: Value = serde_json::from_str(&json).map_err(|e| e.to_string())?;
        tries += 1;
        if found["more_coming"] != true || tries > 30 {
            return Ok(found);
        }
        tokio::time::sleep(std::time::Duration::from_secs(2)).await;
    }
}

/// "15. 1. 2027" becomes "15. 1. 2027 (15 January 2027)": the small model reads the short form wrongly.
pub fn spell_out_dates(text: &str) -> String {
    const MONTHS: [&str; 12] = [
        "January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December",
    ];
    // Digits at the start of `s` and what follows them, after a full stop and at most one space.
    fn number(s: &str, stop: bool) -> Option<(u32, &str)> {
        let end = s.find(|c: char| !c.is_ascii_digit()).unwrap_or(s.len());
        let n = s.get(..end).filter(|d| !d.is_empty() && d.len() <= 4)?.parse().ok()?;
        let rest = &s[end..];
        if !stop {
            return Some((n, rest));
        }
        let rest = rest.strip_prefix('.')?;
        Some((n, rest.strip_prefix([' ', '\u{a0}']).unwrap_or(rest)))
    }
    let mut out = String::new();
    let mut rest = text;
    let mut before = ' ';
    while let Some(c) = rest.chars().next() {
        if c.is_ascii_digit() && !before.is_ascii_digit() && before != '.' {
            let date = number(rest, true).and_then(|(d, r)| {
                let (m, r) = number(r, true)?;
                let (y, r) = number(r, false)?;
                ((1..=31).contains(&d) && (1..=12).contains(&m) && (1900..=2100).contains(&y)).then_some((d, m, y, r))
            });
            if let Some((d, m, y, after)) = date {
                let written = &rest[..rest.len() - after.len()];
                out.push_str(&format!("{written} ({d} {} {y})", MONTHS[m as usize - 1]));
                rest = after;
                before = '0';
                continue;
            }
        }
        out.push(c);
        before = c;
        rest = &rest[c.len_utf8()..];
    }
    out
}

/// The results in a few words each: the model can only keep 4096 of them in mind.
fn describe_hits(found: &Value, text_of_first: &str) -> String {
    let hits = found["hits"].as_array().map(Vec::as_slice).unwrap_or_default();
    if hits.is_empty() {
        return "No files found.".into();
    }
    let mut out = String::from("Found files, the best first:\n");
    for (n, hit) in hits.iter().take(6).enumerate() {
        let part = |key: &str| hit[key].as_str().map(str::trim).filter(|s| !s.is_empty());
        out.push_str(&format!("{}. {}", n + 1, part("path").unwrap_or_default()));
        let kind = match part("match_label") {
            Some("What it shows") => "this photo shows what you searched for",
            other => other.unwrap_or("file"),
        };
        out.push_str(&format!(" ({kind}, {})", part("modified_display").unwrap_or("no date")));
        let people: Vec<&str> = hit["people"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
        if !people.is_empty() {
            out.push_str(&format!(" with {}", people.join(", ")));
        }
        if let Some(place) = part("location") {
            out.push_str(&format!(" in {place}"));
        }
        if let Some(words) = part("summary").or_else(|| part("snippet")) {
            out.push_str(&format!(": {}", words.replace('\n', " ").chars().take(160).collect::<String>()));
        }
        out.push('\n');
    }
    if !text_of_first.trim().is_empty() {
        out.push_str(&format!("\nText of the first file:\n{}\n", text_of_first.trim()));
    }
    spell_out_dates(&out)
}

/// When a photo fits best, the answer shows it, and the next ones too.
fn photos_to_show(found: &Value) -> Vec<PathBuf> {
    let hits = found["hits"].as_array().map(Vec::as_slice).unwrap_or_default();
    hits.iter()
        .take(3)
        .take_while(|h| h["category"] == "Photos")
        .filter_map(|h| h["path"].as_str())
        .filter(|p| {
            let p = p.to_lowercase();
            [".jpg", ".jpeg", ".png", ".webp"].iter().any(|end| p.ends_with(end))
        })
        .map(PathBuf::from)
        .collect()
}

fn quick_actions_for_search_hits(val: &Value) -> Vec<QuickActionSpec> {
    let mut actions = Vec::new();
    let Some(first) = val
        .get("hits")
        .and_then(Value::as_array)
        .and_then(|a| a.first())
    else {
        return actions;
    };
    let Some(path) = first.get("path").and_then(Value::as_str) else {
        return actions;
    };
    let low = path.to_lowercase();
    let start_sec = first
        .get("start_ms")
        .and_then(Value::as_u64)
        .map(|ms| (ms / 1000) as u32)
        .or_else(|| first.get("start_sec").and_then(Value::as_u64).map(|s| s as u32));

    if low.ends_with(".fcstd") || low.ends_with(".step") || low.ends_with(".stp") || low.ends_with(".stl") {
        actions.push(QuickActionSpec {
            kind: "open_app".into(),
            label: "Open in FreeCAD".into(),
            app: Some("FreeCAD".into()),
            action_id: None,
            params_json: String::new(),
            target: path.to_string(),
        });
    } else if low.ends_with(".mp4") || low.ends_with(".mkv") || low.ends_with(".webm") || low.ends_with(".mov") {
        let mut p = json!({ "path": path });
        let label = if let Some(sec) = start_sec.filter(|&s| s > 0) {
            p["start_sec"] = json!(sec);
            format!("Play from {}", format_mm_ss(sec))
        } else {
            "Open in Player".into()
        };
        actions.push(QuickActionSpec {
            kind: "app_automation".into(),
            label,
            app: Some("player".into()),
            action_id: Some("open".into()),
            params_json: p.to_string(),
            target: path.to_string(),
        });
    } else if low.ends_with(".flac") || low.ends_with(".mp3") || low.ends_with(".ogg") || low.ends_with(".m4a") || low.ends_with(".wav") {
        let mut p = json!({ "path": path });
        let label = if let Some(sec) = start_sec.filter(|&s| s > 0) {
            p["start_sec"] = json!(sec);
            format!("Play from {}", format_mm_ss(sec))
        } else {
            "Play in Music".into()
        };
        actions.push(QuickActionSpec {
            kind: "app_automation".into(),
            label,
            app: Some("music".into()),
            action_id: Some("open_file".into()),
            params_json: p.to_string(),
            target: path.to_string(),
        });
    } else {
        actions.push(QuickActionSpec {
            kind: "open_path".into(),
            label: "Open File".into(),
            app: None,
            action_id: None,
            params_json: String::new(),
            target: path.to_string(),
        });
    }

    actions.push(QuickActionSpec {
        kind: "app_automation".into(),
        label: "Show in Files".into(),
        app: Some("files".into()),
        action_id: Some("open_path".into()),
        params_json: json!({ "path": path }).to_string(),
        target: path.to_string(),
    });
    actions
}

/// Execute one model-requested tool call with full security state (web-content taint &
/// local-sensitive-read tracking).
pub async fn execute_tool_call_with_state(
    tool_name: &str,
    args: &Value,
    ctx: &ToolExecutionContext,
    user_confirmed: bool,
    tainted_by_web_content: bool,
    had_local_sensitive_reads: bool,
) -> Result<ToolExecutionResult, McpHarnessError> {
    let dynamic_app_target = resolve_dynamic_app_tool(tool_name, &ctx.discovered_apps);
    let known_app_confirm = dynamic_app_target
        .map(|(_, cap)| cap.requires_confirmation)
        .unwrap_or(false);
    let resolved_app_action = dynamic_app_target.map(|(_, cap)| cap.action_id.as_str());

    authorize_tool_call_with_policy_and_action(
        tool_name,
        args,
        &ctx.enabled_domains,
        ctx.online_enabled,
        ctx.code_execution_enabled,
        known_app_confirm,
        resolved_app_action,
        ctx.confirm_state_changes,
        ctx.code_confirm_each_run,
        tainted_by_web_content,
        user_confirmed,
    )?;

    // Dynamic org.ultima.AppAutomation tool (`app__<slug>__<action>`)
    if let Some((app, cap)) = dynamic_app_target {
        let enforce_confirm = ctx.confirm_state_changes || tainted_by_web_content;
        return match invoke_app_automation(
            &app.bus_name,
            &cap.action_id,
            args,
            enforce_confirm,
            user_confirmed,
        )
        .await?
        {
            Ok((display, res)) if res.ok => Ok(ToolExecutionResult::ok(
                tool_name,
                format!("{display}: {}", res.message),
                res.data_json.unwrap_or(res.message),
                Vec::new(),
            )),
            Ok((display, res)) => Ok(ToolExecutionResult::err(
                tool_name,
                format!("{display} `{}` failed", cap.action_id),
                res.message,
            )),
            Err(err) => Ok(ToolExecutionResult::err(
                tool_name,
                format!("AppAutomation `{}` failed", tool_name),
                err,
            )),
        };
    }

    // External stdio MCP server tool (`mcp__<server_id>__<tool_name>`)
    if tool_name.starts_with("mcp__") {
        let Some(remote) = ctx
            .mcp_tools
            .iter()
            .find(|t| crate::mcp_stdio::encode_mcp_tool_name(&t.server_id, &t.name) == tool_name)
        else {
            return Ok(ToolExecutionResult::err(
                tool_name,
                format!("MCP tool `{tool_name}` is not loaded"),
                format!("No enabled/approved MCP server exposes `{tool_name}`"),
            ));
        };
        return match call_stdio_mcp_tool(&ctx.mcp_config, &remote.server_id, &remote.name, args).await
        {
            Ok((true, text)) => Ok(ToolExecutionResult::ok(
                tool_name,
                format!("MCP `{}` ran `{}`", remote.server_id, remote.name),
                text,
                Vec::new(),
            )),
            Ok((false, err_text)) => Ok(ToolExecutionResult::err(
                tool_name,
                format!("MCP `{}` `{}` returned an error", remote.server_id, remote.name),
                err_text,
            )),
            Err(err) => Ok(ToolExecutionResult::err(
                tool_name,
                format!("MCP `{}` call failed", remote.server_id),
                err,
            )),
        };
    }

    match tool_name {
        "web_search" => {
            let url_arg = args.get("url").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty());
            let query_arg = args.get("query").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty());
            let (check_text, is_url) = if let Some(u) = url_arg {
                (u, true)
            } else if let Some(q) = query_arg {
                let looks_url = q.starts_with("http://") || q.starts_with("https://");
                (q, looks_url)
            } else {
                return Ok(ToolExecutionResult::err(
                    tool_name,
                    "Missing query or url for web_search",
                    "web_search requires `query` or `url`",
                ));
            };

            let local_sensitive = had_local_sensitive_reads || !ctx.attachments.is_empty();
            match validate_outbound_query(check_text, is_url, &ctx.user_prompt, local_sensitive) {
                Ok(OutboundCheck::Allowed) => {}
                Ok(OutboundCheck::NeedsApproval(reason)) => {
                    if !user_confirmed {
                        return Err(McpHarnessError::ConfirmationRequired(reason));
                    }
                }
                Err(e) => {
                    let mut res = ToolExecutionResult::err(tool_name, format!("Blocked outbound query: {e}"), e);
                    res.is_online = true;
                    return Ok(res);
                }
            }

            let (q_pass, u_pass) = if is_url {
                (None, Some(check_text))
            } else {
                (Some(check_text), None)
            };

            match execute_web_search(q_pass, u_pass, &ctx.settings_path).await {
                Ok(out) => {
                    let mut res = ToolExecutionResult::ok(
                        tool_name,
                        out.trace_step,
                        out.formatted_context,
                        Vec::new(),
                    );
                    res.is_online = true;
                    res.untrusted_web_content = true;
                    res.sources = out.sources;
                    Ok(res)
                }
                Err(err) => {
                    let mut res = if is_web_search_not_configured_err(&err) {
                        let mut r = ToolExecutionResult::err(
                            tool_name,
                            "Web search isn't set up yet (Settings → Local AI & Search)",
                            WEB_SEARCH_NOT_CONFIGURED_MSG,
                        );
                        r.direct_user_reply = Some(WEB_SEARCH_NOT_CONFIGURED_MSG.to_string());
                        r
                    } else {
                        ToolExecutionResult::err(
                            tool_name,
                            format!("Web search failed for \"{check_text}\""),
                            err,
                        )
                    };
                    res.is_online = true;
                    Ok(res)
                }
            }
        }
        "weather" => {
            let city = args.get("city").and_then(Value::as_str);
            let days = args.get("days").and_then(Value::as_u64).unwrap_or(3) as u32;
            match execute_weather(city, days, &ctx.settings_path).await {
                Ok((trace, obs)) => {
                    let mut res = ToolExecutionResult::ok(tool_name, trace, obs, Vec::new());
                    res.is_online = true;
                    Ok(res)
                }
                Err(err) => {
                    let mut res = ToolExecutionResult::err(tool_name, "Weather lookup failed", err);
                    res.is_online = true;
                    Ok(res)
                }
            }
        }
        "calculator" => {
            let Some(expr) = args.get("expression").and_then(Value::as_str) else {
                return Ok(ToolExecutionResult::err(
                    tool_name,
                    "Missing expression",
                    "calculator requires `expression`",
                ));
            };
            match evaluate_expression(expr) {
                Ok(val) => {
                    let formatted = format_clean_number(val);
                    Ok(ToolExecutionResult::ok(
                        tool_name,
                        format!("Calculated `{expr}` = {formatted}"),
                        json!({ "ok": true, "expression": expr, "result": val, "formatted": formatted }).to_string(),
                        Vec::new(),
                    ))
                }
                Err(err) => Ok(ToolExecutionResult::err(
                    tool_name,
                    format!("Calculation error for `{expr}`"),
                    err,
                )),
            }
        }
        "unit_convert" => {
            let Some(value) = args.get("value").and_then(Value::as_f64) else {
                return Ok(ToolExecutionResult::err(
                    tool_name,
                    "Missing numeric value",
                    "unit_convert requires numeric `value`",
                ));
            };
            let from = args.get("from").and_then(Value::as_str).unwrap_or("");
            let to = args.get("to").and_then(Value::as_str).unwrap_or("");
            match convert_physical_units(value, from, to) {
                Ok((out, unit_label)) => {
                    let formatted = format_clean_number(out);
                    Ok(ToolExecutionResult::ok(
                        tool_name,
                        format!("Converted {value} {from} = {formatted} {unit_label}"),
                        json!({ "ok": true, "value": out, "formatted": formatted, "unit": unit_label }).to_string(),
                        Vec::new(),
                    ))
                }
                Err(err) => Ok(ToolExecutionResult::err(
                    tool_name,
                    format!("Unit conversion `{from}` → `{to}` failed"),
                    err,
                )),
            }
        }
        "currency_convert" => {
            let Some(amount) = args.get("amount").and_then(Value::as_f64) else {
                return Ok(ToolExecutionResult::err(
                    tool_name,
                    "Missing amount",
                    "currency_convert requires numeric `amount`",
                ));
            };
            let from = args.get("from").and_then(Value::as_str).unwrap_or("");
            let to = args.get("to").and_then(Value::as_str).unwrap_or("");
            match convert_currency_ecb(amount, from, to, &default_ecb_cache_path()).await {
                Ok((converted, date, fetched_online)) => {
                    let trace = if fetched_online {
                        format!(
                            "ECB daily rates ({date}): {amount} {} = {:.2} {} ({})",
                            from.to_uppercase(),
                            converted,
                            to.to_uppercase(),
                            crate::calc::ECB_DAILY_RATES_URL
                        )
                    } else {
                        format!(
                            "Cached ECB rates ({date}): {amount} {} = {:.2} {}",
                            from.to_uppercase(),
                            converted,
                            to.to_uppercase()
                        )
                    };
                    let mut res = ToolExecutionResult::ok(
                        tool_name,
                        trace,
                        json!({
                            "ok": true,
                            "amount": amount,
                            "from": from.to_uppercase(),
                            "to": to.to_uppercase(),
                            "converted": (converted * 100.0).round() / 100.0,
                            "rate_date": date,
                            "source": "European Central Bank",
                        })
                        .to_string(),
                        Vec::new(),
                    );
                    res.is_online = true;
                    Ok(res)
                }
                Err(err) => {
                    let mut res = ToolExecutionResult::err(
                        tool_name,
                        format!("ECB currency conversion `{from}` → `{to}` failed"),
                        err,
                    );
                    res.is_online = true;
                    Ok(res)
                }
            }
        }
        "attachment_read" => {
            let id = args.get("id").and_then(Value::as_str).unwrap_or("");
            let page = args.get("page").and_then(Value::as_u64).unwrap_or(1) as usize;
            match read_attachment_page(&ctx.attachments, id, page) {
                Ok((trace, obs)) => {
                    let mut res = ToolExecutionResult::ok(tool_name, trace, obs, Vec::new());
                    res.read_local_sensitive_data = true;
                    Ok(res)
                }
                Err(err) => Ok(ToolExecutionResult::err(
                    tool_name,
                    format!("Could not read attachment `{id}` page {page}"),
                    err,
                )),
            }
        }
        "run_code" => {
            let code = args.get("code").and_then(Value::as_str).unwrap_or("");
            let att_pairs: Vec<(String, PathBuf)> = ctx
                .attachments
                .iter()
                .map(|a| (a.filename.clone(), a.path.clone()))
                .collect();
            match run_python_in_bwrap(code, &att_pairs, &CodeSandboxLimits::default()).await {
                Ok(run) => {
                    let obs = json!({
                        "ok": run.ok,
                        "exit_code": run.exit_code,
                        "timed_out": run.timed_out,
                        "stdout": run.stdout,
                        "stderr": run.stderr,
                        "output_truncated": run.output_truncated,
                        "saved_images": run.saved_images.iter().map(|p| p.display().to_string()).collect::<Vec<_>>(),
                    })
                    .to_string();
                    let summary = if run.timed_out {
                        "Sandboxed Python timed out (10s CPU limit)".into()
                    } else if run.ok {
                        if run.saved_images.is_empty() {
                            "Ran Python 3 in offline bwrap sandbox".into()
                        } else {
                            format!(
                                "Ran Python 3 in offline bwrap sandbox ({} chart PNG saved)",
                                run.saved_images.len()
                            )
                        }
                    } else {
                        format!(
                            "Sandboxed Python exited with {:?}",
                            run.exit_code.unwrap_or(-1)
                        )
                    };
                    let mut res = if run.ok {
                        ToolExecutionResult::ok(tool_name, summary, obs, Vec::new())
                    } else {
                        let mut r = ToolExecutionResult::err(tool_name, summary, "");
                        r.observation = obs;
                        r
                    };
                    res.generated_images = run.saved_images;
                    Ok(res)
                }
                Err(err) => Ok(ToolExecutionResult::err(
                    tool_name,
                    "Sandboxed Python launch failed",
                    err,
                )),
            }
        }
        "memory_save" => {
            let fact = args.get("fact").and_then(Value::as_str).unwrap_or("");
            let emb = try_embed_256d(&ctx.ai_endpoint, fact)
                .await
                .unwrap_or_default();
            match add_memory(&ctx.memory_path, fact, emb) {
                Ok(entry) => Ok(ToolExecutionResult::ok(
                    tool_name,
                    format!("Saved memory `{}`", entry.id),
                    json!({ "ok": true, "id": entry.id, "fact": entry.fact }).to_string(),
                    Vec::new(),
                )),
                Err(err) => Ok(ToolExecutionResult::err(tool_name, "Failed saving memory", err)),
            }
        }
        "memory_search" => {
            let query = args.get("query").and_then(Value::as_str).unwrap_or("");
            let limit = args.get("limit").and_then(Value::as_u64).unwrap_or(5).clamp(1, 20) as usize;
            let entries = load_memories(&ctx.memory_path);
            let q_emb = try_embed_256d(&ctx.ai_endpoint, query).await;
            let hits = search_memories(&entries, query, q_emb.as_deref(), limit);
            let mut res = ToolExecutionResult::ok(
                tool_name,
                format!("Searched local memory ({} match(es))", hits.len()),
                json!({ "ok": true, "matches": hits }).to_string(),
                Vec::new(),
            );
            res.read_local_sensitive_data = true;
            Ok(res)
        }
        "memory_delete" => {
            let id = args.get("id").and_then(Value::as_str).unwrap_or("");
            match delete_memory(&ctx.memory_path, id) {
                Ok(true) => Ok(ToolExecutionResult::ok(
                    tool_name,
                    format!("Deleted memory `{id}`"),
                    json!({ "ok": true, "deleted_id": id }).to_string(),
                    Vec::new(),
                )),
                Ok(false) => Ok(ToolExecutionResult::err(
                    tool_name,
                    format!("Memory `{id}` not found"),
                    format!("No saved memory with id `{id}`"),
                )),
                Err(err) => Ok(ToolExecutionResult::err(tool_name, "Failed deleting memory", err)),
            }
        }
        "screen_context" => match capture_screen_context_via_portal().await {
            Ok(data_url) => {
                let mut res = ToolExecutionResult::ok(
                    tool_name,
                    "Captured read-only screenshot via XDG Desktop Portal",
                    json!({ "ok": true, "attached_to_vision": true }).to_string(),
                    Vec::new(),
                );
                res.vision_image_data_url = Some(data_url);
                res.read_local_sensitive_data = true;
                Ok(res)
            }
            Err(err) => Ok(ToolExecutionResult::err(
                tool_name,
                "Portal screenshot capture failed",
                err,
            )),
        },
        "clipboard" => {
            let action = args.get("action").and_then(Value::as_str).unwrap_or("");
            let text = args.get("text").and_then(Value::as_str);
            let plan = match build_clipboard_plan(action, text) {
                Ok(p) => p,
                Err(e) => return Ok(ToolExecutionResult::err(tool_name, "Invalid clipboard arguments", e)),
            };
            match execute_clipboard_plan(&plan) {
                Ok((trace, obs)) => {
                    let mut res = ToolExecutionResult::ok(tool_name, trace, obs, Vec::new());
                    if action == "read" {
                        res.read_local_sensitive_data = true;
                    }
                    Ok(res)
                }
                Err(err) => Ok(ToolExecutionResult::err(tool_name, "Clipboard action failed", err)),
            }
        }
        "notifications_summary" => {
            let filter = args.get("filter").and_then(Value::as_str).unwrap_or("all");
            let limit = args.get("limit").and_then(Value::as_u64).unwrap_or(10) as usize;
            match execute_notifications_summary(filter, limit).await {
                Ok((trace, obs)) => {
                    let mut res = ToolExecutionResult::ok(tool_name, trace, obs, Vec::new());
                    res.read_local_sensitive_data = true;
                    Ok(res)
                }
                Err(err) => Ok(ToolExecutionResult::err(
                    tool_name,
                    "Failed reading Hub notifications",
                    err,
                )),
            }
        }
        "files_search" => {
            let plan = match build_files_search_plan(args) {
                Ok(p) => p,
                Err(e) => return Ok(ToolExecutionResult::err(tool_name, "Invalid files_search arguments", e)),
            };
            let conn = match zbus::Connection::session().await {
                Ok(c) => c,
                Err(e) => {
                    return Ok(ToolExecutionResult::err(
                        tool_name,
                        "Session D-Bus unavailable for org.ultima.Search",
                        e.to_string(),
                    ));
                }
            };
            let found = match search_files(&conn, &plan).await {
                Ok(v) => v,
                Err(e) => return Ok(ToolExecutionResult::err(tool_name, "The file search did not answer", e)),
            };
            let actions = quick_actions_for_search_hits(&found);
            // What the best document says, so that questions about it can be answered.
            let mut text = String::new();
            if let Some(path) = found["hits"][0]["path"].as_str().filter(|_| found["hits"][0]["category"] == "Docs") {
                if let Ok(r) = conn
                    .call_method(Some(plan.bus_name), plan.object_path, Some(plan.interface), "GetFileText", &(path, 1500u32))
                    .await
                {
                    text = r.body().deserialize::<String>().unwrap_or_default();
                }
            }
            let mut res = ToolExecutionResult::ok(
                tool_name,
                format!("Searched your files for `{}`", plan.query),
                describe_hits(&found, &text),
                actions,
            );
            res.read_local_sensitive_data = true;
            res.generated_images = photos_to_show(&found);
            Ok(res)
        }
        "files_tag" => {
            let plan = match build_files_tag_plan(args) {
                Ok(p) => p,
                Err(e) => return Ok(ToolExecutionResult::err(tool_name, "Invalid files_tag arguments", e)),
            };
            let conn = match zbus::Connection::session().await {
                Ok(c) => c,
                Err(e) => {
                    return Ok(ToolExecutionResult::err(
                        tool_name,
                        "Session D-Bus unavailable for SetTags",
                        e.to_string(),
                    ));
                }
            };
            let reply = match conn
                .call_method(
                    Some(plan.bus_name),
                    plan.object_path,
                    Some(plan.interface),
                    plan.method,
                    &(plan.path.as_str(), plan.tags.clone()),
                )
                .await
            {
                Ok(r) => r,
                Err(e) => {
                    return Ok(ToolExecutionResult::err(
                        tool_name,
                        format!("Failed tagging `{}` via org.ultima.Search", plan.path),
                        e.to_string(),
                    ));
                }
            };
            let ok = reply.body().deserialize::<bool>().unwrap_or(false);
            if !ok {
                return Ok(ToolExecutionResult::err(
                    tool_name,
                    format!("org.ultima.Search refused SetTags on `{}`", plan.path),
                    format!("SetTags returned false for `{}`", plan.path),
                ));
            }
            let summary = format!("Tagged `{}` with {}", plan.path, plan.tags.join(", "));
            let actions = vec![QuickActionSpec {
                kind: "app_automation".into(),
                label: "Show in Files".into(),
                app: Some("files".into()),
                action_id: Some("open_path".into()),
                params_json: json!({ "path": plan.path }).to_string(),
                target: plan.path.clone(),
            }];
            Ok(ToolExecutionResult::ok(
                tool_name,
                summary,
                json!({ "ok": true, "path": plan.path, "tags": plan.tags }).to_string(),
                actions,
            ))
        }
        "files_trash" => {
            let Some(raw_path) = args
                .get("path")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            else {
                return Ok(ToolExecutionResult::err(
                    tool_name,
                    "Missing file path for files_trash",
                    "files_trash requires `path` under the home directory",
                ));
            };
            let target = expand_user_path(raw_path);
            let home = dirs::home_dir().unwrap_or_else(|| PathBuf::from("/home"));
            if !is_safe_trash_target(&target, &home) {
                return Ok(ToolExecutionResult::err(
                    tool_name,
                    "Rejected unsafe trash path outside home directory",
                    format!(
                        "Refused to trash `{}` (must live inside `{}`)",
                        target.display(),
                        home.display()
                    ),
                ));
            }
            if !target.exists() {
                return Ok(ToolExecutionResult::err(
                    tool_name,
                    format!("File not found: `{}`", target.display()),
                    format!("`{}` does not exist", target.display()),
                ));
            }
            match move_to_xdg_trash(&target) {
                Ok(dest) => Ok(ToolExecutionResult::ok(
                    tool_name,
                    format!("Moved `{}` to Trash", target.display()),
                    json!({ "ok": true, "trashed": target.display().to_string(), "dest": dest.display().to_string() }).to_string(),
                    Vec::new(),
                )),
                Err(e) => Ok(ToolExecutionResult::err(
                    tool_name,
                    format!("Failed moving `{}` to Trash", target.display()),
                    e.to_string(),
                )),
            }
        }
        "app_open" => {
            let Some(app_query) = args
                .get("app")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            else {
                return Ok(ToolExecutionResult::err(
                    tool_name,
                    "Missing app name for app_open",
                    "app_open requires `app` (name or desktop ID)",
                ));
            };
            let target = args
                .get("target")
                .and_then(Value::as_str)
                .map(|s| expand_user_path(s).to_string_lossy().into_owned());
            let installed = scan_installed_apps();
            let Some(entry) = find_desktop_app(app_query, &installed) else {
                return Ok(ToolExecutionResult::err(
                    tool_name,
                    format!("Application `{app_query}` is not installed"),
                    format!(
                        "`{app_query}` is not installed on this PC. The user can look for it in the Store."
                    ),
                ));
            };
            match launch_desktop_app(entry, target.as_deref()) {
                Ok(summary) => Ok(ToolExecutionResult::ok(
                    tool_name,
                    summary,
                    json!({
                        "ok": true,
                        "desktop_id": entry.desktop_id,
                        "name": entry.name,
                        "target": target,
                    })
                    .to_string(),
                    vec![QuickActionSpec {
                        kind: "open_app".into(),
                        label: format!("Open {}", entry.name),
                        app: Some(entry.desktop_id.clone()),
                        action_id: None,
                        params_json: String::new(),
                        target: target.unwrap_or_default(),
                    }],
                )),
                Err(e) => Ok(ToolExecutionResult::err(
                    tool_name,
                    format!("Failed to launch {}", entry.name),
                    e,
                )),
            }
        }
        "app_action" => {
            let app = args.get("app").and_then(Value::as_str).unwrap_or("");
            let action_id = args.get("action_id").and_then(Value::as_str).unwrap_or("");
            let params = args.get("params").cloned().unwrap_or_else(|| json!({}));
            let enforce_confirm = ctx.confirm_state_changes || tainted_by_web_content;
            match invoke_app_automation(app, action_id, &params, enforce_confirm, user_confirmed).await?
            {
                Ok((display, res)) if res.ok => Ok(ToolExecutionResult::ok(
                    tool_name,
                    format!("{display}: {}", res.message),
                    res.data_json.unwrap_or(res.message),
                    Vec::new(),
                )),
                Ok((display, res)) => Ok(ToolExecutionResult::err(
                    tool_name,
                    format!("{display} `{action_id}` failed"),
                    res.message,
                )),
                Err(err) => Ok(ToolExecutionResult::err(
                    tool_name,
                    format!("AppAutomation `{app}.{action_id}` failed"),
                    err,
                )),
            }
        }
        "media_control" => {
            let plan = match build_media_control_command(args) {
                Ok(p) => p,
                Err(e) => return Ok(ToolExecutionResult::err(tool_name, "Invalid media_control arguments", e)),
            };
            match run_checked_command(plan.program, &plan.args) {
                Ok(stdout) => Ok(ToolExecutionResult::ok(
                    tool_name,
                    plan.summary.clone(),
                    json!({ "ok": true, "summary": plan.summary, "output": stdout }).to_string(),
                    Vec::new(),
                )),
                Err(err) => Ok(ToolExecutionResult::err(
                    tool_name,
                    format!("Media control `{}` failed", plan.program),
                    err,
                )),
            }
        }
        "system_toggle" => {
            let plan = match build_system_toggle_plan(args) {
                Ok(p) => p,
                Err(e) => return Ok(ToolExecutionResult::err(tool_name, "Invalid system_toggle arguments", e)),
            };
            match plan {
                SystemTogglePlan::Cli(cli) => match run_checked_command(cli.program, &cli.args) {
                    Ok(stdout) => Ok(ToolExecutionResult::ok(
                        tool_name,
                        cli.summary.clone(),
                        json!({ "ok": true, "summary": cli.summary, "output": stdout }).to_string(),
                        Vec::new(),
                    )),
                    Err(err) => Ok(ToolExecutionResult::err(
                        tool_name,
                        format!("System control `{}` failed", cli.program),
                        err,
                    )),
                },
                SystemTogglePlan::HubDnd {
                    bus_name,
                    object_path,
                    interface,
                    method,
                    enable,
                    summary,
                    ..
                } => {
                    let conn = match zbus::Connection::session().await {
                        Ok(c) => c,
                        Err(e) => {
                            return Ok(ToolExecutionResult::err(
                                tool_name,
                                "Session D-Bus unavailable for org.ultima.Hub",
                                e.to_string(),
                            ));
                        }
                    };
                    match conn
                        .call_method(
                            Some(bus_name),
                            object_path,
                            Some(interface),
                            method,
                            &(enable,),
                        )
                        .await
                    {
                        Ok(_) => Ok(ToolExecutionResult::ok(
                            tool_name,
                            summary,
                            json!({ "ok": true, "dnd": enable }).to_string(),
                            Vec::new(),
                        )),
                        Err(e) => Ok(ToolExecutionResult::err(
                            tool_name,
                            "org.ultima.Hub.SetDnd failed",
                            e.to_string(),
                        )),
                    }
                }
            }
        }
        "calendar_events" => match execute_calendar_tool(args).await {
            Ok((summary, observation)) => Ok(ToolExecutionResult::ok(
                tool_name,
                summary,
                observation,
                Vec::new(),
            )),
            Err(err) => Ok(ToolExecutionResult::err(
                tool_name,
                "Evolution Data Server calendar action failed",
                err,
            )),
        },
        "alarm_timer" => {
            let plan = match build_alarm_timer_plan(args) {
                Ok(p) => p,
                Err(e) => return Ok(ToolExecutionResult::err(tool_name, "Invalid alarm_timer arguments", e)),
            };
            let conn = match zbus::Connection::session().await {
                Ok(c) => c,
                Err(e) => {
                    return Ok(ToolExecutionResult::err(
                        tool_name,
                        "Session D-Bus unavailable for ultima-alarmd",
                        e.to_string(),
                    ));
                }
            };
            match plan {
                AlarmDbusPlan::ListAlarms {
                    bus_name,
                    object_path,
                    interface,
                    method,
                    ..
                } => match conn
                    .call_method(Some(bus_name), object_path, Some(interface), method, &())
                    .await
                {
                    Ok(reply) => match reply.body().deserialize::<String>() {
                        Ok(json_str) => Ok(ToolExecutionResult::ok(
                            tool_name,
                            "Listed alarms from ultima-alarmd",
                            json_str,
                            Vec::new(),
                        )),
                        Err(e) => Ok(ToolExecutionResult::err(
                            tool_name,
                            "Invalid ListAlarms reply from ultima-alarmd",
                            e.to_string(),
                        )),
                    },
                    Err(e) => Ok(ToolExecutionResult::err(
                        tool_name,
                        "ultima-alarmd ListAlarms failed",
                        e.to_string(),
                    )),
                },
                AlarmDbusPlan::AddAlarm {
                    bus_name,
                    object_path,
                    interface,
                    method,
                    alarm_json,
                    display_time,
                    label,
                    ..
                } => match conn
                    .call_method(
                        Some(bus_name),
                        object_path,
                        Some(interface),
                        method,
                        &(alarm_json.as_str(),),
                    )
                    .await
                {
                    Ok(reply) => match reply.body().deserialize::<String>() {
                        Ok(id) => Ok(ToolExecutionResult::ok(
                            tool_name,
                            format!("Scheduled alarm `{label}` for {display_time}"),
                            json!({ "ok": true, "id": id, "time": display_time, "label": label })
                                .to_string(),
                            Vec::new(),
                        )),
                        Err(e) => Ok(ToolExecutionResult::err(
                            tool_name,
                            "Invalid AddAlarm reply from ultima-alarmd",
                            e.to_string(),
                        )),
                    },
                    Err(e) => Ok(ToolExecutionResult::err(
                        tool_name,
                        format!("ultima-alarmd AddAlarm({display_time}) failed"),
                        e.to_string(),
                    )),
                },
                AlarmDbusPlan::RemoveAlarm {
                    bus_name,
                    object_path,
                    interface,
                    method,
                    id,
                    ..
                } => match conn
                    .call_method(
                        Some(bus_name),
                        object_path,
                        Some(interface),
                        method,
                        &(id.as_str(),),
                    )
                    .await
                {
                    Ok(reply) => match reply.body().deserialize::<bool>() {
                        Ok(true) => Ok(ToolExecutionResult::ok(
                            tool_name,
                            format!("Removed alarm `{id}`"),
                            json!({ "ok": true, "removed_id": id }).to_string(),
                            Vec::new(),
                        )),
                        Ok(false) => Ok(ToolExecutionResult::err(
                            tool_name,
                            format!("Alarm `{id}` not found"),
                            format!("ultima-alarmd found no alarm with id `{id}`"),
                        )),
                        Err(e) => Ok(ToolExecutionResult::err(
                            tool_name,
                            "Invalid RemoveAlarm reply from ultima-alarmd",
                            e.to_string(),
                        )),
                    },
                    Err(e) => Ok(ToolExecutionResult::err(
                        tool_name,
                        format!("ultima-alarmd RemoveAlarm({id}) failed"),
                        e.to_string(),
                    )),
                },
                AlarmDbusPlan::StartTimer {
                    bus_name,
                    object_path,
                    interface,
                    method,
                    label,
                    seconds,
                    ..
                } => match conn
                    .call_method(
                        Some(bus_name),
                        object_path,
                        Some(interface),
                        method,
                        &(label.as_str(), seconds),
                    )
                    .await
                {
                    Ok(reply) => match reply.body().deserialize::<String>() {
                        Ok(id) => Ok(ToolExecutionResult::ok(
                            tool_name,
                            format!("Started {seconds}s timer `{label}`"),
                            json!({ "ok": true, "id": id, "label": label, "seconds": seconds })
                                .to_string(),
                            Vec::new(),
                        )),
                        Err(e) => Ok(ToolExecutionResult::err(
                            tool_name,
                            "Invalid StartTimer reply from ultima-alarmd",
                            e.to_string(),
                        )),
                    },
                    Err(e) => Ok(ToolExecutionResult::err(
                        tool_name,
                        format!("ultima-alarmd StartTimer({label}, {seconds}s) failed"),
                        e.to_string(),
                    )),
                },
                AlarmDbusPlan::ListTimers {
                    bus_name,
                    object_path,
                    interface,
                    method,
                    ..
                } => match conn
                    .call_method(Some(bus_name), object_path, Some(interface), method, &())
                    .await
                {
                    Ok(reply) => match reply.body().deserialize::<String>() {
                        Ok(json_str) => Ok(ToolExecutionResult::ok(
                            tool_name,
                            "Listed running timers from ultima-alarmd",
                            json_str,
                            Vec::new(),
                        )),
                        Err(e) => Ok(ToolExecutionResult::err(
                            tool_name,
                            "Invalid ListTimers reply from ultima-alarmd",
                            e.to_string(),
                        )),
                    },
                    Err(e) => Ok(ToolExecutionResult::err(
                        tool_name,
                        "ultima-alarmd ListTimers failed",
                        e.to_string(),
                    )),
                },
                AlarmDbusPlan::CancelTimer {
                    bus_name,
                    object_path,
                    interface,
                    method,
                    id,
                    ..
                } => {
                    let target_id = match id {
                        Some(explicit) => explicit,
                        None => {
                            let list_reply = match conn
                                .call_method(
                                    Some(bus_name),
                                    object_path,
                                    Some(interface),
                                    "ListTimers",
                                    &(),
                                )
                                .await
                            {
                                Ok(r) => r,
                                Err(e) => {
                                    return Ok(ToolExecutionResult::err(
                                        tool_name,
                                        "Failed listing active timers",
                                        e.to_string(),
                                    ));
                                }
                            };
                            let timers_json = list_reply
                                .body()
                                .deserialize::<String>()
                                .unwrap_or_else(|_| "[]".into());
                            let timers: Vec<Value> =
                                serde_json::from_str(&timers_json).unwrap_or_default();
                            match timers.len() {
                                0 => {
                                    return Ok(ToolExecutionResult::err(
                                        tool_name,
                                        "No running timer to cancel",
                                        "There are no active timers",
                                    ));
                                }
                                1 => timers[0]
                                    .get("id")
                                    .and_then(Value::as_str)
                                    .unwrap_or_default()
                                    .to_string(),
                                _ => {
                                    return Ok(ToolExecutionResult::err(
                                        tool_name,
                                        "Multiple timers running; need timer `id`",
                                        format!("Multiple active timers: {timers_json}"),
                                    ));
                                }
                            }
                        }
                    };
                    match conn
                        .call_method(
                            Some(bus_name),
                            object_path,
                            Some(interface),
                            method,
                            &(target_id.as_str(),),
                        )
                        .await
                    {
                        Ok(reply) => match reply.body().deserialize::<bool>() {
                            Ok(true) => Ok(ToolExecutionResult::ok(
                                tool_name,
                                format!("Cancelled timer `{target_id}`"),
                                json!({ "ok": true, "cancelled_id": target_id }).to_string(),
                                Vec::new(),
                            )),
                            Ok(false) => Ok(ToolExecutionResult::err(
                                tool_name,
                                format!("Timer `{target_id}` not found"),
                                format!("ultima-alarmd found no running timer `{target_id}`"),
                            )),
                            Err(e) => Ok(ToolExecutionResult::err(
                                tool_name,
                                "Invalid CancelTimer reply from ultima-alarmd",
                                e.to_string(),
                            )),
                        },
                        Err(e) => Ok(ToolExecutionResult::err(
                            tool_name,
                            format!("ultima-alarmd CancelTimer({target_id}) failed"),
                            e.to_string(),
                        )),
                    }
                }
            }
        }
        other => Err(McpHarnessError::ToolNotWhitelisted(other.to_string())),
    }
}

pub async fn execute_tool_call(
    tool_name: &str,
    args: &Value,
    ctx: &ToolExecutionContext,
    user_confirmed: bool,
) -> Result<ToolExecutionResult, McpHarnessError> {
    execute_tool_call_with_state(tool_name, args, ctx, user_confirmed, false, false).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn describes_found_files_in_few_words() {
        let found = json!({"hits": [
            {"path": "/home/a/Documents/scan-0412.txt", "category": "Docs", "match_label": "Document", "modified_display": "Today, 10:00",
             "snippet": "Invoice\nTotal 84,20 EUR", "people": [], "location": null, "summary": null},
            {"path": "/home/a/Pictures/IMG_1.jpg", "category": "Photos", "match_label": "What it shows", "modified_display": "Jun 01, 2025",
             "snippet": "", "people": ["Ana"], "location": "Prague", "summary": null},
        ]});
        let said = describe_hits(&found, "Invoice\nTotal 84,20 EUR\nPay until 15. 1.");
        assert!(said.contains("1. /home/a/Documents/scan-0412.txt (Document, Today, 10:00): Invoice Total 84,20 EUR\n"));
        assert!(said.contains("2. /home/a/Pictures/IMG_1.jpg (this photo shows what you searched for, Jun 01, 2025) with Ana in Prague\n"));
        assert!(said.ends_with("Pay until 15. 1.\n"));
        assert_eq!(describe_hits(&json!({"hits": []}), ""), "No files found.");
        assert_eq!(spell_out_dates("Splatnosť: 15. 1. 2027\n"), "Splatnosť: 15. 1. 2027 (15 January 2027)\n");
        assert_eq!(spell_out_dates("od 1.12.2026 do 31.12.2026."), "od 1.12.2026 (1 December 2026) do 31.12.2026 (31 December 2026).");
        for same in ["84,20 EUR", "192.168.1.20", "1.2.3", "č. 7203311", "40. 13. 2027", "ďakujem 5."] {
            assert_eq!(spell_out_dates(same), same);
        }
    }

    #[test]
    fn alarm_timer_plans_match_ultima_alarmd_dbus_signatures_exactly() {
        let add = build_alarm_timer_plan(&json!({
            "action": "add_alarm",
            "time": "07:30",
            "label": "Gym",
            "repeat_weekdays": [5, 1, 5]
        }))
        .unwrap();
        match add {
            AlarmDbusPlan::AddAlarm {
                method,
                signature,
                alarm_json,
                ..
            } => {
                assert_eq!(method, "AddAlarm");
                assert_eq!(signature, "s");
                let parsed: Value = serde_json::from_str(&alarm_json).unwrap();
                assert_eq!(parsed["hour"], 7);
                assert_eq!(parsed["minute"], 30);
                assert_eq!(parsed["repeat_weekdays"], json!([1, 5]));
            }
            other => panic!("expected AddAlarm, got {other:?}"),
        }

        let timer = build_alarm_timer_plan(&json!({
            "action": "start_timer",
            "seconds": 300,
            "label": "Tea"
        }))
        .unwrap();
        assert!(matches!(
            timer,
            AlarmDbusPlan::StartTimer { method: "StartTimer", signature: "su", label, seconds: 300, .. }
            if label == "Tea"
        ));
    }

    #[test]
    fn checked_command_and_search_quick_actions_work() {
        assert!(run_checked_command("ultima-nonexistent-binary-xyz-999", &[]).is_err());
        assert!(run_checked_command("false", &[]).is_err());

        let hits = json!({ "hits": [{ "path": "/home/alex/Videos/bday.mp4", "start_ms": 28000 }] });
        let actions = quick_actions_for_search_hits(&hits);
        assert_eq!(actions[0].label, "Play from 0:28");
        assert_eq!(actions[1].label, "Show in Files");
    }

    #[tokio::test]
    async fn calculator_and_unit_convert_execute_deterministically_offline() {
        let ctx = ToolExecutionContext::load_default().unwrap();
        let calc = execute_tool_call("calculator", &json!({"expression": "19.99 * 3"}), &ctx, false)
            .await
            .unwrap();
        assert!(calc.ok);
        assert!(!calc.is_online);
        assert!(calc.observation.contains("59.97"));

        let unit = execute_tool_call(
            "unit_convert",
            &json!({"value": 0.0, "from": "C", "to": "F"}),
            &ctx,
            false,
        )
        .await
        .unwrap();
        assert!(unit.ok);
        assert!(unit.observation.contains("32"));
    }

    #[tokio::test]
    async fn tainted_turn_blocks_dynamic_app_mutation_even_when_requires_confirmation_is_false() {
        use crate::app_automation::{AppCapability, DiscoveredApp};
        let mut ctx = ToolExecutionContext::load_default().unwrap();
        ctx.confirm_state_changes = false;
        ctx.discovered_apps = vec![DiscoveredApp {
            bus_name: "org.ultima.Clock".into(),
            object_path: "/org/ultima/AppAutomation".into(),
            slug: "clock".into(),
            display_name: "Clock".into(),
            capabilities: vec![AppCapability {
                action_id: "alarms.add".into(),
                description: "Add an alarm".into(),
                requires_confirmation: false,
            }],
        }];
        let res = execute_tool_call_with_state(
            "app__clock__alarms_add",
            &json!({"hour": 7, "minute": 0}),
            &ctx,
            false,
            true,
            false,
        )
        .await;
        assert_eq!(
            res,
            Err(McpHarnessError::ConfirmationRequired(
                "app__clock__alarms_add".into()
            ))
        );
    }
}
