//! Devices plugged in with a cable or a small receiver: mice, keyboards, controllers, headsets, cameras
//! and drives. Read from the kernel's own lists, so no service has to run for it.

use crate::kind::{self, DeviceKind};
use crate::ConnectedDevice;
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

pub fn plugged_in() -> Vec<ConnectedDevice> {
    let read = |p: &str| fs::read_to_string(p).unwrap_or_default();
    let mut out = from_input_list(&read("/proc/bus/input/devices"));
    out.extend(from_sound_cards(&read("/proc/asound/cards")));
    out.extend(cameras(Path::new("/sys/class/video4linux")));
    out.extend(drives(Path::new("/sys/block")));
    out
}

fn device(id: String, name: &str, kind: DeviceKind) -> ConnectedDevice {
    ConnectedDevice { id, name: once(name), kind, battery: None, through: None, noise: None }
}

/// Maker and model often both start with the maker: "SanDisk SanDisk Ultra".
fn once(name: &str) -> String {
    let mut words: Vec<&str> = Vec::new();
    for w in name.split_whitespace() {
        if words.last().is_none_or(|last| !last.eq_ignore_ascii_case(w)) {
            words.push(w);
        }
    }
    words.join(" ")
}

/// "Logitech G Pro Mouse" and "Logitech G Pro Consumer Control" are parts of one device.
fn base_name(name: &str) -> &str {
    let mut n = name.trim();
    for part in [" Consumer Control", " System Control", " Keyboard", " Mouse", " Touchpad", " Radio Control"] {
        // "USB Keyboard" keeps its name; "Razer Viper Keyboard" loses the part.
        if let Some(short) = n.strip_suffix(part) {
            if short.split_whitespace().count() > 1 {
                n = short;
            }
        }
    }
    n
}

pub fn from_input_list(list: &str) -> Vec<ConnectedDevice> {
    struct Part {
        name: String,
        handlers: String,
        leds: bool,
    }
    let mut devices: BTreeMap<String, Vec<Part>> = BTreeMap::new();
    for block in list.split("\n\n") {
        let line = |start: &str| block.lines().find_map(|l| l.strip_prefix(start)).unwrap_or("").trim().to_string();
        let (id, phys) = (line("I: "), line("P: Phys="));
        // 0003 is USB. Built-in keyboards and touchpads sit on other buses, Bluetooth is asked from BlueZ.
        if !id.contains("Bus=0003") || phys.is_empty() {
            continue;
        }
        let place = phys.rsplit_once('/').map_or(phys.as_str(), |(p, _)| p).to_string();
        devices.entry(place).or_default().push(Part {
            name: line("N: Name=").trim_matches('"').to_string(),
            handlers: line("H: Handlers="),
            leds: line("B: EV=").to_lowercase().starts_with("12"),
        });
    }
    devices
        .into_iter()
        .filter_map(|(place, parts)| {
            let first = parts.first()?;
            let handled = |word: &str| parts.iter().any(|p| p.handlers.split_whitespace().any(|h| h.starts_with(word)));
            let kind = if handled("js") {
                DeviceKind::Gamepad
            } else if let Some(k) = parts.iter().find_map(|p| kind::from_name(&p.name)) {
                k
            } else if handled("mouse") {
                DeviceKind::Mouse
            } else if handled("kbd") && parts.iter().any(|p| p.leds) {
                DeviceKind::Keyboard
            } else {
                return None; // power buttons, volume keys of a webcam, ...
            };
            let name = parts.iter().map(|p| base_name(&p.name)).min_by_key(|n| n.len()).unwrap_or(&first.name);
            Some(device(place, name, kind))
        })
        .collect()
}

pub fn from_sound_cards(cards: &str) -> Vec<ConnectedDevice> {
    cards
        .lines()
        .filter_map(|l| l.split_once("]: USB-Audio - "))
        .map(|(number, name)| device(format!("sound{}", number.trim()), name, kind::from_name(name).unwrap_or(DeviceKind::Other)))
        .collect()
}

/// True for things soldered into a laptop: the firmware marks their port as "fixed".
fn built_in(sys: &Path) -> bool {
    let Ok(real) = fs::canonicalize(sys) else { return true };
    !real.to_string_lossy().contains("/usb")
        || real.ancestors().take(8).any(|p| fs::read_to_string(p.join("removable")).is_ok_and(|r| r.trim() == "fixed"))
}

