//! "Verified Official" badge: Flathub developer verification and the badge colour.

use serde::{Deserialize, Serialize};

/// AppStream `<custom>` key Flathub sets to `true` on verified apps.
pub const FLATHUB_VERIFIED_KEY: &str = "flathub::verification::verified";
/// Domain the developer proved ownership of (website verification).
pub const FLATHUB_VERIFIED_WEBSITE_KEY: &str = "flathub::verification::website";
/// Account the developer verified with (GitHub, GitLab, ... login verification).
pub const FLATHUB_VERIFIED_LOGIN_KEY: &str = "flathub::verification::login_name";

/// A colour a badge or pill is drawn in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BadgeColour {
    /// The desktop theme's accent colour (Ultima's default theme: warm gold `#D4A853`).
    ThemeAccent,
    /// A fixed colour, as 8-bit sRGB.
    Rgb(u8, u8, u8),
}

/// Ultima's warm gold accent, `#D4A853`.
pub const ULTIMA_GOLD: BadgeColour = BadgeColour::Rgb(0xD4, 0xA8, 0x53);

/// Colour of the "Verified Official" badge. The master plan says "green", but the green in
/// the mockups is COSMIC's wallpaper behind the transparent window, so the badge follows the
/// theme accent. Change it here, and only here.
pub const VERIFIED_BADGE_COLOUR: BadgeColour = BadgeColour::ThemeAccent;

/// Whether Flathub verified that the app is published by its own developer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Verification {
    Unverified,
    /// `by` is the verified website or account, empty when Flathub does not say.
    VerifiedOfficial { by: String },
}

impl Verification {
    pub fn is_verified(&self) -> bool {
        matches!(self, Self::VerifiedOfficial { .. })
    }

    /// Short label for app cards.
    pub fn card_label(&self) -> Option<&'static str> {
        self.is_verified().then_some("Verified")
    }

    /// Label for the app's own page and featured rows.
    pub fn label(&self) -> Option<&'static str> {
        self.is_verified().then_some("Verified Official")
    }
}

/// Read Flathub verification from an app's AppStream `<custom>` (or legacy `<metadata>`)
/// key/value pairs.
pub fn verification_from_custom<'a, I>(pairs: I) -> Verification
where
    I: IntoIterator<Item = (&'a str, &'a str)>,
{
    let mut verified = false;
    let mut website = None;
    let mut login = None;
    for (key, value) in pairs {
        let value = value.trim();
        match key {
            FLATHUB_VERIFIED_KEY => verified = value.eq_ignore_ascii_case("true"),
            FLATHUB_VERIFIED_WEBSITE_KEY if !value.is_empty() => website = Some(value.to_string()),
            FLATHUB_VERIFIED_LOGIN_KEY if !value.is_empty() => login = Some(value.to_string()),
            _ => {}
        }
    }
    if verified {
        Verification::VerifiedOfficial {
            by: website.or(login).unwrap_or_default(),
        }
    } else {
        Verification::Unverified
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_flathub_verification() {
        let firefox = [
            ("flathub::manifest", "https://example.org"),
            (FLATHUB_VERIFIED_KEY, "true"),
            ("flathub::verification::method", "manual"),
        ];
        assert_eq!(
            verification_from_custom(firefox),
            Verification::VerifiedOfficial { by: String::new() }
        );

        let website = [(FLATHUB_VERIFIED_KEY, "true"), (FLATHUB_VERIFIED_WEBSITE_KEY, "gnome.org")];
        let v = verification_from_custom(website);
        assert_eq!(v, Verification::VerifiedOfficial { by: "gnome.org".into() });
        assert_eq!(v.label(), Some("Verified Official"));
        assert_eq!(v.card_label(), Some("Verified"));

        assert_eq!(verification_from_custom([(FLATHUB_VERIFIED_KEY, "false")]), Verification::Unverified);
        assert_eq!(verification_from_custom([]), Verification::Unverified);
        assert_eq!(Verification::Unverified.label(), None);
    }

    #[test]
    fn badge_follows_theme_accent_not_mockup_green() {
        assert_eq!(VERIFIED_BADGE_COLOUR, BadgeColour::ThemeAccent);
        assert_eq!(ULTIMA_GOLD, BadgeColour::Rgb(0xD4, 0xA8, 0x53));
    }
}
