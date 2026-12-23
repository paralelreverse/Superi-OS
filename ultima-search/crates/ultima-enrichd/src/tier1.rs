//! Looks into pictures, recordings and scanned pages, one file after the other:
//! - Faces: `ultima-vision-worker` (YuNet and SFace), compared with the names given in Photos
//! - Speech: `ultima-transcribe` (Whisper medium, any language) or a subtitle file next to it
//! - Text in pictures and scanned PDFs: Tesseract

use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use ultima_search_core::db::{cosine_similarity, ChunkRecord, ChunkType};

pub const DEFAULT_FACE_MATCH_THRESHOLD: f32 = 0.42;
pub const SCANNED_PDF_MIN_CHARS: usize = 20;

/// Small copies of photos and one picture of each video, for the search cards and the search model.
pub fn thumbnails_dir() -> PathBuf {
    dirs::data_local_dir().unwrap_or_else(|| PathBuf::from("/tmp")).join("ultima/search/thumbnails")
}

fn thumbnail_for(blake3_hash: &str) -> Option<PathBuf> {
    let dir = thumbnails_dir();
    fs::create_dir_all(&dir).ok()?;
    let short: String = blake3_hash.chars().take(16).collect();
    (!short.is_empty()).then(|| dir.join(format!("{short}.jpg")))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FaceTemplate {
    pub contact_name: String,
    pub embedding: Vec<f32>,
}

#[derive(Debug, Clone, Default)]
pub struct Tier1EnrichmentOutput {
    pub people: Vec<String>,
    pub ocr_snippet: Option<String>,
    pub faces: Vec<(String, f32, Option<i64>)>,
    pub thumbnail_path: Option<String>,
    pub chunks: Vec<ChunkRecord>,
}

/// True when a PDF has too little embedded text and should fall back to OCR.
pub fn needs_scanned_pdf_ocr(extracted_text_len: usize) -> bool {
    extracted_text_len < SCANNED_PDF_MIN_CHARS
}

/// Load enrolled contact face embeddings from `~/.local/share/ultima/contacts/face_embeddings.json`.
pub fn load_contact_face_templates() -> Vec<FaceTemplate> {
    let Some(base) = dirs::data_local_dir() else {
        return Vec::new();
    };
    let path = base.join("ultima/contacts/face_embeddings.json");
    fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

/// Match a face embedding vector against known local contact templates.
pub fn match_face_embedding(
    embedding: &[f32],
    templates: &[FaceTemplate],
    threshold: f32,
) -> Option<(String, f32)> {
    let mut best: Option<(String, f32)> = None;
    for t in templates {
        let sim = cosine_similarity(embedding, &t.embedding);
        if sim >= threshold && best.as_ref().map_or(true, |(_, b)| sim > *b) {
            best = Some((t.contact_name.clone(), sim));
        }
    }
    best
}

#[derive(Debug, Deserialize)]
struct VisionWorkerFace {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    embedding: Option<Vec<f32>>,
    #[serde(default)]
    confidence: Option<f32>,
}

#[derive(Debug, Deserialize)]
struct VisionWorkerJson {
    #[serde(default)]
    faces: Vec<VisionWorkerFace>,
    #[serde(default)]
    caption: Option<String>,
}

/// Parse JSON output from `ultima-vision-worker` and resolve face embeddings against Contacts.
pub fn parse_vision_worker_json(
    json_text: &str,
    templates: &[FaceTemplate],
    timestamp_sec: Option<i64>,
) -> Tier1EnrichmentOutput {
    let mut out = Tier1EnrichmentOutput::default();
    let Ok(parsed) = serde_json::from_str::<VisionWorkerJson>(json_text) else {
        return out;
    };
    for face in parsed.faces {
        if let Some(emb) = face.embedding {
            if let Some((contact, score)) =
                match_face_embedding(&emb, templates, DEFAULT_FACE_MATCH_THRESHOLD)
            {
                if !out.people.contains(&contact) {
                    out.people.push(contact.clone());
                }
                out.faces.push((contact, score, timestamp_sec));
                continue;
            }
        }
        if let Some(name) = face.name {
            let clean = name.trim().to_string();
            if !clean.is_empty() {
                if !out.people.contains(&clean) {
                    out.people.push(clean.clone());
                }
                out.faces
                    .push((clean, face.confidence.unwrap_or(0.8), timestamp_sec));
            }
        }
    }
    if let Some(cap) = parsed.caption {
        let clean = cap.trim();
        if !clean.is_empty() {
            out.chunks.push(ChunkRecord {
                chunk_type: ChunkType::VideoScene,
                chunk_index: 3000 + timestamp_sec.unwrap_or(0),
                text: clean.to_string(),
                start_sec: timestamp_sec,
                end_sec: timestamp_sec,
            });
        }
    }
    out
}

/// Parse timestamped ASR lines formatted as `[00:14 - 00:26] Yesterday, all my troubles...`.
pub fn parse_timestamped_transcript(raw: &str) -> Vec<ChunkRecord> {
    let mut chunks = Vec::new();
    for (idx, line) in raw.lines().enumerate() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix('[') {
            if let Some((range, text)) = rest.split_once(']') {
                let mut parts = range.split('-').map(str::trim);
                let start_sec = parts.next().and_then(parse_timestamp_sec);
                let end_sec = parts.next().and_then(parse_timestamp_sec);
                let clean = text.trim();
                if !clean.is_empty() {
                    chunks.push(ChunkRecord {
                        chunk_type: ChunkType::AudioTranscript,
                        chunk_index: 2000 + idx as i64,
                        text: clean.to_string(),
                        start_sec,
                        end_sec,
                    });
                    continue;
                }
            }
        }
        chunks.push(ChunkRecord {
            chunk_type: ChunkType::AudioTranscript,
            chunk_index: 2000 + idx as i64,
            text: trimmed.to_string(),
            start_sec: None,
            end_sec: None,
        });
    }
    chunks
}

/// Parse `.srt` or `.vtt` subtitle transcripts into timestamped `AudioTranscript` chunks.
pub fn parse_srt_or_vtt_transcript(raw: &str) -> Vec<ChunkRecord> {
    let mut chunks = Vec::new();
    let mut start_sec: Option<i64> = None;
    let mut end_sec: Option<i64> = None;
    let mut text_lines: Vec<String> = Vec::new();
    let mut idx = 0i64;

    let flush = |chunks: &mut Vec<ChunkRecord>,
                 idx: &mut i64,
                 start: &mut Option<i64>,
                 end: &mut Option<i64>,
                 lines: &mut Vec<String>| {
        if !lines.is_empty() {
            let text = lines.join(" ").trim().to_string();
            if !text.is_empty() {
                chunks.push(ChunkRecord {
                    chunk_type: ChunkType::AudioTranscript,
                    chunk_index: 2000 + *idx,
                    text,
                    start_sec: *start,
                    end_sec: *end,
                });
                *idx += 1;
            }
            lines.clear();
        }
        *start = None;
        *end = None;
    };

    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            flush(&mut chunks, &mut idx, &mut start_sec, &mut end_sec, &mut text_lines);
            continue;
        }
        if trimmed.starts_with("WEBVTT") || trimmed.chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        if let Some((lhs, rhs)) = trimmed.split_once("-->") {
            start_sec = parse_timestamp_sec(lhs.trim());
            end_sec = parse_timestamp_sec(rhs.split_whitespace().next().unwrap_or(rhs.trim()));
            continue;
        }
        if start_sec.is_some() {
            text_lines.push(trimmed.to_string());
        }
    }
    flush(&mut chunks, &mut idx, &mut start_sec, &mut end_sec, &mut text_lines);
    chunks
}

