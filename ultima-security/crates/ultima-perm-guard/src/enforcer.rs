//! Live OS enforcement adapters for `ultima-perm-guard`:
//! - Systemd `app.slice` cgroup scope liveness probe (`cosmic-comp#2856` defense)
//! - `org.freedesktop.impl.portal.PermissionStore` live updates
//! - Per-app PipeWire / `pipewire-pulse` capture stream muting (matched by `application.id`
//!   or `/proc/<pid>/cgroup` scope — NEVER muting `@DEFAULT_AUDIO_SOURCE@` globally!)
//! - Atomic `nft -f` cgroup v2 network kill switch + `flatpak override --unshare=network`

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use ultima_security_core::focus::resolve_scope_from_pid;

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

/// Enforce live per-app PipeWire/Pulse capture stream muting strictly for streams
/// matching `app_id` or its systemd cgroup scope (never touching other apps' mics).
pub fn enforce_wireplumber_capture(app_id: &str, allow: bool) -> usize {
    let Ok(out) = Command::new("pactl").args(["list", "source-outputs"]).output() else {
        return 0;
    };
    if !out.status.success() {
        return 0;
    }
    let streams = parse_pactl_source_outputs(&String::from_utf8_lossy(&out.stdout));
    let mute_val = if allow { "0" } else { "1" };
    let mut updated = 0;

    for st in streams {
        let matches_id = st.app_id.as_deref() == Some(app_id)
            || st.process_binary.as_deref() == Some(app_id);
        let matches_scope = st
            .pid
            .and_then(resolve_scope_from_pid)
            .map_or(false, |sc| sc.contains(app_id));

        if matches_id || matches_scope {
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

pub fn apply_nft_ruleset_atomic(runtime_dir: &Path, nft_script: &str) -> bool {
    let _ = fs::create_dir_all(runtime_dir);
    let path = runtime_dir.join("ultima-netguard.nft");
    if fs::write(&path, nft_script).is_err() {
        return false;
    }
    if let Ok(st) = Command::new("nft").arg("-f").arg(&path).status() {
        if st.success() {
            return true;
        }
    }
    Command::new("pkexec")
        .args(["nft", "-f"])
        .arg(&path)
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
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
    fn builds_flatpak_network_override_args() {
        assert_eq!(
            build_flatpak_network_override_args("org.example.App", false),
            vec!["override", "--user", "--unshare=network", "org.example.App"]
        );
    }
}
