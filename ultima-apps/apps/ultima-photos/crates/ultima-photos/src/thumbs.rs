//! Finds or makes grid thumbnails off the UI thread.

use std::path::{Path, PathBuf};
use ultima_photos_core::thumbnails::{find_thumbnail, own_thumbnail_path};

pub const THUMB_SIZE: u32 = 256;
/// Photos handled per background batch, so the grid fills in as it goes.
pub const BATCH: usize = 24;

/// An existing thumbnail, or a new one in Ultima Photos' cache. `None` for formats the
/// `image` crate cannot decode (HEIC, RAW): the grid shows a placeholder for those.
pub fn ensure_thumbnail(photo: &Path) -> Option<PathBuf> {
    if let Some(existing) = find_thumbnail(photo) {
        return Some(existing);
    }
    let target = own_thumbnail_path(photo)?;
    let img = image::open(photo).ok()?;
    let thumb = img.thumbnail(THUMB_SIZE, THUMB_SIZE);
    if let Some(dir) = target.parent() {
        std::fs::create_dir_all(dir).ok()?;
    }
    // Write to a temporary name first so a half-written file is never picked up.
    let tmp = target.with_extension("png.part");
    thumb
        .save_with_format(&tmp, image::ImageFormat::Png)
        .ok()?;
    std::fs::rename(&tmp, &target).ok()?;
    Some(target)
}

/// Resolves a batch on tokio's blocking pool.
pub async fn resolve_batch(paths: Vec<PathBuf>) -> Vec<(PathBuf, Option<PathBuf>)> {
    tokio::task::spawn_blocking(move || {
        paths
            .into_iter()
            .map(|p| {
                let t = ensure_thumbnail(&p);
                (p, t)
            })
            .collect()
    })
    .await
    .unwrap_or_default()
}
