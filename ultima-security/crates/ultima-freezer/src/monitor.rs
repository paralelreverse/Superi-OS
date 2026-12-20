//! Linux sysfs battery/power reader (`/sys/class/power_supply/`), `app.slice` cgroup v2
//! scope discovery, and PipeWire active audio stream exemption detector.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BatteryPowerReading {
    pub on_battery: bool,
    pub total_watts: f32,
}

/// Convert sysfs `power_now` (microwatts) to watts.
pub fn microwatts_to_watts(uw: u64) -> f32 {
    (uw as f64 / 1_000_000.0) as f32
}

/// Read AC/battery state and instantaneous power draw from `/sys/class/power_supply/`.
pub fn read_battery_power_state(power_supply_root: &Path) -> BatteryPowerReading {
    let mut on_battery = false;
    let mut total_watts = 0.0f32;

    let Ok(entries) = fs::read_dir(power_supply_root) else {
        return BatteryPowerReading {
            on_battery: false,
            total_watts: 0.0,
        };
    };

    for entry in entries.flatten() {
        let p = entry.path();
        let kind = fs::read_to_string(p.join("type")).unwrap_or_default();
        if kind.trim().eq_ignore_ascii_case("Battery") {
            let status = fs::read_to_string(p.join("status")).unwrap_or_default();
            if status.trim().eq_ignore_ascii_case("Discharging") {
                on_battery = true;
            }
            if let Ok(raw_uw) = fs::read_to_string(p.join("power_now")) {
                if let Ok(uw) = raw_uw.trim().parse::<u64>() {
                    total_watts += microwatts_to_watts(uw);
                }
            }
        }
    }

    BatteryPowerReading {
        on_battery,
        total_watts,
    }
}

/// Extract canonical `app_id` from a systemd scope name such as
/// `app-flatpak-org.mozilla.firefox-1234.scope`, `app-ultima-bottle-cad.scope`, or
/// `app-ultima-umu-cyberpunk.scope`.
pub fn extract_app_id_from_scope(scope_name: &str) -> Option<String> {
    let stripped = scope_name.strip_suffix(".scope")?;
    if let Some(rest) = stripped.strip_prefix("app-flatpak-") {
        let mut parts: Vec<&str> = rest.split('-').collect();
        if parts.len() > 1 && parts.last().map_or(false, |s| s.chars().all(|c| c.is_ascii_digit())) {
            parts.pop();
        }
        return Some(parts.join("-"));
    }
    if let Some(rest) = stripped.strip_prefix("app-ultima-bottle-") {
        return Some(format!("bottle:{rest}"));
    }
    if let Some(rest) = stripped.strip_prefix("app-ultima-umu-") {
        return Some(format!("umu:{rest}"));
    }
    None
}

/// Scan `/sys/fs/cgroup/user.slice/user-<uid>.slice/user@<uid>.service/app.slice/`
/// for trackable Flatpak and Bottles app cgroup directories.
pub fn scan_app_slice_cgroups(uid: u32) -> Vec<(String, PathBuf)> {
    let dir = PathBuf::from(format!(
        "/sys/fs/cgroup/user.slice/user-{uid}.slice/user@{uid}.service/app.slice"
    ));
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut found = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if let Some(name) = entry.file_name().to_str() {
                if let Some(app_id) = extract_app_id_from_scope(name) {
                    found.push((app_id, path));
                }
            }
        }
    }
    found
}

/// Best-effort probe of PipeWire/Pulse sink-inputs so apps playing audio are never frozen.
pub fn detect_active_audio_apps() -> HashSet<String> {
    let mut active = HashSet::new();
    let Ok(out) = Command::new("pactl").args(["list", "sink-inputs"]).output() else {
        return active;
    };
    if !out.status.success() {
        return active;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    for line in text.lines() {
        let trimmed = line.trim();
        if let Some(val) = trimmed.strip_prefix("application.process.binary = ") {
            active.insert(val.trim_matches('"').to_string());
        } else if let Some(val) = trimmed.strip_prefix("application.id = ") {
            active.insert(val.trim_matches('"').to_string());
        }
    }
    active
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_microwatts_and_extracts_flatpak_and_bottle_scope_ids() {
        assert!((microwatts_to_watts(1_250_000) - 1.25).abs() < 0.001);
        assert_eq!(
            extract_app_id_from_scope("app-flatpak-org.mozilla.firefox-4821.scope").as_deref(),
            Some("org.mozilla.firefox")
        );
        assert_eq!(
            extract_app_id_from_scope("app-ultima-bottle-cad-tool.scope").as_deref(),
            Some("bottle:cad-tool")
        );
        assert_eq!(
            extract_app_id_from_scope("app-ultima-umu-cyberpunk-2077.scope").as_deref(),
            Some("umu:cyberpunk-2077")
        );
    }
}
