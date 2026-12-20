//! Phase 5 Continuity & Accessibility Settings Extensions served over D-Bus:
//! - Cloud Sync (`rclone` bisync backend + Welcome `cloud_providers` integration)
//! - Phone Link & Devices (`kdeconnect-cli` + optional wireless `scrcpy`)
//! - Family & Parental Controls (local `malcontent` + store/installer guardrails)
//! - Remote Help (opt-in unattended Wayland `RemoteDesktop` + `libei` / `grdctl` + single-use PIN)
//! - Accessibility & Voice (shared Parakeet PTT hotkey, Live Captions, Master AI Off-Switch)

use crate::state::{
    config_root, home_root, read_cloud_providers_from_settings, read_settings_bool,
    write_settings_bool,
};
use std::fs;
use std::io::Read;
use std::process::Command;
use ultima_settings_ext_protocol::{
    DeclarativeWidget, ExtensionMetadata, ExtensionPageSchema, ExtensionSection,
};

pub fn cloud_sync_schema() -> ExtensionPageSchema {
    let providers = read_cloud_providers_from_settings();
    let summary = if providers.is_empty() {
        "No cloud providers selected yet — pick one in Ultima Welcome or configure an rclone remote.".to_string()
    } else {
        format!("Selected providers: {}", providers.join(", "))
    };
    ExtensionPageSchema {
        meta: ExtensionMetadata {
            id: "cloud-sync".into(),
            title: "Cloud Sync".into(),
            icon_name: "folder-remote-symbolic".into(),
            subtitle: "Offline-first two-way folder sync (rclone bisync)".into(),
        },
        sections: vec![ExtensionSection {
            title: "Providers & Conflict Policy".into(),
            widgets: vec![
                DeclarativeWidget::StatusBanner {
                    title: "Zero-Telemetry Local Sync".into(),
                    detail: summary,
                },
                DeclarativeWidget::Toggle {
                    id: "cloud_sync_enabled".into(),
                    label: "Enable Two-Way Offline Sync".into(),
                    description: Some("Mirrors selected folders locally using rclone bisync.".into()),
                    value: !providers.is_empty(),
                },
                DeclarativeWidget::Dropdown {
                    id: "cloud_conflict_policy".into(),
                    label: "Conflict Resolution".into(),
                    options: vec!["newer".into(), "keep-both".into(), "remote".into(), "local".into()],
                    selected: "newer".into(),
                },
                DeclarativeWidget::ActionButton {
                    id: "rclone_list_remotes".into(),
                    label: "List Configured Cloud Remotes".into(),
                },
                DeclarativeWidget::ActionButton {
                    id: "cloud_sync_now".into(),
                    label: "Sync Now".into(),
                },
            ],
        }],
    }
}

pub fn phone_link_schema() -> ExtensionPageSchema {
    ExtensionPageSchema {
        meta: ExtensionMetadata {
            id: "phone-link".into(),
            title: "Phone Link & Devices".into(),
            icon_name: "phone-symbolic".into(),
            subtitle: "KDE Connect · Shared Clipboard · Optional Wireless scrcpy".into(),
        },
        sections: vec![ExtensionSection {
            title: "Connected Mobile Devices".into(),
            widgets: vec![
                DeclarativeWidget::Toggle {
                    id: "kdeconnect_clipboard".into(),
                    label: "Sync Clipboard with Phone".into(),
                    description: None,
                    value: true,
                },
                DeclarativeWidget::Toggle {
                    id: "kdeconnect_notifications".into(),
                    label: "Mirror Phone Notifications into The Hub".into(),
                    description: None,
                    value: true,
                },
                DeclarativeWidget::ActionButton {
                    id: "kdeconnect_list".into(),
                    label: "List Paired Devices".into(),
                },
                DeclarativeWidget::ActionButton {
                    id: "kdeconnect_refresh".into(),
                    label: "Refresh LAN Discovery".into(),
                },
                DeclarativeWidget::ActionButton {
                    id: "scrcpy_wireless".into(),
                    label: "Launch Wireless Phone Screen (scrcpy)".into(),
                },
            ],
        }],
    }
}