/// Parse `.lrc` synced lyrics lines (`[00:14.20] Yesterday, all my troubles...`).
pub fn parse_lrc_transcript(raw: &str) -> Vec<ChunkRecord> {
    let mut entries: Vec<(i64, String)> = Vec::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix('[') {
            if let Some((ts, text)) = rest.split_once(']') {
                if let Some(sec) = parse_timestamp_sec(ts.trim()) {
                    let clean = text.trim();
                    if !clean.is_empty() {
                        entries.push((sec, clean.to_string()));
                    }
                }
            }
        }
    }
    entries
        .iter()
        .enumerate()
        .map(|(i, (start, text))| ChunkRecord {
            chunk_type: ChunkType::AudioTranscript,
            chunk_index: 2000 + i as i64,
            text: text.clone(),
            start_sec: Some(*start),
            end_sec: entries.get(i + 1).map(|(next, _)| *next),
        })
        .collect()
}

fn parse_timestamp_sec(tok: &str) -> Option<i64> {
    let clean = tok.split(&[',', '.'][..]).next()?.trim();
    let parts: Vec<&str> = clean.split(':').collect();
    match parts.as_slice() {
        [m, s] => Some(m.parse::<i64>().ok()? * 60 + s.parse::<i64>().ok()?),
        [h, m, s] => {
            Some(h.parse::<i64>().ok()? * 3600 + m.parse::<i64>().ok()? * 60 + s.parse::<i64>().ok()?)
        }
        _ => None,
    }
}

