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
            || attrs.summary.as_ref().map_or(false, |s| s.len() > XATTR_INLINE_LIMIT_BYTES);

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
}
