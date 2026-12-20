//! Strictly whitelisted, typed-argument OS tool executor for Ultima Assistant.
//!
//! Every tool takes structured JSON arguments chosen by the model (via OpenAI `tool_calls`)
//! — never regex guesses over raw user text — checks every D-Bus reply and CLI exit code,
//! and returns `ok: false` with a real error observation on failure.

use crate::app_automation::{
    invoke_app_automation, resolve_dynamic_app_tool, DiscoveredApp,
};
use crate::desktop_apps::{find_desktop_app, launch_desktop_app, scan_installed_apps};
use crate::eds::execute_calendar_tool;
use crate::mcp_stdio::{
    call_stdio_mcp_tool, default_mcp_config_path, load_mcp_config, McpServersConfig, RemoteMcpTool,
};
use crate::mcp_tools::{
    authorize_tool_call_in_domains, default_settings_path, load_enabled_tool_domains,
    read_confirm_state_changes_setting, McpHarnessError, ToolDomain,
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
        }
    }
}

/// Runtime policy & discovery snapshot passed to `execute_tool_call`.
#[derive(Debug, Clone)]
pub struct ToolExecutionContext {
    pub enabled_domains: Vec<ToolDomain>,
    pub confirm_state_changes: bool,
    pub discovered_apps: Vec<DiscoveredApp>,
    pub mcp_config: McpServersConfig,
    pub mcp_tools: Vec<RemoteMcpTool>,
}

impl ToolExecutionContext {
    pub fn load_default() -> Self {
        let settings_path = default_settings_path();
        Self {
            enabled_domains: load_enabled_tool_domains(&settings_path),
            confirm_state_changes: read_confirm_state_changes_setting(),
            discovered_apps: Vec::new(),
            mcp_config: load_mcp_config(&default_mcp_config_path()),
            mcp_tools: Vec::new(),
        }
    }
}

/// Pure CLI command plan (zero shell execution, unit-testable).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CliCommandPlan {
    pub program: &'static str,
    pub args: Vec<String>,
    pub summary: String,
}

/// Pure `org.ultima.Search.Search` D-Bus plan.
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

/// Pure `org.ultima.Search.SetTags` D-Bus plan.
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

/// Pure `system_toggle` plan (either checked CLI binary or `org.ultima.Hub.SetDnd`).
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

/// Pure `org.ultima.Alarms` D-Bus plan matching `ultima-apps/crates/ultima-alarmd/src/service.rs`.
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

/// Expand leading `~/` to the user's home directory.
pub fn expand_user_path(raw: &str) -> PathBuf {
    let trimmed = raw.trim();
    if let Some(rest) = trimmed.strip_prefix("~/") {
        if let Some(home) = dirs::home_dir() {
            return home.join(rest);
        }
    }
    PathBuf::from(trimmed)
}

/// Ensure a destructive `files_trash` target lives strictly inside `home_dir` (and is not `home_dir`).
pub fn is_safe_trash_target(path: &Path, home_dir: &Path) -> bool {
    if path
        .components()
        .any(|c| matches!(c, std::path::Component::ParentDir))
    {
        return false;
    }
    path.starts_with(home_dir) && path != home_dir
}

/// Move a file to XDG Trash (`~/.local/share/Trash/files` + `.trashinfo`) safely.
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

/// Run a non-shell command and check its exit status; never silently discard failures.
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

/// Build an exact `org.ultima.Alarms` D-Bus call matching `ultima-alarmd/src/service.rs`:
/// - `AddAlarm(alarm_json: String)` (`s`) matching `ultima_alarmd::model::AlarmEntry`
/// - `StartTimer(label: String, seconds: u32)` (`su`)
/// - `ListAlarms()`, `RemoveAlarm(id: String)`, `ListTimers()`, `CancelTimer(id: String)`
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

            // Exact field-for-field JSON layout of `ultima_alarmd::model::AlarmEntry`.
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

