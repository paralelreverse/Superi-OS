//! `ultima-enrichd` — Idle-only sequential background metadata enricher.
//! Runs a startup directory walk + live recursive `notify` watcher over user folders
//! (`~/Documents`, `~/Downloads`, `~/Pictures`, `~/Music`, `~/Videos`) with 30s save
//! debounce, `blake3` hash dedupe, deleted-file cleanup, real AC/CPU/AI-master probing,
//! and non-clobbering writeback of Classic, Tier 1, and Tier 2 (`LFM3-VL` summaries +
//! 256d vectors) into `xattr` + `metadata_store.db` + `search.db`.

mod classic;
mod debounce;
mod idle_queue;
mod tier1;
mod tier2;

use classic::extract_classic_record;
use debounce::{SaveDebouncer, DEFAULT_SAVE_DEBOUNCE};
use idle_queue::{EnrichmentStage, SequentialIdleQueue, SystemPowerState};
use notify::{RecommendedWatcher, RecursiveMode, Watcher};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use tier1::{run_tier1_for_file, Tier1ModelPaths};
use tier2::{generate_doc_summary, generate_embedding_256d};
use ultima_search_core::db::SearchDb;
use ultima_search_core::xattr_store::{MetadataFallbackDb, UltimaXattrs};

fn watched_user_dirs() -> Vec<PathBuf> {
    let mut out = Vec::new();
    for dir in [
        dirs::document_dir(),
        dirs::download_dir(),
        dirs::picture_dir(),
        dirs::audio_dir(),
        dirs::video_dir(),
    ]
    .into_iter()
    .flatten()
    {
        if dir.is_dir() {
            out.push(dir);
        }
    }
    out
}

fn walk_files_bounded(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    if depth == 0 || out.len() >= 5000 {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let p = entry.path();
        if let Some(name) = p.file_name().and_then(|n| n.to_str()) {
            if name.starts_with('.') {
                continue;
            }
        }
        if p.is_dir() {
            walk_files_bounded(&p, depth - 1, out);
        } else if p.is_file() {
            out.push(p);
        }
    }
}

