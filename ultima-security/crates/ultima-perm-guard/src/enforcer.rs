//! Live OS enforcement adapters for `ultima-perm-guard`:
//! - Systemd `app.slice` cgroup scope liveness probe (`cosmic-comp#2856` defense)
//! - `org.freedesktop.impl.portal.PermissionStore` live updates
//! - Per-app PipeWire / `pipewire-pulse` capture stream muting (matched by `application.id`
//!   or `/proc/<pid>/cgroup` scope — NEVER muting `@DEFAULT_AUDIO_SOURCE@` globally!)
//! - Cutting apps off from the internet through `ultima-netguard-helper` + `flatpak override --unshare=network`

use std::collections::HashSet;
use crate::network_kill::{resolve_assistant_llama_port, BlockedCgroupScope, NetguardRequest};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use ultima_security_core::focus::resolve_scope_from_pid;

const NETGUARD_HELPER: &str = "/usr/libexec/ultima/ultima-netguard-helper";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CaptureStream {
    pub index: u32,
    pub app_id: Option<String>,
    pub process_binary: Option<String>,
    pub pid: Option<u32>,
}

pub fn user_app_slice_dir(uid: u32) -> PathBuf {
    PathBuf::from(format!(
        "/sys/fs/cgroup/user.slice/user-{uid}.slice/user@{uid}.service/app.slice"
    ))
}

pub fn probe_live_app_scopes(app_slice_dir: &Path) -> HashSet<String> {
    let mut live = HashSet::new();
    let Ok(entries) = fs::read_dir(app_slice_dir) else {
        return live;
    };
    for entry in entries.flatten() {
        if entry.path().is_dir() {
            if let Some(name) = entry.file_name().to_str() {
                if name.ends_with(".scope") {
                    live.insert(name.to_string());
                }
            }
        }
    }
    live
}

pub async fn set_portal_device_permission(
    resource: &str,
    app_id: &str,
    allow: bool,
) -> bool {
    let Ok(conn) = zbus::Connection::session().await else {
        return false;
    };
    let perms: Vec<&str> = if allow { vec!["yes"] } else { vec!["no"] };
    let res = conn
        .call_method(
            Some("org.freedesktop.impl.portal.PermissionStore"),
            "/org/freedesktop/impl/portal/PermissionStore",
            Some("org.freedesktop.impl.portal.PermissionStore"),
            "SetPermission",
            &("devices", true, resource, app_id, perms),
        )
        .await;
    res.is_ok()
}

/// Parse `pactl list source-outputs` into per-stream descriptors for targeted per-app muting.
pub fn parse_pactl_source_outputs(text: &str) -> Vec<CaptureStream> {
    let mut streams = Vec::new();
    let mut current: Option<CaptureStream> = None;

    for raw in text.lines() {
        let line = raw.trim();
        if let Some(num_str) = line.strip_prefix("Source Output #") {
            if let Some(prev) = current.take() {
                streams.push(prev);
            }
            if let Ok(index) = num_str.trim().parse::<u32>() {
                current = Some(CaptureStream {
                    index,
                    app_id: None,
                    process_binary: None,
                    pid: None,
                });
            }
        } else if let Some(ref mut st) = current {
            if let Some(v) = line.strip_prefix("application.id = ") {
                st.app_id = Some(v.trim_matches('"').to_string());
            } else if let Some(v) = line.strip_prefix("application.process.binary = ") {
                st.process_binary = Some(v.trim_matches('"').to_string());
            } else if let Some(v) = line.strip_prefix("application.process.id = ") {
                st.pid = v.trim_matches('"').parse::<u32>().ok();
            }
        }
    }
    if let Some(prev) = current {
        streams.push(prev);
    }
    streams
}

/// Parse `pw-dump` JSON output for PipeWire audio capture stream nodes (`Stream/Input/Audio`).
pub fn parse_pw_dump_capture_nodes(json_text: &str) -> Vec<CaptureStream> {
    let Ok(items) = serde_json::from_str::<Vec<serde_json::Value>>(json_text) else {
        return Vec::new();
    };
    let mut streams = Vec::new();
    for item in items {
        let Some(kind) = item.get("type").and_then(|v| v.as_str()) else {
            continue;
        };
        if !kind.ends_with(":Node") {
            continue;
        }
        let Some(id) = item.get("id").and_then(|v| v.as_u64()).and_then(|v| u32::try_from(v).ok()) else {
            continue;
        };
        let props = item.pointer("/info/props");
        let media_class = props
            .and_then(|p| p.get("media.class"))
            .and_then(|v| v.as_str());
        if media_class != Some("Stream/Input/Audio") {
            continue;
        }
        let app_id = props
            .and_then(|p| p.get("application.id"))
            .and_then(|v| v.as_str())
            .map(str::to_string);
        let process_binary = props
            .and_then(|p| p.get("application.process.binary"))
            .and_then(|v| v.as_str())
            .map(str::to_string);
        let pid = props
            .and_then(|p| p.get("application.process.id"))
            .and_then(|v| {
                v.as_u64()
                    .and_then(|n| u32::try_from(n).ok())
                    .or_else(|| v.as_str().and_then(|s| s.parse::<u32>().ok()))
            });
        streams.push(CaptureStream {
            index: id,
            app_id,
            process_binary,
            pid,
        });
    }
    streams
}