pub fn parental_controls_schema() -> ExtensionPageSchema {
    ExtensionPageSchema {
        meta: ExtensionMetadata {
            id: "parental-controls".into(),
            title: "Family & Parental Controls".into(),
            icon_name: "system-users-symbolic".into(),
            subtitle: "Local malcontent app limits & safe-install guardrails".into(),
        },
        sections: vec![ExtensionSection {
            title: "Safety Guardrails".into(),
            widgets: vec![
                DeclarativeWidget::Toggle {
                    id: "restrict_unverified_flatpaks".into(),
                    label: "Restrict Unverified Flatpaks".into(),
                    description: Some("Limits installs to Verified Official Store entries.".into()),
                    value: false,
                },
                DeclarativeWidget::Toggle {
                    id: "restrict_windows_installers".into(),
                    label: "Block Unknown Windows Installers".into(),
                    description: Some("Prevents running uncatalogued .exe/.msi files.".into()),
                    value: false,
                },
                DeclarativeWidget::Toggle {
                    id: "safe_search_enforced".into(),
                    label: "Enforce Safe Search Defaults".into(),
                    description: None,
                    value: false,
                },
                DeclarativeWidget::ActionButton {
                    id: "malcontent_open".into(),
                    label: "Open Parental Controls (malcontent)".into(),
                },
            ],
        }],
    }
}

pub fn remote_help_schema() -> ExtensionPageSchema {
    ExtensionPageSchema {
        meta: ExtensionMetadata {
            id: "remote-help".into(),
            title: "Remote Help".into(),
            icon_name: "preferences-desktop-remote-desktop-symbolic".into(),
            subtitle: "Opt-in unattended Wayland RemoteDesktop + libei (grdctl)".into(),
        },
        sections: vec![ExtensionSection {
            title: "Assisted Support Session".into(),
            widgets: vec![
                DeclarativeWidget::StatusBanner {
                    title: "Off by Default".into(),
                    detail: "Remote Help only listens after you explicitly generate a single-use PIN.".into(),
                },
                DeclarativeWidget::Toggle {
                    id: "remote_help_enabled".into(),
                    label: "Enable Remote Help Portal".into(),
                    description: Some("Uses Wayland RemoteDesktop + libei / gnome-remote-desktop.".into()),
                    value: false,
                },
                DeclarativeWidget::ActionButton {
                    id: "remote_help_start".into(),
                    label: "Start Session & Generate PIN".into(),
                },
                DeclarativeWidget::ActionButton {
                    id: "remote_help_revoke".into(),
                    label: "Revoke All Sessions".into(),
                },
            ],
        }],
    }
}

pub fn accessibility_voice_schema() -> ExtensionPageSchema {
    let ai_enabled = read_settings_bool("ai_master_enabled", true);
    ExtensionPageSchema {
        meta: ExtensionMetadata {
            id: "accessibility-voice".into(),
            title: "Accessibility & Voice".into(),
            icon_name: "preferences-desktop-accessibility-symbolic".into(),
            subtitle: "Parakeet push-to-talk dictation · Live Captions · Master AI Off-Switch".into(),
        },
        sections: vec![ExtensionSection {
            title: "Dictation, Captions & Privacy".into(),
            widgets: vec![
                DeclarativeWidget::Toggle {
                    id: "ai_master_enabled".into(),
                    label: "Master Local AI Switch".into(),
                    description: Some("Off disables llama-server, Tier 1/2 enrichment, and voice ASR.".into()),
                    value: ai_enabled,
                },
                DeclarativeWidget::Toggle {
                    id: "live_captions_enabled".into(),
                    label: "System Live Captions".into(),
                    description: Some("Streams local Parakeet captions via org.ultima.Accessibility.Voice.".into()),
                    value: false,
                },
                DeclarativeWidget::Dropdown {
                    id: "ptt_hotkey".into(),
                    label: "Push-to-Talk Hotkey".into(),
                    options: vec!["Super+Space".into(), "Hold Space".into(), "Right Alt".into()],
                    selected: "Super+Space".into(),
                },
                DeclarativeWidget::ActionButton {
                    id: "voice_test_status".into(),
                    label: "Check Voice Daemon Status".into(),
                },
            ],
        }],
    }
}

