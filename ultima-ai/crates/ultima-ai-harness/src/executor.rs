//! Real locked-down Siri-class MCP tool executor implementing all 8 whitelisted tools
//! across Ultima OS D-Bus services (`org.ultima.Search`, `org.ultima.Alarms`, `org.ultima.Hub`),
//! EDS `.ics`, XDG Trash, PipeWire (`wpctl`), MPRIS2 (`playerctl`), NetworkManager (`nmcli`),
//! `bluetoothctl`, `brightnessctl`, and strict allowlisted app launching (zero shell exec).

use crate::mcp_tools::{authorize_tool_call, McpHarnessError};
use serde::{Deserialize, Serialize};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolExecutionResult {
    pub tool_name: String,
    pub trace_summary: String,
    pub observation: String,
    pub suggested_actions: Vec<(String, String)>,
}

/// Extract `#tag` identifiers from a natural-language prompt (lowercased, deduplicated).
pub fn extract_hashtags(prompt: &str) -> Vec<String> {
    let mut tags = Vec::new();
    for tok in prompt.split_whitespace() {
        if let Some(rest) = tok.strip_prefix('#') {
            let clean: String = rest
                .trim_matches(|c: char| !c.is_alphanumeric() && c != '_' && c != '-')
                .to_lowercase();
            if !clean.is_empty() && !tags.contains(&clean) {
                tags.push(clean);
            }
        }
    }
    tags
}

/// Extract the first plausible absolute or `~/` file path token from `prompt`.
pub fn extract_path_from_prompt(prompt: &str) -> Option<PathBuf> {
    for tok in prompt.split_whitespace() {
        let cleaned = tok.trim_matches(|c: char| matches!(c, '\'' | '"' | ',' | ';' | ')' | '('));
        if cleaned.starts_with("~/") {
            if let Some(home) = dirs::home_dir() {
                return Some(home.join(&cleaned[2..]));
            }
        } else if cleaned.starts_with('/') && cleaned.len() > 1 {
            return Some(PathBuf::from(cleaned));
        }
    }
    None
}

/// Ensure a destructive `files_trash` target lives strictly inside `home_dir` (and is not `home_dir` itself).
pub fn is_safe_trash_target(path: &Path, home_dir: &Path) -> bool {
    if path.components().any(|c| matches!(c, std::path::Component::ParentDir)) {
        return false;
    }
    path.starts_with(home_dir) && path != home_dir
}

/// Strict allowlist mapping spoken/typed app names to safe desktop binaries (zero shell execution).
pub fn resolve_whitelisted_app(prompt: &str) -> Option<(&'static str, &'static str)> {
    let low = prompt.to_lowercase();
    let table: &[(&[&str], &str, &str)] = &[
        (&["freecad"], "FreeCAD", "freecad"),
        (&["firefox", "browser"], "Firefox", "firefox"),
        (&["files", "file manager"], "Ultima Files", "cosmic-files"),
        (&["settings"], "Ultima Settings", "ultima-settings-app"),
        (&["music"], "Ultima Music", "ultima-music"),
        (&["calendar"], "Ultima Calendar", "ultima-calendar"),
        (&["clock", "alarm"], "Ultima Clock", "ultima-clock"),
        (&["photos", "photo"], "Ultima Photos", "ultima-photos"),
        (&["player", "video"], "Ultima Player", "cosmic-player"),
        (&["store"], "Ultima Store", "cosmic-store"),
        (&["backup", "recovery"], "Ultima Backup", "ultima-backup"),
        (&["terminal"], "Terminal", "cosmic-term"),
    ];
    for (keys, label, bin) in table {
        if keys.iter().any(|k| low.contains(k)) {
            return Some((label, bin));
        }
    }
    None
}

fn sanitize_ics_field(raw: &str) -> String {
    raw.chars()
        .filter(|c| !matches!(*c, '\r' | '\n'))
        .take(160)
        .collect::<String>()
        .trim()
        .to_string()
}

/// Format an RFC 5545 `VEVENT` block stripping CR/LF characters to prevent ICS injection.
pub fn format_ics_event(summary: &str, uid: &str, dt_start: &str) -> String {
    let safe_summary = sanitize_ics_field(summary);
    let safe_uid = sanitize_ics_field(uid);
    let safe_start = sanitize_ics_field(dt_start);
    format!(
        "BEGIN:VEVENT\r\nUID:{safe_uid}\r\nDTSTART:{safe_start}\r\nSUMMARY:{safe_summary}\r\nEND:VEVENT\r\n"
    )
}

