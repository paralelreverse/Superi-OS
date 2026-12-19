//! Secpak permission audit badges and Unified Settings Extensions catalog models
//! for the Ultima `cosmic-store` fork.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SecpakBadge {
    SandboxedStrict,
    ScopedMedia,
    BroadAccessWarning,
}

/// Classify a Flatpak's declared filesystem grants into a Secpak store badge.
pub fn evaluate_secpak_badge(filesystems: &[&str]) -> SecpakBadge {
    if filesystems.iter().any(|f| {
        *f == "host" || *f == "home" || *f == "host-os" || f.contains(".ssh")
    }) {
        return SecpakBadge::BroadAccessWarning;
    }
    if filesystems
        .iter()
        .any(|f| f.starts_with("xdg-music") || f.starts_with("xdg-pictures") || f.starts_with("xdg-videos"))
    {
        return SecpakBadge::ScopedMedia;
    }
    SecpakBadge::SandboxedStrict
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SettingsExtensionListing {
    pub id: String,
    pub display_name: String,
    pub category: String,
    pub dbus_service: String,
    pub installed: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_secpak_permission_badges() {
        assert_eq!(evaluate_secpak_badge(&[]), SecpakBadge::SandboxedStrict);
        assert_eq!(evaluate_secpak_badge(&["xdg-music:ro"]), SecpakBadge::ScopedMedia);
        assert_eq!(evaluate_secpak_badge(&["home"]), SecpakBadge::BroadAccessWarning);
    }
}