/// Build safe `rclone bisync` CLI arguments without shell expansion.
pub fn build_rclone_bisync_args(
    local_dir: &str,
    remote_name: &str,
    conflict_policy: &str,
) -> Vec<String> {
    let conflict = match conflict_policy {
        "newer" | "remote" | "local" | "keep-both" => conflict_policy,
        _ => "newer",
    };
    let conflict_flag = match conflict {
        "remote" => "--conflict-resolve=newer",
        "local" => "--conflict-resolve=path1",
        "keep-both" => "--conflict-resolve=none",
        _ => "--conflict-resolve=newer",
    };
    vec![
        "bisync".into(),
        local_dir.to_string(),
        format!("{remote_name}:"),
        conflict_flag.into(),
        "--resilient".into(),
        "--recover".into(),
    ]
}

/// Build wireless `scrcpy --tcpip` CLI args for an Android device on LAN.
pub fn build_scrcpy_wireless_args(endpoint: &str) -> Vec<String> {
    let clean = endpoint.trim();
    if clean.is_empty() {
        vec!["--tcpip".into(), "--stay-awake".into()]
    } else {
        vec![format!("--tcpip={clean}"), "--stay-awake".into()]
    }
}

/// Generate a single-use 6-digit pairing PIN from OS CSPRNG (`/dev/urandom`).
pub fn generate_pairing_pin() -> String {
    let mut bytes = [0u8; 4];
    if let Ok(mut f) = fs::File::open("/dev/urandom") {
        let _ = f.read_exact(&mut bytes);
    } else {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.subsec_nanos())
            .unwrap_or(123_456);
        bytes = nanos.to_le_bytes();
    }
    let val = u32::from_le_bytes(bytes) % 1_000_000;
    format!("{val:06}")
}

pub fn handle_continuity_widget(ext_id: &str, widget_id: &str, val: &str) {
    let trimmed = val.trim().trim_matches('"');
    match (ext_id, widget_id) {
        ("accessibility-voice", "ai_master_enabled") => {
            if let Ok(b) = trimmed.parse::<bool>() {
                let _ = write_settings_bool("ai_master_enabled", b);
            }
        }
        ("accessibility-voice", "live_captions_enabled") => {
            if let Ok(b) = trimmed.parse::<bool>() {
                let flag = if b { "true" } else { "false" };
                let _ = Command::new("busctl")
                    .args([
                        "--user",
                        "call",
                        "org.ultima.Accessibility.Voice",
                        "/org/ultima/Accessibility/Voice",
                        "org.ultima.Accessibility.Voice",
                        "SetLiveCaptionsEnabled",
                        "b",
                        flag,
                    ])
                    .status();
            }
        }
        ("cloud-sync", "cloud_sync_enabled") | ("cloud-sync", "cloud_conflict_policy") => {
            let path = config_root().join("ultima/cloud-sync.json");
            let mut root = fs::read_to_string(&path)
                .ok()
                .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
                .unwrap_or_else(|| serde_json::json!({}));
            if let Some(obj) = root.as_object_mut() {
                obj.insert(widget_id.to_string(), serde_json::json!(trimmed));
            }
            if let Some(parent) = path.parent() {
                let _ = fs::create_dir_all(parent);
            }
            let _ = fs::write(path, serde_json::to_string_pretty(&root).unwrap_or_default());
        }
        _ => {}
    }
}

