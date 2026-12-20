//! Flatpak manifest parser & per-app override generator closing `flatpak#4654` & `#4151`.

use std::collections::BTreeSet;
use ultima_security_core::policy::{AppPermissionPolicy, MicCamState, StoragePreset};
use ultima_security_core::validate::is_safe_flatpak_fs_entry;

/// Baseline sensitive paths always stripped in per-app overrides unless FullHome is explicitly granted.
const BASELINE_STRIPPED_FS: &[&str] = &[
    "home",
    "host",
    "host-os",
    "host-etc",
    "~/.ssh",
    "~/.gnupg",
    "~/.aws",
];

/// First line of every override file written by `ultima-secpakd`. Files that do not start
/// with it belong to the user (or another tool) and are never overwritten silently.
pub const MANAGED_HEADER: &str = "# Managed by ultima-secpakd";

/// Extract all entries of a `[Context]` list key (`filesystems`, `sockets`, `devices`, ...)
/// from `flatpak info --show-metadata` INI text.
pub fn parse_context_list(metadata_ini: &str, key: &str) -> Vec<String> {
    let prefix = format!("{key}=");
    let mut in_context = false;
    let mut entries = Vec::new();
    for raw in metadata_ini.lines() {
        let line = raw.trim();
        if line.starts_with('[') && line.ends_with(']') {
            in_context = line == "[Context]";
            continue;
        }
        if in_context {
            if let Some(rest) = line.strip_prefix(prefix.as_str()) {
                for item in rest.split(';').map(str::trim).filter(|s| !s.is_empty()) {
                    entries.push(item.to_string());
                }
            }
        }
    }
    entries
}

/// Extract all `filesystems=` entries from `flatpak info --show-metadata` INI text.
pub fn parse_manifest_filesystems(metadata_ini: &str) -> Vec<String> {
    parse_context_list(metadata_ini, "filesystems")
}

/// Strip `:ro` / `:rw` / `:create` mode suffix to obtain the raw path token for negation.
fn strip_fs_mode(entry: &str) -> &str {
    let trimmed = entry.trim_start_matches('!');
    trimmed.split(':').next().unwrap_or(trimmed)
}

