//! Data models for Control Dashboard Bluetooth device cards, MPRIS2 media player,
//! sliders, and the 3x5 bottom-anchored quick-toggle grid.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BluetoothActionPill {
    pub id: String,
    pub label: String,
    pub active: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BluetoothDeviceCard {
    pub address: String,
    pub name: String,
    pub icon_name: String,
    pub connected: bool,
    pub battery_pct: Option<u8>,
    pub actions: Vec<BluetoothActionPill>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MediaPlayerState {
    pub title: String,
    pub artist: String,
    pub playing: bool,
    pub progress_ratio: f32,
}

impl Default for MediaPlayerState {
    fn default() -> Self {
        Self {
            title: "No media playing".into(),
            artist: "MPRIS2 idle".into(),
            playing: false,
            progress_ratio: 0.0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum QuickToggleId {
    Wifi,
    Bluetooth,
    Cellular,
    ScreenMirroring,
    AudioOutput,
    DoNotDisturb,
    ScreenLock,
    Flashlight,
    Nfc,
    ScreenRecording,
    SmartHome,
    Hotspot,
    CameraGuard,
    Location,
    AiFreezer,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuickToggleTile {
    pub id: QuickToggleId,
    pub label: String,
    pub subtitle: Option<String>,
    pub icon_name: String,
    pub active: bool,
}

/// Canonical 3x5 quick-toggle grid matching Screenshot 3 (15 tiles).
pub fn default_quick_toggles(frozen_apps: u32) -> Vec<QuickToggleTile> {
    vec![
        QuickToggleTile { id: QuickToggleId::Wifi, label: "Wi-Fi".into(), subtitle: None, icon_name: "network-wireless-symbolic".into(), active: true },
        QuickToggleTile { id: QuickToggleId::Bluetooth, label: "Bluetooth".into(), subtitle: None, icon_name: "bluetooth-active-symbolic".into(), active: true },
        QuickToggleTile { id: QuickToggleId::Cellular, label: "Cellular".into(), subtitle: None, icon_name: "network-cellular-symbolic".into(), active: false },
        QuickToggleTile { id: QuickToggleId::ScreenMirroring, label: "Screen Mirroring".into(), subtitle: None, icon_name: "video-display-symbolic".into(), active: false },
        QuickToggleTile { id: QuickToggleId::AudioOutput, label: "Audio Output".into(), subtitle: None, icon_name: "audio-speakers-symbolic".into(), active: false },
        QuickToggleTile { id: QuickToggleId::DoNotDisturb, label: "Do Not Disturb".into(), subtitle: None, icon_name: "notifications-disabled-symbolic".into(), active: false },
        QuickToggleTile { id: QuickToggleId::ScreenLock, label: "Screen Lock".into(), subtitle: None, icon_name: "system-lock-screen-symbolic".into(), active: false },
        QuickToggleTile { id: QuickToggleId::Flashlight, label: "Flashlight".into(), subtitle: None, icon_name: "display-brightness-symbolic".into(), active: false },
        QuickToggleTile { id: QuickToggleId::Nfc, label: "NFC".into(), subtitle: None, icon_name: "network-wireless-signal-excellent-symbolic".into(), active: false },
        QuickToggleTile { id: QuickToggleId::ScreenRecording, label: "Screen Recording".into(), subtitle: None, icon_name: "media-record-symbolic".into(), active: false },
        QuickToggleTile { id: QuickToggleId::SmartHome, label: "Smart Home".into(), subtitle: None, icon_name: "go-home-symbolic".into(), active: false },
        QuickToggleTile { id: QuickToggleId::Hotspot, label: "Hotspot".into(), subtitle: None, icon_name: "network-wireless-hotspot-symbolic".into(), active: false },
        QuickToggleTile { id: QuickToggleId::CameraGuard, label: "Camera Guard".into(), subtitle: None, icon_name: "camera-web-symbolic".into(), active: false },
        QuickToggleTile { id: QuickToggleId::Location, label: "Location".into(), subtitle: None, icon_name: "find-location-symbolic".into(), active: false },
        QuickToggleTile {
            id: QuickToggleId::AiFreezer,
            label: "AI Freezer".into(),
            subtitle: Some(format!("{frozen_apps} apps frozen")),
            icon_name: "weather-snow-symbolic".into(),
            active: true,
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quick_toggle_grid_has_exact_3x5_layout() {
        let tiles = default_quick_toggles(3);
        assert_eq!(tiles.len(), 15);
        assert_eq!(tiles[0].label, "Wi-Fi");
        assert_eq!(tiles[14].label, "AI Freezer");
        assert_eq!(tiles[14].subtitle.as_deref(), Some("3 apps frozen"));
    }
}
