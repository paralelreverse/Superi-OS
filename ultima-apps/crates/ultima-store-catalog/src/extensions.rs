//! The "System Extensions" category: apps that extend the desktop rather than stand alone.
//!
//! - Ultima Settings extensions: anything whose AppStream `<provides>` lists
//!   [`SETTINGS_EXTENSION_PROVIDE`] (rendered in Unified Settings over D-Bus, Phase 5).
//! - COSMIC panel applets ([`COSMIC_APPLET_PROVIDE`]).
//! - Companion apps for the hardware in Settings' `EXTENSIONS` section (printers and scanners,
//!   audio peripherals, keyboards and mice, VR), listed in [`HARDWARE_COMPANION_APPS`].

/// AppStream `<provides><id>` of Ultima Settings extensions.
pub const SETTINGS_EXTENSION_PROVIDE: &str = "org.ultima.SettingsExtension";
/// AppStream `<provides><id>` of COSMIC panel applets.
pub const COSMIC_APPLET_PROVIDE: &str = "com.system76.CosmicApplet";

/// Flathub apps that drive peripherals (all checked to exist on Flathub, 2026-12-20).
pub const HARDWARE_COMPANION_APPS: &[&str] = &[
    // Audio peripherals
    "me.timschneeberger.GalaxyBudsClient",
    "com.github.wwmm.easyeffects",
    // Keyboards, mice and RGB
    "org.freedesktop.Piper",
    "io.github.pwr_solaar.solaar",
    "org.openrgb.OpenRGB",
    // VR
    "io.github.wivrn.wivrn",
    // Printers & scanners
    "org.gnome.SimpleScan",
    // Firmware
    "org.gnome.Firmware",
];

fn normalize(id: &str) -> &str {
    id.trim_end_matches(".desktop")
}

/// Whether an app belongs in "System Extensions".
pub fn is_system_extension<'a, P>(app_id: &str, provides: P) -> bool
where
    P: IntoIterator<Item = &'a str>,
{
    let app_id = normalize(app_id);
    HARDWARE_COMPANION_APPS.contains(&app_id)
        || provides
            .into_iter()
            .any(|p| p == SETTINGS_EXTENSION_PROVIDE || p == COSMIC_APPLET_PROVIDE)
}

/// An extension of Settings: a page for a special kind of device. They are part of the system, and a
/// person adds the ones they need here. Settings reads the same file (`protos/extensions.rs` there).
pub struct SettingsExtension {
    pub id: &'static str,
    pub name: &'static str,
    pub about: &'static str,
    pub icon: &'static str,
}

pub const SETTINGS_EXTENSIONS: [SettingsExtension; 4] = [
    SettingsExtension { id: "ext-earbuds", name: "Earbuds", about: "Noise control and sound quality of Bluetooth headphones", icon: "protos-device-earbuds" },
    SettingsExtension { id: "ext-keyboards", name: "Custom keyboards", about: "Change the keys of QMK and VIA keyboards", icon: "protos-device-keyboard" },
    SettingsExtension { id: "ext-mice", name: "Gaming mice", about: "Speed and report rate of gaming mice", icon: "protos-device-mouse" },
    SettingsExtension { id: "ext-vr", name: "VR headsets", about: "Choose the program that drives the headset", icon: "protos-device-glasses" },
];

fn settings_extensions_file() -> Option<std::path::PathBuf> {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(std::path::PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|h| std::path::PathBuf::from(h).join(".config")))?;
    Some(base.join("ultima/extensions.json"))
}

fn read_json(path: &std::path::Path) -> serde_json::Value {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .filter(serde_json::Value::is_object)
        .unwrap_or_else(|| serde_json::json!({}))
}

fn names(value: &serde_json::Value, key: &str) -> Vec<String> {
    let list = value.get(key).and_then(serde_json::Value::as_array);
    list.map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect()).unwrap_or_default()
}

/// Ids of the extensions this person has.
pub fn installed_settings_extensions() -> Vec<String> {
    settings_extensions_file().map(|p| names(&read_json(&p), "installed")).unwrap_or_default()
}

pub fn set_settings_extension(id: &str, wanted: bool) -> std::io::Result<()> {
    let path = settings_extensions_file().ok_or(std::io::ErrorKind::NotFound)?;
    set_in(&path, id, wanted)
}

fn set_in(path: &std::path::Path, id: &str, wanted: bool) -> std::io::Result<()> {
    let mut all = read_json(path);
    for key in ["installed", "off"] {
        let mut list = names(&all, key);
        list.retain(|i| i != id);
        if wanted && key == "installed" {
            list.push(id.to_string());
        }
        all[key] = serde_json::json!(list);
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let new = path.with_extension("new");
    std::fs::write(&new, all.to_string())?;
    std::fs::rename(new, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adds_and_removes_settings_extensions() {
        let path = std::env::temp_dir().join(format!("ultima-ext-{}/extensions.json", std::process::id()));
        set_in(&path, "ext-vr", true).unwrap();
        set_in(&path, "ext-mice", true).unwrap();
        set_in(&path, "ext-mice", true).unwrap();
        assert_eq!(names(&read_json(&path), "installed"), ["ext-vr", "ext-mice"]);
        set_in(&path, "ext-vr", false).unwrap();
        assert_eq!(names(&read_json(&path), "installed"), ["ext-mice"]);
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn finds_system_extensions() {
        assert!(is_system_extension("org.openrgb.OpenRGB.desktop", []));
        assert!(is_system_extension("com.example.Applet", [COSMIC_APPLET_PROVIDE]));
        assert!(is_system_extension("org.ultima.Printers", [SETTINGS_EXTENSION_PROVIDE]));
        assert!(!is_system_extension("org.mozilla.firefox", ["org.mozilla.firefox.desktop"]));
    }
}