fn load_sidecar_transcript(path: &Path) -> Vec<ChunkRecord> {
    for ext in ["lrc", "srt", "vtt"] {
        let candidate = path.with_extension(ext);
        if candidate.is_file() {
            if let Ok(raw) = fs::read_to_string(&candidate) {
                let chunks = if ext == "lrc" {
                    parse_lrc_transcript(&raw)
                } else {
                    parse_srt_or_vtt_transcript(&raw)
                };
                if !chunks.is_empty() {
                    return chunks;
                }
            }
        }
    }
    Vec::new()
}

/// Faces; also keeps a small copy of the photo at `small`.
fn run_vision_worker(
    path: &Path,
    small: Option<&Path>,
    templates: &[FaceTemplate],
    timestamp_sec: Option<i64>,
) -> Tier1EnrichmentOutput {
    let mut cmd = Command::new("ultima-vision-worker");
    if let Some(small) = small {
        cmd.arg("--small").arg(small);
    }
    cmd.arg(path);
    if let Ok(out) = cmd.output() {
        if out.status.success() {
            return parse_vision_worker_json(
                &String::from_utf8_lossy(&out.stdout),
                templates,
                timestamp_sec,
            );
        }
    }
    Tier1EnrichmentOutput::default()
}

/// Tesseract's name for the language of the system, if it knows it.
fn own_language() -> Option<&'static str> {
    let lang = std::env::var("LC_ALL").or_else(|_| std::env::var("LANG")).unwrap_or_default();
    let code = match lang.get(..2)? {
        "sk" => "slk",
        "cs" => "ces",
        "de" => "deu",
        "pl" => "pol",
        "hu" => "hun",
        "fr" => "fra",
        "es" => "spa",
        "it" => "ita",
        "pt" => "por",
        "nl" => "nld",
        _ => return None,
    };
    Path::new(&format!("/usr/share/tesseract/tessdata/{code}.traineddata")).is_file().then_some(code)
}

/// Text in a picture. Only words Tesseract is sure about: in photos of grass and hair it sees letters too.
fn run_image_ocr(path: &Path) -> Option<String> {
    let languages = own_language().map_or("eng".to_string(), |own| format!("{own}+eng"));
    let out = Command::new("tesseract")
        .arg(path)
        .args(["stdout", "--oem", "1", "-l", &languages, "tsv"])
        .output()
        .ok()
        .filter(|o| o.status.success())?;
    sure_words(&String::from_utf8_lossy(&out.stdout))
}

/// From Tesseract's table: level page block par line word left top width height conf text
fn sure_words(table: &str) -> Option<String> {
    let mut lines: Vec<(String, Vec<&str>)> = Vec::new();
    for row in table.lines().skip(1) {
        let cells: Vec<&str> = row.split('\t').collect();
        let [_, page, block, par, line, _, _, _, _, _, conf, word] = cells[..] else { continue };
        if word.trim().is_empty() || conf.parse::<f32>().unwrap_or(-1.0) < 60.0 {
            continue;
        }
        let place = format!("{page}/{block}/{par}/{line}");
        match lines.last_mut() {
            Some((p, words)) if *p == place => words.push(word.trim()),
            _ => lines.push((place, vec![word.trim()])),
        }
    }
    let real = |w: &&str| w.chars().filter(|c| c.is_alphabetic()).count() >= 3;
    lines.retain(|(_, words)| words.iter().any(|w| real(w)));
    // One lonely word is a mistake more often than a text.
    if lines.iter().flat_map(|(_, w)| w).filter(|w| real(w)).count() < 2 {
        return None;
    }
    Some(lines.iter().map(|(_, w)| w.join(" ")).collect::<Vec<_>>().join("\n"))
}

