//! Unified permission model governing BOTH Flatpak apps and Bottles/Wine Windows apps.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AppRuntimeKind {
    Flatpak,
    BottlesWine,
    UmuGame,
    /// A phone app in its own box (`ultima-androidbox`).
    Android,
}

impl AppRuntimeKind {
    /// The kind of an app, by its ID in Settings.
    pub fn of(app_id: &str) -> Self {
        match app_id.split_once(':') {
            Some(("bottle", _)) => Self::BottlesWine,
            Some(("umu", _)) => Self::UmuGame,
            Some(("android", _)) => Self::Android,
            _ => Self::Flatpak,
        }
    }
}

/// Android-style Storage Scopes presets (Default = zero access to `~/`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum StoragePreset {
    /// Zero access to `~/`; private sandbox + one-off xdg-desktop-portal FileChooser grants only.
    NoFiles,
    /// `xdg-music:ro`
    MusicRo,
    /// `xdg-music:rw`
    MusicRw,
    /// `xdg-pictures:ro` + `xdg-videos:ro`
    MediaRo,
    /// Scoped user-selected directory (e.g. `~/Games` or `~/Projects`).
    CustomFolder(String),
    /// Full `$HOME` access (displays warning badge in Unified Settings & Store).
    FullHome,
}

/// 3-state Microphone & Camera hardware capture policy enforced by `ultima-perm-guard`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MicCamState {
    Deny,
    WhileOpen,
    FocusedOnly,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppPermissionPolicy {
    pub app_id: String,
    pub runtime: AppRuntimeKind,
    pub network_enabled: bool,
    pub storage_preset: StoragePreset,
    /// 1-click Compatibility Reset (`--persist=.`) so broken apps never lose state to ephemeral tmpfs.
    pub persist_compat_reset: bool,
    pub mic_policy: MicCamState,
    pub camera_policy: MicCamState,
    /// Explicit Background Access switch; when false, eligible for 0% CPU `cgroup v2` freezing.
    pub background_access: bool,
    /// Systemd scope name for live `nftables` cgroupv2 network kill switch & freezing.
    pub cgroup_scope_hint: Option<String>,
    /// Allow access to `/dev/input`, `/dev/hidraw*`, and `/dev/bus/usb` (controllers, dongles, USB tokens).
    #[serde(default)]
    pub usb_devices_enabled: bool,
    /// Hard offline lock for unknown/untrusted Windows installers: applies `--unshare-net` at launch
    /// rather than relying solely on runtime `nftables` blocking.
    #[serde(default)]
    pub network_never: bool,
    /// When true, prefer Wine's native Wayland driver and withhold the X11 socket to prevent
    /// cross-window snooping / global keylogging.
    #[serde(default)]
    pub prefer_wayland_driver: bool,
    /// Human-readable application name (used by Windows app launcher `.desktop` files and Settings).
    #[serde(default)]
    pub display_name: Option<String>,
    /// Bottles bottle name for `BottlesWine` apps.
    #[serde(default)]
    pub bottle_name: Option<String>,
    /// Executable program name or path inside the Bottle prefix.
    #[serde(default)]
    pub executable: Option<String>,
}

impl AppPermissionPolicy {
    /// Default-deny hardened posture applied automatically on app install.
    pub fn default_hardened(app_id: impl Into<String>, runtime: AppRuntimeKind) -> Self {
        let app_id = app_id.into();
        let storage_preset = match runtime {
            AppRuntimeKind::UmuGame => StoragePreset::CustomFolder("~/Games".into()),
            AppRuntimeKind::Flatpak | AppRuntimeKind::BottlesWine | AppRuntimeKind::Android => StoragePreset::NoFiles,
        };
        let background_access = app_id == "io.github.homebound.Homebound";
        Self {
            app_id,
            runtime,
            network_enabled: true,
            storage_preset,
            persist_compat_reset: false,
            mic_policy: MicCamState::FocusedOnly,
            camera_policy: MicCamState::Deny,
            // Proto-link has to notice the phone while nobody looks at it.
            background_access,
            cgroup_scope_hint: None,
            usb_devices_enabled: false,
            network_never: false,
            prefer_wayland_driver: false,
            display_name: None,
            bottle_name: None,
            executable: None,
        }
    }

