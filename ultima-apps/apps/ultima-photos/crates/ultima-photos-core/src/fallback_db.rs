//! Read-only access to `ultima-searchd`'s `metadata_store.db`
//! (`~/.local/share/ultima/search/metadata_store.db`). The indexer stores metadata there for
//! files on volumes without extended attributes (FAT32, exFAT, NTFS, SMB) and for payloads
//! too large for an xattr. Rows are keyed by `(device_id, inode)`; `last_path` is the path
//! the file had when it was indexed.

use crate::metadata::{parse_list, parse_objects, UltimaMetadata};
use rusqlite::{params, Connection, OpenFlags, OptionalExtension};
use serde::Deserialize;
use std::path::{Path, PathBuf};

/// Mirrors `UltimaXattrs` in `ultima-search-core` (JSON in `payload_json`).
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Payload {
    summary: Option<String>,
    tags: Vec<String>,
    objects: Vec<String>,
    people: Vec<String>,
    location: Option<String>,
    season: Option<String>,
    hash: Option<String>,
}

impl From<Payload> for UltimaMetadata {
    fn from(p: Payload) -> Self {
        // Reuse the xattr list cleaning so both sources look the same.
        let clean = |v: Vec<String>| parse_list(&v.join(","));
        let favorite = p
            .tags
            .iter()
            .any(|t| t.eq_ignore_ascii_case("favorite") || t.eq_ignore_ascii_case("favourite"));
        UltimaMetadata {
            summary: p.summary.filter(|s| !s.trim().is_empty()),
            tags: clean(p.tags),
            objects: parse_objects(&p.objects.join(",")),
            people: clean(p.people),
            location: p.location.filter(|s| !s.trim().is_empty()),
            season: p.season.filter(|s| !s.trim().is_empty()),
            hash: p.hash.filter(|s| !s.trim().is_empty()),
            favorite,
        }
    }
}

pub struct FallbackDb {
    conn: Connection,
}

impl FallbackDb {
    pub fn default_path() -> Option<PathBuf> {
        dirs::data_local_dir().map(|d| d.join("ultima/search/metadata_store.db"))
    }

    /// Opens the indexer's database if it exists. Never creates it.
    pub fn open_default() -> Option<Self> {
        let path = Self::default_path()?;
        if !path.exists() {
            return None;
        }
        match Self::open(&path) {
            Ok(db) => Some(db),
            Err(e) => {
                tracing::warn!(?path, error = %e, "cannot open metadata_store.db");
                None
            }
        }
    }

    pub fn open(path: &Path) -> rusqlite::Result<Self> {
        let conn = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        Ok(Self { conn })
    }

    /// Metadata for `path`, by inode first, then by the path it was indexed under.
    pub fn lookup(&self, path: &Path) -> Option<UltimaMetadata> {
        let json = self.lookup_by_inode(path).or_else(|| {
            self.conn
                .query_row(
                    "SELECT payload_json FROM metadata_overflow WHERE last_path = ?1 ORDER BY updated_at DESC LIMIT 1",
                    params![path.to_string_lossy().to_string()],
                    |r| r.get::<_, String>(0),
                )
                .optional()
                .ok()
                .flatten()
        })?;
        serde_json::from_str::<Payload>(&json).ok().map(Into::into)
    }

    #[cfg(unix)]
    fn lookup_by_inode(&self, path: &Path) -> Option<String> {
        use std::os::unix::fs::MetadataExt;
        let m = std::fs::metadata(path).ok()?;
        self.conn
            .query_row(
                "SELECT payload_json FROM metadata_overflow WHERE device_id = ?1 AND inode = ?2",
                params![m.dev() as i64, m.ino() as i64],
                |r| r.get::<_, String>(0),
            )
            .optional()
            .ok()
            .flatten()
    }

    #[cfg(not(unix))]
    fn lookup_by_inode(&self, _path: &Path) -> Option<String> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Same schema as `MetadataFallbackDb::init` in `ultima-search-core`.
    fn create_db(path: &Path) -> Connection {
        let conn = Connection::open(path).unwrap();
        conn.execute_batch(
            "CREATE TABLE metadata_overflow (
                 device_id INTEGER NOT NULL,
                 inode INTEGER NOT NULL,
                 fingerprint TEXT NOT NULL,
                 last_path TEXT NOT NULL,
                 payload_json TEXT NOT NULL,
                 updated_at INTEGER NOT NULL,
                 PRIMARY KEY (device_id, inode)
             );",
        )
        .unwrap();
        conn
    }

    #[test]
    fn looks_up_by_last_path() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("metadata_store.db");
        let conn = create_db(&db_path);
        conn.execute(
            "INSERT INTO metadata_overflow VALUES (1, 100, 'fp', '/media/usb/DCIM/a.jpg', ?1, 1700000000)",
            params![r#"{"tags":["beach","Favorite"],"objects":["dog","dog"],"people":["Sam"],"location":"Venice Beach, CA","ocr":null}"#],
        )
        .unwrap();
        drop(conn);

        let db = FallbackDb::open(&db_path).unwrap();
        let meta = db.lookup(Path::new("/media/usb/DCIM/a.jpg")).unwrap();
        assert_eq!(meta.objects, vec!["dog"]);
        assert_eq!(meta.people, vec!["Sam"]);
        assert_eq!(meta.location.as_deref(), Some("Venice Beach, CA"));
        assert!(meta.favorite);
        assert!(db.lookup(Path::new("/media/usb/DCIM/b.jpg")).is_none());
    }

    #[cfg(unix)]
    #[test]
    fn looks_up_by_inode_after_a_move() {
        use std::os::unix::fs::MetadataExt;
        let dir = tempfile::tempdir().unwrap();
        let photo = dir.path().join("moved.jpg");
        std::fs::write(&photo, b"x").unwrap();
        let m = std::fs::metadata(&photo).unwrap();

        let db_path = dir.path().join("metadata_store.db");
        let conn = create_db(&db_path);
        conn.execute(
            "INSERT INTO metadata_overflow VALUES (?1, ?2, 'fp', '/old/place.jpg', ?3, 1)",
            params![m.dev() as i64, m.ino() as i64, r#"{"people":["Alex"]}"#],
        )
        .unwrap();
        drop(conn);

        let db = FallbackDb::open(&db_path).unwrap();
        assert_eq!(db.lookup(&photo).unwrap().people, vec!["Alex"]);
    }
}
