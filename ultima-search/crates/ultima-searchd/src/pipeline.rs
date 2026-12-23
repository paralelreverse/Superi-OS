//! <50 ms query pipeline: deterministic slot parser -> SQLite FTS5 BM25
//! (+ optional FTS5 OR fallback & direct slot scan + optional Tier 2 256d EmbeddingGemma 2
//! vector query with 150 ms timeout fallback) -> RRF (`k = 60`) -> categorized Start Menu
//! cards & contextual action buttons.

use chrono::{DateTime, Datelike, Timelike, Utc};
use rusqlite::params;
use std::collections::HashMap;
use std::time::{Duration, Instant};
use ultima_search_core::db::{sanitize_fts5_or_query, sanitize_fts5_query, SearchDb};
use ultima_search_core::dbus_types::{
    CategoryCounts, HitAction, SearchCategory, SearchHit, SearchResponse,
};
use ultima_search_core::rrf::fuse_rrf;
use ultima_search_core::slot_parser::parse_query_slots;

/// Strict timeout ceiling for optional Tier 2 semantic vector search before
/// transparently falling back to pure FTS5 BM25.
pub const SEMANTIC_TIMEOUT: Duration = Duration::from_millis(150);

/// Format Unix timestamp into a compact human-readable label (`Today, HH:MM`,
/// `Yesterday, HH:MM`, `N days ago`, or `Mon DD, YYYY`).
pub fn format_modified_display(modified_at: i64, now_ts: i64) -> String {
    if modified_at <= 0 {
        return "Indexed".into();
    }
    let Some(dt) = DateTime::<Utc>::from_timestamp(modified_at, 0) else {
        return "Indexed".into();
    };
    let Some(now) = DateTime::<Utc>::from_timestamp(now_ts, 0) else {
        return "Indexed".into();
    };
    let dt_day = dt.num_days_from_ce();
    let now_day = now.num_days_from_ce();
    let day_diff = now_day - dt_day;

    if day_diff == 0 {
        format!("Today, {:02}:{:02}", dt.hour(), dt.minute())
    } else if day_diff == 1 {
        format!("Yesterday, {:02}:{:02}", dt.hour(), dt.minute())
    } else if (2..=6).contains(&day_diff) {
        format!("{day_diff} days ago")
    } else {
        dt.format("%b %d, %Y").to_string()
    }
}

fn matches_date_hint(hint: &str, modified_at: i64, now_ts: i64) -> bool {
    if modified_at <= 0 {
        return false;
    }
    let Some(dt) = DateTime::<Utc>::from_timestamp(modified_at, 0) else {
        return false;
    };
    let Some(now) = DateTime::<Utc>::from_timestamp(now_ts, 0) else {
        return false;
    };
    let day_diff = now.num_days_from_ce() - dt.num_days_from_ce();
    match hint {
        "today" => day_diff == 0,
        "yesterday" => day_diff == 1,
        "last week" => (0..=14).contains(&day_diff),
        "last month" => (0..=45).contains(&day_diff),
        _ => true,
    }
}

fn run_fts_query(
    db: &SearchDb,
    match_expr: &str,
) -> (
    Vec<i64>,
    HashMap<i64, (String, String, Option<u32>, Option<u32>)>,
) {
    let mut ranked = Vec::new();
    let mut best_chunk: HashMap<i64, (String, String, Option<u32>, Option<u32>)> = HashMap::new();
    if match_expr.is_empty() {
        return (ranked, best_chunk);
    }

    if let Ok(mut stmt) = db.connection().prepare(
        "SELECT c.file_id, c.chunk_type, c.text, c.start_sec, c.end_sec
         FROM chunks_fts f
         JOIN chunks c ON c.id = f.rowid
         WHERE chunks_fts MATCH ?1
         ORDER BY bm25(chunks_fts)
         LIMIT 100",
    ) {
        if let Ok(rows) = stmt.query_map(params![match_expr], |r| {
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
                let entry = (
                    chunk_type.clone(),
                    text.chars().take(180).collect::<String>(),
                    start_sec.map(|v| v as u32),
                    end_sec.map(|v| v as u32),
                );
                if let Some(existing) = best_chunk.get_mut(&file_id) {
                    // Prefer content/transcript chunks over synthetic metadata/filename rows.
                    if matches!(existing.0.as_str(), "metadata" | "filename")
                        && !matches!(chunk_type.as_str(), "metadata" | "filename")
                    {
                        *existing = entry;
                    }
                } else {
                    ranked.push(file_id);
                    best_chunk.insert(file_id, entry);
                }
            }
        }
    }
    (ranked, best_chunk)
}