fn cameras(class: &Path) -> Vec<ConnectedDevice> {
    let mut out: Vec<ConnectedDevice> = Vec::new();
    for e in fs::read_dir(class).into_iter().flatten().flatten() {
        let name = fs::read_to_string(e.path().join("name")).unwrap_or_default();
        let name = name.split(": ").next().unwrap_or("").trim().to_string();
        if !name.is_empty() && !built_in(&e.path().join("device")) && !out.iter().any(|d| d.name == name) {
            out.push(device(format!("camera{name}"), &name, DeviceKind::Webcam));
        }
    }
    out
}

fn drives(block: &Path) -> Vec<ConnectedDevice> {
    let mut out = Vec::new();
    for e in fs::read_dir(block).into_iter().flatten().flatten() {
        let disk = e.file_name().to_string_lossy().to_string();
        let size = fs::read_to_string(e.path().join("size")).ok().and_then(|s| s.trim().parse::<u64>().ok()).unwrap_or(0);
        if !disk.starts_with("sd") || size == 0 || built_in(&e.path().join("device")) {
            continue;
        }
        let part = |f: &str| fs::read_to_string(e.path().join("device").join(f)).unwrap_or_default().trim().to_string();
        let name = format!("{} {}", part("vendor"), part("model"));
        let name = if name.trim().is_empty() { "USB drive".to_string() } else { name };
        out.push(device(disk, &name, DeviceKind::Drive));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maker_only_once() {
        assert_eq!(once("SanDisk SanDisk Ultra "), "SanDisk Ultra");
        assert_eq!(once("Logitech G Pro"), "Logitech G Pro");
    }

    const LIST: &str = r#"I: Bus=0011 Vendor=0001 Product=0001 Version=ab41
N: Name="AT Translated Set 2 keyboard"
P: Phys=isa0060/serio0/input0
H: Handlers=sysrq kbd event3 leds
B: EV=120013

I: Bus=0003 Vendor=046d Product=c539 Version=0111
N: Name="Logitech G Pro Mouse"
P: Phys=usb-0000:00:14.0-2/input0
H: Handlers=event5 mouse0
B: EV=17

I: Bus=0003 Vendor=046d Product=c539 Version=0111
N: Name="Logitech G Pro Keyboard"
P: Phys=usb-0000:00:14.0-2/input1
H: Handlers=sysrq kbd event6 leds
B: EV=120013

I: Bus=0003 Vendor=1a2c Product=2124 Version=0110
N: Name="SEM USB Keyboard"
P: Phys=usb-0000:00:14.0-3/input0
H: Handlers=sysrq kbd event7 leds
B: EV=120013

I: Bus=0003 Vendor=045e Product=02ea Version=0301
N: Name="Microsoft X-Box One S pad"
P: Phys=usb-0000:00:14.0-4/input0
H: Handlers=event8 js0
B: EV=20000b

I: Bus=0003 Vendor=0c45 Product=6366 Version=0100
N: Name="USB 2.0 thing"
P: Phys=usb-0000:00:14.0-5/button
H: Handlers=kbd event9
B: EV=3
"#;

    #[test]
    fn usb_parts_become_devices_and_built_in_ones_are_left_out() {
        let d = from_input_list(LIST);
        let found: Vec<_> = d.iter().map(|d| (d.name.as_str(), d.kind)).collect();
        assert_eq!(found, [
            ("Logitech G Pro", DeviceKind::Mouse),
            ("SEM USB", DeviceKind::Keyboard),
            ("Microsoft X-Box One S pad", DeviceKind::Gamepad),
        ]);
    }

    #[test]
    fn usb_sound_cards() {
        let cards = " 0 [PCH            ]: HDA-Intel - HDA Intel PCH\n                      HDA Intel PCH at 0xf7f10000\n 1 [Headset        ]: USB-Audio - SteelSeries Arctis 7\n                      SteelSeries at usb-0000:00:14.0-1, full speed\n";
        let d = from_sound_cards(cards);
        assert_eq!(d.len(), 1);
        assert_eq!((d[0].name.as_str(), d[0].kind), ("SteelSeries Arctis 7", DeviceKind::Headset));
    }
}
