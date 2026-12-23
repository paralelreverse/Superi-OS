//! Real Linux hardware & D-Bus backends for Control Dashboard:
//! - Battery: `/sys/class/power_supply/BAT*`
//! - Backlight: `/sys/class/backlight/*` & `brightnessctl`
//! - Volume: PipeWire `wpctl`
//! - Bluetooth: `bluetoothctl` + `org.ultima.SettingsExtension.TierA`
//! - Media: MPRIS2 `org.mpris.MediaPlayer2.*`
//! - Quick Toggles: `nmcli`, `bluetoothctl`, `org.ultima.Hub`, `org.ultima.PermGuard`, `org.ultima.Freezer`

use crate::widgets::{BluetoothActionPill, BluetoothDeviceCard, MediaPlayerState, QuickToggleId};
use std::fs;
use std::path::Path;
use std::process::Command;

#[derive(Debug, Clone)]
pub struct HardwareSnapshot {
    pub battery_pct: u8,
    pub battery_status: String,
    pub brightness: f32,
    pub volume: f32,
    pub wifi_on: bool,
    pub bt_on: bool,
    pub dnd_on: bool,
    pub frozen_apps: u32,
    pub bluetooth_devices: Vec<BluetoothDeviceCard>,
    pub media: MediaPlayerState,
}

/// Battery status of a PC without a battery.
pub const NO_BATTERY: &str = "AC Power";

/// Read real battery percentage & remaining time from `/sys/class/power_supply/`.
pub fn read_real_battery(root: &Path) -> (u8, String) {
    let Ok(entries) = fs::read_dir(root) else {
        return (100, NO_BATTERY.into());
    };
    for entry in entries.flatten() {
        let p = entry.path();
        let kind = fs::read_to_string(p.join("type")).unwrap_or_default();
        if !kind.trim().eq_ignore_ascii_case("Battery") {
            continue;
        }
        let cap: u8 = fs::read_to_string(p.join("capacity"))
            .ok()
            .and_then(|s| s.trim().parse().ok())
            .unwrap_or(100);
        let status = fs::read_to_string(p.join("status"))
            .unwrap_or_else(|_| "Unknown".into())
            .trim()
            .to_string();
        if status.eq_ignore_ascii_case("Discharging") {
            let energy = fs::read_to_string(p.join("energy_now"))
                .or_else(|_| fs::read_to_string(p.join("charge_now")))
                .ok()
                .and_then(|s| s.trim().parse::<f64>().ok())
                .unwrap_or(0.0);
            let power = fs::read_to_string(p.join("power_now"))
                .or_else(|_| fs::read_to_string(p.join("current_now")))
                .ok()
                .and_then(|s| s.trim().parse::<f64>().ok())
                .unwrap_or(0.0);
            if energy > 0.0 && power > 0.0 {
                let hours = energy / power;
                let h = hours.floor() as u32;
                let m = ((hours - hours.floor()) * 60.0).round() as u32;
                return (cap, format!("{h}h {m:02}m remaining"));
            }
            return (cap, "Discharging".into());
        }
        return (cap, status);
    }
    (100, NO_BATTERY.into())
}

pub fn read_backlight_pct(root: &Path) -> f32 {
    let Ok(entries) = fs::read_dir(root) else {
        return 70.0;
    };
    for entry in entries.flatten() {
        let p = entry.path();
        let cur: f32 = fs::read_to_string(p.join("brightness"))
            .ok()
            .and_then(|s| s.trim().parse().ok())
            .unwrap_or(0.0);
        let max: f32 = fs::read_to_string(p.join("max_brightness"))
            .ok()
            .and_then(|s| s.trim().parse().ok())
            .unwrap_or(0.0);
        if max > 0.0 {
            return ((cur / max) * 100.0).clamp(1.0, 100.0);
        }
    }
    70.0
}

pub fn set_backlight_pct(pct: f32) {
    let clamped = pct.round().clamp(1.0, 100.0) as u32;
    let _ = Command::new("brightnessctl")
        .args(["set", &format!("{clamped}%")])
        .status();
}

pub fn parse_wpctl_volume(output: &str) -> f32 {
    // e.g. "Volume: 0.65" or "Volume: 0.65 [MUTED]"
    for tok in output.split_whitespace() {
        if let Ok(v) = tok.parse::<f32>() {
            return (v * 100.0).clamp(0.0, 100.0);
        }
    }
    50.0
}