fn scan_all_file_ids(db: &SearchDb) -> Vec<i64> {
    let mut ids = Vec::new();
    if let Ok(mut stmt) = db
        .connection()
        .prepare("SELECT id FROM files ORDER BY modified_at DESC LIMIT 500")
    {
        if let Ok(rows) = stmt.query_map([], |r| r.get::<_, i64>(0)) {
            for id in rows.flatten() {
                ids.push(id);
            }
        }
    }
    ids
}

/// For slot-only queries (where FTS5 had no residual text), pick the most informative
/// chunk for `file_id`, preferring timestamped `audio_transcript`/`video_scene` chunks
/// that mention any extracted `slots.objects` term so `Play from M:SS` still fires.
fn lookup_best_slot_chunk(
    conn: &rusqlite::Connection,
    file_id: i64,
    objects: &[String],
) -> Option<(String, String, Option<u32>, Option<u32>)> {
    let mut stmt = conn
        .prepare(
            "SELECT chunk_type, text, start_sec, end_sec
             FROM chunks
             WHERE file_id = ?1 AND chunk_type NOT IN ('metadata', 'filename')
             ORDER BY chunk_index ASC
             LIMIT 32",
        )
        .ok()?;
    let rows = stmt
        .query_map(params![file_id], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, Option<i64>>(2)?,
                r.get::<_, Option<i64>>(3)?,
            ))
        })
        .ok()?;

    let mut best: Option<(i32, String, String, Option<u32>, Option<u32>)> = None;
    for row in rows.flatten() {
        let (ctype, text, s, e) = row;
        let low = text.to_lowercase();
        let obj_hits = objects
            .iter()
            .filter(|o| low.contains(o.as_str()))
            .count() as i32;
        let has_ts = if s.is_some() { 2 } else { 0 };
        let type_bonus = match ctype.as_str() {
            "audio_transcript" | "video_scene" => 2,
            "image_ocr" => 1,
            _ => 0,
        };
        let score = obj_hits * 10 + has_ts + type_bonus;
        let snippet: String = text.chars().take(180).collect();
        if best.as_ref().map_or(true, |(bs, _, _, _, _)| score > *bs) {
            best = Some((
                score,
                ctype,
                snippet,
                s.map(|v| v as u32),
                e.map(|v| v as u32),
            ));
        }
    }
    best.map(|(_, c, t, s, e)| (c, t, s, e))
}

pub fn execute_search(
    db: &SearchDb,
    query: &str,
    category_filter: &str,
    limit: u32,
    known_contacts: &[String],
) -> SearchResponse {
    execute_search_with_options(
        db,
        query,
        category_filter,
        limit,
        known_contacts,
        None,
        Utc::now().timestamp(),
    )
}

