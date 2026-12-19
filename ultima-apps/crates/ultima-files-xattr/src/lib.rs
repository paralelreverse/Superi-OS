//! `user.ultima.*` extended attributes for Ultima Files (the `cosmic-files` fork) and
//! the Metadata & `xattr` Inspector pane.
//!
//! Attribute layout (all values UTF-8):
//! - `user.ultima.tags`: comma-separated tag names, e.g. `engineering, cad, draft`.
//! - `user.ultima.summary`: AI summary text (written by `ultima-enrichd`, Phase 4).
//! - `user.ultima.location`: human-readable place name from the offline GeoNames lookup.
//! - `user.ultima.geo`: `lat,lon` in decimal degrees.
//! - `user.ultima.season`: `spring` / `summer` / `autumn` / `winter`.
//! - `user.ultima.blake3`: content hash recorded by the indexer.
//!
//! On filesystems without xattr support (FAT32/exFAT/NTFS through some drivers) reads
//! return nothing and writes return the OS error; `ultima-searchd` keeps a SQLite
//! fallback for those (Phase 4).

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

pub mod hash;
pub mod registry;
pub mod season;
pub mod tags;

pub use hash::{blake3_file, blake3_file_cancellable, short_hash};
pub use registry::{TagEntry, TagRegistry};
pub use season::{Hemisphere, Season};
pub use tags::{format_tags, parse_tags, read_tags, write_tags};

pub const ULTIMA_XATTR_PREFIX: &str = "user.ultima.";
pub const XATTR_TAGS: &str = "user.ultima.tags";
pub const XATTR_SUMMARY: &str = "user.ultima.summary";
pub const XATTR_LOCATION: &str = "user.ultima.location";
pub const XATTR_GEO: &str = "user.ultima.geo";
pub const XATTR_SEASON: &str = "user.ultima.season";
pub const XATTR_BLAKE3: &str = "user.ultima.blake3";

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct XattrInspectorPane {
    pub path: String,
    pub attributes: BTreeMap<String, String>,
}

impl XattrInspectorPane {
    pub fn get(&self, name: &str) -> Option<&str> {
        self.attributes
            .get(name)
            .map(String::as_str)
            .filter(|v| !v.trim().is_empty())
    }

    pub fn tags(&self) -> Vec<String> {
        self.get(XATTR_TAGS).map(parse_tags).unwrap_or_default()
    }

    /// `(lat, lon)` from `user.ultima.geo`, if present and well formed.
    pub fn geo(&self) -> Option<(f64, f64)> {
        let (lat, lon) = self.get(XATTR_GEO)?.split_once(',')?;
        let lat: f64 = lat.trim().parse().ok()?;
        let lon: f64 = lon.trim().parse().ok()?;
        ((-90.0..=90.0).contains(&lat) && (-180.0..=180.0).contains(&lon)).then_some((lat, lon))
    }
}

/// Names of all `user.ultima.*` attributes on `path`.
#[cfg(unix)]
fn ultima_xattr_names(path: &Path) -> std::io::Result<Vec<String>> {
    Ok(xattr::list(path)?
        .filter_map(|name| name.to_str().map(str::to_owned))
        .filter(|key| key.starts_with(ULTIMA_XATTR_PREFIX))
        .collect())
}

#[cfg(unix)]
pub fn inspect_ultima_xattrs(path: &Path) -> std::io::Result<XattrInspectorPane> {
    let mut attributes = BTreeMap::new();
    for key in ultima_xattr_names(path)? {
        if let Ok(Some(val)) = xattr::get(path, &key) {
            attributes.insert(key, String::from_utf8_lossy(&val).to_string());
        }
    }
    Ok(XattrInspectorPane {
        path: path.to_string_lossy().to_string(),
        attributes,
    })
}

#[cfg(not(unix))]
pub fn inspect_ultima_xattrs(path: &Path) -> std::io::Result<XattrInspectorPane> {
    Ok(XattrInspectorPane {
        path: path.to_string_lossy().to_string(),
        attributes: BTreeMap::new(),
    })
}

/// Read one attribute as UTF-8 text. `Ok(None)` when it is not set.
#[cfg(unix)]
pub fn get_xattr(path: &Path, name: &str) -> std::io::Result<Option<String>> {
    Ok(xattr::get(path, name)?.map(|v| String::from_utf8_lossy(&v).into_owned()))
}

#[cfg(not(unix))]
pub fn get_xattr(_path: &Path, _name: &str) -> std::io::Result<Option<String>> {
    Ok(None)
}