pub fn read_volume_pct() -> f32 {
    Command::new("wpctl")
        .args(["get-volume", "@DEFAULT_AUDIO_SINK@"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| parse_wpctl_volume(&String::from_utf8_lossy(&o.stdout)))
        .unwrap_or(50.0)
}

pub fn set_volume_pct(pct: f32) {
    let clamped = pct.round().clamp(0.0, 100.0) as u32;
    let _ = Command::new("wpctl")
        .args(["set-volume", "@DEFAULT_AUDIO_SINK@", &format!("{clamped}%")])
        .status();
}

pub fn parse_bluetoothctl_devices(output: &str) -> Vec<BluetoothDeviceCard> {
    let mut devices = Vec::new();
    for line in output.lines() {
        let Some(rest) = line.trim().strip_prefix("Device ") else {
            continue;
        };
        let mut parts = rest.splitn(2, ' ');
        let Some(addr) = parts.next() else { continue };
        let name = parts.next().unwrap_or("Bluetooth Device").trim().to_string();
        let lower = name.to_lowercase();
        let (icon_name, actions) = if lower.contains("buds") || lower.contains("pod") || lower.contains("wh-") || lower.contains("head") {
            (
                "audio-headphones-symbolic".to_string(),
                vec![
                    BluetoothActionPill { id: "anc".into(), label: "ANC".into(), active: true },
                    BluetoothActionPill { id: "ambient".into(), label: "Ambient".into(), active: false },
                    BluetoothActionPill { id: "audio".into(), label: "Audio".into(), active: false },
                ],
            )
        } else {
            (
                "bluetooth-active-symbolic".to_string(),
                vec![
                    BluetoothActionPill { id: "disconnect".into(), label: "Disconnect".into(), active: true },
                    BluetoothActionPill { id: "battery".into(), label: "Battery".into(), active: false },
                ],
            )
        };
        devices.push(BluetoothDeviceCard {
            address: addr.to_string(),
            name,
            icon_name,
            connected: true,
            battery_pct: None,
            actions,
        });
    }
    devices
}

pub fn probe_bluetooth_devices() -> Vec<BluetoothDeviceCard> {
    Command::new("bluetoothctl")
        .args(["devices", "Connected"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| parse_bluetoothctl_devices(&String::from_utf8_lossy(&o.stdout)))
        .unwrap_or_default()
}

pub fn run_bluetooth_action(address: &str, action_id: &str) {
    match action_id {
        "disconnect" => {
            let _ = Command::new("bluetoothctl").args(["disconnect", address]).spawn();
        }
        "connect" => {
            let _ = Command::new("bluetoothctl").args(["connect", address]).spawn();
        }
        "anc" | "ambient" | "transparency" => {
            let _ = Command::new("busctl")
                .args([
                    "--user",
                    "call",
                    "org.ultima.SettingsExtension.TierA",
                    "/org/ultima/SettingsExtension/BluetoothAudio",
                    "org.ultima.SettingsExtension",
                    "SetWidgetValue",
                    "ss",
                    "anc_mode",
                    &format!("\"{action_id}\""),
                ])
                .spawn();
        }
        _ => {}
    }
}

pub fn probe_mpris_media() -> MediaPlayerState {
    let title = Command::new("playerctl")
        .args(["metadata", "--format", "{{title}}"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .filter(|s| !s.is_empty());

    let Some(title) = title else {
        return MediaPlayerState::default();
    };
    let artist = Command::new("playerctl")
        .args(["metadata", "--format", "{{artist}}"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_default();
    let playing = Command::new("playerctl")
        .arg("status")
        .output()
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim() == "Playing")
        .unwrap_or(false);

    MediaPlayerState {
        title,
        artist,
        playing,
        progress_ratio: 0.0,
    }
}

pub fn control_mpris(cmd: &str) {
    let _ = Command::new("playerctl").arg(cmd).spawn();
}

pub fn execute_quick_toggle(id: QuickToggleId, active: bool) {
    match id {
        QuickToggleId::Wifi => {
            let _ = Command::new("nmcli")
                .args(["radio", "wifi", if active { "on" } else { "off" }])
                .spawn();
        }
        QuickToggleId::Bluetooth => {
            let _ = Command::new("bluetoothctl")
                .args(["power", if active { "on" } else { "off" }])
                .spawn();
        }
        QuickToggleId::Cellular => {
            let _ = Command::new("nmcli")
                .args(["radio", "wwan", if active { "on" } else { "off" }])
                .spawn();
        }
        QuickToggleId::Hotspot => {
            if active {
                let _ = Command::new("nmcli").args(["device", "wifi", "hotspot"]).spawn();
            } else {
                let _ = Command::new("nmcli").args(["connection", "down", "Hotspot"]).spawn();
            }
        }
        QuickToggleId::ScreenLock => {
            let _ = Command::new("loginctl").arg("lock-session").spawn();
        }
        QuickToggleId::Flashlight => {
            set_backlight_pct(if active { 100.0 } else { 65.0 });
        }
        QuickToggleId::ScreenRecording => {
            let _ = Command::new("cosmic-screenshot").spawn();
        }
        QuickToggleId::AudioOutput | QuickToggleId::ScreenMirroring | QuickToggleId::SmartHome => {
            let _ = Command::new("ultima-settings-app").spawn();
        }
        _ => {}
    }
}

pub fn probe_wifi_enabled() -> bool {
    Command::new("nmcli")
        .args(["radio", "wifi"])
        .output()
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim() == "enabled")
        .unwrap_or(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_wpctl_volume_and_bluetoothctl_devices() {
        assert!((parse_wpctl_volume("Volume: 0.64") - 64.0).abs() < 0.01);
        assert!((parse_wpctl_volume("Volume: 0.35 [MUTED]") - 35.0).abs() < 0.01);

        let bt = parse_bluetoothctl_devices("Device AA:BB:CC:DD:EE:FF Galaxy Buds2 Pro\nDevice 11:22:33:44:55:66 Keychron Q1\n");
        assert_eq!(bt.len(), 2);
        assert_eq!(bt[0].name, "Galaxy Buds2 Pro");
        assert_eq!(bt[0].actions[0].id, "anc");
        assert_eq!(bt[1].name, "Keychron Q1");
    }
}
