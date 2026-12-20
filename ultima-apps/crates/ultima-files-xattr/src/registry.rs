//! The list of tags shown in the Ultima Files sidebar, with their dot colours.
//!
//! Stored as JSON (default: `$XDG_DATA_HOME/ultima/files/tags.json`). Tags are added
//! when the user tags a file in the inspector. Until `ultima-searchd` (Phase 4) indexes
//! tags, this is the only list of known tags.

use crate::tags::normalize_tag;
use serde::{Deserialize, Serialize};
use std::path::Path;

/// Dot colours, assigned in order. The first is the Ultima gold accent.
pub const TAG_PALETTE: &[&str] = &[
    "#D4A853", "#5B9BD5", "#E06C75", "#56B6C2", "#B48EAD", "#E5A04B", "#98C379", "#D67BA8",
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TagEntry {
    pub name: String,
    /// `#RRGGBB`
    pub color: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TagRegistry {
    pub tags: Vec<TagEntry>,
}

impl TagRegistry {
    /// Load from `path`; a missing or unreadable file gives an empty registry.
    pub fn load(path: &Path) -> Self {
        std::fs::read(path)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let json = serde_json::to_vec_pretty(self).map_err(std::io::Error::other)?;
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, json)?;
        std::fs::rename(tmp, path)
    }

    pub fn contains(&self, name: &str) -> bool {
        self.tags.iter().any(|t| t.name.eq_ignore_ascii_case(name))
    }

    pub fn color_of(&self, name: &str) -> Option<&str> {
        self.tags
            .iter()
            .find(|t| t.name.eq_ignore_ascii_case(name))
            .map(|t| t.color.as_str())
    }

    /// Add `name` if new. Returns true when the registry changed.
    pub fn add(&mut self, name: &str) -> bool {
        let Some(name) = normalize_tag(name) else {
            return false;
        };
        if self.contains(&name) {
            return false;
        }
        let color = TAG_PALETTE[self.tags.len() % TAG_PALETTE.len()].to_string();
        self.tags.push(TagEntry { name, color });
        true
    }

    /// Add every tag in `names`. Returns true when the registry changed.
    pub fn add_all<'a>(&mut self, names: impl IntoIterator<Item = &'a String>) -> bool {
        let mut changed = false;
        for name in names {
            changed |= self.add(name);
        }
        changed
    }

    pub fn remove(&mut self, name: &str) -> bool {
        let before = self.tags.len();
        self.tags.retain(|t| !t.name.eq_ignore_ascii_case(name));
        before != self.tags.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn add_assigns_palette_and_dedupes() {
        let mut reg = TagRegistry::default();
        assert!(reg.add("Work"));
        assert!(!reg.add("work"));
        assert!(reg.add("Travel"));
        assert_eq!(reg.color_of("WORK"), Some(TAG_PALETTE[0]));
        assert_eq!(reg.color_of("travel"), Some(TAG_PALETTE[1]));
        assert!(!reg.add("  "));
        assert!(reg.remove("work"));
        assert!(!reg.contains("Work"));
    }

    #[test]
    fn save_and_load_round_trip() {
        let dir = std::env::temp_dir().join(format!("ultima-tags-{}", std::process::id()));
        let path = dir.join("tags.json");
        let mut reg = TagRegistry::default();
        reg.add("cad");
        reg.save(&path).unwrap();
        assert_eq!(TagRegistry::load(&path), reg);
        assert_eq!(TagRegistry::load(&dir.join("missing.json")), TagRegistry::default());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
