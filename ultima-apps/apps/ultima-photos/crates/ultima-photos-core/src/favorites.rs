//! Favourites. The flag lives in `user.ultima.favorite` on the file, so Files and Search see
//! it too. Files on volumes without extended attributes are remembered in
//! `~/.local/share/ultima/photos/favorites.json` instead.

use crate::metadata::write_favorite_xattr;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FavoritesStore {
    file: Option<PathBuf>,
    paths: BTreeSet<PathBuf>,
}

impl FavoritesStore {
    pub fn default_path() -> Option<PathBuf> {
        dirs::data_local_dir().map(|d| d.join("ultima/photos/favorites.json"))
    }

    pub fn load_default() -> Self {
        match Self::default_path() {
            Some(p) => Self::load(p),
            None => Self::default(),
        }
    }

    pub fn load(file: PathBuf) -> Self {
        let paths = std::fs::read_to_string(&file)
            .ok()
            .and_then(|s| serde_json::from_str::<BTreeSet<PathBuf>>(&s).ok())
            .unwrap_or_default();
        Self {
            file: Some(file),
            paths,
        }
    }

    pub fn contains(&self, path: &Path) -> bool {
        self.paths.contains(path)
    }

    /// Stores the flag: on the file when possible, else in the JSON list. Returns where it went.
    pub fn set(&mut self, path: &Path, favorite: bool) -> std::io::Result<FavoriteStorage> {
        match write_favorite_xattr(path, favorite) {
            Ok(()) => {
                // Keep a single source of truth for this file.
                if self.paths.remove(path) {
                    self.save()?;
                }
                Ok(FavoriteStorage::Xattr)
            }
            Err(_) => {
                if favorite {
                    self.paths.insert(path.to_path_buf());
                } else {
                    self.paths.remove(path);
                }
                self.save()?;
                Ok(FavoriteStorage::List)
            }
        }
    }

    fn save(&self) -> std::io::Result<()> {
        let Some(file) = &self.file else {
            return Ok(());
        };
        if let Some(dir) = file.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let json = serde_json::to_string_pretty(&self.paths).map_err(std::io::Error::other)?;
        std::fs::write(file, json)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FavoriteStorage {
    Xattr,
    List,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_that_cannot_hold_xattrs_go_to_the_list() {
        let dir = tempfile::tempdir().unwrap();
        let list = dir.path().join("favorites.json");
        let mut store = FavoritesStore::load(list.clone());
        // A path that does not exist cannot take an xattr.
        let missing = dir.path().join("gone.jpg");
        assert_eq!(store.set(&missing, true).unwrap(), FavoriteStorage::List);
        assert!(store.contains(&missing));

        let reloaded = FavoritesStore::load(list.clone());
        assert!(reloaded.contains(&missing));

        store.set(&missing, false).unwrap();
        assert!(!FavoritesStore::load(list).contains(&missing));
    }
}
