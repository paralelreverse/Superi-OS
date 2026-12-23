//! Shared persisted user settings (`~/.config/ultima/settings.json`) synchronized
//! across `ultima-settings-app`, `ultima-applet-start`, and `ultima-enrichd`.

use crate::config::{AppCategory, StartMenuConfig, StartMenuMode};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

/// Desktop layout picked in Ultima Welcome (step 1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DesktopLayout {
    /// 48px bottom panel, full Start Menu (the Ultima default).
    #[default]
    Ultima,
    /// Same panel, Start Menu shows only apps + Power/Lock.
    ClearWall,
    /// Top bar + bottom dock, closer to macOS habits.
    FruitLike,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct UltimaUserSettings {
    pub clear_wall_start_menu: bool,
    /// Also search inside pictures and recordings. `None`: where the PC can handle it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tier2_multimodal_search: Option<bool>,
    pub start_menu_categories: Vec<AppCategory>,
    pub desktop_layout: DesktopLayout,
    /// Cloud providers the user wants to sync (e.g. "google-drive"), set in Welcome.
    pub cloud_providers: Vec<String>,
    /// App IDs pinned to the front of the Start Menu grid (`policy_app_id`).
    pub pinned_apps: Vec<String>,
    /// What Settings and the assistant keep in the same file. Saving a pinned app must not lose it.
    #[serde(flatten)]
    pub others: serde_json::Map<String, serde_json::Value>,
}

impl Default for UltimaUserSettings {
    fn default() -> Self {
        Self {
            clear_wall_start_menu: false,
            tier2_multimodal_search: None,
            start_menu_categories: StartMenuConfig::default().categories,
            desktop_layout: DesktopLayout::Ultima,
            cloud_providers: Vec::new(),
            pinned_apps: Vec::new(),
            others: serde_json::Map::new(),
        }
    }
}

impl UltimaUserSettings {
    pub fn default_path() -> PathBuf {
        dirs::config_dir()
            .unwrap_or_else(|| PathBuf::from("/tmp"))
            .join("ultima/settings.json")
    }

    pub fn load_from(path: &Path) -> Self {
        fs::read_to_string(path)
            .ok()
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .unwrap_or_default()
    }

    pub fn load() -> Self {
        Self::load_from(&Self::default_path())
    }

    pub fn save_to(&self, path: &Path) -> std::io::Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let tmp = path.with_extension("json.tmp");
        let json = serde_json::to_string_pretty(self).unwrap_or_else(|_| "{}".into());
        fs::write(&tmp, json)?;
        fs::rename(&tmp, path)?;
        Ok(())
    }

    pub fn save(&self) -> std::io::Result<()> {
        self.save_to(&Self::default_path())
    }

    pub fn start_menu_mode(&self) -> StartMenuMode {
        if self.clear_wall_start_menu {
            StartMenuMode::ClearWall
        } else {
            StartMenuMode::Ultima
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_of_other_programs_survive() {
        let mut s: UltimaUserSettings = serde_json::from_str(r#"{"pinned_apps":["a"],"assistant_internet_enabled":true}"#).unwrap();
        s.pinned_apps.push("b".into());
        let back: serde_json::Value = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        assert_eq!(back["assistant_internet_enabled"], true);
        assert_eq!(back["pinned_apps"], serde_json::json!(["a", "b"]));
        assert!(back.get("tier2_multimodal_search").is_none());
    }

    #[test]
    fn roundtrips_shared_user_settings() {
        let tmp = std::env::temp_dir().join("ultima_user_settings_test.json");
        let _ = fs::remove_file(&tmp);
        let mut s = UltimaUserSettings::default();
        s.clear_wall_start_menu = true;
        s.tier2_multimodal_search = Some(true);
        s.save_to(&tmp).unwrap();

        let loaded = UltimaUserSettings::load_from(&tmp);
        assert_eq!(loaded.start_menu_mode(), StartMenuMode::ClearWall);
        assert_eq!(loaded.tier2_multimodal_search, Some(true));
        let _ = fs::remove_file(&tmp);
    }

    #[test]
    fn loads_settings_written_before_welcome_fields_existed() {
        let tmp = std::env::temp_dir().join("ultima_user_settings_legacy_test.json");
        fs::write(&tmp, r#"{"clear_wall_start_menu": true, "tier2_multimodal_search": false}"#).unwrap();
        let loaded = UltimaUserSettings::load_from(&tmp);
        assert!(loaded.clear_wall_start_menu);
        assert_eq!(loaded.desktop_layout, DesktopLayout::Ultima);
        assert!(!loaded.start_menu_categories.is_empty());
        assert!(loaded.pinned_apps.is_empty());
        let _ = fs::remove_file(&tmp);
    }
}
