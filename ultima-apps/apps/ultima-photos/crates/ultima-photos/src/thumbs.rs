//! Finds or makes grid thumbnails off the UI thread.

use image::{DynamicImage, ImageDecoder, ImageReader};
use std::path::{Path, PathBuf};
use std::process::Command;
use ultima_photos_core::thumbnails::{find_thumbnail, own_thumbnail_path};

pub const THUMB_SIZE: u32 = 256;
/// Photos handled per background batch, so the grid fills in as it goes.
pub const BATCH: usize = 24;

/// Kinds the `image` crate cannot decode; libheif's tools do (photos of iPhones).
const FOREIGN: [&str; 3] = ["heic", "heif", "avif"];

pub fn is_foreign(photo: &Path) -> bool {
    photo
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| FOREIGN.contains(&e.to_ascii_lowercase().as_str()))
}

/// The picture the right way up: phones store photos lying on their side and only note how to turn them.
fn read(photo: &Path) -> Option<DynamicImage> {
    let mut decoder = ImageReader::open(photo).ok()?.with_guessed_format().ok()?.into_decoder().ok()?;
    let turn = decoder.orientation().ok();
    let mut img = DynamicImage::from_decoder(decoder).ok()?;
    if let Some(turn) = turn {
        img.apply_orientation(turn);
    }
    Some(img)
}

/// The whole picture as a JPEG that can be drawn. Only the last one is kept: they are large.
pub fn convert(photo: &Path) -> Option<PathBuf> {
    let dir = own_thumbnail_path(photo)?.parent()?.with_file_name("shown");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).ok()?;
    let target = dir.join(own_thumbnail_path(photo)?.with_extension("jpg").file_name()?);
    let done = Command::new("heif-dec").args(["-q", "90"]).arg(photo).arg(&target).output().ok()?;
    (done.status.success() && target.exists()).then_some(target)
}

/// An existing thumbnail, or a new one in Ultima Photos' cache. `None` for formats nothing
/// here can decode (RAW): the grid shows a placeholder for those.
pub fn ensure_thumbnail(photo: &Path) -> Option<PathBuf> {
    if let Some(existing) = find_thumbnail(photo) {
        return Some(existing);
    }
    let target = own_thumbnail_path(photo)?;
    if let Some(dir) = target.parent() {
        std::fs::create_dir_all(dir).ok()?;
    }
    // Write to a temporary name first so a half-written file is never picked up.
    let tmp = target.with_extension("part.png");
    if is_foreign(photo) {
        let size = THUMB_SIZE.to_string();
        let done = Command::new("heif-thumbnailer").args(["-s", &size]).arg(photo).arg(&tmp).output().ok()?;
        if !done.status.success() {
            return None;
        }
    } else {
        read(photo)?
            .thumbnail(THUMB_SIZE, THUMB_SIZE)
            .save_with_format(&tmp, image::ImageFormat::Png)
            .ok()?;
    }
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
