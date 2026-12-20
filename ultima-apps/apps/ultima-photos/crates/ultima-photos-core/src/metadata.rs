//! `user.ultima.*` extended attributes, as written by the Phase 4 indexer
//! (`ultima-search/crates/ultima-search-core/src/xattr_store.rs`).
//!
//! Lists (`tags`, `objects`, `people`) are stored as one string joined with `", "`.
//! `location`, `season`, `summary` and `hash` are plain strings. Ultima Photos adds one
//! key of its own, `user.ultima.favorite` (`"1"` when set).

use serde::{Deserialize, Serialize};
use std::path::Path;

pub const XATTR_PREFIX: &str = "user.ultima.";
pub const XATTR_SUMMARY: &str = "user.ultima.summary";
pub const XATTR_TAGS: &str = "user.ultima.tags";
pub const XATTR_OBJECTS: &str = "user.ultima.objects";
pub const XATTR_PEOPLE: &str = "user.ultima.people";
pub const XATTR_LOCATION: &str = "user.ultima.location";
pub const XATTR_SEASON: &str = "user.ultima.season";
pub const XATTR_HASH: &str = "user.ultima.hash";
pub const XATTR_FAVORITE: &str = "user.ultima.favorite";

/// The `user.ultima.*` metadata of one photo.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct UltimaMetadata {
    pub summary: Option<String>,
    pub tags: Vec<String>,
    /// YOLO object classes (`dog`, `car`, `screw`, ...).
    pub objects: Vec<String>,
    /// Names of recognised faces, matched against Contacts.
    pub people: Vec<String>,
    /// Offline GeoNames place, e.g. `Venice Beach, CA`.
    pub location: Option<String>,
    pub season: Option<String>,
    pub hash: Option<String>,
    pub favorite: bool,
}

impl UltimaMetadata {
    /// Builds the metadata from raw `(name, value)` attribute pairs. Names outside
    /// `user.ultima.*` and unknown keys are ignored.
    pub fn from_attributes<'a, I>(attrs: I) -> Self
    where
        I: IntoIterator<Item = (&'a str, &'a [u8])>,
    {
        let mut meta = Self::default();
        for (name, raw) in attrs {
            let value = String::from_utf8_lossy(raw);
            let value = value.trim_matches(|c: char| c == '\0' || c.is_whitespace());
            match name {
                XATTR_SUMMARY => meta.summary = non_empty(value),
                XATTR_TAGS => meta.tags = parse_list(value),
                XATTR_OBJECTS => meta.objects = parse_objects(value),
                XATTR_PEOPLE => meta.people = parse_list(value),
                XATTR_LOCATION => meta.location = non_empty(value),
                XATTR_SEASON => meta.season = non_empty(value),
                XATTR_HASH => meta.hash = non_empty(value),
                XATTR_FAVORITE => meta.favorite = parse_bool(value),
                _ => {}
            }
        }
        // A plain "favorite" tag also counts, so tags set in Files show up here.
        if meta
            .tags
            .iter()
            .any(|t| t.eq_ignore_ascii_case("favorite") || t.eq_ignore_ascii_case("favourite"))
        {
            meta.favorite = true;
        }
        meta
    }

    /// True when the indexer has written anything about faces, objects, places or tags.
    pub fn has_index_data(&self) -> bool {
        !self.tags.is_empty()
            || !self.objects.is_empty()
            || !self.people.is_empty()
            || self.location.is_some()
            || self.summary.is_some()
    }

    /// Fills the fields that are still empty from `other` (used for the SQLite fallback).
    pub fn fill_missing_from(&mut self, other: &UltimaMetadata) {
        if self.summary.is_none() {
            self.summary = other.summary.clone();
        }
        if self.tags.is_empty() {
            self.tags = other.tags.clone();
        }
        if self.objects.is_empty() {
            self.objects = other.objects.clone();
        }
        if self.people.is_empty() {
            self.people = other.people.clone();
        }
        if self.location.is_none() {
            self.location = other.location.clone();
        }
        if self.season.is_none() {
            self.season = other.season.clone();
        }
        if self.hash.is_none() {
            self.hash = other.hash.clone();
        }
        self.favorite |= other.favorite;
    }
}

fn non_empty(value: &str) -> Option<String> {
    let v = value.trim();
    (!v.is_empty()).then(|| v.to_string())
}

