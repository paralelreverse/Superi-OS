//! The switches at the bottom of the corner panel. Only what this PC has, and only what works.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tile {
    Wifi,
    Bluetooth,
    DoNotDisturb,
    Hotspot,
    SoundOutput,
    ScreenLock,
    Screenshot,
    BackgroundApps,
}

impl Tile {
    pub fn label(self) -> &'static str {
        match self {
            Tile::Wifi => "Wi-Fi",
            Tile::Bluetooth => "Bluetooth",
            Tile::DoNotDisturb => "Do not disturb",
            Tile::Hotspot => "Hotspot",
            Tile::SoundOutput => "Sound",
            Tile::ScreenLock => "Lock",
            Tile::Screenshot => "Screenshot",
            Tile::BackgroundApps => "Paused apps",
        }
    }

    pub fn icon(self) -> &'static str {
        match self {
            Tile::Wifi => "network-wireless-symbolic",
            Tile::Bluetooth => "bluetooth-active-symbolic",
            Tile::DoNotDisturb => "notifications-disabled-symbolic",
            Tile::Hotspot => "network-wireless-hotspot-symbolic",
            Tile::SoundOutput => "audio-speakers-symbolic",
            Tile::ScreenLock => "system-lock-screen-symbolic",
            Tile::Screenshot => "camera-photo-symbolic",
            Tile::BackgroundApps => "media-playback-pause-symbolic",
        }
    }
}

/// `None` means that this PC has no such hardware.
pub fn tiles(wifi: Option<bool>, bluetooth: Option<bool>, paused_apps: u32) -> Vec<Tile> {
    let mut t = Vec::new();
    if wifi.is_some() {
        t.push(Tile::Wifi);
    }
    if bluetooth.is_some() {
        t.push(Tile::Bluetooth);
    }
    t.push(Tile::DoNotDisturb);
    if wifi.is_some() {
        t.push(Tile::Hotspot);
    }
    t.extend([Tile::SoundOutput, Tile::Screenshot, Tile::ScreenLock]);
    if paused_apps > 0 {
        t.push(Tile::BackgroundApps);
    }
    t
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pc_without_wireless_gets_no_wireless_switches() {
        let t = tiles(None, None, 0);
        assert!(!t.contains(&Tile::Wifi) && !t.contains(&Tile::Bluetooth) && !t.contains(&Tile::Hotspot));
        assert_eq!(tiles(Some(true), Some(false), 2).len(), 8);
    }
}