fn stream_matches_app(st: &CaptureStream, app_id: &str) -> bool {
    let matches_id = st.app_id.as_deref() == Some(app_id)
        || st.process_binary.as_deref() == Some(app_id);
    let matches_scope = st
        .pid
        .and_then(resolve_scope_from_pid)
        .map_or(false, |sc| sc.contains(app_id));
    matches_id || matches_scope
}

/// Enforce live per-app PipeWire/Pulse capture stream muting strictly for streams
/// matching `app_id` or its systemd cgroup scope (never touching other apps' mics).
/// Tries native `pw-dump` + `wpctl set-mute` first and falls back to `pactl`.
pub fn enforce_wireplumber_capture(app_id: &str, allow: bool) -> usize {
    let mute_val = if allow { "0" } else { "1" };
    let mut updated = 0;

    if let Ok(pw_out) = Command::new("pw-dump").output() {
        if pw_out.status.success() {
            let nodes = parse_pw_dump_capture_nodes(&String::from_utf8_lossy(&pw_out.stdout));
            if !nodes.is_empty() {
                for st in nodes {
                    if stream_matches_app(&st, app_id) {
                        let _ = Command::new("wpctl")
                            .args(["set-mute", &st.index.to_string(), mute_val])
                            .status();
                        updated += 1;
                    }
                }
                tracing::debug!(%app_id, allow, updated, "Applied per-app wpctl capture enforcement");
                return updated;
            }
        }
    }

    let Ok(out) = Command::new("pactl").args(["list", "source-outputs"]).output() else {
        return 0;
    };
    if !out.status.success() {
        return 0;
    }
    let streams = parse_pactl_source_outputs(&String::from_utf8_lossy(&out.stdout));

    for st in streams {
        if stream_matches_app(&st, app_id) {
            let _ = Command::new("pactl")
                .args(["set-source-output-mute", &st.index.to_string(), mute_val])
                .status();
            updated += 1;
        }
    }
    tracing::debug!(%app_id, allow, updated, "Applied per-app PipeWire capture enforcement");
    updated
}

pub fn build_flatpak_network_override_args(app_id: &str, enabled: bool) -> Vec<String> {
    vec![
        "override".into(),
        "--user".into(),
        if enabled {
            "--share=network".into()
        } else {
            "--unshare=network".into()
        },
        app_id.to_string(),
    ]
}

/// Hands the list of blocked apps to the one helper that may change the firewall.
pub fn apply_network_blocks(blocked: Vec<BlockedCgroupScope>) -> bool {
    let request = NetguardRequest { ai_port: resolve_assistant_llama_port(), blocked };
    let Ok(text) = serde_json::to_string(&request) else {
        return false;
    };
    let started = Command::new("pkexec").arg(NETGUARD_HELPER).stdin(Stdio::piped()).spawn();
    let Ok(mut helper) = started else {
        return false;
    };
    if let Some(mut input) = helper.stdin.take() {
        let _ = input.write_all(text.as_bytes());
    }
    let done = helper.wait().map(|s| s.success()).unwrap_or(false);
    if !done {
        tracing::warn!("the internet could not be switched for an app");
    }
    done
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_pactl_source_outputs_for_per_app_muting() {
        let sample = r#"
Source Output #42
    Properties:
        application.id = "org.mozilla.firefox"
        application.process.id = "12345"
        application.process.binary = "firefox"

Source Output #43
    Properties:
        application.id = "com.discordapp.Discord"
        application.process.id = "12999"
"#;
        let parsed = parse_pactl_source_outputs(sample);
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].index, 42);
        assert_eq!(parsed[0].app_id.as_deref(), Some("org.mozilla.firefox"));
        assert_eq!(parsed[0].pid, Some(12345));
        assert_eq!(parsed[1].index, 43);
    }

    #[test]
    fn parses_pw_dump_capture_nodes_ignoring_playback_and_non_nodes() {
        let sample = r#"[
            { "id": 10, "type": "PipeWire:Interface:Link", "info": { "props": {} } },
            { "id": 55, "type": "PipeWire:Interface:Node", "info": { "props": {
                "media.class": "Stream/Output/Audio",
                "application.id": "org.videolan.VLC"
            }}},
            { "id": 77, "type": "PipeWire:Interface:Node", "info": { "props": {
                "media.class": "Stream/Input/Audio",
                "application.id": "com.discordapp.Discord",
                "application.process.binary": "Discord",
                "application.process.id": 4321
            }}}
        ]"#;
        let parsed = parse_pw_dump_capture_nodes(sample);
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].index, 77);
        assert_eq!(parsed[0].app_id.as_deref(), Some("com.discordapp.Discord"));
        assert_eq!(parsed[0].process_binary.as_deref(), Some("Discord"));
        assert_eq!(parsed[0].pid, Some(4321));
    }

    #[test]
    fn builds_flatpak_network_override_args() {
        assert_eq!(
            build_flatpak_network_override_args("org.example.App", false),
            vec!["override", "--user", "--unshare=network", "org.example.App"]
        );
    }
}