fn parse_bool(value: &str) -> bool {
    matches!(
        value.trim().to_ascii_lowercase().as_str(),
        "1" | "true" | "yes" | "on"
    )
}

/// Parses a list value. Accepts the indexer's `"a, b, c"`, `;` or newline separators, and a
/// JSON array of strings. Trims entries, drops empty ones and duplicates (case-insensitive,
/// first spelling wins).
pub fn parse_list(raw: &str) -> Vec<String> {
    let raw = raw.trim();
    let items: Vec<String> = if raw.starts_with('[') {
        match serde_json::from_str::<Vec<String>>(raw) {
            Ok(v) => v,
            Err(_) => split_list(raw.trim_start_matches('[').trim_end_matches(']')),
        }
    } else {
        split_list(raw)
    };

    let mut out: Vec<String> = Vec::with_capacity(items.len());
    for item in items {
        let item = item.trim().trim_matches('"').trim();
        if item.is_empty() {
            continue;
        }
        if !out.iter().any(|o| o.eq_ignore_ascii_case(item)) {
            out.push(item.to_string());
        }
    }
    out
}

fn split_list(raw: &str) -> Vec<String> {
    raw.split([',', ';', '\n'])
        .map(|s| s.to_string())
        .collect()
}

/// Object lists may carry detector confidences (`dog:0.92`, `dog (0.92)`); those are dropped.
pub fn parse_objects(raw: &str) -> Vec<String> {
    let cleaned: Vec<String> = parse_list(raw)
        .into_iter()
        .map(|o| strip_confidence(&o).to_string())
        .collect();
    let mut out: Vec<String> = Vec::with_capacity(cleaned.len());
    for o in cleaned {
        if !o.is_empty() && !out.iter().any(|x| x.eq_ignore_ascii_case(&o)) {
            out.push(o);
        }
    }
    out
}

fn strip_confidence(item: &str) -> &str {
    let item = item.trim();
    if let Some((name, conf)) = item.rsplit_once(':') {
        if conf.trim().parse::<f32>().is_ok() {
            return name.trim();
        }
    }
    if let Some(open) = item.rfind(" (") {
        if item.ends_with(')') && item[open + 2..item.len() - 1].trim().parse::<f32>().is_ok() {
            return item[..open].trim();
        }
    }
    item
}

/// Reads the `user.ultima.*` attributes of `path`. Returns empty metadata on systems or
/// filesystems without extended attributes.
#[cfg(unix)]
pub fn read_xattrs(path: &Path) -> std::io::Result<UltimaMetadata> {
    let mut pairs: Vec<(String, Vec<u8>)> = Vec::new();
    for name in xattr::list(path)? {
        let key = name.to_string_lossy().to_string();
        if key.starts_with(XATTR_PREFIX) {
            if let Ok(Some(value)) = xattr::get(path, &key) {
                pairs.push((key, value));
            }
        }
    }
    Ok(UltimaMetadata::from_attributes(
        pairs.iter().map(|(k, v)| (k.as_str(), v.as_slice())),
    ))
}

#[cfg(not(unix))]
pub fn read_xattrs(_path: &Path) -> std::io::Result<UltimaMetadata> {
    Ok(UltimaMetadata::default())
}

/// Sets or clears `user.ultima.favorite` on the file.
#[cfg(unix)]
pub fn write_favorite_xattr(path: &Path, favorite: bool) -> std::io::Result<()> {
    if favorite {
        xattr::set(path, XATTR_FAVORITE, b"1")
    } else {
        match xattr::remove(path, XATTR_FAVORITE) {
            Ok(()) => Ok(()),
            // Nothing to remove.
            Err(e) if e.raw_os_error() == Some(61) || e.kind() == std::io::ErrorKind::NotFound => {
                Ok(())
            }
            Err(e) => Err(e),
        }
    }
}

