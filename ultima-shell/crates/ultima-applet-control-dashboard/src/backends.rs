//! Reads and changes what the corner panel shows: screen brightness, volume, music, battery.
//! Devices and networks come from `ultima-devices`. Everything is asynchronous and has a time limit.

use std::fs;
use std::path::Path;
use std::time::Duration;
use ultima_devices::run::{output, start};

const LIMIT: Duration = Duration::from_millis(1500);

/// This PC's battery in percent, whether it is charging, and the time left in words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Battery {
    pub percent: u8,
    pub charging: bool,
    pub text: String,
}

/// `None` on a PC without a battery. Batteries of mice and headsets are not this PC's.
pub fn read_battery(root: &Path) -> Option<Battery> {
    let read = |p: &Path, f: &str| fs::read_to_string(p.join(f)).map(|s| s.trim().to_string()).unwrap_or_default();
    for entry in fs::read_dir(root).ok()?.flatten() {
        let p = entry.path();
        if !read(&p, "type").eq_ignore_ascii_case("battery") || read(&p, "scope").eq_ignore_ascii_case("device") {
            continue;
        }
        let percent = read(&p, "capacity").parse().unwrap_or(100);
        let status = read(&p, "status");
        let number = |a: &str, b: &str| -> f64 {
            read(&p, a).parse().or_else(|_| read(&p, b).parse()).unwrap_or(0.0)
        };
        let (energy, power) = (number("energy_now", "charge_now"), number("power_now", "current_now"));
        let text = if status == "Discharging" && energy > 0.0 && power > 0.0 {
            let minutes = (energy / power * 60.0).round() as u32;
            format!("{}h {:02}m left", minutes / 60, minutes % 60)
        } else {
            match status.as_str() {
                "Discharging" => "On battery".into(),
                "Not charging" => "Plugged in".into(),
                "" => String::new(),
                other => other.to_string(),
            }
        };
        return Some(Battery { percent, charging: status == "Charging" || status == "Full", text });
    }
    None
}

/// `None` when the screen's brightness can't be changed (most desktop PCs).
pub fn read_backlight(root: &Path) -> Option<f32> {
    fs::read_dir(root).ok()?.flatten().find_map(|entry| {
        let read = |f: &str| fs::read_to_string(entry.path().join(f)).ok()?.trim().parse::<f32>().ok();
        let max = read("max_brightness").filter(|m| *m > 0.0)?;
        Some((read("brightness")? / max * 100.0).clamp(1.0, 100.0))
    })
}

pub fn set_backlight(percent: f32) {
    start("brightnessctl", &["--quiet", "set", &format!("{}%", percent.round().clamp(1.0, 100.0))]);
}

/// "Volume: 0.35 [MUTED]" -> (35.0, true)
pub fn parse_volume(text: &str) -> Option<(f32, bool)> {
    let level: f32 = text.split_whitespace().find_map(|t| t.parse().ok())?;
    Some(((level * 100.0).clamp(0.0, 100.0), text.contains("MUTED")))
}

pub async fn read_volume() -> Option<(f32, bool)> {
    parse_volume(&output("wpctl", &["get-volume", "@DEFAULT_AUDIO_SINK@"], LIMIT).await?)
}

pub fn set_volume(percent: f32) {
    start("wpctl", &["set-volume", "@DEFAULT_AUDIO_SINK@", &format!("{}%", percent.round().clamp(0.0, 100.0))]);
    start("wpctl", &["set-mute", "@DEFAULT_AUDIO_SINK@", "0"]);
}

pub fn toggle_mute() {
    start("wpctl", &["set-mute", "@DEFAULT_AUDIO_SINK@", "toggle"]);
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Media {
    pub title: String,
    pub artist: String,
    pub playing: bool,
}

/// `None` when nothing plays or is paused.
pub async fn read_media() -> Option<Media> {
    parse_media(&output("playerctl", &["metadata", "--format", "{{status}}\t{{title}}\t{{artist}}"], LIMIT).await?)
}

pub fn parse_media(line: &str) -> Option<Media> {
    let mut parts = line.trim_end().splitn(3, '\t');
    let status = parts.next()?;
    let title = parts.next()?.trim().to_string();
    let artist = parts.next().unwrap_or("").trim().to_string();
    (status != "Stopped" && !title.is_empty()).then_some(Media { title, artist, playing: status == "Playing" })
}

pub fn control_media(command: &str) {
    start("playerctl", &[command]);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_volume_and_media() {
        assert_eq!(parse_volume("Volume: 0.64"), Some((64.0, false)));
        assert_eq!(parse_volume("Volume: 0.35 [MUTED]"), Some((35.0, true)));
        assert_eq!(parse_volume(""), None);
        let m = parse_media("Playing\tBlue in Green\tMiles Davis\n").unwrap();
        assert_eq!((m.title.as_str(), m.playing), ("Blue in Green", true));
        assert_eq!(parse_media("Stopped\t\t"), None);
    }

    #[test]
    fn a_mouse_battery_is_not_the_battery_of_the_pc() {
        let dir = std::env::temp_dir().join(format!("ultima-battery-{}", std::process::id()));
        let write = |device: &str, files: &[(&str, &str)]| {
            fs::create_dir_all(dir.join(device)).unwrap();
            for (f, v) in files {
                fs::write(dir.join(device).join(f), v).unwrap();
            }
        };
        write("hidpp_battery_0", &[("type", "Battery\n"), ("scope", "Device\n"), ("capacity", "20\n")]);
        assert_eq!(read_battery(&dir), None);
        write("BAT0", &[("type", "Battery"), ("capacity", "80"), ("status", "Discharging"), ("energy_now", "40000000"), ("power_now", "10000000")]);
        let b = read_battery(&dir).unwrap();
        assert_eq!((b.percent, b.charging, b.text.as_str()), (80, false, "4h 00m left"));
        let _ = fs::remove_dir_all(&dir);
    }
}
