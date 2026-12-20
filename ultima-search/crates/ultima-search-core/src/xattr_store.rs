//! Primary `user.ultima.*` extended-attribute storage with automatic SQLite
//! overflow/fallback (`metadata_store.db`) for non-xattr filesystems (FAT32, exFAT,
//! NTFS, SMB) and payloads exceeding 2 KB, keyed by `(device_id, inode)` + fast
//! `blake3` head/tail fingerprint so moved files relink cleanly.

use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use thiserror::Error;

/// Payloads larger than 2 KB automatically spill into `metadata_store.db`.
pub const XATTR_INLINE_LIMIT_BYTES: usize = 2048;

pub const XATTR_SUMMARY: &str = "user.ultima.summary";
pub const XATTR_TAGS: &str = "user.ultima.tags";
pub const XATTR_OBJECTS: &str = "user.ultima.objects";
pub const XATTR_PEOPLE: &str = "user.ultima.people";
pub const XATTR_OCR: &str = "user.ultima.ocr";
pub const XATTR_LOCATION: &str = "user.ultima.location";
pub const XATTR_SEASON: &str = "user.ultima.season";
pub const XATTR_HASH: &str = "user.ultima.hash";
pub const XATTR_TRANSCRIPT: &str = "user.ultima.transcript";

#[derive(Debug, Error)]
pub enum MetadataStoreError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("SQLite error: {0}")]
    Sql(#[from] rusqlite::Error),
    #[error("JSON serialization error: {0}")]
    Json(#[from] serde_json::Error),
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UltimaXattrs {
    pub summary: Option<String>,
    pub tags: Vec<String>,
    pub objects: Vec<String>,
    pub people: Vec<String>,
    pub ocr: Option<String>,
    pub location: Option<String>,
    pub season: Option<String>,
    pub hash: Option<String>,
    #[serde(default)]
    pub transcript: Option<String>,
}

fn merge_string_list_dedup(target: &mut Vec<String>, incoming: &[String]) {
    for item in incoming {
        let trimmed = item.trim();
        if trimmed.is_empty() {
            continue;
        }
        let exists = target.iter().any(|e| e.eq_ignore_ascii_case(trimmed));
        if !exists {
            target.push(trimmed.to_string());
        }
    }
}

impl UltimaXattrs {
    /// Merge non-empty fields from `patch` into `self` without wiping existing metadata.
    /// List fields (`tags`, `objects`, `people`) are deduplicated case-insensitively.
    pub fn merge_from(&mut self, patch: &UltimaXattrs) {
        if let Some(ref s) = patch.summary {
            if !s.trim().is_empty() {
                self.summary = Some(s.clone());
            }
        }
        merge_string_list_dedup(&mut self.tags, &patch.tags);
        merge_string_list_dedup(&mut self.objects, &patch.objects);
        merge_string_list_dedup(&mut self.people, &patch.people);
        if let Some(ref s) = patch.ocr {
            if !s.trim().is_empty() {
                self.ocr = Some(s.clone());
            }
        }
        if let Some(ref s) = patch.location {
            if !s.trim().is_empty() {
                self.location = Some(s.clone());
            }
        }
        if let Some(ref s) = patch.season {
            if !s.trim().is_empty() {
                self.season = Some(s.clone());
            }
        }
        if let Some(ref s) = patch.hash {
            if !s.trim().is_empty() {
                self.hash = Some(s.clone());
            }
        }
        if let Some(ref s) = patch.transcript {
            if !s.trim().is_empty() {
                self.transcript = Some(s.clone());
            }
        }
    }

    pub fn is_empty(&self) -> bool {
        self.summary.as_deref().map_or(true, |s| s.trim().is_empty())
            && self.tags.is_empty()
            && self.objects.is_empty()
            && self.people.is_empty()
            && self.ocr.as_deref().map_or(true, |s| s.trim().is_empty())
            && self.location.as_deref().map_or(true, |s| s.trim().is_empty())
            && self.season.as_deref().map_or(true, |s| s.trim().is_empty())
            && self.hash.as_deref().map_or(true, |s| s.trim().is_empty())
            && self.transcript.as_deref().map_or(true, |s| s.trim().is_empty())
    }
}

fn split_csv(raw: &str) -> Vec<String> {
    raw.split(',')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

/// Read native `user.ultima.*` extended attributes from `path` on Unix filesystems.
/// Returns `None` if unsupported or no `user.ultima.*` attributes are present.
#[cfg(unix)]
pub fn read_native_xattrs(path: &Path) -> Option<UltimaXattrs> {
    let get = |key: &str| -> Option<String> {
        xattr::get(path, key)
            .ok()
            .flatten()
            .and_then(|bytes| String::from_utf8(bytes).ok())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    };
    let attrs = UltimaXattrs {
        summary: get(XATTR_SUMMARY),
        tags: get(XATTR_TAGS).map(|s| split_csv(&s)).unwrap_or_default(),
        objects: get(XATTR_OBJECTS).map(|s| split_csv(&s)).unwrap_or_default(),
        people: get(XATTR_PEOPLE).map(|s| split_csv(&s)).unwrap_or_default(),
        ocr: get(XATTR_OCR),
        location: get(XATTR_LOCATION),
        season: get(XATTR_SEASON),
        hash: get(XATTR_HASH),
        transcript: get(XATTR_TRANSCRIPT),
    };
    if attrs.is_empty() {
        None
    } else {
        Some(attrs)
    }
}

#[cfg(not(unix))]
pub fn read_native_xattrs(_path: &Path) -> Option<UltimaXattrs> {
    None
}

/// Fast `blake3` head/tail fingerprint (first 64 KiB + last 64 KiB + total length)
/// used to detect real content edits and relink moved files across non-xattr volumes.
pub fn compute_head_tail_fingerprint(path: &Path) -> Result<String, std::io::Error> {
    const WINDOW: usize = 64 * 1024;
    let mut file = File::open(path)?;
    let len = file.metadata()?.len();
    let mut hasher = blake3::Hasher::new();
    hasher.update(&len.to_le_bytes());

    let mut buf = vec![0u8; WINDOW];
    let n = file.read(&mut buf)?;
    hasher.update(&buf[..n]);

    if len > WINDOW as u64 {
        let tail_start = len.saturating_sub(WINDOW as u64);
        file.seek(SeekFrom::Start(tail_start))?;
        let n_tail = file.read(&mut buf)?;
        hasher.update(&buf[..n_tail]);
    }

    Ok(hasher.finalize().to_hex().to_string())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileIdentity {
    pub device_id: u64,
    pub inode: u64,
}

#[cfg(unix)]
pub fn file_identity(path: &Path) -> Result<FileIdentity, std::io::Error> {
    use std::os::unix::fs::MetadataExt;
    let m = std::fs::metadata(path)?;
    Ok(FileIdentity {
        device_id: m.dev(),
        inode: m.ino(),
    })
}

#[cfg(not(unix))]
pub fn file_identity(_path: &Path) -> Result<FileIdentity, std::io::Error> {
    Ok(FileIdentity {
        device_id: 0,
        inode: 0,
    })
}

/// SQLite fallback & overflow store (`metadata_store.db`).
pub struct MetadataFallbackDb {
    conn: Connection,
}

impl MetadataFallbackDb {
    pub fn open(db_path: &Path) -> Result<Self, MetadataStoreError> {
        let conn = Connection::open(db_path)?;
        Self::init(conn)
    }

    pub fn open_in_memory() -> Result<Self, MetadataStoreError> {
        let conn = Connection::open_in_memory()?;
        Self::init(conn)
    }

    fn init(conn: Connection) -> Result<Self, MetadataStoreError> {
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;
             CREATE TABLE IF NOT EXISTS metadata_overflow (
                 device_id INTEGER NOT NULL,
                 inode INTEGER NOT NULL,
                 fingerprint TEXT NOT NULL,
                 last_path TEXT NOT NULL,
                 payload_json TEXT NOT NULL,
                 updated_at INTEGER NOT NULL,
                 PRIMARY KEY (device_id, inode)
             );
             CREATE INDEX IF NOT EXISTS idx_metadata_fingerprint
                 ON metadata_overflow(fingerprint);",
        )?;
        Ok(Self { conn })
    }

    /// Persist metadata to `xattr` where supported and under 2 KB, and always store
    /// overflow / non-xattr fallback records in `metadata_store.db`.
    pub fn save_for_file(
        &self,
        path: &Path,
        attrs: &UltimaXattrs,
    ) -> Result<(), MetadataStoreError> {
        let id = file_identity(path)?;
        let fp = match &attrs.hash {
            Some(h) if !h.is_empty() => h.clone(),
            _ => compute_head_tail_fingerprint(path)?,
        };

        let xattr_written = try_write_native_xattrs(path, attrs);
        let needs_overflow = !xattr_written
            || attrs.ocr.as_ref().map_or(false, |s| s.len() > XATTR_INLINE_LIMIT_BYTES)
            || attrs.summary.as_ref().map_or(false, |s| s.len() > XATTR_INLINE_LIMIT_BYTES)
            || attrs.transcript.as_ref().map_or(false, |s| s.len() > XATTR_INLINE_LIMIT_BYTES);

        if needs_overflow {
            let json = serde_json::to_string(attrs)?;
            let now = chrono::Utc::now().timestamp();
            self.conn.execute(
                "INSERT INTO metadata_overflow (device_id, inode, fingerprint, last_path, payload_json, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                 ON CONFLICT(device_id, inode) DO UPDATE SET
                     fingerprint = excluded.fingerprint,
                     last_path = excluded.last_path,
                     payload_json = excluded.payload_json,
                     updated_at = excluded.updated_at",
                params![
                    id.device_id as i64,
                    id.inode as i64,
                    fp,
                    path.to_string_lossy().to_string(),
                    json,
                    now
                ],
            )?;
        }
        Ok(())
    }

    /// Load merged metadata for `path` from SQLite overflow (by `(device_id, inode)` or
    /// `blake3` fingerprint) overlaid with any native `user.ultima.*` xattrs.
    pub fn load_for_file(&self, path: &Path) -> Option<UltimaXattrs> {
        let native = read_native_xattrs(path);
        let id = file_identity(path).ok();
        let fp = native
            .as_ref()
            .and_then(|n| n.hash.clone())
            .or_else(|| compute_head_tail_fingerprint(path).ok());

        let overflow = match (id, fp.as_deref()) {
            (Some(fid), Some(hash)) => self.load_fallback(fid, hash).ok().flatten(),
            (Some(fid), None) => self.load_fallback(fid, "").ok().flatten(),
            _ => None,
        };

        match (overflow, native) {
            (None, None) => None,
            (Some(o), None) => Some(o),
            (None, Some(n)) => Some(n),
            (Some(mut o), Some(n)) => {
                o.merge_from(&n);
                Some(o)
            }
        }
    }

    /// Read existing metadata, merge `patch` without clobbering earlier stages, and persist
    /// back to native `xattr` + SQLite overflow fallback.
    pub fn merge_and_save_for_file(
        &self,
        path: &Path,
        patch: &UltimaXattrs,
    ) -> Result<UltimaXattrs, MetadataStoreError> {
        let mut merged = self.load_for_file(path).unwrap_or_default();
        merged.merge_from(patch);
        self.save_for_file(path, &merged)?;
        Ok(merged)
    }

    /// Look up overflow metadata by `(device_id, inode)`, falling back to `blake3`
    /// head/tail fingerprint if the file was moved across directories or volumes.
    pub fn load_fallback(
        &self,
        id: FileIdentity,
        fingerprint: &str,
    ) -> Result<Option<UltimaXattrs>, MetadataStoreError> {
        let by_inode: Option<String> = self
            .conn
            .query_row(
                "SELECT payload_json FROM metadata_overflow WHERE device_id = ?1 AND inode = ?2",
                params![id.device_id as i64, id.inode as i64],
                |r| r.get(0),
            )
            .ok();

        if let Some(json) = by_inode {
            return Ok(Some(serde_json::from_str(&json)?));
        }

        if fingerprint.is_empty() {
            return Ok(None);
        }

        let by_fp: Option<String> = self
            .conn
            .query_row(
                "SELECT payload_json FROM metadata_overflow WHERE fingerprint = ?1 ORDER BY updated_at DESC LIMIT 1",
                params![fingerprint],
                |r| r.get(0),
            )
            .ok();

        match by_fp {
            Some(json) => Ok(Some(serde_json::from_str(&json)?)),
            None => Ok(None),
        }
    }
}

#[cfg(unix)]
fn try_write_native_xattrs(path: &Path, attrs: &UltimaXattrs) -> bool {
    let mut pairs: Vec<(&str, String)> = Vec::new();
    if let Some(s) = &attrs.summary {
        if s.len() <= XATTR_INLINE_LIMIT_BYTES {
            pairs.push((XATTR_SUMMARY, s.clone()));
        }
    }
    if !attrs.tags.is_empty() {
        pairs.push((XATTR_TAGS, attrs.tags.join(", ")));
    }
    if !attrs.objects.is_empty() {
        pairs.push((XATTR_OBJECTS, attrs.objects.join(", ")));
    }
    if !attrs.people.is_empty() {
        pairs.push((XATTR_PEOPLE, attrs.people.join(", ")));
    }
    if let Some(ocr) = &attrs.ocr {
        if ocr.len() <= 1024 {
            pairs.push((XATTR_OCR, ocr.clone()));
        }
    }
    if let Some(loc) = &attrs.location {
        pairs.push((XATTR_LOCATION, loc.clone()));
    }
    if let Some(season) = &attrs.season {
        pairs.push((XATTR_SEASON, season.clone()));
    }
    if let Some(hash) = &attrs.hash {
        pairs.push((XATTR_HASH, hash.clone()));
    }
    if let Some(transcript) = &attrs.transcript {
        if transcript.len() <= XATTR_INLINE_LIMIT_BYTES {
            pairs.push((XATTR_TRANSCRIPT, transcript.clone()));
        }
    }

    for (key, val) in pairs {
        if xattr::set(path, key, val.as_bytes()).is_err() {
            return false;
        }
    }
    true
}

#[cfg(not(unix))]
fn try_write_native_xattrs(_path: &Path, _attrs: &UltimaXattrs) -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn large_transcript_spills_to_overflow_db_and_roundtrips() {
        let dir = std::env::temp_dir().join(format!(
            "ultima_xattr_transcript_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("long_track.flac");
        std::fs::write(&file, b"fake-audio-data").unwrap();

        let big_transcript = "[00:00 - 00:05] ".to_string() + &"lyrics line ".repeat(350);
        assert!(big_transcript.len() > XATTR_INLINE_LIMIT_BYTES);

        let db = MetadataFallbackDb::open_in_memory().expect("in-memory db");
        let attrs = UltimaXattrs {
            transcript: Some(big_transcript.clone()),
            ..Default::default()
        };
        db.save_for_file(&file, &attrs).unwrap();
        let loaded = db.load_for_file(&file).expect("loaded overflow metadata");
        assert_eq!(loaded.transcript.as_deref(), Some(big_transcript.as_str()));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn fallback_db_relinks_by_blake3_fingerprint_after_move() {
        let db = MetadataFallbackDb::open_in_memory().expect("in-memory db");
        let attrs = UltimaXattrs {
            summary: Some("Chassis bracket v2 spec".into()),
            tags: vec!["engineering".into(), "cad".into()],
            location: Some("Prague".into()),
            hash: Some("deadbeef1234".into()),
            ..Default::default()
        };

        let json = serde_json::to_string(&attrs).unwrap();
        db.conn
            .execute(
                "INSERT INTO metadata_overflow (device_id, inode, fingerprint, last_path, payload_json, updated_at)
                 VALUES (1, 100, 'deadbeef1234', '/old/path.pdf', ?1, 1700000000)",
                params![json],
            )
            .unwrap();

        // Simulate file moved to a different inode on a FAT32 drive
        let loaded = db
            .load_fallback(FileIdentity { device_id: 2, inode: 999 }, "deadbeef1234")
            .unwrap()
            .expect("should relink via blake3 fingerprint");
        assert_eq!(loaded.tags, vec!["engineering", "cad"]);
        assert_eq!(loaded.location.as_deref(), Some("Prague"));
    }

    #[test]
    fn merges_metadata_stages_without_clobbering_existing_fields() {
        let mut base = UltimaXattrs {
            location: Some("Prague".into()),
            season: Some("autumn".into()),
            tags: vec!["engineering".into()],
            hash: Some("h1".into()),
            ..Default::default()
        };
        let tier1 = UltimaXattrs {
            people: vec!["Alex M.".into()],
            objects: vec!["bracket".into()],
            ocr: Some("SPEC-2026".into()),
            tags: vec!["Engineering".into(), "cad".into()],
            ..Default::default()
        };
        base.merge_from(&tier1);

        let tier2 = UltimaXattrs {
            summary: Some("Structural load test report.".into()),
            ..Default::default()
        };
        base.merge_from(&tier2);

        assert_eq!(base.location.as_deref(), Some("Prague"));
        assert_eq!(base.season.as_deref(), Some("autumn"));
        assert_eq!(base.hash.as_deref(), Some("h1"));
        assert_eq!(base.people, vec!["Alex M."]);
        assert_eq!(base.objects, vec!["bracket"]);
        assert_eq!(base.ocr.as_deref(), Some("SPEC-2026"));
        assert_eq!(base.summary.as_deref(), Some("Structural load test report."));
        assert_eq!(base.tags, vec!["engineering", "cad"]);
    }

    #[test]
    fn merge_and_save_preserves_across_writes_on_temp_file() {
        let path = std::env::temp_dir().join(format!("ultima_xattr_merge_{}.txt", std::process::id()));
        std::fs::write(&path, b"hello ultima metadata").unwrap();
        let db = MetadataFallbackDb::open_in_memory().unwrap();

        let classic = UltimaXattrs {
            season: Some("summer".into()),
            location: Some("Vienna".into()),
            ..Default::default()
        };
        db.merge_and_save_for_file(&path, &classic).unwrap();

        let tier1 = UltimaXattrs {
            tags: vec!["travel".into()],
            objects: vec!["dog".into()],
            ..Default::default()
        };
        let merged = db.merge_and_save_for_file(&path, &tier1).unwrap();
        assert_eq!(merged.season.as_deref(), Some("summer"));
        assert_eq!(merged.location.as_deref(), Some("Vienna"));
        assert_eq!(merged.tags, vec!["travel"]);
        assert_eq!(merged.objects, vec!["dog"]);

        let reloaded = db.load_for_file(&path).unwrap();
        assert_eq!(reloaded.location.as_deref(), Some("Vienna"));
        assert_eq!(reloaded.objects, vec!["dog"]);

        let _ = std::fs::remove_file(&path);
    }
}