#[cfg(not(unix))]
pub fn write_favorite_xattr(_path: &Path, _favorite: bool) -> std::io::Result<()> {
    Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "extended attributes are not supported on this platform",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn meta(pairs: &[(&str, &str)]) -> UltimaMetadata {
        UltimaMetadata::from_attributes(pairs.iter().map(|(k, v)| (*k, v.as_bytes())))
    }

    #[test]
    fn reads_indexer_attributes() {
        let m = meta(&[
            ("user.ultima.tags", "beach, sunset, summer"),
            ("user.ultima.objects", "dog, surfboard"),
            ("user.ultima.people", "Alex Rivera, Sam"),
            ("user.ultima.location", "Venice Beach, CA"),
            ("user.ultima.season", "summer"),
            ("user.ultima.hash", "deadbeef"),
            ("user.ultima.summary", "Dog running on the beach at sunset"),
        ]);
        assert_eq!(m.tags, vec!["beach", "sunset", "summer"]);
        assert_eq!(m.objects, vec!["dog", "surfboard"]);
        assert_eq!(m.people, vec!["Alex Rivera", "Sam"]);
        // The location keeps its comma: it is one place, not a list.
        assert_eq!(m.location.as_deref(), Some("Venice Beach, CA"));
        assert_eq!(m.season.as_deref(), Some("summer"));
        assert_eq!(m.hash.as_deref(), Some("deadbeef"));
        assert!(m.has_index_data());
        assert!(!m.favorite);
    }

    #[test]
    fn ignores_foreign_and_unknown_keys() {
        let m = meta(&[
            ("user.xdg.tags", "beach"),
            ("user.ultima.ocr", "some text"),
            ("security.selinux", "x"),
        ]);
        assert_eq!(m, UltimaMetadata::default());
        assert!(!m.has_index_data());
    }

    #[test]
    fn list_parsing_handles_separators_json_and_duplicates() {
        assert_eq!(parse_list(" a ,b,, A ;c\nd "), vec!["a", "b", "c", "d"]);
        assert_eq!(parse_list(r#"["Alex", "Sam", "alex"]"#), vec!["Alex", "Sam"]);
        assert_eq!(parse_list(""), Vec::<String>::new());
        assert_eq!(parse_list("   "), Vec::<String>::new());
    }

    #[test]
    fn object_confidences_are_dropped() {
        assert_eq!(
            parse_objects("dog:0.92, car (0.81), bolt, Dog:0.5"),
            vec!["dog", "car", "bolt"]
        );
        // A colon that is not a confidence stays.
        assert_eq!(parse_objects("model:x"), vec!["model:x"]);
    }

    #[test]
    fn favorite_from_own_key_or_tag() {
        assert!(meta(&[("user.ultima.favorite", "1")]).favorite);
        assert!(meta(&[("user.ultima.favorite", "true\0")]).favorite);
        assert!(!meta(&[("user.ultima.favorite", "0")]).favorite);
        assert!(meta(&[("user.ultima.tags", "trip, Favorite")]).favorite);
    }

    #[test]
    fn trailing_nul_and_whitespace_are_trimmed() {
        let m = meta(&[("user.ultima.location", " Prague\0"), ("user.ultima.summary", "  ")]);
        assert_eq!(m.location.as_deref(), Some("Prague"));
        assert_eq!(m.summary, None);
    }

    #[test]
    fn fill_missing_keeps_existing_values() {
        let mut a = meta(&[("user.ultima.location", "Prague")]);
        let b = meta(&[
            ("user.ultima.location", "Brno"),
            ("user.ultima.people", "Sam"),
            ("user.ultima.favorite", "1"),
        ]);
        a.fill_missing_from(&b);
        assert_eq!(a.location.as_deref(), Some("Prague"));
        assert_eq!(a.people, vec!["Sam"]);
        assert!(a.favorite);
    }

    #[cfg(unix)]
    #[test]
    fn reads_real_xattrs_when_the_filesystem_supports_them() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("photo.jpg");
        std::fs::write(&path, b"not really a jpeg").unwrap();
        if xattr::set(&path, XATTR_PEOPLE, b"Sam, Alex").is_err() {
            // tmpfs without user xattrs: nothing to check here.
            return;
        }
        xattr::set(&path, XATTR_LOCATION, b"Venice Beach, CA").unwrap();
        let m = read_xattrs(&path).unwrap();
        assert_eq!(m.people, vec!["Sam", "Alex"]);
        assert_eq!(m.location.as_deref(), Some("Venice Beach, CA"));

        write_favorite_xattr(&path, true).unwrap();
        assert!(read_xattrs(&path).unwrap().favorite);
        write_favorite_xattr(&path, false).unwrap();
        assert!(!read_xattrs(&path).unwrap().favorite);
        // Clearing twice is fine.
        write_favorite_xattr(&path, false).unwrap();
    }
}
