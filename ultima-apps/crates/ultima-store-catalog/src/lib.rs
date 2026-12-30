//! Store logic for Ultima Store (the `cosmic-store` fork in `ultima-apps/forks/cosmic-store`),
//! kept out of the UI so it is tested in the `ultima-apps` workspace:
//!
//! - [`badge`]: Flathub "Verified Official" badges and their colour.
//! - [`sandbox`]: "Sandboxed" / "Scoped" pills from Flatpak permissions and the
//!   `ultima-secpakd` policy model.
//! - [`extensions`]: the "System Extensions" category.
//! - [`automation`]: the Store's `org.ultima.AppAutomation` actions.
//! - [`android`]: the free Android apps from F-Droid.

pub mod android;
pub mod automation;
pub mod badge;
pub mod extensions;
pub mod sandbox;

pub use badge::{BadgeColour, VERIFIED_BADGE_COLOUR, Verification, verification_from_custom};
pub use extensions::{is_system_extension, installed_settings_extensions, set_settings_extension, SETTINGS_EXTENSIONS};
pub use sandbox::{FlatpakPermissions, FolderScope, SandboxPill, SandboxProfile};

use serde::{Deserialize, Serialize};

/// Coarse badge kept from the first version of this crate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SecpakBadge {
    SandboxedStrict,
    ScopedMedia,
    BroadAccessWarning,
}

/// Classify a Flatpak's declared filesystem grants into a coarse badge. New code should use
/// [`SandboxProfile`].
pub fn evaluate_secpak_badge(filesystems: &[&str]) -> SecpakBadge {
    if filesystems
        .iter()
        .any(|f| *f == "host" || *f == "home" || *f == "host-os" || f.contains(".ssh"))
    {
        return SecpakBadge::BroadAccessWarning;
    }
    if filesystems.iter().any(|f| {
        f.starts_with("xdg-music") || f.starts_with("xdg-pictures") || f.starts_with("xdg-videos")
    }) {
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
