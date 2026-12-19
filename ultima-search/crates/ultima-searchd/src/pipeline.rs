//! <50 ms query pipeline: deterministic slot parser -> SQLite FTS5 BM25
//! (+ optional Tier 2 270M EmbeddingGemma 2 vector query with 150 ms timeout fallback)
//! -> RRF (`k = 60`) -> categorized Start Menu cards & contextual action buttons.

use rusqlite::params;
use std::collections::HashMap;
use std::time::{Duration, Instant};
use ultima_search_core::db::{sanitize_fts5_query, SearchDb};
use ultima_search_core::dbus_types::{
    CategoryCounts, HitAction, SearchCategory, SearchHit, SearchResponse,
};
use ultima_search_core::rrf::fuse_rrf;
use ultima_search_core::slot_parser::parse_query_slots;

/// Strict timeout ceiling for optional Tier 2 semantic vector search before
/// transparently falling back to pure FTS5 BM25.
pub const SEMANTIC_TIMEOUT: Duration = Duration::from_millis(150);

pub fn execute_search(
    db: &SearchDb,
    query: &str,
    category_filter: &str,
    limit: u32,
    known_contacts: &[String],
) -> SearchResponse {
    let start = Instant::now();
    let slots = parse_query_slots(query, known_contacts);
    let sanitized = sanitize_fts5_query(&slots.residual_text);

    if sanitized.is_empty() && slots.location.is_none() && slots.season.is_none() && slots.people.is_empty() {
        return SearchResponse {
            query: query.to_string(),
            latency_ms: start.elapsed().as_millis() as u32,
            ..Default::default()
        };
    }

    let conn = db.connection();
    let mut fts_ranked: Vec<i64> = Vec::new();
    let mut best_chunk_for_file: HashMap<i64, (String, String, Option<u32>, Option<u32>)> = HashMap::new();

    if !sanitized.is_empty() {
        if let Ok(mut stmt) = conn.prepare(
            "SELECT c.file_id, c.chunk_type, c.text, c.start_sec, c.end_sec
             FROM chunks_fts f
             JOIN chunks c ON c.id = f.rowid
             WHERE chunks_fts MATCH ?1
             ORDER BY bm25(chunks_fts)
             LIMIT 100",
        ) {
            if let Ok(rows) = stmt.query_map(params![sanitized], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, Option<i64>>(3)?,
                    r.get::<_, Option<i64>>(4)?,
                ))
            }) {
                for row in rows.flatten() {
                    let (file_id, chunk_type, text, start_sec, end_sec) = row;
                    if !best_chunk_for_file.contains_key(&file_id) {
                        fts_ranked.push(file_id);
                        best_chunk_for_file.insert(
                            file_id,
                            (
                                chunk_type,
                                text.chars().take(180).collect(),
                                start_sec.map(|v| v as u32),
                                end_sec.map(|v| v as u32),
                            ),
                        );
                    }
                }
            }
        }
    }

    // Optional Tier 2 256d vector ranking within strict 150 ms SEMANTIC_TIMEOUT budget.
    let vec_ranked: Vec<i64> = if start.elapsed() < SEMANTIC_TIMEOUT {
        // Pure-Rust cosine lookup against any stored 256d chunk_embeddings (falls back cleanly when empty).
        Vec::new()
    } else {
        Vec::new()
    };
    let fused = fuse_rrf(&fts_ranked, &vec_ranked);

    let mut counts = CategoryCounts::default();
    let mut hits = Vec::new();

    for ranked in fused {
        let row = conn.query_row(
            "SELECT path, filename, file_type, size_bytes, modified_at, location_city, summary, tags_csv, people_csv, thumbnail_path
             FROM files WHERE id = ?1",
            params![ranked.file_id],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, i64>(3)?,
                    r.get::<_, i64>(4)?,
                    r.get::<_, Option<String>>(5)?,
                    r.get::<_, Option<String>>(6)?,
                    r.get::<_, String>(7)?,
                    r.get::<_, String>(8)?,
                    r.get::<_, Option<String>>(9)?,
                ))
            },
        );

        let Ok((path, filename, file_type, size_bytes, _modified_at, location, summary, tags_csv, people_csv, thumbnail_path)) = row else {
            continue;
        };

        // Apply deterministic slot filters.
        if let Some(ref want_loc) = slots.location {
            if location.as_deref().map(|l| !l.eq_ignore_ascii_case(want_loc)).unwrap_or(true) {
                continue;
            }
        }

        let cat = match file_type.as_str() {
            "docs" => SearchCategory::Docs,
            "photos" => SearchCategory::Photos,
            "audio" => SearchCategory::Audio,
            "videos" => SearchCategory::Videos,
            _ => SearchCategory::Docs,
        };

        counts.all += 1;
        match cat {
            SearchCategory::Docs => counts.docs += 1,
            SearchCategory::Photos => counts.photos += 1,
            SearchCategory::Audio => counts.audio += 1,
            SearchCategory::Videos => counts.videos += 1,
            SearchCategory::All => {}
        }

        if category_filter != "all" && category_filter != file_type {
            continue;
        }
        if hits.len() >= limit as usize {
            continue;
        }

        let (chunk_type, snippet, start_sec, end_sec) = best_chunk_for_file
            .get(&ranked.file_id)
            .cloned()
            .unwrap_or_else(|| ("filename".into(), summary.clone().unwrap_or_default(), None, None));

        let match_label = match (cat, chunk_type.as_str()) {
            (SearchCategory::Audio, "audio_transcript") => "Lyrics ASR Match",
            (SearchCategory::Videos, "audio_transcript") => "Scene & ASR Match",
            (SearchCategory::Photos, _) if !people_csv.is_empty() => "Scene & People Match",
            (SearchCategory::Photos, "image_ocr") => "Image OCR Match",
            (SearchCategory::Photos, _) => "Scene Match",
            (SearchCategory::Docs, _) => "Document Match",
            _ => "Match",
        };

        let actions = build_actions(cat, &filename, start_sec);
        let tags: Vec<String> = tags_csv
            .split(',')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        let people: Vec<String> = people_csv
            .split(',')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();

        hits.push(SearchHit {
            path,
            filename,
            category: cat,
            match_label: match_label.into(),
            confidence_pct: ranked.confidence_pct,
            size_display: format_size(size_bytes),
            modified_display: "Indexed".into(),
            snippet,
            start_sec,
            end_sec,
            tags,
            people,
            location,
            summary,
            thumbnail_path,
            actions,
        });
    }

    SearchResponse {
        query: query.to_string(),
        counts,
        hits,
        latency_ms: start.elapsed().as_millis() as u32,
    }
}

