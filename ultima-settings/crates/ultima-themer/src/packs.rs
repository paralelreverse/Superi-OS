//! Structural theme pack definitions mapping Ultima, Windows Aero, Windows XP
//! Luna, and FruitOS Aqua onto COSMIC `.ron` per-user keys and GTK3/GTK4 CSS.

use serde::{Deserialize, Serialize};

pub const CSS_BEGIN_MARKER: &str = "/* BEGIN ULTIMA-THEMER */";
pub const CSS_END_MARKER: &str = "/* END ULTIMA-THEMER */";

/// Complete list of per-user `~/.config/cosmic/...` keys managed by
/// `ultima-themer`. System defaults in `/usr/share/cosmic` are never modified;
/// removing these files reverts cleanly to the immutable Ultima OS theme.
pub const MANAGED_COSMIC_KEYS: &[&str] = &[
    // Panel & Dock structure
    "com.system76.CosmicPanel/v1/entries",
    "com.system76.CosmicPanel.Panel/v1/anchor",
    "com.system76.CosmicPanel.Panel/v1/anchor_gap",
    "com.system76.CosmicPanel.Panel/v1/background",
    "com.system76.CosmicPanel.Panel/v1/border_radius",
    "com.system76.CosmicPanel.Panel/v1/expand_to_edges",
    "com.system76.CosmicPanel.Panel/v1/margin",
    "com.system76.CosmicPanel.Panel/v1/opacity",
    "com.system76.CosmicPanel.Panel/v1/padding",
    "com.system76.CosmicPanel.Panel/v1/plugins_center",
    "com.system76.CosmicPanel.Panel/v1/plugins_wings",
    "com.system76.CosmicPanel.Panel/v1/size",
    "com.system76.CosmicPanel.Dock/v1/name",
    "com.system76.CosmicPanel.Dock/v1/anchor",
    "com.system76.CosmicPanel.Dock/v1/anchor_gap",
    "com.system76.CosmicPanel.Dock/v1/border_radius",
    "com.system76.CosmicPanel.Dock/v1/expand_to_edges",
    "com.system76.CosmicPanel.Dock/v1/margin",
    "com.system76.CosmicPanel.Dock/v1/opacity",
    "com.system76.CosmicPanel.Dock/v1/plugins_center",
    "com.system76.CosmicPanel.Dock/v1/plugins_wings",
    "com.system76.CosmicPanel.Dock/v1/size",
    // Theme mode & Dark/Light builders
    "com.system76.CosmicTheme.Mode/v1/is_dark",
    "com.system76.CosmicTheme.Dark/v1/active_hint",
    "com.system76.CosmicTheme.Dark/v1/is_frosted",
    "com.system76.CosmicTheme.Dark.Builder/v1/accent",
    "com.system76.CosmicTheme.Dark.Builder/v1/active_hint",
    "com.system76.CosmicTheme.Dark.Builder/v1/bg_color",
    "com.system76.CosmicTheme.Dark.Builder/v1/corner_radii",
    "com.system76.CosmicTheme.Dark.Builder/v1/is_frosted",
    "com.system76.CosmicTheme.Dark.Builder/v1/neutral_tint",
    "com.system76.CosmicTheme.Light/v1/active_hint",
    "com.system76.CosmicTheme.Light/v1/is_frosted",
    "com.system76.CosmicTheme.Light.Builder/v1/accent",
    "com.system76.CosmicTheme.Light.Builder/v1/active_hint",
    "com.system76.CosmicTheme.Light.Builder/v1/bg_color",
    "com.system76.CosmicTheme.Light.Builder/v1/corner_radii",
    "com.system76.CosmicTheme.Light.Builder/v1/is_frosted",
    "com.system76.CosmicTheme.Light.Builder/v1/neutral_tint",
    // Compositor border hint
    "com.system76.CosmicComp/v1/active_hint",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ThemePackId {
    UltimaDefault,
    WindowsAero,
    WindowsXpLuna,
    FruitOsAqua,
}

impl ThemePackId {
    pub const ALL: &'static [ThemePackId] = &[
        ThemePackId::UltimaDefault,
        ThemePackId::WindowsAero,
        ThemePackId::WindowsXpLuna,
        ThemePackId::FruitOsAqua,
    ];

    pub fn id(self) -> &'static str {
        match self {
            ThemePackId::UltimaDefault => "ultima-default",
            ThemePackId::WindowsAero => "windows-aero",
            ThemePackId::WindowsXpLuna => "windows-xp-luna",
            ThemePackId::FruitOsAqua => "fruitos-aqua",
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            ThemePackId::UltimaDefault => "Ultima Default (Dark Frosted Gold)",
            ThemePackId::WindowsAero => "Windows Aero (Glass Bars)",
            ThemePackId::WindowsXpLuna => "Windows XP Luna (Classic Blue)",
            ThemePackId::FruitOsAqua => "FruitOS Aqua (Top Bar + Floating Dock)",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            ThemePackId::UltimaDefault => {
                "Reverts all user overrides to the immutable dark frosted-glass Ultima OS theme (#D4A853 gold, 0px active border, 48px bottom panel)."
            }
            ThemePackId::WindowsAero => {
                "Translucent Vista/Win7 Aero dark-steel glass taskbar, cool sky-blue accent, specular titlebar sheen, and 8px rounded glass borders."
            }
            ThemePackId::WindowsXpLuna => {
                "Classic light warm-ivory XP Luna chrome with sapphire blue accent, crisp 4px beveled borders, and green Start button highlight."
            }
            ThemePackId::FruitOsAqua => {
                "Structural top menu bar + floating centered bottom dock with Aqua blue accent, frosted translucency, and traffic-light window controls."
            }
        }
    }

    pub fn from_id(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "ultima-default" | "ultima" | "default" => Some(ThemePackId::UltimaDefault),
            "windows-aero" | "aero" | "win7" => Some(ThemePackId::WindowsAero),
            "windows-xp-luna" | "xp-luna" | "xp" | "luna" => Some(ThemePackId::WindowsXpLuna),
            "fruitos-aqua" | "fruitos" | "aqua" | "macos" => Some(ThemePackId::FruitOsAqua),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThemePackSpec {
    pub id: ThemePackId,
    pub name: String,
    pub summary: String,
    pub is_dark: bool,
    pub active_hint_px: u32,
    pub cosmic_overrides: Vec<(String, String)>,
    pub gtk_css: String,
}

fn ov(key: &str, val: &str) -> (String, String) {
    (key.to_string(), format!("{val}\n"))
}

pub fn get_pack_spec(id: ThemePackId) -> ThemePackSpec {
    match id {
        ThemePackId::UltimaDefault => ThemePackSpec {
            id,
            name: id.display_name().into(),
            summary: id.description().into(),
            is_dark: true,
            active_hint_px: 0,
            cosmic_overrides: Vec::new(),
            gtk_css: String::new(),
        },
        ThemePackId::WindowsAero => ThemePackSpec {
            id,
            name: id.display_name().into(),
            summary: id.description().into(),
            is_dark: true,
            active_hint_px: 1,
            cosmic_overrides: vec![
                ov("com.system76.CosmicTheme.Mode/v1/is_dark", "true"),
                ov("com.system76.CosmicComp/v1/active_hint", "false"),
                ov("com.system76.CosmicTheme.Dark/v1/active_hint", "1"),
                ov("com.system76.CosmicTheme.Dark/v1/is_frosted", "true"),
                ov("com.system76.CosmicTheme.Dark.Builder/v1/active_hint", "1"),
                ov("com.system76.CosmicTheme.Dark.Builder/v1/is_frosted", "true"),
                ov(
                    "com.system76.CosmicTheme.Dark.Builder/v1/accent",
                    "Some((red: 0.310, green: 0.620, blue: 0.890))",
                ),
                ov(
                    "com.system76.CosmicTheme.Dark.Builder/v1/bg_color",
                    "Some((red: 0.095, green: 0.145, blue: 0.215, alpha: 0.78))",
                ),
                ov(
                    "com.system76.CosmicTheme.Dark.Builder/v1/neutral_tint",
                    "Some((red: 0.160, green: 0.230, blue: 0.320))",
                ),
                ov(
                    "com.system76.CosmicTheme.Dark.Builder/v1/corner_radii",
                    "(\n    radius_0: (0.0, 0.0, 0.0, 0.0),\n    radius_xs: (4.0, 4.0, 4.0, 4.0),\n    radius_s: (6.0, 6.0, 6.0, 6.0),\n    radius_m: (8.0, 8.0, 8.0, 8.0),\n    radius_l: (12.0, 12.0, 12.0, 12.0),\n    radius_xl: (999.0, 999.0, 999.0, 999.0),\n)",
                ),
                ov("com.system76.CosmicPanel/v1/entries", "[\n    \"Panel\",\n]"),
                ov("com.system76.CosmicPanel.Panel/v1/anchor", "Bottom"),
                ov("com.system76.CosmicPanel.Panel/v1/anchor_gap", "false"),
                ov("com.system76.CosmicPanel.Panel/v1/background", "Dark"),
                ov("com.system76.CosmicPanel.Panel/v1/border_radius", "0"),
                ov("com.system76.CosmicPanel.Panel/v1/expand_to_edges", "true"),
                ov("com.system76.CosmicPanel.Panel/v1/margin", "0"),
                ov("com.system76.CosmicPanel.Panel/v1/opacity", "0.76"),
                ov("com.system76.CosmicPanel.Panel/v1/padding", "4"),
                ov("com.system76.CosmicPanel.Panel/v1/size", "M"),
            ],
            gtk_css: r#"/* Windows Aero Glass Chrome */
window.csd decoration,
window.background {
    border-radius: 8px;
    border: 1px solid rgba(255, 255, 255, 0.38);
    box-shadow: 0 8px 28px rgba(0, 0, 0, 0.45), inset 0 1px 0 rgba(255, 255, 255, 0.42);
}
headerbar {
    background-image: linear-gradient(
        180deg,
        rgba(170, 210, 245, 0.45) 0%,
        rgba(64, 112, 165, 0.52) 48%,
        rgba(28, 56, 92, 0.68) 50%,
        rgba(22, 44, 72, 0.78) 100%
    );
    border-bottom: 1px solid rgba(255, 255, 255, 0.25);
    color: #f4f8ff;
}
button.suggested-action {
    background-image: linear-gradient(180deg, #6ab2f0, #2f7ec7);
    border: 1px solid rgba(255, 255, 255, 0.45);
    color: #ffffff;
}
"#
            .to_string(),
        },
        ThemePackId::WindowsXpLuna => ThemePackSpec {
            id,
            name: id.display_name().into(),
            summary: id.description().into(),
            is_dark: false,
            active_hint_px: 2,
            cosmic_overrides: vec![
                ov("com.system76.CosmicTheme.Mode/v1/is_dark", "false"),
                ov("com.system76.CosmicComp/v1/active_hint", "false"),
                ov("com.system76.CosmicTheme.Light/v1/active_hint", "2"),
                ov("com.system76.CosmicTheme.Light/v1/is_frosted", "false"),
                ov("com.system76.CosmicTheme.Light.Builder/v1/active_hint", "2"),
                ov("com.system76.CosmicTheme.Light.Builder/v1/is_frosted", "false"),
                ov(
                    "com.system76.CosmicTheme.Light.Builder/v1/accent",
                    "Some((red: 0.145, green: 0.365, blue: 0.855))",
                ),
                ov(
                    "com.system76.CosmicTheme.Light.Builder/v1/bg_color",
                    "Some((red: 0.925, green: 0.914, blue: 0.847, alpha: 1.0))",
                ),
                ov(
                    "com.system76.CosmicTheme.Light.Builder/v1/neutral_tint",
                    "Some((red: 0.850, green: 0.835, blue: 0.775))",
                ),
                ov(
                    "com.system76.CosmicTheme.Light.Builder/v1/corner_radii",
                    "(\n    radius_0: (0.0, 0.0, 0.0, 0.0),\n    radius_xs: (2.0, 2.0, 2.0, 2.0),\n    radius_s: (3.0, 3.0, 3.0, 3.0),\n    radius_m: (4.0, 4.0, 4.0, 4.0),\n    radius_l: (6.0, 6.0, 6.0, 6.0),\n    radius_xl: (8.0, 8.0, 8.0, 8.0),\n)",
                ),
                ov("com.system76.CosmicPanel/v1/entries", "[\n    \"Panel\",\n]"),
                ov("com.system76.CosmicPanel.Panel/v1/anchor", "Bottom"),
                ov("com.system76.CosmicPanel.Panel/v1/anchor_gap", "false"),
                ov("com.system76.CosmicPanel.Panel/v1/background", "ThemeDefault"),
                ov("com.system76.CosmicPanel.Panel/v1/border_radius", "0"),
                ov("com.system76.CosmicPanel.Panel/v1/expand_to_edges", "true"),
                ov("com.system76.CosmicPanel.Panel/v1/margin", "0"),
                ov("com.system76.CosmicPanel.Panel/v1/opacity", "1.0"),
                ov("com.system76.CosmicPanel.Panel/v1/padding", "3"),
                ov("com.system76.CosmicPanel.Panel/v1/size", "S"),
            ],
            gtk_css: r#"/* Windows XP Luna Classic Chrome */
window.csd decoration,
window.background {
    background-color: #ece9d8;
    border-radius: 4px 4px 0 0;
    border: 2px solid #0054e3;
}
headerbar {
    background-image: linear-gradient(180deg, #3b8af7 0%, #0054e3 28%, #0046d1 88%, #0035a3 100%);
    color: #ffffff;
    border-bottom: 1px solid #00308f;
    text-shadow: 1px 1px 0 rgba(0, 0, 0, 0.45);
}
button.suggested-action {
    background-image: linear-gradient(180deg, #5cc24e 0%, #3a9c2e 55%, #2b7d22 100%);
    border: 1px solid #1f5c18;
    border-radius: 6px;
    color: #ffffff;
}
"#
            .to_string(),
        },
        ThemePackId::FruitOsAqua => ThemePackSpec {
            id,
            name: id.display_name().into(),
            summary: id.description().into(),
            is_dark: true,
            active_hint_px: 0,
            cosmic_overrides: vec![
                ov("com.system76.CosmicTheme.Mode/v1/is_dark", "true"),
                ov("com.system76.CosmicComp/v1/active_hint", "false"),
                ov("com.system76.CosmicTheme.Dark/v1/active_hint", "0"),
                ov("com.system76.CosmicTheme.Dark/v1/is_frosted", "true"),
                ov("com.system76.CosmicTheme.Dark.Builder/v1/active_hint", "0"),
                ov("com.system76.CosmicTheme.Dark.Builder/v1/is_frosted", "true"),
                ov(
                    "com.system76.CosmicTheme.Dark.Builder/v1/accent",
                    "Some((red: 0.000, green: 0.478, blue: 1.000))",
                ),
                ov(
                    "com.system76.CosmicTheme.Dark.Builder/v1/bg_color",
                    "Some((red: 0.118, green: 0.122, blue: 0.133, alpha: 0.82))",
                ),
                ov(
                    "com.system76.CosmicTheme.Dark.Builder/v1/neutral_tint",
                    "Some((red: 0.180, green: 0.184, blue: 0.200))",
                ),
                ov(
                    "com.system76.CosmicTheme.Dark.Builder/v1/corner_radii",
                    "(\n    radius_0: (0.0, 0.0, 0.0, 0.0),\n    radius_xs: (6.0, 6.0, 6.0, 6.0),\n    radius_s: (10.0, 10.0, 10.0, 10.0),\n    radius_m: (14.0, 14.0, 14.0, 14.0),\n    radius_l: (20.0, 20.0, 20.0, 20.0),\n    radius_xl: (999.0, 999.0, 999.0, 999.0),\n)",
                ),
                ov(
                    "com.system76.CosmicPanel/v1/entries",
                    "[\n    \"Panel\",\n    \"Dock\",\n]",
                ),
                ov("com.system76.CosmicPanel.Panel/v1/anchor", "Top"),
                ov("com.system76.CosmicPanel.Panel/v1/anchor_gap", "false"),
                ov("com.system76.CosmicPanel.Panel/v1/background", "Dark"),
                ov("com.system76.CosmicPanel.Panel/v1/border_radius", "0"),
                ov("com.system76.CosmicPanel.Panel/v1/expand_to_edges", "true"),
                ov("com.system76.CosmicPanel.Panel/v1/margin", "0"),
                ov("com.system76.CosmicPanel.Panel/v1/opacity", "0.78"),
                ov("com.system76.CosmicPanel.Panel/v1/padding", "2"),
                ov("com.system76.CosmicPanel.Panel/v1/size", "XS"),
                ov("com.system76.CosmicPanel.Dock/v1/name", "\"Dock\""),
                ov("com.system76.CosmicPanel.Dock/v1/anchor", "Bottom"),
                ov("com.system76.CosmicPanel.Dock/v1/anchor_gap", "true"),
                ov("com.system76.CosmicPanel.Dock/v1/border_radius", "18"),
                ov("com.system76.CosmicPanel.Dock/v1/expand_to_edges", "false"),
                ov("com.system76.CosmicPanel.Dock/v1/margin", "6"),
                ov("com.system76.CosmicPanel.Dock/v1/opacity", "0.72"),
                ov(
                    "com.system76.CosmicPanel.Dock/v1/plugins_center",
                    "Some([\n    \"com.system76.CosmicAppList\",\n])",
                ),
                ov("com.system76.CosmicPanel.Dock/v1/plugins_wings", "None"),
                ov("com.system76.CosmicPanel.Dock/v1/size", "L"),
            ],
            gtk_css: r#"/* FruitOS Aqua Chrome & Traffic-Light Window Controls */
window.csd decoration {
    border-radius: 12px;
    border: 1px solid rgba(255, 255, 255, 0.14);
}
headerbar {
    background-color: rgba(30, 31, 34, 0.82);
    border-bottom: 1px solid rgba(255, 255, 255, 0.08);
}
windowcontrols button.close {
    background-color: #FF5F56;
    border-radius: 999px;
    min-width: 12px;
    min-height: 12px;
    color: transparent;
}
windowcontrols button.minimize {
    background-color: #FFBD2E;
    border-radius: 999px;
    min-width: 12px;
    min-height: 12px;
    color: transparent;
}
windowcontrols button.maximize {
    background-color: #27C93F;
    border-radius: 999px;
    min-width: 12px;
    min-height: 12px;
    color: transparent;
}
"#
            .to_string(),
        },
    }
}

/// Replaces only the section bounded by `CSS_BEGIN_MARKER` and `CSS_END_MARKER`
/// inside an existing GTK `gtk.css` file, preserving any user CSS outside it.
/// Passing an empty `block_css` removes the managed block cleanly.
pub fn merge_managed_css(existing: &str, block_css: &str) -> String {
    let trimmed_block = block_css.trim();
    let replacement = if trimmed_block.is_empty() {
        String::new()
    } else {
        format!("{CSS_BEGIN_MARKER}\n{trimmed_block}\n{CSS_END_MARKER}\n")
    };

    if let (Some(start), Some(end)) = (existing.find(CSS_BEGIN_MARKER), existing.find(CSS_END_MARKER)) {
        if end >= start {
            let after_end = end + CSS_END_MARKER.len();
            let rest = existing[after_end..].strip_prefix('\n').unwrap_or(&existing[after_end..]);
            let prefix = existing[..start].trim_end_matches('\n');
            let mut out = String::new();
            if !prefix.is_empty() {
                out.push_str(prefix);
                out.push('\n');
                if !replacement.is_empty() || !rest.is_empty() {
                    out.push('\n');
                }
            }
            out.push_str(&replacement);
            out.push_str(rest);
            return out;
        }
    }

    if replacement.is_empty() {
        return existing.to_string();
    }

    let mut out = existing.trim_end_matches('\n').to_string();
    if !out.is_empty() {
        out.push_str("\n\n");
    }
    out.push_str(&replacement);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_pack_keys_belong_to_managed_list() {
        for &id in ThemePackId::ALL {
            let spec = get_pack_spec(id);
            for (k, v) in &spec.cosmic_overrides {
                assert!(
                    MANAGED_COSMIC_KEYS.contains(&k.as_str()),
                    "Pack {} writes unmanaged key {k}",
                    id.id()
                );
                assert!(v.ends_with('\n'), "RON override {k} should end with newline");
            }
        }
    }

    #[test]
    fn fruitos_aqua_splits_top_panel_and_floating_dock() {
        let spec = get_pack_spec(ThemePackId::FruitOsAqua);
        let map: std::collections::HashMap<&str, &str> = spec
            .cosmic_overrides
            .iter()
            .map(|(k, v)| (k.as_str(), v.trim()))
            .collect();
        assert!(map["com.system76.CosmicPanel/v1/entries"].contains("\"Dock\""));
        assert_eq!(map["com.system76.CosmicPanel.Panel/v1/anchor"], "Top");
        assert_eq!(map["com.system76.CosmicPanel.Dock/v1/anchor"], "Bottom");
        assert_eq!(map["com.system76.CosmicPanel.Dock/v1/expand_to_edges"], "false");
        assert!(spec.gtk_css.contains("#FF5F56"));
        assert!(spec.gtk_css.contains("#FFBD2E"));
        assert!(spec.gtk_css.contains("#27C93F"));
    }

    #[test]
    fn merge_managed_css_preserves_user_rules_and_removes_cleanly() {
        let user_css = "/* user custom */\nlabel { font-size: 13px; }\n";
        let merged = merge_managed_css(user_css, "headerbar { color: #fff; }");
        assert!(merged.contains("label { font-size: 13px; }"));
        assert!(merged.contains(CSS_BEGIN_MARKER));
        assert!(merged.contains("headerbar { color: #fff; }"));

        let updated = merge_managed_css(&merged, "headerbar { color: #000; }");
        assert!(updated.contains("label { font-size: 13px; }"));
        assert!(!updated.contains("color: #fff;"));
        assert!(updated.contains("color: #000;"));

        let restored = merge_managed_css(&updated, "");
        assert!(restored.contains("label { font-size: 13px; }"));
        assert!(!restored.contains(CSS_BEGIN_MARKER));
        assert!(!restored.contains(CSS_END_MARKER));
    }
}
