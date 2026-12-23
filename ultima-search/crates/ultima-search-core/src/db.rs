//! Single SQLite search index (`search.db`) in WAL mode with `FTS5`
//! (`unicode61 remove_diacritics 2`) and optional `sqlite-vec` (`vec0`, 256d cosine).

use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::path::Path;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum SearchDbError {
    #[error("SQLite error: {0}")]
    Sql(#[from] rusqlite::Error),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ChunkType {
    Filename,
    DocText,
    ImageOcr,
    AudioTranscript,
    VideoScene,
    Metadata,
}

impl ChunkType {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Filename => "filename",
            Self::DocText => "doc_text",
            Self::ImageOcr => "image_ocr",
            Self::AudioTranscript => "audio_transcript",
            Self::VideoScene => "video_scene",
            Self::Metadata => "metadata",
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

/// Concatenate all structured metadata columns of a `FileRecord` into one searchable
/// `ChunkType::Metadata` text blob for FTS5 indexing.
pub fn build_metadata_chunk_text(file: &FileRecord) -> String {
    let mut parts = Vec::new();
    if let Some(ref s) = file.season {
        if !s.trim().is_empty() {
            parts.push(s.trim().to_string());
        }
    }
    if let Some(ref c) = file.location_city {
        if !c.trim().is_empty() {
            parts.push(c.trim().to_string());
        }
    }
    if let Some(ref c) = file.location_country {
        if !c.trim().is_empty() {
            parts.push(c.trim().to_string());
        }
    }
    if let Some(ref s) = file.summary {
        if !s.trim().is_empty() {
            parts.push(s.trim().to_string());
        }
    }
    if !file.tags_csv.trim().is_empty() {
        parts.push(file.tags_csv.trim().to_string());
    }
    if !file.objects_csv.trim().is_empty() {
        parts.push(file.objects_csv.trim().to_string());
    }
    if !file.people_csv.trim().is_empty() {
        parts.push(file.people_csv.trim().to_string());
    }
    parts.join(" ")
}

fn sanitize_fts5_tokens(raw: &str) -> Vec<String> {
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
    tokens
}

/// Sanitize arbitrary user input before passing to SQLite FTS5 `MATCH` (implicit AND).
pub fn sanitize_fts5_query(raw: &str) -> String {
    sanitize_fts5_tokens(raw).join(" ")
}

/// Sanitize arbitrary user input into an FTS5 `OR` fallback query.
pub fn sanitize_fts5_or_query(raw: &str) -> String {
    sanitize_fts5_tokens(raw).join(" OR ")
}

/// What was already done with a file (`files.looked`), so that it is done only once.
pub const LOOKED_INSIDE: i64 = 1;
pub const LOOKED_MEANING: i64 = 2;
pub const LOOKED_SUMMARY: i64 = 4;
/// Raise it when files have to be looked into again after an update.
const LOOK_VERSION: i64 = 1;

/// How close a question has to be to a photo or a text to count as found. Measured with EmbeddingGemma 2:
/// photos that fit get 0.67 to 0.80, others stay below about 0.66; texts that fit 0.77, others 0.56 to 0.65.
const PICTURE_FITS: f32 = 0.665;
const TEXT_FITS: f32 = 0.69;
/// When photos are asked for, a photo that fits a bit less is better than none.
const PICTURE_FITS_WHEN_ASKED: f32 = 0.64;
/// Results that much worse than the best one are left out.
const CLOSE_TO_BEST: f32 = 0.055;

pub struct SearchDb {
    conn: Connection,
    vec_enabled: bool,
}

fn refresh_metadata_chunk_tx(tx: &rusqlite::Transaction<'_>, file_id: i64) -> Result<(), SearchDbError> {
    let file = tx.query_row(
        "SELECT path, filename, device_id, inode, blake3_hash, mime_type, file_type,
                size_bytes, created_at, modified_at, season, location_city,
                location_country, summary, tags_csv, objects_csv, people_csv, thumbnail_path
         FROM files WHERE id = ?1",
        params![file_id],
        row_to_file_record,
    )?;

    tx.execute(
        "DELETE FROM chunks_fts WHERE rowid IN (SELECT id FROM chunks WHERE file_id = ?1 AND chunk_type = 'metadata')",
        params![file_id],
    )?;
    tx.execute(
        "DELETE FROM chunks WHERE file_id = ?1 AND chunk_type = 'metadata'",
        params![file_id],
    )?;

    let meta_text = build_metadata_chunk_text(&file);
    if !meta_text.is_empty() {
        tx.execute(
            "INSERT INTO chunks (file_id, chunk_type, chunk_index, text, start_sec, end_sec)
             VALUES (?1, 'metadata', -1, ?2, NULL, NULL)",
            params![file_id, meta_text],
        )?;
        let chunk_id = tx.last_insert_rowid();
        tx.execute(
            "INSERT INTO chunks_fts (rowid, text, chunk_type, file_id)
             VALUES (?1, ?2, 'metadata', ?3)",
            params![chunk_id, meta_text, file_id],
        )?;
    }
    Ok(())
}

fn row_to_file_record(r: &rusqlite::Row<'_>) -> rusqlite::Result<FileRecord> {
    Ok(FileRecord {
        path: r.get(0)?,
        filename: r.get(1)?,
        device_id: r.get(2)?,
        inode: r.get(3)?,
        blake3_hash: r.get(4)?,
        mime_type: r.get(5)?,
        file_type: r.get(6)?,
        size_bytes: r.get(7)?,
        created_at: r.get(8)?,
        modified_at: r.get(9)?,
        season: r.get(10)?,
        location_city: r.get(11)?,
        location_country: r.get(12)?,
        summary: r.get(13)?,
        tags_csv: r.get(14)?,
        objects_csv: r.get(15)?,
        people_csv: r.get(16)?,
        thumbnail_path: r.get(17)?,
    })
}

fn non_empty_opt(s: &Option<String>) -> Option<String> {
    s.as_deref()
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(str::to_string)
}

fn merge_csv(existing: &str, incoming: &str) -> String {
    let mut out = Vec::new();
    for raw in existing.split(',').chain(incoming.split(',')) {
        let t = raw.trim();
        if !t.is_empty() && !out.iter().any(|e: &String| e.eq_ignore_ascii_case(t)) {
            out.push(t.to_string());
        }
    }
    out.join(", ")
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

        let version: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        if version < LOOK_VERSION {
            // Fails if the column is already there.
            let _ = conn.execute("ALTER TABLE files ADD COLUMN looked INTEGER NOT NULL DEFAULT 0", []);
            conn.execute_batch(&format!(
                "UPDATE files SET looked = 0; DELETE FROM chunk_embeddings; PRAGMA user_version = {LOOK_VERSION};"
            ))?;
        }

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

    pub fn get_file_by_path(&self, path: &str) -> Option<FileRecord> {
        self.conn
            .query_row(
                "SELECT path, filename, device_id, inode, blake3_hash, mime_type, file_type,
                        size_bytes, created_at, modified_at, season, location_city,
                        location_country, summary, tags_csv, objects_csv, people_csv, thumbnail_path
                 FROM files WHERE path = ?1",
                params![path],
                row_to_file_record,
            )
            .ok()
    }

    /// The texts of a file in pieces of a few paragraphs, each with the number of its first chunk.
    pub fn passages(&self, path: &str) -> Option<(i64, Vec<(i64, String)>)> {
        const LONG: usize = 1200;
        const MOST: usize = 12;
        let file_id = self.file_id_by_path(path)?;
        let mut stmt = self
            .conn
            .prepare(
                "SELECT id, text FROM chunks WHERE file_id = ?1 AND chunk_type NOT IN ('metadata', 'filename')
                 ORDER BY chunk_index LIMIT 2000",
            )
            .ok()?;
        let rows = stmt.query_map(params![file_id], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))).ok()?;
        let mut out: Vec<(i64, String)> = Vec::new();
        for (id, text) in rows.flatten().filter(|(_, t)| !t.trim().is_empty()) {
            let full = out.len() == MOST;
            match out.last_mut() {
                Some((_, last)) if last.len() + text.len() <= LONG => {
                    last.push(' ');
                    last.push_str(text.trim());
                }
                _ if full => break,
                _ => out.push((id, text.trim().to_string())),
            }
        }
        Some((file_id, out))
    }

    /// Fingerprint, time, size and what was already done with a file.
    pub fn known_state(&self, path: &str) -> Option<(String, i64, i64, i64)> {
        self.conn
            .query_row(
                "SELECT blake3_hash, modified_at, size_bytes, looked FROM files WHERE path = ?1",
                params![path],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .ok()
    }

    pub fn set_modified(&self, path: &str, time: i64) {
        let _ = self.conn.execute("UPDATE files SET modified_at = ?1 WHERE path = ?2", params![time, path]);
    }

    pub fn mark_looked(&self, path: &str, what: i64) {
        let _ = self.conn.execute("UPDATE files SET looked = looked | ?1 WHERE path = ?2", params![what, path]);
    }

    /// The small pictures that are still used, to clear away the others.
    pub fn thumbnails(&self) -> std::collections::HashSet<String> {
        let mut out = std::collections::HashSet::new();
        if let Ok(mut stmt) = self.conn.prepare("SELECT thumbnail_path FROM files WHERE thumbnail_path IS NOT NULL") {
            if let Ok(rows) = stmt.query_map([], |r| r.get::<_, String>(0)) {
                out.extend(rows.flatten());
            }
        }
        out
    }

    pub fn has_any_embeddings(&self) -> bool {
        self.conn
            .query_row("SELECT EXISTS(SELECT 1 FROM chunk_embeddings LIMIT 1)", [], |r| {
                r.get::<_, i64>(0)
            })
            .map(|v| v != 0)
            .unwrap_or(false)
    }

    /// Return distinct known contact names from `faces` and `files.people_csv`.
    pub fn distinct_known_people(&self) -> Vec<String> {
        let mut names = BTreeSet::new();
        if let Ok(mut stmt) = self.conn.prepare("SELECT DISTINCT contact_name FROM faces") {
            if let Ok(rows) = stmt.query_map([], |r| r.get::<_, String>(0)) {
                for n in rows.flatten() {
                    let t = n.trim();
                    if !t.is_empty() {
                        names.insert(t.to_string());
                    }
                }
            }
        }
        if let Ok(mut stmt) = self
            .conn
            .prepare("SELECT people_csv FROM files WHERE people_csv != ''")
        {
            if let Ok(rows) = stmt.query_map([], |r| r.get::<_, String>(0)) {
                for csv in rows.flatten() {
                    for part in csv.split(',') {
                        let t = part.trim();
                        if !t.is_empty() {
                            names.insert(t.to_string());
                        }
                    }
                }
            }
        }
        names.into_iter().collect()
    }

    /// Upsert a file record and replace its Classic chunks + refresh the `Metadata` FTS5 chunk
    /// in a single atomic SQLite transaction, preserving existing enrichment fields when omitted.
    pub fn upsert_file_atomic(
        &mut self,
        file: &FileRecord,
        chunks: &[ChunkRecord],
    ) -> Result<i64, SearchDbError> {
        let tx = self.conn.transaction()?;

        let existing: Option<(Option<String>, String, String, String, Option<String>)> = tx
            .query_row(
                "SELECT summary, tags_csv, objects_csv, people_csv, thumbnail_path
                 FROM files WHERE path = ?1",
                params![file.path],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
            )
            .ok();

        let (summary, tags_csv, objects_csv, people_csv, thumbnail_path) = match existing {
            Some((ex_sum, ex_tags, ex_obj, ex_ppl, ex_thumb)) => (
                non_empty_opt(&file.summary).or_else(|| non_empty_opt(&ex_sum)),
                merge_csv(&ex_tags, &file.tags_csv),
                merge_csv(&ex_obj, &file.objects_csv),
                merge_csv(&ex_ppl, &file.people_csv),
                non_empty_opt(&file.thumbnail_path).or_else(|| non_empty_opt(&ex_thumb)),
            ),
            None => (
                non_empty_opt(&file.summary),
                file.tags_csv.clone(),
                file.objects_csv.clone(),
                file.people_csv.clone(),
                non_empty_opt(&file.thumbnail_path),
            ),
        };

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
                summary,
                tags_csv,
                objects_csv,
                people_csv,
                thumbnail_path,
            ],
        )?;

        let file_id: i64 = tx.query_row(
            "SELECT id FROM files WHERE path = ?1",
            params![file.path],
            |r| r.get(0),
        )?;

        // The file is new or was changed: everything about its content has to be found out again.
        tx.execute("UPDATE files SET looked = 0 WHERE id = ?1", params![file_id])?;
        tx.execute("DELETE FROM chunk_embeddings WHERE file_id = ?1", params![file_id])?;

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

        refresh_metadata_chunk_tx(&tx, file_id)?;
        tx.commit()?;
        Ok(file_id)
    }

    pub fn update_tags(&mut self, path: &str, tags: &[String]) -> Result<bool, SearchDbError> {
        let tx = self.conn.transaction()?;
        let csv = tags.join(", ");
        let changed = tx.execute(
            "UPDATE files SET tags_csv = ?1 WHERE path = ?2",
            params![csv, path],
        )?;
        if changed > 0 {
            if let Ok(file_id) = tx.query_row(
                "SELECT id FROM files WHERE path = ?1",
                params![path],
                |r| r.get::<_, i64>(0),
            ) {
                refresh_metadata_chunk_tx(&tx, file_id)?;
            }
        }
        tx.commit()?;
        Ok(changed > 0)
    }

    pub fn update_summary(&mut self, path: &str, summary: &str) -> Result<bool, SearchDbError> {
        let tx = self.conn.transaction()?;
        let changed = tx.execute(
            "UPDATE files SET summary = ?1 WHERE path = ?2",
            params![summary, path],
        )?;
        if changed > 0 {
            if let Ok(file_id) = tx.query_row(
                "SELECT id FROM files WHERE path = ?1",
                params![path],
                |r| r.get::<_, i64>(0),
            ) {
                refresh_metadata_chunk_tx(&tx, file_id)?;
            }
        }
        tx.commit()?;
        Ok(changed > 0)
    }

    pub fn update_thumbnail(&self, path: &str, thumb: &str) -> Result<bool, SearchDbError> {
        let changed = self.conn.execute(
            "UPDATE files SET thumbnail_path = ?1 WHERE path = ?2",
            params![thumb, path],
        )?;
        Ok(changed > 0)
    }

    pub fn upsert_faces(
        &mut self,
        path: &str,
        faces: &[(String, f32, Option<i64>)],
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
        tx.execute("DELETE FROM faces WHERE file_id = ?1", params![file_id])?;
        for (name, conf, ts) in faces {
            tx.execute(
                "INSERT INTO faces (file_id, contact_name, confidence, timestamp_sec)
                 VALUES (?1, ?2, ?3, ?4)",
                params![file_id, name, *conf as f64, ts],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Update Tier 1 metadata (`people`, `objects`, and OCR/ASR/scene chunks), replacing
    /// any previous chunks of the incoming Tier 1 types to avoid duplicates on re-runs.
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

        let mut replace_types = BTreeSet::new();
        for ch in extra_chunks {
            if matches!(
                ch.chunk_type,
                ChunkType::ImageOcr | ChunkType::AudioTranscript | ChunkType::VideoScene
            ) {
                replace_types.insert(ch.chunk_type.as_str());
            }
        }
        for ctype in replace_types {
            tx.execute(
                "DELETE FROM chunks_fts WHERE rowid IN (SELECT id FROM chunks WHERE file_id = ?1 AND chunk_type = ?2)",
                params![file_id, ctype],
            )?;
            tx.execute(
                "DELETE FROM chunks WHERE file_id = ?1 AND chunk_type = ?2",
                params![file_id, ctype],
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

        refresh_metadata_chunk_tx(&tx, file_id)?;
        tx.commit()?;
        Ok(())
    }

    /// `chunk_id` is the first chunk of a passage, or minus the file's number for the picture itself.
    pub fn upsert_embedding(
        &self,
        file_id: i64,
        chunk_id: i64,
        vec256: &[f32],
    ) -> Result<(), SearchDbError> {
        let blob = encode_f32_vec(vec256);
        self.conn.execute(
            "INSERT INTO chunk_embeddings (chunk_id, file_id, vec_blob)
             VALUES (?1, ?2, ?3)
             ON CONFLICT(chunk_id) DO UPDATE SET vec_blob = excluded.vec_blob",
            params![chunk_id, file_id, blob],
        )?;
        if self.vec_enabled {
            let _ = self.conn.execute(
                "INSERT OR REPLACE INTO chunks_vec (chunk_id, embedding) VALUES (?1, ?2)",
                params![chunk_id, blob],
            );
        }
        Ok(())
    }

    /// Remove a file and all associated FTS5, chunk, face, and embedding records.
    pub fn delete_file_by_path(&mut self, path: &str) -> Result<bool, SearchDbError> {
        let vec_enabled = self.vec_enabled;
        let tx = self.conn.transaction()?;
        let file_id: i64 = match tx.query_row(
            "SELECT id FROM files WHERE path = ?1",
            params![path],
            |r| r.get(0),
        ) {
            Ok(id) => id,
            Err(_) => return Ok(false),
        };
        if vec_enabled {
            let _ = tx.execute(
                "DELETE FROM chunks_vec WHERE chunk_id IN (SELECT chunk_id FROM chunk_embeddings WHERE file_id = ?1)",
                params![file_id],
            );
        }
        tx.execute(
            "DELETE FROM chunks_fts WHERE rowid IN (SELECT id FROM chunks WHERE file_id = ?1)",
            params![file_id],
        )?;
        tx.execute("DELETE FROM chunks WHERE file_id = ?1", params![file_id])?;
        tx.execute("DELETE FROM faces WHERE file_id = ?1", params![file_id])?;
        tx.execute("DELETE FROM chunk_embeddings WHERE file_id = ?1", params![file_id])?;
        let changed = tx.execute("DELETE FROM files WHERE id = ?1", params![file_id])?;
        tx.commit()?;
        Ok(changed > 0)
    }

    /// Delete database entries whose paths no longer exist on disk.
    pub fn prune_missing_files(&mut self) -> Result<usize, SearchDbError> {
        let paths: Vec<String> = {
            let mut stmt = self.conn.prepare("SELECT path FROM files")?;
            let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
            rows.flatten().collect()
        };
        let mut removed = 0;
        for p in paths {
            if !Path::new(&p).exists() && self.delete_file_by_path(&p)? {
                removed += 1;
            }
        }
        Ok(removed)
    }

    /// Files whose photo or text means what is asked for, the best first: (file, chunk or minus the file for
    /// the photo itself).
    pub fn find_by_meaning(&self, question: &[f32], k: usize, photos_asked: bool) -> Vec<(i64, i64)> {
        let Ok(mut stmt) = self
            .conn
            .prepare("SELECT file_id, chunk_id, vec_blob FROM chunk_embeddings")
        else {
            return Vec::new();
        };
        // How far above the line each file is.
        let mut best: std::collections::HashMap<i64, (f32, i64)> = std::collections::HashMap::new();
        if let Ok(rows) = stmt.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?, r.get::<_, Vec<u8>>(2)?))) {
            for (file_id, chunk_id, blob) in rows.flatten() {
                let line = match (chunk_id < 0, photos_asked) {
                    (true, true) => PICTURE_FITS_WHEN_ASKED,
                    (true, false) => PICTURE_FITS,
                    _ => TEXT_FITS,
                };
                let above = cosine_similarity(question, &decode_f32_vec(&blob)) - line;
                if above >= 0.0 && best.get(&file_id).map_or(true, |(b, _)| above > *b) {
                    best.insert(file_id, (above, chunk_id));
                }
            }
        }
        let mut ranked: Vec<(i64, f32, i64)> = best.into_iter().map(|(f, (above, chunk))| (f, above, chunk)).collect();
        ranked.sort_by(|a, b| b.1.total_cmp(&a.1));
        let Some(top) = ranked.first().map(|r| r.1) else {
            return Vec::new();
        };
        ranked
            .into_iter()
            .take_while(|r| r.1 >= top - CLOSE_TO_BEST)
            .take(k)
            .map(|(f, _, chunk)| (f, chunk))
            .collect()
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

    fn sample_file(path: &str, file_type: &str) -> FileRecord {
        FileRecord {
            path: path.into(),
            filename: Path::new(path)
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("file")
                .into(),
            device_id: 1,
            inode: 42,
            blake3_hash: "abc123".into(),
            mime_type: "application/octet-stream".into(),
            file_type: file_type.into(),
            size_bytes: 1024,
            created_at: 1700000000,
            modified_at: 1700000000,
            season: Some("summer".into()),
            location_city: Some("Prague".into()),
            location_country: Some("Czechia".into()),
            summary: Some("Initial summary".into()),
            tags_csv: "engineering, cad".into(),
            objects_csv: "bracket".into(),
            people_csv: "Alex M.".into(),
            thumbnail_path: Some("/tmp/thumb.jpg".into()),
        }
    }

    #[test]
    fn sanitizes_hostile_fts5_and_or_queries() {
        let q = sanitize_fts5_query("chassis:bracket \"v2\" OR NOT * (spec)");
        assert_eq!(q, "\"chassisbracket\"* \"v2\"* \"OR\"* \"NOT\"* \"spec\"*");
        assert_eq!(
            sanitize_fts5_or_query("dog beach"),
            "\"dog\"* OR \"beach\"*"
        );
        assert!(sanitize_fts5_query("   ***   ").is_empty());
    }

    #[test]
    fn atomic_upsert_indexes_and_matches_diacritics_insensitive_fts5() {
        let mut db = SearchDb::open_in_memory().unwrap();
        let mut file = sample_file("/home/alex/Music/The Beatles - Yesterday.flac", "audio");
        file.tags_csv = "classic, 1965, rock".into();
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

        // Metadata chunk makes tags & location directly FTS-searchable
        let meta_hits: i64 = db
            .connection()
            .query_row(
                "SELECT COUNT(*) FROM chunks_fts WHERE chunks_fts MATCH ?1",
                params![sanitize_fts5_query("engineering classic Prague")],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(meta_hits, 0);
        let classic_hits: i64 = db
            .connection()
            .query_row(
                "SELECT COUNT(*) FROM chunks_fts WHERE chunks_fts MATCH ?1",
                params![sanitize_fts5_query("classic Prague")],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(classic_hits, 1);
    }

    #[test]
    fn preserves_enrichment_fields_on_classic_reupsert_and_cleans_on_delete() {
        let mut db = SearchDb::open_in_memory().unwrap();
        let enriched = sample_file("/home/alex/Docs/bracket.pdf", "docs");
        let fid = db.upsert_file_atomic(&enriched, &[]).unwrap();
        db.upsert_faces(&enriched.path, &[("Alex M.".into(), 0.91, None)])
            .unwrap();
        db.upsert_embedding(fid, fid, &[1.0, 0.0, 0.0]).unwrap();
        assert!(db.has_any_embeddings());
        assert_eq!(db.distinct_known_people(), vec!["Alex M.".to_string()]);

        // Re-run classic upsert with empty enrichment fields -> existing fields survive!
        let classic_only = FileRecord {
            summary: None,
            tags_csv: String::new(),
            objects_csv: String::new(),
            people_csv: String::new(),
            thumbnail_path: None,
            ..enriched.clone()
        };
        db.upsert_file_atomic(&classic_only, &[]).unwrap();
        let stored = db.get_file_by_path(&enriched.path).unwrap();
        assert_eq!(stored.summary.as_deref(), Some("Initial summary"));
        assert_eq!(stored.tags_csv, "engineering, cad");
        assert_eq!(stored.objects_csv, "bracket");
        assert_eq!(stored.people_csv, "Alex M.");
        assert_eq!(stored.thumbnail_path.as_deref(), Some("/tmp/thumb.jpg"));
        // What the old content meant is gone.
        assert!(!db.has_any_embeddings());
        assert_eq!(db.known_state(&enriched.path).unwrap().3, 0);
        db.mark_looked(&enriched.path, LOOKED_INSIDE);
        db.mark_looked(&enriched.path, LOOKED_MEANING);
        assert_eq!(db.known_state(&enriched.path).unwrap().3, LOOKED_INSIDE | LOOKED_MEANING);
        db.upsert_embedding(fid, -fid, &[1.0, 0.0, 0.0]).unwrap();

        // Re-running Tier 1 replaces old OCR chunk without duplicating
        let ocr1 = vec![ChunkRecord {
            chunk_type: ChunkType::ImageOcr,
            chunk_index: 1000,
            text: "OLD OCR".into(),
            start_sec: None,
            end_sec: None,
        }];
        let ocr2 = vec![ChunkRecord {
            chunk_type: ChunkType::ImageOcr,
            chunk_index: 1000,
            text: "NEW OCR".into(),
            start_sec: None,
            end_sec: None,
        }];
        db.update_tier1_metadata(&enriched.path, &[], &[], &ocr1)
            .unwrap();
        db.update_tier1_metadata(&enriched.path, &[], &[], &ocr2)
            .unwrap();
        let ocr_count: i64 = db
            .connection()
            .query_row(
                "SELECT COUNT(*) FROM chunks WHERE file_id = ?1 AND chunk_type = 'image_ocr'",
                params![fid],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(ocr_count, 1);

        assert_eq!(db.passages(&enriched.path).unwrap().1.len(), 1);

        // Found by meaning: only what is close enough
        assert_eq!(db.find_by_meaning(&[0.9, 0.1, 0.0], 5, false), vec![(fid, -fid)]);
        assert!(db.find_by_meaning(&[0.0, 1.0, 0.0], 5, true).is_empty());

        // Delete removes everything cleanly
        assert!(db.delete_file_by_path(&enriched.path).unwrap());
        assert!(db.get_file_by_path(&enriched.path).is_none());
        assert!(!db.has_any_embeddings());
        assert!(db.distinct_known_people().is_empty());
    }
}