    /// Strict offline-first posture for unknown Windows `.exe`/`.msi` installers (W5).
    pub fn default_unknown_windows_installer(app_id: impl Into<String>) -> Self {
        Self {
            app_id: app_id.into(),
            runtime: AppRuntimeKind::BottlesWine,
            network_enabled: false,
            storage_preset: StoragePreset::NoFiles,
            persist_compat_reset: false,
            mic_policy: MicCamState::Deny,
            camera_policy: MicCamState::Deny,
            background_access: false,
            cgroup_scope_hint: None,
            usb_devices_enabled: false,
            network_never: true,
            prefer_wayland_driver: true,
            display_name: None,
            bottle_name: None,
            executable: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_posture_is_strict_no_files_for_flatpak_and_bottles_and_games_only_for_umu() {
        let fp = AppPermissionPolicy::default_hardened("org.example.App", AppRuntimeKind::Flatpak);
        assert_eq!(fp.storage_preset, StoragePreset::NoFiles);
        assert_eq!(fp.mic_policy, MicCamState::FocusedOnly);
        assert_eq!(fp.camera_policy, MicCamState::Deny);
        assert!(!fp.background_access);
        assert!(!fp.usb_devices_enabled);
        assert!(!fp.network_never);

        let bottle = AppPermissionPolicy::default_hardened("bottle:cad-tool", AppRuntimeKind::BottlesWine);
        assert_eq!(bottle.storage_preset, StoragePreset::NoFiles);

        let game = AppPermissionPolicy::default_hardened("umu:cyberpunk", AppRuntimeKind::UmuGame);
        assert_eq!(game.storage_preset, StoragePreset::CustomFolder("~/Games".into()));
    }

    #[test]
    fn unknown_windows_installer_starts_offline_and_fully_denied() {
        let pol = AppPermissionPolicy::default_unknown_windows_installer("bottle:setup-xyz");
        assert_eq!(pol.runtime, AppRuntimeKind::BottlesWine);
        assert!(!pol.network_enabled);
        assert!(pol.network_never);
        assert_eq!(pol.storage_preset, StoragePreset::NoFiles);
        assert_eq!(pol.mic_policy, MicCamState::Deny);
        assert_eq!(pol.camera_policy, MicCamState::Deny);
        assert!(!pol.usb_devices_enabled);
        assert!(!pol.background_access);
        assert!(pol.prefer_wayland_driver);
    }

    #[test]
    fn deserializes_legacy_policy_json_without_phase3_fields() {
        let legacy = r#"{
            "app_id": "org.mozilla.firefox",
            "runtime": "Flatpak",
            "network_enabled": true,
            "storage_preset": "NoFiles",
            "persist_compat_reset": false,
            "mic_policy": "FocusedOnly",
            "camera_policy": "Deny",
            "background_access": false,
            "cgroup_scope_hint": null
        }"#;
        let pol: AppPermissionPolicy = serde_json::from_str(legacy).unwrap();
        assert_eq!(pol.app_id, "org.mozilla.firefox");
        assert!(!pol.usb_devices_enabled);
        assert!(!pol.network_never);
        assert!(!pol.prefer_wayland_driver);
        assert_eq!(pol.display_name, None);
        assert_eq!(pol.bottle_name, None);
        assert_eq!(pol.executable, None);

        let roundtrip = serde_json::to_string(&pol).unwrap();
        let decoded: AppPermissionPolicy = serde_json::from_str(&roundtrip).unwrap();
        assert_eq!(decoded, pol);
    }
}