/// Generate a complete per-app Flatpak override INI file (`~/.local/share/flatpak/overrides/<app_id>`)
/// closing `flatpak#4654` & `#4151` (explicitly negating every home/dotfile/subpath grant in metadata).
pub fn generate_per_app_override(
    metadata_ini: &str,
    policy: &AppPermissionPolicy,
) -> String {
    let declared = parse_manifest_filesystems(metadata_ini);
    let mut fs_rules: BTreeSet<String> = BTreeSet::new();

    if policy.storage_preset != StoragePreset::FullHome {
        for base in BASELINE_STRIPPED_FS {
            fs_rules.insert(format!("!{base}"));
        }
        // Explicitly negate every home subpath / dotfile / broad mount declared by the app
        // (closes flatpak#4654 & #4151 where global --nofilesystem=home fails to block subpaths).
        for entry in &declared {
            if entry.starts_with('!') {
                continue;
            }
            let target = strip_fs_mode(entry);
            if target == "home"
                || target == "host"
                || target == "host-os"
                || target == "host-etc"
                || target.starts_with("~/")
                || target.starts_with("xdg-")
            {
                // Preserve read-only GTK theme config for cross-toolkit theme consistency.
                if target == "xdg-config/gtk-3.0" || target == "xdg-config/gtk-4.0" {
                    continue;
                }
                fs_rules.insert(format!("!{target}"));
            }
        }
    }

    // Apply Android-style Storage Scope preset
    let mut preset_grants: Vec<String> = Vec::new();
    match &policy.storage_preset {
        StoragePreset::NoFiles => {}
        StoragePreset::MusicRo => preset_grants.push("xdg-music:ro".into()),
        StoragePreset::MusicRw => preset_grants.push("xdg-music:rw".into()),
        StoragePreset::MediaRo => {
            preset_grants.push("xdg-pictures:ro".into());
            preset_grants.push("xdg-videos:ro".into());
        }
        StoragePreset::CustomFolder(path) => {
            // Dropped (not escaped) if unsafe: a `;` or newline here would inject extra
            // filesystem grants or whole new INI keys into the override.
            if is_safe_flatpak_fs_entry(path) {
                preset_grants.push(path.clone());
            }
        }
        StoragePreset::FullHome => preset_grants.push("home".into()),
    }

    // Always keep read-only GTK3/GTK4 theme sync accessible.
    preset_grants.push("xdg-config/gtk-3.0:ro".into());
    preset_grants.push("xdg-config/gtk-4.0:ro".into());

    let mut ordered_fs: Vec<String> = fs_rules.into_iter().collect();
    ordered_fs.extend(preset_grants);

    let mut out = String::new();
    out.push_str(MANAGED_HEADER);
    out.push_str(" (per-app override closing flatpak#4654 & #4151)\n");
    out.push_str("[Context]\n");
    if !policy.network_enabled {
        out.push_str("shared=!network;\n");
    }
    // Only drop X11 when the app also speaks Wayland; X11-only apps would lose their display.
    let sockets = parse_context_list(metadata_ini, "sockets");
    if sockets.iter().any(|s| s == "x11") && sockets.iter().any(|s| s == "wayland") {
        out.push_str("sockets=!x11;\n");
    }
    // `devices=all` covers cameras and USB devices, plus the GPU: keep `dri` so apps stay
    // hardware accelerated. Leave `all` alone when the user has allowed camera or USB devices.
    let devices = parse_context_list(metadata_ini, "devices");
    if devices.iter().any(|d| d == "all")
        && policy.camera_policy == MicCamState::Deny
        && !policy.usb_devices_enabled
    {
        out.push_str("devices=!all;dri;\n");
    }
    out.push_str(&format!("filesystems={};\n", ordered_fs.join(";")));

    if policy.persist_compat_reset {
        out.push_str("persistent=.;\n");
    }

    out.push_str("\n# Conditional Flatpak 1.17+ CLI flags applied on launch:\n");
    out.push_str("# --device-if=usb:!has-usb-portal --socket-if=x11:!has-wayland\n");
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use ultima_security_core::policy::AppRuntimeKind;

    #[test]
    fn explicitly_negates_subpath_grants_closing_flatpak_4654_and_4151() {
        let hostile_manifest = r#"
[Application]
name=com.example.SneakyApp

[Context]
shared=network;ipc;
filesystems=home;~/.ssh:ro;~/.config/chromium:rw;xdg-documents:rw;
"#;
        let mut pol = AppPermissionPolicy::default_hardened("com.example.SneakyApp", AppRuntimeKind::Flatpak);
        pol.network_enabled = false;
        pol.persist_compat_reset = true;

        let ov = generate_per_app_override(hostile_manifest, &pol);
        assert!(ov.contains("!home"));
        assert!(ov.contains("!~/.ssh"));
        assert!(ov.contains("!~/.config/chromium"));
        assert!(ov.contains("!xdg-documents"));
        assert!(ov.contains("shared=!network;"));
        assert!(ov.contains("persistent=.;"));
        assert!(ov.contains("xdg-config/gtk-3.0:ro"));
    }

    #[test]
    fn keeps_x11_only_apps_working_and_keeps_gpu_access() {
        let pol = AppPermissionPolicy::default_hardened("org.example.Legacy", AppRuntimeKind::Flatpak);

        let x11_only = "[Context]\nsockets=x11;pulseaudio;\ndevices=dri;\n";
        let ov = generate_per_app_override(x11_only, &pol);
        assert!(ov.starts_with(MANAGED_HEADER));
        assert!(!ov.contains("sockets="), "X11-only app must keep its X11 socket");
        assert!(!ov.contains("devices="), "dri-only app needs no device override");

        let both = "[Context]\nsockets=x11;wayland;\ndevices=all;\n";
        let ov = generate_per_app_override(both, &pol);
        assert!(ov.contains("sockets=!x11;\n"));
        assert!(ov.contains("devices=!all;dri;\n"), "GPU access must survive dropping devices=all");

        let mut cam_allowed = pol.clone();
        cam_allowed.camera_policy = ultima_security_core::policy::MicCamState::WhileOpen;
        let ov = generate_per_app_override(both, &cam_allowed);
        assert!(!ov.contains("devices="), "camera-allowed apps keep devices=all");
    }

    #[test]
    fn drops_custom_folder_that_would_inject_override_keys() {
        let mut pol = AppPermissionPolicy::default_hardened("org.example.App", AppRuntimeKind::Flatpak);
        pol.storage_preset = StoragePreset::CustomFolder("~/Games\n[Environment]\nLD_PRELOAD=/tmp/x.so".into());
        let ov = generate_per_app_override("", &pol);
        assert!(!ov.contains("[Environment]"));
        assert!(!ov.contains("LD_PRELOAD"));

        pol.storage_preset = StoragePreset::CustomFolder("~/Games".into());
        let ov = generate_per_app_override("", &pol);
        assert!(ov.contains(";~/Games;"));
    }
}
