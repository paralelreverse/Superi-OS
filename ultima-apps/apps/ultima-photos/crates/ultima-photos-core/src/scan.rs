//! Walks the photo folders and builds [`Photo`]s from EXIF and `user.ultima.*` metadata.

use crate::exif_info::{modified_time, read_exif, resolve_date};
use crate::fallback_db::FallbackDb;
use crate::favorites::FavoritesStore;
use crate::library::{Library, Photo};
use crate::metadata::read_xattrs;
use std::path::{Path, PathBuf};

pub const IMAGE_EXTENSIONS: &[&str] = &[
    "jpg", "jpeg", "png", "webp", "heic", "heif", "avif", "tif", "tiff", "gif", "bmp", "dng",
    "cr2", "cr3", "nef", "arw", "orf", "rw2", "raf",
];

/// Folders that never hold the user's own photos.
const SKIPPED_DIRS: &[&str] = &["node_modules", "@eaDir", "lost+found"];

const MAX_DEPTH: usize = 16;

pub fn is_image(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|e| IMAGE_EXTENSIONS.contains(&e.to_ascii_lowercase().as_str()))
        .unwrap_or(false)
}

/// The default library folder: `$XDG_PICTURES_DIR`, else `~/Pictures`.
pub fn default_roots() -> Vec<PathBuf> {
    let root = dirs::picture_dir()
        .or_else(|| dirs::home_dir().map(|h| h.join("Pictures")))
        .unwrap_or_else(|| PathBuf::from("Pictures"));
    vec![root]
}

/// Every image file under `root`, skipping hidden folders and not following symlinked folders.
pub fn find_images(root: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    walk(root, 0, &mut out);
    out.sort();
    out
}

fn walk(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    if depth > MAX_DEPTH {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.starts_with('.') {
            continue;
        }
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_dir() {
            if !SKIPPED_DIRS.contains(&name.as_ref()) {
                walk(&path, depth + 1, out);
            }
        } else if (file_type.is_file() || file_type.is_symlink()) && is_image(&path) {
            out.push(path);
        }
    }
}

/// The folder of `path` relative to `root`, `/`-separated. `None` for files in `root` itself.
pub fn album_for(root: &Path, path: &Path) -> Option<String> {
    let parent = path.parent()?.strip_prefix(root).ok()?;
    let parts: Vec<String> = parent
        .components()
        .map(|c| c.as_os_str().to_string_lossy().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    (!parts.is_empty()).then(|| parts.join("/"))
}

/// Reads one photo: `user.ultima.*` xattrs, then the indexer's SQLite fallback for anything
/// missing, then Photos' own favourites list; the date from EXIF, file name or mtime.
pub fn load_photo(
    root: &Path,
    path: &Path,
    fallback: Option<&FallbackDb>,
    favorites: &FavoritesStore,
) -> Photo {
    let mut meta = read_xattrs(path).unwrap_or_default();
    if let Some(db) = fallback {
        if let Some(extra) = db.lookup(path) {
            meta.fill_missing_from(&extra);
        }
    }
    if favorites.contains(path) {
        meta.favorite = true;
    }
    let exif = read_exif(path).unwrap_or_default();
    let file_name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    let (taken, date_source) = resolve_date(exif.taken, &file_name, modified_time(path));
    Photo {
        path: path.to_path_buf(),
        file_name,
        taken,
        date_source,
        album: album_for(root, path),
        camera: exif.camera,
        gps: exif.gps,
        meta,
    }
}

/// Scans all `roots` into a library.
pub fn scan_library(roots: &[PathBuf]) -> Library {
    let fallback = FallbackDb::open_default();
    let favorites = FavoritesStore::load_default();
    let mut photos = Vec::new();
    for root in roots {
        for path in find_images(root) {
            photos.push(load_photo(root, &path, fallback.as_ref(), &favorites));
        }
    }
    tracing::info!(count = photos.len(), "photo library scanned");
    Library::new(roots.to_vec(), photos)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::exif_info::DateSource;

    #[test]
    fn recognises_image_extensions() {
        assert!(is_image(Path::new("/a/b.JPG")));
        assert!(is_image(Path::new("b.heic")));
        assert!(!is_image(Path::new("b.txt")));
        assert!(!is_image(Path::new("jpg")));
    }

    #[test]
    fn albums_are_relative_folders() {
        let root = Path::new("/home/alex/Pictures");
        assert_eq!(album_for(root, Path::new("/home/alex/Pictures/a.jpg")), None);
        assert_eq!(
            album_for(root, Path::new("/home/alex/Pictures/Trips/Venice/a.jpg")).as_deref(),
            Some("Trips/Venice")
        );
        assert_eq!(album_for(root, Path::new("/elsewhere/a.jpg")), None);
    }

    #[test]
    fn scans_folders_and_falls_back_to_file_name_dates() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::create_dir_all(root.join("Trips/Venice")).unwrap();
        std::fs::create_dir_all(root.join(".hidden")).unwrap();
        std::fs::write(root.join("Trips/Venice/IMG_20260712_143200.jpg"), b"x").unwrap();
        std::fs::write(root.join("DSC_0001.png"), b"x").unwrap();
        std::fs::write(root.join("notes.txt"), b"x").unwrap();
        std::fs::write(root.join(".hidden/secret.jpg"), b"x").unwrap();

        let images = find_images(root);
        assert_eq!(images.len(), 2);

        let favorites = FavoritesStore::default();
        let photos: Vec<Photo> = images
            .iter()
            .map(|p| load_photo(root, p, None, &favorites))
            .collect();
        let venice = photos
            .iter()
            .find(|p| p.file_name.starts_with("IMG_"))
            .unwrap();
        assert_eq!(venice.album.as_deref(), Some("Trips/Venice"));
        assert_eq!(venice.date_source, DateSource::FileName);
        assert_eq!(venice.taken.to_string(), "2026-07-12 14:32:00");
        let dsc = photos.iter().find(|p| p.file_name == "DSC_0001.png").unwrap();
        assert_eq!(dsc.date_source, DateSource::Modified);
        assert_eq!(dsc.album, None);
    }
}