/// Execute one model-requested tool call with structured JSON arguments, checking every
/// whitelist rule, enabled domain toggle, state-change confirmation, D-Bus reply, and exit status.
pub async fn execute_tool_call(
    tool_name: &str,
    args: &Value,
    ctx: &ToolExecutionContext,
    user_confirmed: bool,
) -> Result<ToolExecutionResult, McpHarnessError> {
    // Check dynamic `app__<slug>__<action>` capability confirmation flag up front if known.
    let dynamic_app_target = resolve_dynamic_app_tool(tool_name, &ctx.discovered_apps);
    let known_app_confirm = dynamic_app_target
        .map(|(_, cap)| cap.requires_confirmation)
        .unwrap_or(false);

    authorize_tool_call_in_domains(
        tool_name,
        args,
        &ctx.enabled_domains,
        known_app_confirm,
        ctx.confirm_state_changes,
        user_confirmed,
    )?;

    // Dynamic org.ultima.AppAutomation tool (`app__<slug>__<action>`)
    if let Some((app, cap)) = dynamic_app_target {
        return match invoke_app_automation(
            &app.bus_name,
            &cap.action_id,
            args,
            ctx.confirm_state_changes,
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
            let reply = match conn
                .call_method(
                    Some(plan.bus_name),
                    plan.object_path,
                    Some(plan.interface),
                    plan.method,
                    &(plan.query.as_str(), plan.category.as_str(), plan.limit),
                )
                .await
            {
                Ok(r) => r,
                Err(e) => {
                    return Ok(ToolExecutionResult::err(
                        tool_name,
                        "org.ultima.Search.Search failed",
                        e.to_string(),
                    ));
                }
            };
            let json_str = match reply.body().deserialize::<String>() {
                Ok(s) => s,
                Err(e) => {
                    return Ok(ToolExecutionResult::err(
                        tool_name,
                        "Invalid reply from org.ultima.Search",
                        e.to_string(),
                    ));
                }
            };
            let actions = serde_json::from_str::<Value>(&json_str)
                .map(|v| quick_actions_for_search_hits(&v))
                .unwrap_or_default();
            Ok(ToolExecutionResult::ok(
                tool_name,
                format!("Searched local metadata index for `{}`", plan.query),
                json_str,
                actions,
            ))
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
                summary.clone(),
                json!({ "ok": true, "path": plan.path, "tags": plan.tags }).to_string(),
                actions,
            ))
        }
        "files_trash" => {
            let Some(raw_path) = args.get("path").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()) else {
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
                    format!("Refused to trash `{}` (must live inside `{}`)", target.display(), home.display()),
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
            let Some(app_query) = args.get("app").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()) else {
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
                        "No installed desktop entry matched `{app_query}` (scanned {} apps)",
                        installed.len()
                    ),
                ));
            };
            match launch_desktop_app(entry, target.as_deref()) {
                Ok(summary) => Ok(ToolExecutionResult::ok(
                    tool_name,
                    summary.clone(),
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
            match invoke_app_automation(
                app,
                action_id,
                &params,
                ctx.confirm_state_changes,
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
                            summary.clone(),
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn alarm_timer_plans_match_ultima_alarmd_dbus_signatures_exactly() {
        // AddAlarm(alarm_json: String) — signature "s"
        let add = build_alarm_timer_plan(&json!({
            "action": "add_alarm",
            "time": "07:30",
            "label": "Gym",
            "repeat_weekdays": [5, 1, 5]
        }))
        .unwrap();
        match add {
            AlarmDbusPlan::AddAlarm {
                bus_name,
                object_path,
                interface,
                method,
                signature,
                alarm_json,
                display_time,
                label,
            } => {
                assert_eq!(bus_name, "org.ultima.Alarms");
                assert_eq!(object_path, "/org/ultima/Alarms");
                assert_eq!(interface, "org.ultima.Alarms");
                assert_eq!(method, "AddAlarm");
                assert_eq!(signature, "s");
                assert_eq!(display_time, "07:30");
                assert_eq!(label, "Gym");
                let parsed: Value = serde_json::from_str(&alarm_json).unwrap();
                assert_eq!(parsed["hour"], 7);
                assert_eq!(parsed["minute"], 30);
                assert_eq!(parsed["label"], "Gym");
                assert_eq!(parsed["repeat_weekdays"], json!([1, 5]));
                assert_eq!(parsed["enabled"], true);
                assert_eq!(parsed["wake_system"], true);
            }
            other => panic!("expected AddAlarm, got {other:?}"),
        }

        // StartTimer(label: String, seconds: u32) — signature "su" (label FIRST, seconds SECOND!)
        let timer = build_alarm_timer_plan(&json!({
            "action": "start_timer",
            "seconds": 300,
            "label": "Tea"
        }))
        .unwrap();
        match timer {
            AlarmDbusPlan::StartTimer {
                method,
                signature,
                label,
                seconds,
                ..
            } => {
                assert_eq!(method, "StartTimer");
                assert_eq!(signature, "su");
                assert_eq!(label, "Tea");
                assert_eq!(seconds, 300u32);
            }
            other => panic!("expected StartTimer, got {other:?}"),
        }

        // ListAlarms, RemoveAlarm, ListTimers, CancelTimer
        assert!(matches!(
            build_alarm_timer_plan(&json!({"action": "list_alarms"})).unwrap(),
            AlarmDbusPlan::ListAlarms { method: "ListAlarms", signature: "", .. }
        ));
        assert!(matches!(
            build_alarm_timer_plan(&json!({"action": "remove_alarm", "id": "alarm-9"})).unwrap(),
            AlarmDbusPlan::RemoveAlarm { method: "RemoveAlarm", signature: "s", id, .. } if id == "alarm-9"
        ));
        assert!(matches!(
            build_alarm_timer_plan(&json!({"action": "cancel_timer", "id": "timer-2"})).unwrap(),
            AlarmDbusPlan::CancelTimer { method: "CancelTimer", signature: "s", id: Some(ref id), .. } if id == "timer-2"
        ));

        // Validation errors
        assert!(build_alarm_timer_plan(&json!({"action": "add_alarm", "time": "25:00"})).is_err());
        assert!(build_alarm_timer_plan(&json!({"action": "start_timer", "seconds": 0})).is_err());
        assert!(build_alarm_timer_plan(&json!({"action": "remove_alarm"})).is_err());
    }

    #[test]
    fn files_media_and_system_plans_build_exact_signatures_and_validate_inputs() {
        let search = build_files_search_plan(&json!({
            "query": "chassis bracket",
            "category": "docs",
            "limit": 3
        }))
        .unwrap();
        assert_eq!(search.bus_name, "org.ultima.Search");
        assert_eq!(search.method, "Search");
        assert_eq!(search.signature, "ssu");
        assert_eq!(search.category, "docs");
        assert_eq!(search.limit, 3);
        assert!(build_files_search_plan(&json!({"query": ""})).is_err());

        let tag = build_files_tag_plan(&json!({
            "path": "/home/alex/bracket.fcstd",
            "tags": ["#Engineering", "CAD", "cad"]
        }))
        .unwrap();
        assert_eq!(tag.method, "SetTags");
        assert_eq!(tag.signature, "sas");
        assert_eq!(tag.tags, vec!["engineering", "cad"]);

        let media = build_media_control_command(&json!({
            "action": "volume_up",
            "step_percent": 10
        }))
        .unwrap();
        assert_eq!(media.program, "wpctl");
        assert_eq!(media.args, vec!["set-volume", "-l", "1.0", "@DEFAULT_AUDIO_SINK@", "10%+"]);
        assert!(build_media_control_command(&json!({"action": "set_volume", "volume_percent": 150})).is_err());

        let wifi = build_system_toggle_plan(&json!({"target": "wifi", "state": "off"})).unwrap();
        assert!(matches!(
            wifi,
            SystemTogglePlan::Cli(CliCommandPlan { program: "nmcli", ref args, .. })
            if args == &vec!["radio".to_string(), "wifi".to_string(), "off".to_string()]
        ));

        let dnd = build_system_toggle_plan(&json!({"target": "dnd", "state": "on"})).unwrap();
        assert!(matches!(
            dnd,
            SystemTogglePlan::HubDnd {
                bus_name: "org.ultima.Hub",
                method: "SetDnd",
                signature: "b",
                enable: true,
                ..
            }
        ));
        assert!(build_system_toggle_plan(&json!({"target": "wifi"})).is_err());
    }

    #[test]
    fn checked_command_reports_failures_and_never_claims_success() {
        let missing = run_checked_command("ultima-nonexistent-binary-xyz-999", &[]);
        assert!(missing.is_err());

        let failed = run_checked_command("false", &[]);
        assert!(failed.is_err());
    }

    #[test]
    fn xdg_trash_moves_file_and_validates_home_containment() {
        let home = Path::new("/home/alex");
        assert!(is_safe_trash_target(Path::new("/home/alex/Downloads/old.tmp"), home));
        assert!(!is_safe_trash_target(Path::new("/home/alex"), home));
        assert!(!is_safe_trash_target(Path::new("/etc/passwd"), home));
        assert!(!is_safe_trash_target(Path::new("/home/alex/../../etc/passwd"), home));

        let src = std::env::temp_dir().join(format!(
            "ultima_trash_test_file_{}.txt",
            std::process::id()
        ));
        fs::write(&src, "hello").unwrap();
        let moved = move_to_xdg_trash(&src).unwrap();
        assert!(!src.exists());
        assert!(moved.exists());
        let _ = fs::remove_file(moved);
    }

    #[test]
    fn search_hits_produce_app_automation_quick_actions() {
        let hits = json!({
            "hits": [
                { "path": "/home/alex/Videos/birthday.mp4", "start_ms": 28000 }
            ]
        });
        let actions = quick_actions_for_search_hits(&hits);
        assert_eq!(actions.len(), 2);
        assert_eq!(actions[0].kind, "app_automation");
        assert_eq!(actions[0].label, "Play from 0:28");
        assert_eq!(actions[0].app.as_deref(), Some("player"));
        assert_eq!(actions[0].action_id.as_deref(), Some("open"));
        assert_eq!(actions[1].label, "Show in Files");
        assert_eq!(actions[1].app.as_deref(), Some("files"));
        assert_eq!(actions[1].action_id.as_deref(), Some("open_path"));
    }
}