/// OCR pages 1..=5 of a scanned PDF using `pdftoppm` into a temporary directory, then clean up.
pub fn run_scanned_pdf_ocr(path: &Path) -> Option<String> {
    let tmp_dir = std::env::temp_dir().join(format!("ultima_pdf_ocr_{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp_dir);
    fs::create_dir_all(&tmp_dir).ok()?;
    let prefix = tmp_dir.join("page");

    let status = Command::new("pdftoppm")
        .args(["-png", "-f", "1", "-l", "5"])
        .arg(path)
        .arg(&prefix)
        .status()
        .ok()?;
    let mut collected = Vec::new();
    if status.success() {
        let mut pages: Vec<PathBuf> = fs::read_dir(&tmp_dir)
            .ok()
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("png"))
            .collect();
        pages.sort();
        for p in pages {
            if let Some(txt) = run_image_ocr(&p) {
                collected.push(txt);
            }
        }
    }
    let _ = fs::remove_dir_all(&tmp_dir);
    if collected.is_empty() {
        None
    } else {
        Some(collected.join("\n"))
    }
}

fn transcode_to_wav_16k(path: &Path) -> Option<PathBuf> {
    let wav = std::env::temp_dir().join(format!("ultima_asr_{}.wav", std::process::id()));
    let _ = fs::remove_file(&wav);
    let ok = Command::new("ffmpeg")
        .args(["-y", "-loglevel", "error", "-i"])
        .arg(path)
        .args(["-ar", "16000", "-ac", "1", "-f", "wav"])
        .arg(&wav)
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    if ok && wav.is_file() {
        Some(wav)
    } else {
        let _ = fs::remove_file(&wav);
        None
    }
}

fn run_audio_asr(path: &Path) -> Vec<ChunkRecord> {
    let sidecar = load_sidecar_transcript(path);
    if !sidecar.is_empty() {
        return sidecar;
    }

    let wav_opt = transcode_to_wav_16k(path);
    let input = wav_opt.as_deref().unwrap_or(path);
    let mut result = Vec::new();

    if let Ok(out) = Command::new("ultima-transcribe").arg("--times").arg(input).output() {
        if out.status.success() {
            result = parse_timestamped_transcript(&String::from_utf8_lossy(&out.stdout));
        }
    }

    if let Some(wav) = wav_opt {
        let _ = fs::remove_file(wav);
    }
    result
}

/// One picture of a video, two seconds in or at the start of a shorter one.
fn extract_video_thumbnail(path: &Path, out: &Path) -> bool {
    out.is_file()
        || ["2", "0"].into_iter().any(|start| {
            Command::new("ffmpeg")
                .args(["-y", "-loglevel", "error", "-ss", start, "-i"])
                .arg(path)
                .args(["-frames:v", "1", "-vf", "scale=640:-2", "-q:v", "4"])
                .arg(out)
                .status()
                .is_ok_and(|s| s.success())
                && out.is_file()
        })
}

pub fn run_tier1_for_file(
    path: &Path,
    file_type: &str,
    blake3_hash: &str,
) -> Tier1EnrichmentOutput {
    let mut out = Tier1EnrichmentOutput::default();
    let templates = load_contact_face_templates();

    match file_type {
        "photos" => {
            if let Some(ocr) = run_image_ocr(path) {
                out.chunks.push(ChunkRecord {
                    chunk_type: ChunkType::ImageOcr,
                    chunk_index: 1000,
                    text: ocr.clone(),
                    start_sec: None,
                    end_sec: None,
                });
                out.ocr_snippet = Some(ocr.chars().take(1024).collect());
            }
            let small = thumbnail_for(blake3_hash);
            let vis = run_vision_worker(path, small.as_deref(), &templates, None);
            out.people.extend(vis.people);
            out.faces.extend(vis.faces);
            out.chunks.extend(vis.chunks);
            out.thumbnail_path = small.filter(|s| s.is_file()).map(|s| s.to_string_lossy().to_string());
        }
        "docs" => {
            let is_pdf = path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("pdf"));
            if is_pdf {
                let text_len = crate::classic::extract_document_text(path)
                    .map(|t| t.trim().len())
                    .unwrap_or(0);
                if needs_scanned_pdf_ocr(text_len) {
                    if let Some(ocr) = run_scanned_pdf_ocr(path) {
                        out.chunks.push(ChunkRecord {
                            chunk_type: ChunkType::ImageOcr,
                            chunk_index: 1000,
                            text: ocr.clone(),
                            start_sec: None,
                            end_sec: None,
                        });
                        out.ocr_snippet = Some(ocr.chars().take(1024).collect());
                    }
                }
            }
        }
        "audio" => {
            out.chunks.extend(run_audio_asr(path));
        }
        "videos" => {
            out.chunks.extend(run_audio_asr(path));
            if let Some(thumb) = thumbnail_for(blake3_hash).filter(|t| extract_video_thumbnail(path, t)) {
                let vis = run_vision_worker(&thumb, None, &templates, Some(2));
                out.people.extend(vis.people);
                out.faces.extend(vis.faces);
                out.chunks.extend(vis.chunks);
                out.thumbnail_path = Some(thumb.to_string_lossy().to_string());
            }
        }
        _ => {}
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_timestamped_asr_lyrics_into_chunks() {
        let whisper = parse_timestamped_transcript("[00:00:14.120 - 00:01:26.000] Yesterday");
        assert_eq!((whisper[0].start_sec, whisper[0].end_sec), (Some(14), Some(86)));
        let raw = "[00:14 - 00:26] Yesterday, all my troubles seemed so far away\n[00:28 - 00:34] Happy 30th birthday!\n";
        let chunks = parse_timestamped_transcript(raw);
        assert_eq!(chunks.len(), 2);
        assert_eq!(chunks[0].start_sec, Some(14));
        assert_eq!(chunks[0].end_sec, Some(26));
        assert_eq!(chunks[1].start_sec, Some(28));
    }

    #[test]
    fn parses_srt_vtt_and_lrc_sidecars() {
        let srt = "1\n00:00:28,000 --> 00:00:34,000\nHappy 30th birthday!\n\n2\n00:01:02,500 --> 00:01:05,000\nBlow out the candles\n";
        let sc = parse_srt_or_vtt_transcript(srt);
        assert_eq!(sc.len(), 2);
        assert_eq!(sc[0].start_sec, Some(28));
        assert_eq!(sc[0].end_sec, Some(34));
        assert_eq!(sc[1].start_sec, Some(62));

        let vtt = "WEBVTT\n\n00:12.000 --> 00:18.000\nHappy birthday to you\n";
        let vc = parse_srt_or_vtt_transcript(vtt);
        assert_eq!(vc.len(), 1);
        assert_eq!(vc[0].start_sec, Some(12));

        let lrc = "[00:14.20] Yesterday, all my troubles\n[00:26.00] Now it looks as though\n";
        let lc = parse_lrc_transcript(lrc);
        assert_eq!(lc.len(), 2);
        assert_eq!(lc[0].start_sec, Some(14));
        assert_eq!(lc[0].end_sec, Some(26));
    }

    #[test]
    fn matches_vision_worker_faces_against_contact_templates() {
        let templates = vec![
            FaceTemplate {
                contact_name: "Alex M.".into(),
                embedding: vec![1.0, 0.0, 0.0],
            },
            FaceTemplate {
                contact_name: "David K.".into(),
                embedding: vec![0.0, 1.0, 0.0],
            },
        ];
        let json = r#"{
            "faces": [
                { "embedding": [0.95, 0.05, 0.0] },
                { "embedding": [0.0, 0.0, 1.0] }
            ],
            "caption": "Golden retriever running on beach"
        }"#;
        let out = parse_vision_worker_json(json, &templates, Some(5));
        assert_eq!(out.people, vec!["Alex M."]);
        assert_eq!(out.faces.len(), 1);
        assert_eq!(out.faces[0].0, "Alex M.");
        assert_eq!(out.chunks.len(), 1);
        assert_eq!(out.chunks[0].chunk_type, ChunkType::VideoScene);
        assert!(needs_scanned_pdf_ocr(5));
        assert!(!needs_scanned_pdf_ocr(120));
    }

    #[test]
    fn keeps_only_words_it_is_sure_about() {
        let head = "level\tpage_num\tblock_num\tpar_num\tline_num\tword_num\tleft\ttop\twidth\theight\tconf\ttext\n";
        let word = |line: u32, conf: &str, text: &str| format!("5\t1\t1\t1\t{line}\t1\t0\t0\t9\t9\t{conf}\t{text}\n");
        let table = [head, "1\t1\t0\t0\t0\t0\t0\t0\t9\t9\t-1\t\n", &word(1, "96.1", "CONCERT"), &word(1, "95", "IN"), &word(1, "91", "BRATISLAVA"), &word(2, "12", "~ey"), &word(3, "88", "17"), &word(3, "93", "APRIL")].concat();
        assert_eq!(sure_words(&table).as_deref(), Some("CONCERT IN BRATISLAVA\n17 APRIL"));
        assert_eq!(sure_words(&[head, &word(1, "70", "eae")].concat()), None);
    }
}
