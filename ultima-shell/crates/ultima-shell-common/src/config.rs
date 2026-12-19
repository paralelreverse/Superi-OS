//! Persistent configuration models for Start Menu and Control Dashboard.

use serde::{Deserialize, Serialize};

/// Two Start Menu modes sharing the exact same bottom-left corner footprint
/// and Power/Lock footer placement.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum StartMenuMode {
    /// Default mode: top unified search/ask pill, compact 5-column app grid,
    /// unlimited bottom category tabs, and Power/Lock footer.
    Ultima,
    /// Windows-like minimalist mode: strips search bar and category tabs,
    /// showing only the compact app grid + Power/Lock footer.
    ClearWall,
}

impl Default for StartMenuMode {
    fn default() -> Self {
        Self::Ultima
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppCategory {
    pub id: String,
    pub label: String,
    pub icon_name: String,
    /// Desktop entry IDs or `steam:<appid>` IDs pinned to this category.
    pub app_ids: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StartMenuConfig {
    pub mode: StartMenuMode,
    pub grid_columns: usize,
    pub steam_auto_import: bool,
    pub categories: Vec<AppCategory>,
}

impl Default for StartMenuConfig {
    fn default() -> Self {
        Self {
            mode: StartMenuMode::Ultima,
            grid_columns: 5,
            steam_auto_import: true,
            categories: vec![
                AppCategory {
                    id: "home".into(),
                    label: "Home".into(),
                    icon_name: "user-home-symbolic".into(),
                    app_ids: vec![
                        "com.usebottles.bottles".into(),
                        "com.system76.CosmicFiles".into(),
                        "org.ultima.Settings".into(),
                        "com.system76.CosmicStore".into(),
                        "com.system76.CosmicTerm".into(),
                        "firefox".into(),
                        "org.freecad.FreeCAD".into(),
                        "com.valvesoftware.Steam".into(),
                        "com.system76.CosmicPlayer".into(),
                        "io.bassi.Amberol".into(),
                    ],
                },
                AppCategory {
                    id: "docs".into(),
                    label: "Docs".into(),
                    icon_name: "x-office-document-symbolic".into(),
                    app_ids: Vec::new(),
                },
                AppCategory {
                    id: "chat".into(),
                    label: "Chat".into(),
                    icon_name: "mail-message-new-symbolic".into(),
                    app_ids: Vec::new(),
                },
                AppCategory {
                    id: "games".into(),
                    label: "Games".into(),
                    icon_name: "input-gaming-symbolic".into(),
                    app_ids: vec!["com.valvesoftware.Steam".into()],
                },
                AppCategory {
                    id: "ai".into(),
                    label: "AI".into(),
                    icon_name: "starred-symbolic".into(),
                    app_ids: vec!["org.ultima.Assistant".into()],
                },
                AppCategory {
                    id: "work".into(),
                    label: "Work".into(),
                    icon_name: "folder-documents-symbolic".into(),
                    app_ids: vec!["org.freecad.FreeCAD".into()],
                },
            ],
        }
    }
}

impl StartMenuConfig {
    /// Add an unlimited custom category tab (replacing stock COSMIC's 8-folder cap).
    pub fn add_custom_category(&mut self, label: impl Into<String>) -> &AppCategory {
        let label = label.into();
        let slug = label
            .to_lowercase()
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
            .collect::<String>();
        self.categories.push(AppCategory {
            id: slug,
            label,
            icon_name: "folder-symbolic".into(),
            app_ids: Vec::new(),
        });
        self.categories.last().expect("just pushed category")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_start_menu_supports_unlimited_categories() {
        let mut cfg = StartMenuConfig::default();
        assert_eq!(cfg.mode, StartMenuMode::Ultima);
        assert_eq!(cfg.grid_columns, 5);
        for idx in 1..=10 {
            cfg.add_custom_category(format!("Custom {idx}"));
        }
        assert!(cfg.categories.len() > 8);
    }
}
