//! Tag reading with `lofty`: library metadata while scanning, and cover art plus embedded
//! lyrics when a track starts playing.

use crate::library::{TagInfo, TagReader, Track};
use lofty::picture::PictureType;
use lofty::prelude::*;
use lofty::tag::Tag;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};

pub struct LoftyReader;

fn best_tag(file: &lofty::file::TaggedFile) -> Option<&Tag> {
    file.primary_tag().or_else(|| file.first_tag())
}

impl TagReader for LoftyReader {
    fn read(&self, path: &Path) -> Option<TagInfo> {
        let file = lofty::read_from_path(path).ok()?;
        let duration = file.properties().duration().as_millis() as u64;
        let mut info = TagInfo {
            duration_ms: (duration > 0).then_some(duration),
            ..TagInfo::default()
        };
        if let Some(tag) = best_tag(&file) {
            info.title = tag.title().map(|s| s.into_owned());
            info.artist = tag.artist().map(|s| s.into_owned());
            info.album = tag.album().map(|s| s.into_owned());
            info.album_artist = tag.get_string(ItemKey::AlbumArtist).map(str::to_string);
            info.track_no = tag.track();
            info.disc_no = tag.disk();
            info.year = tag.date().map(|d| u32::from(d.year));
            info.has_embedded_art = !tag.pictures().is_empty();
        }
        Some(info)
    }
}

/// What the player needs beyond the library entry when a track starts.
#[derive(Debug, Clone, Default)]
pub struct TrackExtras {
    pub art_bytes: Option<Vec<u8>>,
    /// A file holding the art, for MPRIS `mpris:artUrl`.
    pub art_file: Option<PathBuf>,
    pub embedded_lyrics: Option<String>,
}

fn cache_dir() -> PathBuf {
    dirs::cache_dir()
        .unwrap_or_else(|| PathBuf::from("/tmp"))
        .join("ultima-music/art")
}

/// Read embedded art and lyrics; fall back to the folder's cover image.
pub fn load_extras(track: &Track) -> TrackExtras {
    let mut extras = TrackExtras::default();
    if let Ok(file) = lofty::read_from_path(&track.path) {
        if let Some(tag) = best_tag(&file) {
            extras.embedded_lyrics = tag
                .get_string(ItemKey::Lyrics)
                .or_else(|| tag.get_string(ItemKey::UnsyncLyrics))
                .map(str::to_string)
                .filter(|l| !l.trim().is_empty());
            let pictures = tag.pictures();
            let picture = pictures
                .iter()
                .find(|p| p.pic_type() == PictureType::CoverFront)
                .or_else(|| pictures.first());
            if let Some(p) = picture {
                extras.art_bytes = Some(p.data().to_vec());
            }
        }
    }

    if let Some(bytes) = &extras.art_bytes {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        track.path.hash(&mut h);
        bytes.len().hash(&mut h);
        let path = cache_dir().join(format!("{:016x}.img", h.finish()));
        if path.is_file()
            || std::fs::create_dir_all(cache_dir())
                .and_then(|_| std::fs::write(&path, bytes))
                .is_ok()
        {
            extras.art_file = Some(path);
        }
    } else if let Some(folder) = &track.folder_art {
        extras.art_bytes = std::fs::read(folder).ok();
        extras.art_file = Some(folder.clone());
    }
    extras
}