/// Set one attribute, or remove it when `value` is `None`. Removing a missing attribute is not an error.
#[cfg(unix)]
pub fn set_xattr(path: &Path, name: &str, value: Option<&str>) -> std::io::Result<()> {
    match value {
        Some(value) => xattr::set(path, name, value.as_bytes()),
        None => match xattr::remove(path, name) {
            Ok(()) => Ok(()),
            Err(err) if xattr_missing(&err) => Ok(()),
            Err(err) => Err(err),
        },
    }
}

#[cfg(not(unix))]
pub fn set_xattr(_path: &Path, _name: &str, _value: Option<&str>) -> std::io::Result<()> {
    Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "extended attributes are not supported on this platform",
    ))
}

#[cfg(unix)]
fn xattr_missing(err: &std::io::Error) -> bool {
    // ENODATA on Linux, ENOATTR (== ENODATA) elsewhere.
    #[cfg(target_os = "linux")]
    const ENODATA: i32 = 61;
    #[cfg(not(target_os = "linux"))]
    const ENODATA: i32 = 93;
    err.raw_os_error() == Some(ENODATA)
}

/// Copy every `user.ultima.*` attribute from `src` onto `dst` (both must exist).
///
/// Returns how many attributes were copied. Attributes the destination filesystem
/// refuses are skipped; the first such error is returned only when nothing was copied.
#[cfg(unix)]
pub fn copy_ultima_xattrs(src: &Path, dst: &Path) -> std::io::Result<usize> {
    let mut copied = 0;
    let mut first_err = None;
    for key in ultima_xattr_names(src)? {
        let Ok(Some(value)) = xattr::get(src, &key) else {
            continue;
        };
        match xattr::set(dst, &key, &value) {
            Ok(()) => copied += 1,
            Err(err) => {
                first_err.get_or_insert(err);
            }
        }
    }
    match first_err {
        Some(err) if copied == 0 => Err(err),
        _ => Ok(copied),
    }
}

#[cfg(not(unix))]
pub fn copy_ultima_xattrs(_src: &Path, _dst: &Path) -> std::io::Result<usize> {
    Ok(0)
}

/// Copy a file while preserving all `user.ultima.*` extended attributes.
pub fn copy_with_ultima_xattrs(src: &Path, dst: &Path) -> std::io::Result<u64> {
    let bytes = fs::copy(src, dst)?;
    let _ = copy_ultima_xattrs(src, dst);
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inspector_serializes_cleanly_for_ui_pane() {
        let mut pane = XattrInspectorPane {
            path: "/home/alex/Downloads/chassis_bracket_v2.fcstd".into(),
            attributes: BTreeMap::new(),
        };
        pane.attributes
            .insert("user.ultima.tags".into(), "engineering, cad, draft".into());
        let json = serde_json::to_string(&pane).unwrap();
        assert!(json.contains("user.ultima.tags"));
        assert_eq!(pane.tags(), vec!["engineering", "cad", "draft"]);
    }

    #[test]
    fn geo_parses_and_validates() {
        let mut pane = XattrInspectorPane::default();
        pane.attributes.insert(XATTR_GEO.into(), "-33.87, 151.21".into());
        assert_eq!(pane.geo(), Some((-33.87, 151.21)));
        pane.attributes.insert(XATTR_GEO.into(), "95,10".into());
        assert_eq!(pane.geo(), None);
        pane.attributes.insert(XATTR_GEO.into(), "nonsense".into());
        assert_eq!(pane.geo(), None);
    }

    #[test]
    fn blank_values_read_as_missing() {
        let mut pane = XattrInspectorPane::default();
        pane.attributes.insert(XATTR_SUMMARY.into(), "  ".into());
        assert_eq!(pane.get(XATTR_SUMMARY), None);
    }

    /// Runs where the temp dir supports user xattrs (tmpfs/ext4/btrfs); skips otherwise.
    #[cfg(target_os = "linux")]
    #[test]
    fn copy_preserves_ultima_xattrs_only() {
        let dir = std::env::temp_dir().join(format!("ultima-xattr-test-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let src = dir.join("src.txt");
        let dst = dir.join("dst.txt");
        fs::write(&src, b"hello").unwrap();
        if xattr::set(&src, XATTR_TAGS, b"a, b").is_err() {
            eprintln!("temp dir has no user xattr support; skipping");
            let _ = fs::remove_dir_all(&dir);
            return;
        }
        xattr::set(&src, "user.other", b"keep-out").unwrap();
        copy_with_ultima_xattrs(&src, &dst).unwrap();
        assert_eq!(read_tags(&dst).unwrap(), vec!["a", "b"]);
        assert!(xattr::get(&dst, "user.other").unwrap().is_none());

        write_tags(&dst, &[]).unwrap();
        assert!(get_xattr(&dst, XATTR_TAGS).unwrap().is_none());
        let _ = fs::remove_dir_all(&dir);
    }
}
