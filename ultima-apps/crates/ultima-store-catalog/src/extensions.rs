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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_system_extensions() {
        assert!(is_system_extension("org.openrgb.OpenRGB.desktop", []));
        assert!(is_system_extension("com.example.Applet", [COSMIC_APPLET_PROVIDE]));
        assert!(is_system_extension("org.ultima.Printers", [SETTINGS_EXTENSION_PROVIDE]));
        assert!(!is_system_extension("org.mozilla.firefox", ["org.mozilla.firefox.desktop"]));
    }
}
