//! Unified permission model governing BOTH Flatpak apps and Bottles/Wine Windows apps.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AppRuntimeKind {
    Flatpak,
    BottlesWine,
    UmuGame,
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
}

impl AppPermissionPolicy {
    /// Default-deny hardened posture applied automatically on app install.
    pub fn default_hardened(app_id: impl Into<String>, runtime: AppRuntimeKind) -> Self {
        let app_id = app_id.into();
        let storage_preset = match runtime {
            AppRuntimeKind::UmuGame => StoragePreset::CustomFolder("~/Games".into()),
            AppRuntimeKind::Flatpak | AppRuntimeKind::BottlesWine => StoragePreset::NoFiles,
        };
        Self {
            app_id,
            runtime,
            network_enabled: true,
            storage_preset,
            persist_compat_reset: false,
            mic_policy: MicCamState::FocusedOnly,
            camera_policy: MicCamState::Deny,
            background_access: false,
            cgroup_scope_hint: None,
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

        let bottle = AppPermissionPolicy::default_hardened("bottle:cad-tool", AppRuntimeKind::BottlesWine);
        assert_eq!(bottle.storage_preset, StoragePreset::NoFiles);

        let game = AppPermissionPolicy::default_hardened("umu:cyberpunk", AppRuntimeKind::UmuGame);
        assert_eq!(game.storage_preset, StoragePreset::CustomFolder("~/Games".into()));
    }
}
