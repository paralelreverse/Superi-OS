//! Thumbnail lookup. Uses the shared freedesktop cache (`~/.cache/thumbnails/{large,normal}`)
//! when another app already made one, else Ultima Photos' own cache
//! (`~/.cache/ultima/photos/thumbnails`). Both are named by the MD5 of the file URI.

use md5::{Digest, Md5};
use std::path::{Path, PathBuf};

/// `file:///home/a%20b/x.jpg`, percent-encoding everything but unreserved characters and `/`.
pub fn file_uri(path: &Path) -> String {
    let raw = path.to_string_lossy();
    let mut uri = String::from("file://");
    for b in raw.as_bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b'/' => {
                uri.push(*b as char)
            }
            _ => uri.push_str(&format!("%{b:02X}")),
        }
    }
    uri
}

/// `<md5 of the URI>.png`, as the thumbnail spec names files.
pub fn thumbnail_name(path: &Path) -> String {
    let digest = Md5::digest(file_uri(path).as_bytes());
    let hex: String = digest.iter().map(|b| format!("{b:02x}")).collect();
    format!("{hex}.png")
}

pub fn freedesktop_dirs() -> Vec<PathBuf> {
    let Some(cache) = dirs::cache_dir() else {
        return Vec::new();
    };
    ["x-large", "large", "normal"]
        .iter()
        .map(|s| cache.join("thumbnails").join(s))
        .collect()
}

pub fn own_cache_dir() -> Option<PathBuf> {
    dirs::cache_dir().map(|c| c.join("ultima/photos/thumbnails"))
}

/// An existing thumbnail at least as new as the photo, if any.
pub fn find_thumbnail(path: &Path) -> Option<PathBuf> {
    let name = thumbnail_name(path);
    let photo_mtime = std::fs::metadata(path).and_then(|m| m.modified()).ok();
    freedesktop_dirs()
        .into_iter()
        .chain(own_cache_dir())
        .map(|d| d.join(&name))
        .find(|t| match (std::fs::metadata(t).and_then(|m| m.modified()), photo_mtime) {
            (Ok(thumb), Some(photo)) => thumb >= photo,
            (Ok(_), None) => true,
            _ => false,
        })
}

/// Where Ultima Photos writes a new thumbnail for `path`.
pub fn own_thumbnail_path(path: &Path) -> Option<PathBuf> {
    own_cache_dir().map(|d| d.join(thumbnail_name(path)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uri_and_name_follow_the_thumbnail_spec() {
        // Example from the freedesktop thumbnail specification.
        let p = Path::new("/home/jens/photos/me.png");
        assert_eq!(file_uri(p), "file:///home/jens/photos/me.png");
        assert_eq!(thumbnail_name(p), "c6ee772d9e49320e97ec29a7eb5b1697.png");
    }

    #[test]
    fn uri_escapes_spaces_and_unicode() {
        assert_eq!(
            file_uri(Path::new("/home/a b/č.jpg")),
            "file:///home/a%20b/%C4%8D.jpg"
        );
    }
}