fn read_system_power_state() -> SystemPowerState {
    let mut on_ac_power = true;
    if let Ok(entries) = fs::read_dir("/sys/class/power_supply") {
        for e in entries.flatten() {
            let p = e.path();
            if fs::read_to_string(p.join("type"))
                .unwrap_or_default()
                .trim()
                .eq_ignore_ascii_case("Battery")
            {
                if fs::read_to_string(p.join("status"))
                    .unwrap_or_default()
                    .trim()
                    .eq_ignore_ascii_case("Discharging")
                {
                    on_ac_power = false;
                }
            }
        }
    }

    let cpu_load_pct = fs::read_to_string("/proc/loadavg")
        .ok()
        .and_then(|s| s.split_whitespace().next().and_then(|v| v.parse::<f32>().ok()))
        .map(|load1| (load1 * 25.0).clamp(0.0, 100.0))
        .unwrap_or(15.0);

    let settings_json = dirs::config_dir()
        .map(|c| c.join("ultima/settings.json"))
        .and_then(|p| fs::read_to_string(p).ok())
        .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok());

    let tier2_enabled = settings_json
        .as_ref()
        .and_then(|v| v.get("tier2_multimodal_search")?.as_bool())
        .unwrap_or(true); // the service only runs where the PC can handle it
    let ai_master_enabled = settings_json
        .as_ref()
        .and_then(|v| v.get("ai_master_enabled")?.as_bool())
        .unwrap_or(true);

    SystemPowerState {
        on_ac_power,
        cpu_load_pct,
        tier2_enabled,
        ai_master_enabled,
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt()
        .with_env_filter("ultima_enrichd=info")
        .init();

    let data_dir = dirs::data_local_dir()
        .unwrap_or_else(|| PathBuf::from("/tmp"))
        .join("ultima/search");
    fs::create_dir_all(&data_dir)?;

    let mut search_db = SearchDb::open(&data_dir.join("search.db"))?;
    let pruned = search_db.prune_missing_files().unwrap_or(0);
    if pruned > 0 {
        tracing::info!(pruned, "Removed stale entries for deleted files on startup");
    }

    let fallback_db = MetadataFallbackDb::open(&data_dir.join("metadata_store.db"))?;
    let mut debouncer = SaveDebouncer::new(DEFAULT_SAVE_DEBOUNCE);
    let mut queue = SequentialIdleQueue::new();
    let tier1_models = Tier1ModelPaths::default();
    let ai_endpoint = std::env::var("ULTIMA_AI_ENDPOINT")
        .unwrap_or_else(|_| "http://127.0.0.1:11435".to_string());
    let search_endpoint = std::env::var("ULTIMA_AI_SEARCH_ENDPOINT")
        .unwrap_or_else(|_| "http://127.0.0.1:11437".to_string());

    // 1. Startup bounded directory walk to seed the index immediately.
    let watch_roots = watched_user_dirs();
    let mut initial_files = Vec::new();
    for root in &watch_roots {
        walk_files_bounded(root, 4, &mut initial_files);
    }
    let initial_tier2 = read_system_power_state().tier2_enabled;
    for path in initial_files {
        queue.enqueue_file(path, initial_tier2);
    }

    // 2. Live recursive notify watcher feeding 30s SaveDebouncer (handles creates, edits, deletes).
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<PathBuf>();
    let mut watcher: Option<RecommendedWatcher> = notify::recommended_watcher(move |res: Result<notify::Event, _>| {
        if let Ok(ev) = res {
            for p in ev.paths {
                let _ = tx.send(p);
            }
        }
    })
    .ok();
    if let Some(ref mut w) = watcher {
        for root in &watch_roots {
            let _ = w.watch(root, RecursiveMode::Recursive);
        }
    }

    tracing::info!(?data_dir, roots = watch_roots.len(), "ultima-enrichd started");

    let mut tick = tokio::time::interval(Duration::from_secs(2));
    loop {
        tick.tick().await;
        let now = Instant::now();
        while let Ok(changed_path) = rx.try_recv() {
            if !changed_path.exists() {
                let p_str = changed_path.to_string_lossy().to_string();
                let _ = search_db.delete_file_by_path(&p_str);
            } else if changed_path.is_file() {
                debouncer.record_event(changed_path, now);
            }
        }

        let power = read_system_power_state();
        for ready_path in debouncer.drain_ready(now) {
            if ready_path.is_file() {
                queue.enqueue_file(ready_path, power.tier2_enabled);
            } else {
                let p_str = ready_path.to_string_lossy().to_string();
                let _ = search_db.delete_file_by_path(&p_str);
            }
        }

        if let Some(job) = queue.pop_next(power) {
            if !job.path.is_file() {
                let p_str = job.path.to_string_lossy().to_string();
                let _ = search_db.delete_file_by_path(&p_str);
                if job.stage != EnrichmentStage::Classic {
                    queue.mark_heavy_stage_finished();
                }
                continue;
            }

            match job.stage {
                EnrichmentStage::Classic => {
                    if let Ok((mut record, chunks)) = extract_classic_record(&job.path, None) {
                        if debouncer.has_content_changed(&job.path, &record.blake3_hash) {
                            let existing_tags: Vec<String> = record
                                .tags_csv
                                .split(',')
                                .map(|s| s.trim().to_string())
                                .filter(|s| !s.is_empty())
                                .collect();
                            let patch = UltimaXattrs {
                                tags: existing_tags,
                                season: record.season.clone(),
                                location: record.location_city.clone(),
                                hash: Some(record.blake3_hash.clone()),
                                ..Default::default()
                            };
                            if let Ok(merged) = fallback_db.merge_and_save_for_file(&job.path, &patch)
                            {
                                if !merged.tags.is_empty() {
                                    record.tags_csv = merged.tags.join(", ");
                                }
                                if !merged.objects.is_empty() {
                                    record.objects_csv = merged.objects.join(", ");
                                }
                                if !merged.people.is_empty() {
                                    record.people_csv = merged.people.join(", ");
                                }
                                if record.summary.is_none() {
                                    record.summary = merged.summary;
                                }
                            }
                            let _ = search_db.upsert_file_atomic(&record, &chunks);
                        }
                    }
                }
                EnrichmentStage::Tier1VisionOcrAsr => {
                    let (file_type, _) = classic::classify_file_type(&job.path);
                    let path_str = job.path.to_string_lossy().to_string();
                    let hash = search_db
                        .get_file_by_path(&path_str)
                        .map(|f| f.blake3_hash)
                        .unwrap_or_default();
                    let res = run_tier1_for_file(&job.path, file_type, &hash, &tier1_models);
                    if !res.chunks.is_empty()
                        || !res.people.is_empty()
                        || !res.objects.is_empty()
                        || !res.faces.is_empty()
                        || res.thumbnail_path.is_some()
                    {
                        let _ = search_db.update_tier1_metadata(
                            &path_str,
                            &res.people,
                            &res.objects,
                            &res.chunks,
                        );
                        if !res.faces.is_empty() {
                            let _ = search_db.upsert_faces(&path_str, &res.faces);
                        }
                        if let Some(ref thumb) = res.thumbnail_path {
                            let _ = search_db.update_thumbnail(&path_str, thumb);
                        }
                        let formatted_transcript = {
                            let lines: Vec<String> = res
                                .chunks
                                .iter()
                                .filter(|c| c.chunk_type == ultima_search_core::db::ChunkType::AudioTranscript)
                                .map(|c| {
                                    let s = c.start_sec.unwrap_or(0).max(0);
                                    let e = c.end_sec.unwrap_or(s).max(s);
                                    format!(
                                        "[{:02}:{:02} - {:02}:{:02}] {}",
                                        s / 60,
                                        s % 60,
                                        e / 60,
                                        e % 60,
                                        c.text.trim()
                                    )
                                })
                                .collect();
                            if lines.is_empty() {
                                None
                            } else {
                                Some(lines.join("\n"))
                            }
                        };
                        let patch = UltimaXattrs {
                            people: res.people,
                            objects: res.objects,
                            ocr: res.ocr_snippet,
                            transcript: formatted_transcript,
                            ..Default::default()
                        };
                        let _ = fallback_db.merge_and_save_for_file(&job.path, &patch);
                    }
                    queue.mark_heavy_stage_finished();
                }
                EnrichmentStage::Tier2MultimodalVectors => {
                    let path_str = job.path.to_string_lossy().to_string();
                    if let Some((file_id, searchable)) =
                        search_db.get_searchable_text_for_file(&path_str)
                    {
                        if let Some(vec256) = generate_embedding_256d(&search_endpoint, &searchable).await
                        {
                            let _ = search_db.upsert_embedding(file_id, file_id, &vec256);
                        }
                    }
                    queue.mark_heavy_stage_finished();
                }
                EnrichmentStage::Tier2DocSummary => {
                    let (file_type, _) = classic::classify_file_type(&job.path);
                    if file_type == "docs" {
                        if let Some(excerpt) = classic::extract_document_text(&job.path) {
                            if let Some(summary) =
                                generate_doc_summary(&ai_endpoint, &job.path, &excerpt).await
                            {
                                let path_str = job.path.to_string_lossy().to_string();
                                let _ = search_db.update_summary(&path_str, &summary);
                                let patch = UltimaXattrs {
                                    summary: Some(summary),
                                    ..Default::default()
                                };
                                let _ = fallback_db.merge_and_save_for_file(&job.path, &patch);
                            }
                        }
                    }
                    queue.mark_heavy_stage_finished();
                }
            }
        }
    }
}
