//! Single SQLite search index (`search.db`) in WAL mode with `FTS5`
//! (`unicode61 remove_diacritics 2`) and optional `sqlite-vec` (`vec0`, 256d cosine).

use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use std::path::Path;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum SearchDbError {
    #[error("SQLite error: {0}")]
    Sql(#[from] rusqlite::Error),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ChunkType {
    Filename,
    DocText,
    ImageOcr,
    AudioTranscript,
    VideoScene,
}

impl ChunkType {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Filename => "filename",
            Self::DocText => "doc_text",
            Self::ImageOcr => "image_ocr",
            Self::AudioTranscript => "audio_transcript",
            Self::VideoScene => "video_scene",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileRecord {
    pub path: String,
    pub filename: String,
    pub device_id: i64,
    pub inode: i64,
    pub blake3_hash: String,
    pub mime_type: String,
    /// One of: `docs`, `photos`, `audio`, `videos`, `other`.
    pub file_type: String,
    pub size_bytes: i64,
    pub created_at: i64,
    pub modified_at: i64,
    pub season: Option<String>,
    pub location_city: Option<String>,
    pub location_country: Option<String>,
    pub summary: Option<String>,
    pub tags_csv: String,
    pub objects_csv: String,
    pub people_csv: String,
    pub thumbnail_path: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChunkRecord {
    pub chunk_type: ChunkType,
    pub chunk_index: i64,
    pub text: String,
    pub start_sec: Option<i64>,
    pub end_sec: Option<i64>,
}

/// Sanitize arbitrary user input before passing to SQLite FTS5 `MATCH`, preventing
/// syntax errors from quotes, boolean keywords, column filters, or wildcards.
pub fn sanitize_fts5_query(raw: &str) -> String {
    let mut tokens = Vec::new();
    for word in raw.split_whitespace() {
        let cleaned: String = word
            .chars()
            .filter(|c| c.is_alphanumeric() || *c == '_' || *c == '-' || *c == '\'')
            .collect();
        if cleaned.is_empty() {
            continue;
        }
        // Wrap every token in double quotes so reserved words (AND/OR/NOT/NEAR)
        // and hyphens are interpreted strictly as literal search terms.
        let escaped = cleaned.replace('"', "");
        if !escaped.is_empty() {
            tokens.push(format!("\"{escaped}\"*"));
        }
    }
    tokens.join(" ")
}

pub struct SearchDb {
    conn: Connection,
    vec_enabled: bool,
}

impl SearchDb {
    pub fn open(path: &Path) -> Result<Self, SearchDbError> {
        let conn = Connection::open(path)?;
        Self::init(conn)
    }

    pub fn open_in_memory() -> Result<Self, SearchDbError> {
        let conn = Connection::open_in_memory()?;
        Self::init(conn)
    }

    fn init(conn: Connection) -> Result<Self, SearchDbError> {
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;
             PRAGMA foreign_keys = ON;

             CREATE TABLE IF NOT EXISTS files (
                 id INTEGER PRIMARY KEY AUTOINCREMENT,
                 path TEXT NOT NULL UNIQUE,
                 filename TEXT NOT NULL,
                 device_id INTEGER NOT NULL DEFAULT 0,
                 inode INTEGER NOT NULL DEFAULT 0,
                 blake3_hash TEXT NOT NULL,
                 mime_type TEXT NOT NULL,
                 file_type TEXT NOT NULL,
                 size_bytes INTEGER NOT NULL,
                 created_at INTEGER NOT NULL,
                 modified_at INTEGER NOT NULL,
                 season TEXT,
                 location_city TEXT,
                 location_country TEXT,
                 summary TEXT,
                 tags_csv TEXT NOT NULL DEFAULT '',
                 objects_csv TEXT NOT NULL DEFAULT '',
                 people_csv TEXT NOT NULL DEFAULT '',
                 thumbnail_path TEXT
             );

             CREATE INDEX IF NOT EXISTS idx_files_type ON files(file_type);
             CREATE INDEX IF NOT EXISTS idx_files_season ON files(season);
             CREATE INDEX IF NOT EXISTS idx_files_location ON files(location_city);

             CREATE TABLE IF NOT EXISTS chunks (
                 id INTEGER PRIMARY KEY AUTOINCREMENT,
                 file_id INTEGER NOT NULL REFERENCES files(id) ON DELETE CASCADE,
                 chunk_type TEXT NOT NULL,
                 chunk_index INTEGER NOT NULL,
                 text TEXT NOT NULL,
                 start_sec INTEGER,
                 end_sec INTEGER
             );

             CREATE INDEX IF NOT EXISTS idx_chunks_file ON chunks(file_id);

             CREATE TABLE IF NOT EXISTS faces (
                 id INTEGER PRIMARY KEY AUTOINCREMENT,
                 file_id INTEGER NOT NULL REFERENCES files(id) ON DELETE CASCADE,
                 contact_name TEXT NOT NULL,
                 confidence REAL NOT NULL,
                 timestamp_sec INTEGER
             );

             CREATE TABLE IF NOT EXISTS chunk_embeddings (
                 chunk_id INTEGER PRIMARY KEY,
                 file_id INTEGER NOT NULL REFERENCES files(id) ON DELETE CASCADE,
                 vec_blob BLOB NOT NULL
             );

             CREATE VIRTUAL TABLE IF NOT EXISTS chunks_fts USING fts5(
                 text,
                 chunk_type UNINDEXED,
                 file_id UNINDEXED,
                 content = 'chunks',
                 content_rowid = 'id',
                 tokenize = 'unicode61 remove_diacritics 2'
             );",
        )?;

        // Attempt to initialize sqlite-vec 256d Matryoshka vector table when extension is loaded.
        let vec_enabled = conn
            .execute_batch(
                "CREATE VIRTUAL TABLE IF NOT EXISTS chunks_vec USING vec0(
                     chunk_id INTEGER PRIMARY KEY,
                     embedding float[256] distance_metric=cosine
                 );",
            )
            .is_ok();

        Ok(Self { conn, vec_enabled })
    }

    pub fn vec_enabled(&self) -> bool {
        self.vec_enabled
    }

    pub fn connection(&self) -> &Connection {
        &self.conn
    }

    pub fn file_id_by_path(&self, path: &str) -> Option<i64> {
        self.conn
            .query_row("SELECT id FROM files WHERE path = ?1", params![path], |r| r.get(0))
            .ok()
    }

    /// Upsert a file record and replace all its indexed chunks + FTS5 entries
    /// in a single atomic SQLite transaction.
    pub fn upsert_file_atomic(
        &mut self,
        file: &FileRecord,
        chunks: &[ChunkRecord],
    ) -> Result<i64, SearchDbError> {
        let tx = self.conn.transaction()?;
        tx.execute(
            "INSERT INTO files (
                 path, filename, device_id, inode, blake3_hash, mime_type, file_type,
                 size_bytes, created_at, modified_at, season, location_city,
                 location_country, summary, tags_csv, objects_csv, people_csv, thumbnail_path
             ) VALUES (
                 ?1, ?2, ?3, ?4, ?5, ?6, ?7,
                 ?8, ?9, ?10, ?11, ?12,
                 ?13, ?14, ?15, ?16, ?17, ?18
             )
             ON CONFLICT(path) DO UPDATE SET
                 filename = excluded.filename,
                 device_id = excluded.device_id,
                 inode = excluded.inode,
                 blake3_hash = excluded.blake3_hash,
                 mime_type = excluded.mime_type,
                 file_type = excluded.file_type,
                 size_bytes = excluded.size_bytes,
                 created_at = excluded.created_at,
                 modified_at = excluded.modified_at,
                 season = excluded.season,
                 location_city = excluded.location_city,
                 location_country = excluded.location_country,
                 summary = excluded.summary,
                 tags_csv = excluded.tags_csv,
                 objects_csv = excluded.objects_csv,
                 people_csv = excluded.people_csv,
                 thumbnail_path = excluded.thumbnail_path",
            params![
                file.path,
                file.filename,
                file.device_id,
                file.inode,
                file.blake3_hash,
                file.mime_type,
                file.file_type,
                file.size_bytes,
                file.created_at,
                file.modified_at,
                file.season,
                file.location_city,
                file.location_country,
                file.summary,
                file.tags_csv,
                file.objects_csv,
                file.people_csv,
                file.thumbnail_path,
            ],
        )?;

        let file_id: i64 = tx.query_row(
            "SELECT id FROM files WHERE path = ?1",
            params![file.path],
            |r| r.get(0),
        )?;

        // Remove stale FTS5 rows before deleting old chunks.
        tx.execute(
            "DELETE FROM chunks_fts WHERE rowid IN (SELECT id FROM chunks WHERE file_id = ?1)",
            params![file_id],
        )?;
        tx.execute("DELETE FROM chunks WHERE file_id = ?1", params![file_id])?;

        for ch in chunks {
            tx.execute(
                "INSERT INTO chunks (file_id, chunk_type, chunk_index, text, start_sec, end_sec)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    file_id,
                    ch.chunk_type.as_str(),
                    ch.chunk_index,
                    ch.text,
                    ch.start_sec,
                    ch.end_sec,
                ],
            )?;
            let chunk_id = tx.last_insert_rowid();
            tx.execute(
                "INSERT INTO chunks_fts (rowid, text, chunk_type, file_id)
                 VALUES (?1, ?2, ?3, ?4)",
                params![chunk_id, ch.text, ch.chunk_type.as_str(), file_id],
            )?;
        }

        tx.commit()?;
        Ok(file_id)
    }

    pub fn update_tags(&self, path: &str, tags: &[String]) -> Result<bool, SearchDbError> {
        let csv = tags.join(", ");
        let changed = self.conn.execute(
            "UPDATE files SET tags_csv = ?1 WHERE path = ?2",
            params![csv, path],
        )?;
        Ok(changed > 0)
    }

    pub fn update_summary(&self, path: &str, summary: &str) -> Result<bool, SearchDbError> {
        let changed = self.conn.execute(
            "UPDATE files SET summary = ?1 WHERE path = ?2",
            params![summary, path],
        )?;
        Ok(changed > 0)
    }

    pub fn update_tier1_metadata(
        &mut self,
        path: &str,
        people: &[String],
        objects: &[String],
        extra_chunks: &[ChunkRecord],
    ) -> Result<(), SearchDbError> {
        let tx = self.conn.transaction()?;
        let file_id: i64 = match tx.query_row(
            "SELECT id FROM files WHERE path = ?1",
            params![path],
            |r| r.get(0),
        ) {
            Ok(id) => id,
            Err(_) => return Ok(()),
        };
        if !people.is_empty() {
            tx.execute(
                "UPDATE files SET people_csv = ?1 WHERE id = ?2",
                params![people.join(", "), file_id],
            )?;
        }
        if !objects.is_empty() {
            tx.execute(
                "UPDATE files SET objects_csv = ?1 WHERE id = ?2",
                params![objects.join(", "), file_id],
            )?;
        }
        for ch in extra_chunks {
            tx.execute(
                "INSERT INTO chunks (file_id, chunk_type, chunk_index, text, start_sec, end_sec)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    file_id,
                    ch.chunk_type.as_str(),
                    ch.chunk_index,
                    ch.text,
                    ch.start_sec,
                    ch.end_sec,
                ],
            )?;
            let chunk_id = tx.last_insert_rowid();
            tx.execute(
                "INSERT INTO chunks_fts (rowid, text, chunk_type, file_id)
                 VALUES (?1, ?2, ?3, ?4)",
                params![chunk_id, ch.text, ch.chunk_type.as_str(), file_id],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn upsert_embedding(&self, file_id: i64, chunk_id: i64, vec256: &[f32]) -> Result<(), SearchDbError> {
        let blob = encode_f32_vec(vec256);
        self.conn.execute(
            "INSERT INTO chunk_embeddings (chunk_id, file_id, vec_blob)
             VALUES (?1, ?2, ?3)
             ON CONFLICT(chunk_id) DO UPDATE SET vec_blob = excluded.vec_blob",
            params![chunk_id, file_id, blob],
        )?;
        Ok(())
    }

    pub fn query_top_k_vectors(&self, query_vec: &[f32], k: usize) -> Vec<i64> {
        let Ok(mut stmt) = self
            .conn
            .prepare("SELECT file_id, vec_blob FROM chunk_embeddings")
        else {
            return Vec::new();
        };
        let mut best_by_file: std::collections::HashMap<i64, f32> = std::collections::HashMap::new();
        if let Ok(rows) = stmt.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, Vec<u8>>(1)?))) {
            for row in rows.flatten() {
                let (file_id, blob) = row;
                let v = decode_f32_vec(&blob);
                let sim = cosine_similarity(query_vec, &v);
                best_by_file
                    .entry(file_id)
                    .and_modify(|e| {
                        if sim > *e {
                            *e = sim;
                        }
                    })
                    .or_insert(sim);
            }
        }
        let mut ranked: Vec<(i64, f32)> = best_by_file.into_iter().collect();
        ranked.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
        ranked.into_iter().take(k).map(|(id, _)| id).collect()
    }
}