pub fn execute_search_with_options(
    db: &SearchDb,
    query: &str,
    category_filter: &str,
    limit: u32,
    known_contacts: &[String],
    query_vec: Option<&[f32]>,
    now_ts: i64,
) -> SearchResponse {
    let start = Instant::now();
    let slots = parse_query_slots(query, known_contacts);
    let sanitized_and = sanitize_fts5_query(&slots.residual_text);
    let has_slot_filters = slots.location.is_some()
        || slots.season.is_some()
        || !slots.people.is_empty()
        || !slots.objects.is_empty()
        || slots.date_hint.is_some()
        || slots.file_type.is_some();

    if sanitized_and.is_empty() && !has_slot_filters && query_vec.is_none() {
        return SearchResponse {
            query: query.to_string(),
            latency_ms: start.elapsed().as_millis() as u32,
            ..Default::default()
        };
    }

    // 1. Primary FTS5 AND match on residual text
    let (mut fts_ranked, mut best_chunk_for_file) = run_fts_query(db, &sanitized_and);

    // 2. Fallback to FTS5 OR match if AND produced 0 results
    if fts_ranked.is_empty() && !sanitized_and.is_empty() {
        let sanitized_or = sanitize_fts5_or_query(&slots.residual_text);
        let (or_ranked, or_chunks) = run_fts_query(db, &sanitized_or);
        fts_ranked = or_ranked;
        best_chunk_for_file = or_chunks;
    }

    // 3. Pure slot query OR slot-bearing query with no literal residual hit -> scan files table
    if fts_ranked.is_empty() && has_slot_filters {
        fts_ranked = scan_all_file_ids(db);
    }

    // 4. Optional Tier 2 256d vector ranking within strict SEMANTIC_TIMEOUT budget
    let vec_ranked: Vec<i64> = match query_vec {
        Some(v) if start.elapsed() < SEMANTIC_TIMEOUT => db.query_top_k_vectors(v, 100),
        _ => Vec::new(),
    };

    let fused = fuse_rrf(&fts_ranked, &vec_ranked);

    let conn = db.connection();
    let mut counts = CategoryCounts::default();
    let mut hits = Vec::new();
    let want_cat_norm = category_filter.trim().to_ascii_lowercase();

    for ranked in fused {
        let row = conn.query_row(
            "SELECT path, filename, file_type, size_bytes, modified_at, season, location_city,
                    location_country, summary, tags_csv, objects_csv, people_csv, thumbnail_path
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
                    r.get::<_, Option<String>>(7)?,
                    r.get::<_, Option<String>>(8)?,
                    r.get::<_, String>(9)?,
                    r.get::<_, String>(10)?,
                    r.get::<_, String>(11)?,
                    r.get::<_, Option<String>>(12)?,
                ))
            },
        );

        let Ok((
            path,
            filename,
            file_type,
            size_bytes,
            modified_at,
            season,
            location,
            country,
            summary,
            tags_csv,
            objects_csv,
            people_csv,
            thumbnail_path,
        )) = row
        else {
            continue;
        };

        // Enforce deterministic slot filters
        if let Some(ref want_loc) = slots.location {
            let loc_ok = location
                .as_deref()
                .is_some_and(|l| l.eq_ignore_ascii_case(want_loc))
                || country
                    .as_deref()
                    .is_some_and(|c| c.eq_ignore_ascii_case(want_loc));
            if !loc_ok {
                continue;
            }
        }
        if let Some(ref want_season) = slots.season {
            if !season
                .as_deref()
                .is_some_and(|s| s.eq_ignore_ascii_case(want_season))
            {
                continue;
            }
        }
        if !slots.people.is_empty() {
            let ppl_lower = people_csv.to_lowercase();
            let all_people_match = slots.people.iter().all(|person| {
                let first = person
                    .split_whitespace()
                    .next()
                    .unwrap_or(person)
                    .to_lowercase();
                ppl_lower.contains(&first)
            });
            if !all_people_match {
                continue;
            }
        }
        if !slots.objects.is_empty() {
            let hay = format!(
                "{} {} {} {}",
                objects_csv.to_lowercase(),
                tags_csv.to_lowercase(),
                filename.to_lowercase(),
                best_chunk_for_file
                    .get(&ranked.file_id)
                    .map(|(_, s, _, _)| s.to_lowercase())
                    .unwrap_or_default()
            );
            if !slots.objects.iter().all(|o| hay.contains(o.as_str())) {
                continue;
            }
        }
        if let Some(ref hint) = slots.date_hint {
            if !matches_date_hint(hint, modified_at, now_ts) {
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

        let active_filter = if want_cat_norm != "all" && !want_cat_norm.is_empty() {
            want_cat_norm.as_str()
        } else if let Some(ref ft) = slots.file_type {
            ft.as_str()
        } else {
            "all"
        };
        if active_filter != "all" && active_filter != file_type {
            continue;
        }
        if hits.len() >= limit as usize {
            continue;
        }

        let (chunk_type, snippet, start_sec, end_sec) = best_chunk_for_file
            .get(&ranked.file_id)
            .cloned()
            .or_else(|| lookup_best_slot_chunk(conn, ranked.file_id, &slots.objects))
            .unwrap_or_else(|| {
                (
                    "filename".into(),
                    summary.clone().unwrap_or_default(),
                    None,
                    None,
                )
            });

        let match_label = match (cat, chunk_type.as_str()) {
            (SearchCategory::Audio, "audio_transcript") => "Lyrics ASR Match",
            (SearchCategory::Videos, "audio_transcript") => "Scene & ASR Match",
            (SearchCategory::Videos, "video_scene") => "Scene Match",
            (SearchCategory::Photos, _) if !people_csv.is_empty() => "Scene & People Match",
            (SearchCategory::Photos, "image_ocr") => "Image OCR Match",
            (SearchCategory::Photos, _) => "Scene Match",
            (SearchCategory::Docs, "image_ocr") => "Scanned OCR Match",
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
            modified_display: format_modified_display(modified_at, now_ts),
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
    let lower = filename.to_ascii_lowercase();
    match cat {
        SearchCategory::Docs => {
            if lower.ends_with(".fcstd")
                || lower.ends_with(".step")
                || lower.ends_with(".stp")
                || lower.ends_with(".stl")
            {
                vec![
                    HitAction {
                        id: "open_freecad".into(),
                        label: "Open in FreeCAD".into(),
                        start_sec: None,
                    },
                    HitAction {
                        id: "reveal".into(),
                        label: "Show in Files".into(),
                        start_sec: None,
                    },
                ]
            } else if lower.ends_with(".pdf") {
                vec![
                    HitAction {
                        id: "open".into(),
                        label: "View PDF".into(),
                        start_sec: None,
                    },
                    HitAction {
                        id: "reveal".into(),
                        label: "Show in Files".into(),
                        start_sec: None,
                    },
                ]
            } else {
                vec![
                    HitAction {
                        id: "open".into(),
                        label: "Open".into(),
                        start_sec: None,
                    },
                    HitAction {
                        id: "reveal".into(),
                        label: "Show in Files".into(),
                        start_sec: None,
                    },
                ]
            }
        }
        SearchCategory::Audio => vec![
            HitAction {
                id: "play_music".into(),
                label: "Play in Music".into(),
                start_sec,
            },
            HitAction {
                id: "view_lyrics".into(),
                label: "View Lyrics".into(),
                start_sec,
            },
        ],
        SearchCategory::Photos => vec![
            HitAction {
                id: "view_photo".into(),
                label: "View Photo".into(),
                start_sec: None,
            },
            HitAction {
                id: "reveal".into(),
                label: "Show in Files".into(),
                start_sec: None,
            },
        ],
        SearchCategory::Videos => {
            let play_label = match start_sec {
                Some(s) => format!("Play from {}:{:02}", s / 60, s % 60),
                None => "Play Video".into(),
            };
            vec![
                HitAction {
                    id: "play_video".into(),
                    label: play_label,
                    start_sec,
                },
                HitAction {
                    id: "open_video".into(),
                    label: "Open Video".into(),
                    start_sec: None,
                },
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

    const NOW: i64 = 1_766_230_000; // Dec 2025

    fn seed_mockup_db() -> (SearchDb, i64, i64) {
        let mut db = SearchDb::open_in_memory().unwrap();

        let doc = FileRecord {
            path: "/home/alex/Documents/chassis_bracket_v2_spec.pdf".into(),
            filename: "chassis_bracket_v2_spec.pdf".into(),
            device_id: 1,
            inode: 1,
            blake3_hash: "doc1".into(),
            mime_type: "application/pdf".into(),
            file_type: "docs".into(),
            size_bytes: 1_400_000,
            created_at: NOW - 3600,
            modified_at: NOW - 3600,
            season: Some("winter".into()),
            location_city: None,
            location_country: None,
            summary: Some("Engineering design specification for ProtOS chassis bracket assembly v2.".into()),
            tags_csv: "engineering, cad, spec, chassis".into(),
            objects_csv: "bracket".into(),
            people_csv: String::new(),
            thumbnail_path: None,
        };
        let doc_id = db
            .upsert_file_atomic(
                &doc,
                &[ChunkRecord {
                    chunk_type: ChunkType::DocText,
                    chunk_index: 0,
                    text: "Chassis bracket assembly v2 structural load design specification.".into(),
                    start_sec: None,
                    end_sec: None,
                }],
            )
            .unwrap();

        let song = FileRecord {
            path: "/home/alex/Music/The Beatles - Yesterday.flac".into(),
            filename: "The Beatles - Yesterday.flac".into(),
            device_id: 1,
            inode: 2,
            blake3_hash: "song2".into(),
            mime_type: "audio/flac".into(),
            file_type: "audio".into(),
            size_bytes: 3_200_000,
            created_at: NOW - 86_400 * 30,
            modified_at: NOW - 86_400 * 30,
            season: None,
            location_city: None,
            location_country: None,
            summary: None,
            tags_csv: "classic, 1965, rock".into(),
            objects_csv: String::new(),
            people_csv: String::new(),
            thumbnail_path: None,
        };
        db.upsert_file_atomic(
            &song,
            &[ChunkRecord {
                chunk_type: ChunkType::AudioTranscript,
                chunk_index: 0,
                text: "Yesterday, all my troubles seemed so far away".into(),
                start_sec: Some(14),
                end_sec: Some(26),
            }],
        )
        .unwrap();

        let photo = FileRecord {
            path: "/home/alex/Pictures/golden_retriever_and_alex_beach.jpg".into(),
            filename: "golden_retriever_and_alex_beach.jpg".into(),
            device_id: 1,
            inode: 3,
            blake3_hash: "pic3".into(),
            mime_type: "image/jpeg".into(),
            file_type: "photos".into(),
            size_bytes: 3_800_000,
            created_at: NOW - 86_400 * 10,
            modified_at: NOW - 86_400 * 10,
            season: Some("summer".into()),
            location_city: Some("Prague".into()),
            location_country: Some("Czechia".into()),
            summary: Some("Golden retriever dog running on beach with friend Alex.".into()),
            tags_csv: "dog, beach, summer".into(),
            objects_csv: "dog, beach".into(),
            people_csv: "Alex M.".into(),
            thumbnail_path: None,
        };
        let photo_id = db.upsert_file_atomic(&photo, &[]).unwrap();

        let video = FileRecord {
            path: "/home/alex/Videos/30th_birthday_celebration_cake.mp4".into(),
            filename: "30th_birthday_celebration_cake.mp4".into(),
            device_id: 1,
            inode: 4,
            blake3_hash: "vid4".into(),
            mime_type: "video/mp4".into(),
            file_type: "videos".into(),
            size_bytes: 44_145_049,
            created_at: NOW - 86_400,
            modified_at: NOW - 86_400,
            season: Some("autumn".into()),
            location_city: Some("Prague".into()),
            location_country: Some("Czechia".into()),
            summary: None,
            tags_csv: "birthday, cake, party".into(),
            objects_csv: "cake, person".into(),
            people_csv: "David K., Elena R.".into(),
            thumbnail_path: None,
        };
        db.upsert_file_atomic(
            &video,
            &[ChunkRecord {
                chunk_type: ChunkType::AudioTranscript,
                chunk_index: 0,
                text: "Happy 30th birthday! Blow out the candles on the cake!".into(),
                start_sec: Some(28),
                end_sec: Some(34),
            }],
        )
        .unwrap();

        (db, doc_id, photo_id)
    }

    #[test]
    fn satisfies_all_four_mockup_queries_and_pure_slots() {
        let (db, _doc_id, _photo_id) = seed_mockup_db();
        let contacts = vec!["Alex M.".to_string(), "David K.".to_string()];

        let q1 = execute_search_with_options(&db, "chassis bracket design document", "all", 10, &contacts, None, NOW);
        assert_eq!(q1.hits.len(), 1);
        assert_eq!(q1.hits[0].filename, "chassis_bracket_v2_spec.pdf");
        assert_eq!(q1.hits[0].actions[0].label, "View PDF");

        let q2 = execute_search_with_options(&db, "yesterday all my troubles seemed so far away", "all", 10, &contacts, None, NOW);
        assert_eq!(q2.hits.len(), 1);
        assert_eq!(q2.hits[0].match_label, "Lyrics ASR Match");
        assert_eq!(q2.hits[0].start_sec, Some(14));

        let q3 = execute_search_with_options(&db, "dog and friend on a beach", "all", 10, &contacts, None, NOW);
        assert_eq!(q3.hits.len(), 1);
        assert_eq!(q3.hits[0].filename, "golden_retriever_and_alex_beach.jpg");

        let q4 = execute_search_with_options(&db, "birthday video cake", "all", 10, &contacts, None, NOW);
        assert_eq!(q4.hits.len(), 1);
        assert_eq!(q4.hits[0].actions[0].label, "Play from 0:28");

        let pure_slot = execute_search_with_options(&db, "photos from Praha last summer", "all", 10, &contacts, None, NOW);
        assert_eq!(pure_slot.hits.len(), 1);
        assert_eq!(pure_slot.hits[0].location.as_deref(), Some("Prague"));

        let date_filter = execute_search_with_options(&db, "from yesterday", "all", 10, &contacts, None, NOW);
        assert_eq!(date_filter.hits.len(), 1);
        assert_eq!(date_filter.hits[0].filename, "30th_birthday_celebration_cake.mp4");
        assert!(date_filter.hits[0].modified_display.starts_with("Yesterday,"));
    }

    #[test]
    fn hybrid_vector_search_boosts_rrf_rank() {
        let (db, doc_id, photo_id) = seed_mockup_db();
        db.upsert_embedding(doc_id, doc_id, &[0.1, 0.9, 0.0]).unwrap();
        db.upsert_embedding(photo_id, photo_id, &[0.98, 0.02, 0.0]).unwrap();

        let res = execute_search_with_options(
            &db,
            "sunny coast",
            "all",
            10,
            &[],
            Some(&[1.0, 0.0, 0.0]),
            NOW,
        );
        assert!(!res.hits.is_empty());
        assert_eq!(res.hits[0].filename, "golden_retriever_and_alex_beach.jpg");
    }

    #[test]
    fn cad_file_exposes_open_in_freecad_action() {
        let actions = build_actions(SearchCategory::Docs, "chassis_bracket_v2.fcstd", None);
        assert_eq!(actions[0].id, "open_freecad");
        assert_eq!(actions[0].label, "Open in FreeCAD");
    }
}
