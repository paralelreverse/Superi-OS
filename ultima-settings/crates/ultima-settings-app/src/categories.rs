//! 15 desktop categories (Android drill-down scaled to desktop) + horizontal switchboard
//! definitions for complex pages.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsCategory {
    Network,
    Bluetooth,
    Displays,
    Sound,
    Appearance,
    DesktopPanel,
    NotificationsHub,
    Apps,
    SecurityPrivacy,
    LocalAiSearch,
    PowerBattery,
    Storage,
    InputDevices,
    UsersAccounts,
    SystemUpdates,
}

pub const ALL_15_CATEGORIES: &[(SettingsCategory, &str)] = &[
    (SettingsCategory::Network, "Network & Internet"),
    (SettingsCategory::Bluetooth, "Bluetooth & Devices"),
    (SettingsCategory::Displays, "Displays & Graphics"),
    (SettingsCategory::Sound, "Sound & Audio"),
    (SettingsCategory::Appearance, "Appearance & Glass"),
    (SettingsCategory::DesktopPanel, "Desktop & Panel"),
    (SettingsCategory::NotificationsHub, "Notifications & The Hub"),
    (SettingsCategory::Apps, "Apps & Handlers"),
    (SettingsCategory::SecurityPrivacy, "Security & Privacy"),
    (SettingsCategory::LocalAiSearch, "Local AI & Search"),
    (SettingsCategory::PowerBattery, "Power & Battery"),
    (SettingsCategory::Storage, "Storage & Drives"),
    (SettingsCategory::InputDevices, "Input Devices"),
    (SettingsCategory::UsersAccounts, "Users & Accounts"),
    (SettingsCategory::SystemUpdates, "System & Updates"),
];

/// Horizontal switchboards inside complex categories (per Ultima OS blueprint §1.10).
pub fn switchboard_tabs(cat: SettingsCategory) -> &'static [&'static str] {
    match cat {
        SettingsCategory::Network => &["Wi-Fi", "Ethernet", "VPN", "Hotspot"],
        SettingsCategory::Bluetooth => &["Devices", "Audio Codecs", "Nearby"],
        SettingsCategory::Displays => &["Arrangement", "Resolution & Refresh", "Night Light"],
        SettingsCategory::Apps => &["Installed Apps", "Permissions", "Startup"],
        SettingsCategory::SecurityPrivacy => &[
            "App Permissions",
            "Mic & Camera Guard",
            "Background Freezer",
            "Firewall",
        ],
        _ => &[],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exposes_exact_15_categories_and_horizontal_switchboards() {
        assert_eq!(ALL_15_CATEGORIES.len(), 15);
        assert_eq!(switchboard_tabs(SettingsCategory::SecurityPrivacy).len(), 4);
        assert_eq!(switchboard_tabs(SettingsCategory::Network).len(), 4);
    }
}