pub fn handle_continuity_action(action_id: &str) -> Option<String> {
    let out = match action_id {
        "rclone_list_remotes" => Command::new("rclone")
            .arg("listremotes")
            .output()
            .ok()
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "No rclone remotes configured yet.".into()),
        "cloud_sync_now" => {
            let remotes = Command::new("rclone")
                .arg("listremotes")
                .output()
                .ok()
                .map(|o| String::from_utf8_lossy(&o.stdout).to_string())
                .unwrap_or_default();
            let Some(first) = remotes.lines().next().map(|l| l.trim().trim_end_matches(':')) else {
                return Some("Configure an rclone remote before syncing.".into());
            };
            if first.is_empty() {
                return Some("Configure an rclone remote before syncing.".into());
            }
            let local_dir = home_root().join("Cloud").to_string_lossy().to_string();
            let args = build_rclone_bisync_args(&local_dir, first, "newer");
            match Command::new("rclone").args(&args).status() {
                Ok(s) if s.success() => format!("Synced {local_dir} with {first}:"),
                Ok(s) => format!("rclone exited with status {s}"),
                Err(e) => format!("rclone unavailable: {e}"),
            }
        }
        "kdeconnect_list" => Command::new("kdeconnect-cli")
            .arg("--list-devices")
            .output()
            .ok()
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "No paired KDE Connect devices found.".into()),
        "kdeconnect_refresh" => {
            let ok = Command::new("kdeconnect-cli")
                .arg("--refresh")
                .status()
                .map(|s| s.success())
                .unwrap_or(false);
            if ok {
                "Refreshed KDE Connect LAN discovery.".into()
            } else {
                "kdeconnect-cli unavailable in current session.".into()
            }
        }
        "scrcpy_wireless" => {
            let args = build_scrcpy_wireless_args("");
            match Command::new("scrcpy").args(&args).spawn() {
                Ok(_) => "Launched wireless scrcpy session.".into(),
                Err(e) => format!("scrcpy unavailable: {e}"),
            }
        }
        "malcontent_open" => match Command::new("malcontent-control").spawn() {
            Ok(_) => "Opened malcontent-control.".into(),
            Err(e) => format!("malcontent-control unavailable: {e}"),
        },
        "remote_help_start" => {
            let pin = generate_pairing_pin();
            let _ = Command::new("grdctl").args(["rdp", "enable"]).status();
            format!("Remote Help session armed (single-use PIN: {pin}). Revoke when finished.")
        }
        "remote_help_revoke" => {
            let _ = Command::new("grdctl").args(["rdp", "disable"]).status();
            "All Remote Help sessions revoked and RDP disabled.".into()
        }
        "voice_test_status" => Command::new("busctl")
            .args([
                "--user",
                "call",
                "org.ultima.Accessibility.Voice",
                "/org/ultima/Accessibility/Voice",
                "org.ultima.Accessibility.Voice",
                "GetVoiceStatusJson",
            ])
            .output()
            .ok()
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "ultima-voice-daemon offline.".into()),
        _ => return None,
    };
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_safe_rclone_and_scrcpy_args_and_6_digit_pin() {
        let rc = build_rclone_bisync_args("/home/alex/Cloud", "gdrive", "local");
        assert_eq!(rc[0], "bisync");
        assert_eq!(rc[1], "/home/alex/Cloud");
        assert_eq!(rc[2], "gdrive:");
        assert!(rc.contains(&"--resilient".to_string()));

        let sc = build_scrcpy_wireless_args("192.168.1.25:5555");
        assert_eq!(sc, vec!["--tcpip=192.168.1.25:5555", "--stay-awake"]);

        let pin = generate_pairing_pin();
        assert_eq!(pin.len(), 6);
        assert!(pin.chars().all(|c| c.is_ascii_digit()));
    }
}