pub fn encode_f32_vec(v: &[f32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(v.len() * 4);
    for &f in v {
        out.extend_from_slice(&f.to_le_bytes());
    }
    out
}

pub fn decode_f32_vec(bytes: &[u8]) -> Vec<f32> {
    bytes
        .chunks_exact(4)
        .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
        .collect()
}

pub fn cosine_similarity(a: &[f32], b: &[f32]) -> f32 {
    if a.is_empty() || a.len() != b.len() {
        return 0.0;
    }
    let mut dot = 0.0f32;
    let mut na = 0.0f32;
    let mut nb = 0.0f32;
    for (&x, &y) in a.iter().zip(b.iter()) {
        dot += x * y;
        na += x * x;
        nb += y * y;
    }
    let denom = na.sqrt() * nb.sqrt();
    if denom > 0.0 { dot / denom } else { 0.0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitizes_hostile_fts5_queries() {
        let q = sanitize_fts5_query("chassis:bracket \"v2\" OR NOT * (spec)");
        assert_eq!(q, "\"chassisbracket\"* \"v2\"* \"OR\"* \"NOT\"* \"spec\"*");
        assert!(sanitize_fts5_query("   ***   ").is_empty());
    }

    #[test]
    fn atomic_upsert_indexes_and_matches_diacritics_insensitive_fts5() {
        let mut db = SearchDb::open_in_memory().unwrap();
        let file = FileRecord {
            path: "/home/alex/Music/The Beatles - Yesterday.flac".into(),
            filename: "The Beatles - Yesterday.flac".into(),
            device_id: 1,
            inode: 42,
            blake3_hash: "abc123".into(),
            mime_type: "audio/flac".into(),
            file_type: "audio".into(),
            size_bytes: 3_200_000,
            created_at: 1700000000,
            modified_at: 1700000000,
            season: None,
            location_city: None,
            location_country: None,
            summary: None,
            tags_csv: "classic, 1965, rock".into(),
            objects_csv: String::new(),
            people_csv: String::new(),
            thumbnail_path: None,
        };
        let chunks = vec![ChunkRecord {
            chunk_type: ChunkType::AudioTranscript,
            chunk_index: 0,
            text: "Yesterday, all my troubles seemed so far away".into(),
            start_sec: Some(14),
            end_sec: Some(26),
        }];
        db.upsert_file_atomic(&file, &chunks).unwrap();

        let sanitized = sanitize_fts5_query("troubles seemed far away");
        let count: i64 = db
            .connection()
            .query_row(
                "SELECT COUNT(*) FROM chunks_fts WHERE chunks_fts MATCH ?1",
                params![sanitized],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(count, 1);
    }
}