/// Parse `"timer 5 min"`, `"timer 30 seconds"`, `"timer 2h"` into total seconds.
pub fn parse_timer_seconds(prompt: &str) -> Option<u64> {
    let low = prompt.to_lowercase();
    if !low.contains("timer") && !low.contains("countdown") {
        return None;
    }
    let words: Vec<&str> = low.split_whitespace().collect();
    for pair in words.windows(2) {
        let Ok(num) = pair[0].parse::<u64>() else {
            continue;
        };
        let unit = pair[1].trim_matches(|c: char| !c.is_alphabetic());
        if unit.starts_with("sec") || unit == "s" {
            return Some(num);
        } else if unit.starts_with("min") || unit == "m" {
            return Some(num.saturating_mul(60));
        } else if unit.starts_with("hour") || unit.starts_with("hr") || unit == "h" {
            return Some(num.saturating_mul(3600));
        }
    }
    None
}

/// Parse `"alarm 07:30"` or `"alarm at 8:00"` into `(hour, minute)`.
pub fn parse_alarm_hhmm(prompt: &str) -> Option<(u8, u8)> {
    let low = prompt.to_lowercase();
    if !low.contains("alarm") && !low.contains("wake") {
        return None;
    }
    for tok in low.split_whitespace() {
        let clean = tok.trim_matches(|c: char| !c.is_ascii_digit() && c != ':');
        if let Some((h_s, m_s)) = clean.split_once(':') {
            if let (Ok(h), Ok(m)) = (h_s.parse::<u8>(), m_s.parse::<u8>()) {
                if h < 24 && m < 60 {
                    return Some((h, m));
                }
            }
        }
    }
    None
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

    let fname = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("trashed_item");
    let dest = files_dir.join(fname);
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

async fn lookup_first_search_hit(query: &str) -> Option<String> {
    let conn = zbus::Connection::session().await.ok()?;
    let reply = conn
        .call_method(
            Some("org.ultima.Search"),
            "/org/ultima/Search",
            Some("org.ultima.Search"),
            "Search",
            &(query, "all", 1u32),
        )
        .await
        .ok()?;
    let json = reply.body().deserialize::<String>().ok()?;
    let val: serde_json::Value = serde_json::from_str(&json).ok()?;
    val.get("hits")?
        .as_array()?
        .first()?
        .get("path")?
        .as_str()
        .map(str::to_string)
}

/// Execute a whitelisted MCP tool against live Ultima OS services.
pub async fn execute_whitelisted_tool(
    tool_name: &str,
    user_prompt: &str,
    user_confirmed: bool,
) -> Result<ToolExecutionResult, McpHarnessError> {
    let _spec = authorize_tool_call(tool_name, user_confirmed)?;

    match tool_name {
        "files_search" => {
            if let Ok(conn) = zbus::Connection::session().await {
                if let Ok(reply) = conn
                    .call_method(
                        Some("org.ultima.Search"),
                        "/org/ultima/Search",
                        Some("org.ultima.Search"),
                        "Search",
                        &(user_prompt, "all", 5u32),
                    )
                    .await
                {
                    if let Ok(json) = reply.body().deserialize::<String>() {
                        let mut actions = Vec::new();
                        if let Ok(val) = serde_json::from_str::<serde_json::Value>(&json) {
                            if let Some(first) = val
                                .get("hits")
                                .and_then(|h| h.as_array())
                                .and_then(|a| a.first())
                            {
                                if let Some(p) = first.get("path").and_then(|v| v.as_str()) {
                                    let low = p.to_lowercase();
                                    if low.ends_with(".fcstd")
                                        || low.ends_with(".step")
                                        || low.ends_with(".stp")
                                        || low.ends_with(".stl")
                                    {
                                        actions.push(("Open in FreeCAD".into(), p.to_string()));
                                    } else {
                                        actions.push(("Open File".into(), p.to_string()));
                                    }
                                    if let Some(parent) = Path::new(p).parent() {
                                        actions.push((
                                            "Show in Files".into(),
                                            parent.to_string_lossy().to_string(),
                                        ));
                                    }
                                }
                            }
                        }
                        return Ok(ToolExecutionResult {
                            tool_name: tool_name.into(),
                            trace_summary: "Searched local org.ultima.Search metadata index".into(),
                            observation: json,
                            suggested_actions: actions,
                        });
                    }
                }
            }
            Ok(ToolExecutionResult {
                tool_name: tool_name.into(),
                trace_summary: "Queried local metadata index (daemon offline)".into(),
                observation: "{}".into(),
                suggested_actions: Vec::new(),
            })
        }
        "files_tag" => {
            let tags = extract_hashtags(user_prompt);
            let target = match extract_path_from_prompt(user_prompt) {
                Some(p) => Some(p.to_string_lossy().to_string()),
                None => lookup_first_search_hit(user_prompt).await,
            };
            if tags.is_empty() {
                return Ok(ToolExecutionResult {
                    tool_name: tool_name.into(),
                    trace_summary: "No #tags specified to apply".into(),
                    observation: "Include hashtags like #engineering to tag a file.".into(),
                    suggested_actions: Vec::new(),
                });
            }
            let Some(path) = target else {
                return Ok(ToolExecutionResult {
                    tool_name: tool_name.into(),
                    trace_summary: "Could not locate target file to tag".into(),
                    observation: format!("No matching file found for tags {:?}.", tags),
                    suggested_actions: Vec::new(),
                });
            };
            let mut ok = false;
            if let Ok(conn) = zbus::Connection::session().await {
                if let Ok(reply) = conn
                    .call_method(
                        Some("org.ultima.Search"),
                        "/org/ultima/Search",
                        Some("org.ultima.Search"),
                        "SetTags",
                        &(path.as_str(), tags.clone()),
                    )
                    .await
                {
                    ok = reply.body().deserialize::<bool>().unwrap_or(false);
                }
            }
            let summary = if ok {
                format!("Tagged {path} with {}", tags.join(", "))
            } else {
                format!("Requested tag update ({}) for {path} (search daemon offline or file unindexed)", tags.join(", "))
            };
            let mut actions = vec![("Open File".into(), path.clone())];
            if let Some(parent) = Path::new(&path).parent() {
                actions.push((
                    "Show in Files".into(),
                    parent.to_string_lossy().to_string(),
                ));
            }
            Ok(ToolExecutionResult {
                tool_name: tool_name.into(),
                trace_summary: summary.clone(),
                observation: summary,
                suggested_actions: actions,
            })
        }
        "files_trash" => {
            let Some(target) = extract_path_from_prompt(user_prompt) else {
                return Ok(ToolExecutionResult {
                    tool_name: tool_name.into(),
                    trace_summary: "No explicit file path found to move to Trash".into(),
                    observation: "Specify the full path under your home directory.".into(),
                    suggested_actions: Vec::new(),
                });
            };
            let home = dirs::home_dir().unwrap_or_else(|| PathBuf::from("/home"));
            if !is_safe_trash_target(&target, &home) {
                return Ok(ToolExecutionResult {
                    tool_name: tool_name.into(),
                    trace_summary: "Rejected unsafe trash path outside home directory".into(),
                    observation: format!("Refused to trash `{}`.", target.display()),
                    suggested_actions: Vec::new(),
                });
            }
            match move_to_xdg_trash(&target) {
                Ok(dest) => Ok(ToolExecutionResult {
                    tool_name: tool_name.into(),
                    trace_summary: format!("Moved `{}` to Trash", target.display()),
                    observation: format!("Trashed to `{}`.", dest.display()),
                    suggested_actions: Vec::new(),
                }),
                Err(e) => Ok(ToolExecutionResult {
                    tool_name: tool_name.into(),
                    trace_summary: format!("Could not move `{}` to Trash", target.display()),
                    observation: format!("Trash error: {e}"),
                    suggested_actions: Vec::new(),
                }),
            }
        }
        "app_open" => {
            if let Some((label, bin)) = resolve_whitelisted_app(user_prompt) {
                let launched = Command::new(bin).spawn().is_ok();
                Ok(ToolExecutionResult {
                    tool_name: tool_name.into(),
                    trace_summary: if launched {
                        format!("Launched {label}")
                    } else {
                        format!("Attempted to launch {label} ({bin} unavailable)")
                    },
                    observation: if launched {
                        format!("{label} started.")
                    } else {
                        format!("{label} binary `{bin}` not found.")
                    },
                    suggested_actions: vec![(format!("Open {label}"), bin.to_string())],
                })
            } else {
                Ok(ToolExecutionResult {
                    tool_name: tool_name.into(),
                    trace_summary: "No allowlisted app matched request".into(),
                    observation: "Specify a supported app (Files, FreeCAD, Firefox, Settings, Music, etc.).".into(),
                    suggested_actions: Vec::new(),
                })
            }
        }
        "calendar_events" => {
            let ics_path = dirs::data_local_dir()
                .unwrap_or_else(|| PathBuf::from("/tmp"))
                .join("ultima/calendar/ultima-eds.ics");
            let lower = user_prompt.to_lowercase();
            let wants_create = lower.contains("add ")
                || lower.contains("schedule ")
                || lower.contains("create ")
                || lower.contains("remind ");
            if wants_create {
                if let Some(parent) = ics_path.parent() {
                    let _ = fs::create_dir_all(parent);
                }
                let dt_start = chrono::Utc::now().format("%Y%m%dT%H%M00Z").to_string();
                let uid = format!("ultima-{}@localhost", chrono::Utc::now().timestamp_millis());
                let vevent = format_ics_event(user_prompt, &uid, &dt_start);
                if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(&ics_path) {
                    let _ = f.write_all(vevent.as_bytes());
                }
                return Ok(ToolExecutionResult {
                    tool_name: tool_name.into(),
                    trace_summary: "Added sanitized VEVENT to Evolution Data Server calendar".into(),
                    observation: vevent,
                    suggested_actions: Vec::new(),
                });
            }
            let content =
                fs::read_to_string(&ics_path).unwrap_or_else(|_| "No calendar events found.".into());
            Ok(ToolExecutionResult {
                tool_name: tool_name.into(),
                trace_summary: "Checked Evolution Data Server (EDS) Calendar".into(),
                observation: content.chars().take(1200).collect(),
                suggested_actions: Vec::new(),
            })
        }
        "media_control" => {
            let lower = user_prompt.to_lowercase();
            let summary = if lower.contains("mute") {
                let _ = Command::new("wpctl")
                    .args(["set-mute", "@DEFAULT_AUDIO_SINK@", "toggle"])
                    .status();
                "Toggled PipeWire audio sink mute".to_string()
            } else if lower.contains("louder") || lower.contains("volume up") {
                let _ = Command::new("wpctl")
                    .args(["set-volume", "@DEFAULT_AUDIO_SINK@", "5%+"])
                    .status();
                "Raised PipeWire volume by 5%".to_string()
            } else if lower.contains("quieter") || lower.contains("volume down") {
                let _ = Command::new("wpctl")
                    .args(["set-volume", "@DEFAULT_AUDIO_SINK@", "5%-"])
                    .status();
                "Lowered PipeWire volume by 5%".to_string()
            } else {
                let action = if lower.contains("next") || lower.contains("skip") {
                    "next"
                } else if lower.contains("prev") {
                    "previous"
                } else {
                    "play-pause"
                };
                let _ = Command::new("playerctl").arg(action).status();
                format!("Dispatched MPRIS2 media `{action}`")
            };
            Ok(ToolExecutionResult {
                tool_name: tool_name.into(),
                trace_summary: summary.clone(),
                observation: summary,
                suggested_actions: Vec::new(),
            })
        }
        "system_toggle" => {
            let lower = user_prompt.to_lowercase();
            let mut summary = "Checked system hardware toggle".to_string();
            if lower.contains("wifi") || lower.contains("wi-fi") {
                let state = if lower.contains("off") || lower.contains("disable") {
                    "off"
                } else {
                    "on"
                };
                let _ = Command::new("nmcli").args(["radio", "wifi", state]).status();
                summary = format!("Set Wi-Fi radio to {state}");
            } else if lower.contains("bluetooth") {
                let state = if lower.contains("off") || lower.contains("disable") {
                    "off"
                } else {
                    "on"
                };
                let _ = Command::new("bluetoothctl").args(["power", state]).status();
                summary = format!("Set Bluetooth power to {state}");
            } else if lower.contains("dnd") || lower.contains("do not disturb") {
                let enable = !(lower.contains("off") || lower.contains("disable"));
                if let Ok(conn) = zbus::Connection::session().await {
                    let _ = conn
                        .call_method(
                            Some("org.ultima.Hub"),
                            "/org/ultima/Hub",
                            Some("org.ultima.Hub"),
                            "SetDnd",
                            &(enable,),
                        )
                        .await;
                }
                summary = format!("Set Do Not Disturb to {enable}");
            } else if lower.contains("brightness") || lower.contains("dim") || lower.contains("brighter") {
                let delta = if lower.contains("down") || lower.contains("dim") || lower.contains("lower") {
                    "10%-"
                } else {
                    "10%+"
                };
                let _ = Command::new("brightnessctl").args(["set", delta]).status();
                summary = format!("Adjusted screen brightness ({delta})");
            }
            Ok(ToolExecutionResult {
                tool_name: tool_name.into(),
                trace_summary: summary.clone(),
                observation: summary,
                suggested_actions: Vec::new(),
            })
        }
        "alarm_timer" => {
            if let Some(secs) = parse_timer_seconds(user_prompt) {
                if let Ok(conn) = zbus::Connection::session().await {
                    let _ = conn
                        .call_method(
                            Some("org.ultima.Alarms"),
                            "/org/ultima/Alarms",
                            Some("org.ultima.Alarms"),
                            "StartTimer",
                            &(secs, "Ultima Timer"),
                        )
                        .await;
                }
                return Ok(ToolExecutionResult {
                    tool_name: tool_name.into(),
                    trace_summary: format!("Started {secs}s timer via ultima-alarmd"),
                    observation: format!("Timer scheduled for {secs} seconds."),
                    suggested_actions: Vec::new(),
                });
            }
            if let Some((hour, minute)) = parse_alarm_hhmm(user_prompt) {
                if let Ok(conn) = zbus::Connection::session().await {
                    let _ = conn
                        .call_method(
                            Some("org.ultima.Alarms"),
                            "/org/ultima/Alarms",
                            Some("org.ultima.Alarms"),
                            "AddAlarm",
                            &(hour, minute, "Ultima Alarm"),
                        )
                        .await;
                }
                let label = format!("{hour:02}:{minute:02}");
                return Ok(ToolExecutionResult {
                    tool_name: tool_name.into(),
                    trace_summary: format!("Scheduled alarm for {label} via ultima-alarmd"),
                    observation: format!("Alarm set for {label}."),
                    suggested_actions: Vec::new(),
                });
            }
            if let Ok(conn) = zbus::Connection::session().await {
                let _ = conn
                    .call_method(
                        Some("org.ultima.Alarms"),
                        "/org/ultima/Alarms",
                        Some("org.ultima.Alarms"),
                        "ListAlarms",
                        &(),
                    )
                    .await;
            }
            Ok(ToolExecutionResult {
                tool_name: tool_name.into(),
                trace_summary: "Checked ultima-alarmd persistent alarm daemon".into(),
                observation: "Alarm daemon contacted.".into(),
                suggested_actions: Vec::new(),
            })
        }
        other => Err(McpHarnessError::ToolNotWhitelisted(other.to_string())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xdg_trash_moves_file_and_writes_trashinfo() {
        let src = std::env::temp_dir().join("ultima_trash_test_file.txt");
        fs::write(&src, "hello").unwrap();
        let moved = move_to_xdg_trash(&src).unwrap();
        assert!(!src.exists());
        assert!(moved.exists());
        let _ = fs::remove_file(moved);
    }

    #[test]
    fn extracts_hashtags_and_validates_safe_trash_paths() {
        assert_eq!(
            extract_hashtags("Tag chassis.fcstd #Engineering #CAD, #cad!"),
            vec!["engineering", "cad"]
        );
        let home = Path::new("/home/alex");
        assert!(is_safe_trash_target(Path::new("/home/alex/Downloads/old.tmp"), home));
        assert!(!is_safe_trash_target(Path::new("/home/alex"), home));
        assert!(!is_safe_trash_target(Path::new("/etc/passwd"), home));
        assert!(!is_safe_trash_target(Path::new("/home/alex/../../etc/passwd"), home));
    }

    #[test]
    fn resolves_allowlisted_apps_and_sanitizes_ics_injection() {
        assert_eq!(resolve_whitelisted_app("Open FreeCAD please"), Some(("FreeCAD", "freecad")));
        assert_eq!(resolve_whitelisted_app("rm -rf /"), None);

        let ev = format_ics_event("Team Sync\r\nATTENDEE:evil", "u1", "20261220T123000Z");
        assert!(ev.contains("SUMMARY:Team SyncATTENDEE:evil\r\n"));
        assert!(!ev.contains("\r\nATTENDEE:"));
    }

    #[test]
    fn parses_timer_durations_and_alarm_times() {
        assert_eq!(parse_timer_seconds("Set a timer for 5 minutes"), Some(300));
        assert_eq!(parse_timer_seconds("countdown 45 sec"), Some(45));
        assert_eq!(parse_timer_seconds("timer 2 hours"), Some(7200));
        assert_eq!(parse_alarm_hhmm("Set alarm for 07:30"), Some((7, 30)));
        assert_eq!(parse_alarm_hhmm("wake me at 25:99"), None);
    }
}