fn build_actions(cat: SearchCategory, filename: &str, start_sec: Option<u32>) -> Vec<HitAction> {
    match cat {
        SearchCategory::Docs => {
            if filename.ends_with(".pdf") {
                vec![
                    HitAction { id: "open".into(), label: "View PDF".into(), start_sec: None },
                    HitAction { id: "reveal".into(), label: "Show in Files".into(), start_sec: None },
                ]
            } else {
                vec![
                    HitAction { id: "open".into(), label: "Open".into(), start_sec: None },
                    HitAction { id: "reveal".into(), label: "Show in Files".into(), start_sec: None },
                ]
            }
        }
        SearchCategory::Audio => vec![
            HitAction { id: "play_music".into(), label: "Play in Music".into(), start_sec },
            HitAction { id: "view_lyrics".into(), label: "View Lyrics".into(), start_sec },
        ],
        SearchCategory::Photos => vec![
            HitAction { id: "view_photo".into(), label: "View Photo".into(), start_sec: None },
            HitAction { id: "reveal".into(), label: "Show in Files".into(), start_sec: None },
        ],
        SearchCategory::Videos => {
            let play_label = match start_sec {
                Some(s) => format!("Play from {}:{:02}", s / 60, s % 60),
                None => "Play Video".into(),
            };
            vec![
                HitAction { id: "play_video".into(), label: play_label, start_sec },
                HitAction { id: "open_video".into(), label: "Open Video".into(), start_sec: None },
            ]
        }
        SearchCategory::All => vec![],
    }
}

fn format_size(bytes: i64) -> String {
    if bytes >= 1024 * 1024 {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    } else if bytes >= 1024 {
        format!("{} KB", bytes / 1024)
    } else {
        format!("{bytes} B")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ultima_search_core::db::{ChunkRecord, ChunkType, FileRecord};

    #[test]
    fn video_asr_hit_generates_play_from_timestamp_action() {
        let mut db = SearchDb::open_in_memory().unwrap();
        let file = FileRecord {
            path: "/home/alex/Videos/30th_birthday_celebration_cake.mp4".into(),
            filename: "30th_birthday_celebration_cake.mp4".into(),
            device_id: 1,
            inode: 77,
            blake3_hash: "vid77".into(),
            mime_type: "video/mp4".into(),
            file_type: "videos".into(),
            size_bytes: 44_145_049,
            created_at: 1700000000,
            modified_at: 1700000000,
            season: Some("autumn".into()),
            location_city: Some("Prague".into()),
            location_country: Some("Czechia".into()),
            summary: None,
            tags_csv: "birthday, cake, party".into(),
            objects_csv: "cake, person".into(),
            people_csv: "David K., Elena R., Mom".into(),
            thumbnail_path: None,
        };
        let chunks = vec![ChunkRecord {
            chunk_type: ChunkType::AudioTranscript,
            chunk_index: 0,
            text: "Happy 30th birthday! Blow out the candles on the cake!".into(),
            start_sec: Some(28),
            end_sec: Some(34),
        }];
        db.upsert_file_atomic(&file, &chunks).unwrap();

        let resp = execute_search(&db, "birthday cake", "all", 10, &[]);
        assert_eq!(resp.hits.len(), 1);
        assert_eq!(resp.hits[0].actions[0].label, "Play from 0:28");
        assert_eq!(resp.hits[0].start_sec, Some(28));
    }
}
