//! Tier 1 Ultra-Light Vision, OCR & Timestamped Audio/Video ASR runner (~80-120 MB RAM):
//! - Faces: `YuNet` (~230 KB) + `EdgeFace-XXS` (~4.9 MB) matched against local Contacts templates
//! - Objects: `YOLO11n` / `YOLOv8n` (~6.5 MB ONNX) via `ultima-vision-worker`
//! - OCR: `oar-ocr` / `ppocr-cli` / `tesseract` on photos & scanned PDFs (`pdftoppm`)
//! - Audio/Video ASR: sidecar `.lrc`/`.srt`/`.vtt` parsing + `ffmpeg` 16 kHz mono WAV ->
//!   `ultima-parakeet-asr` / `sherpa-onnx-offline` (with Silero VAD) / `whisper-cli`
//! - Video thumbnails & keyframe scene tags via `ffmpeg`

use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use ultima_search_core::db::{cosine_similarity, ChunkRecord, ChunkType};

pub const DEFAULT_FACE_MATCH_THRESHOLD: f32 = 0.42;
pub const SCANNED_PDF_MIN_CHARS: usize = 20;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Tier1ModelPaths {
    pub yunet_onnx: PathBuf,
    pub edgeface_xxs_onnx: PathBuf,
    pub yolo_onnx: PathBuf,
    pub ppocr_v6_tiny_det: PathBuf,
    pub ppocr_v6_tiny_rec: PathBuf,
    pub silero_vad_onnx: PathBuf,
    pub parakeet_tdt_v3_dir: PathBuf,
    pub thumbnails_dir: PathBuf,
}

impl Default for Tier1ModelPaths {
    fn default() -> Self {
        let base = dirs::data_local_dir().unwrap_or_else(|| PathBuf::from("/usr/share"));
        let root = base.join("ultima/models/tier1");
        Self {
            yunet_onnx: root.join("face_detection_yunet_2023mar.onnx"),
            edgeface_xxs_onnx: root.join("edgeface_xxs.onnx"),
            yolo_onnx: root.join("yolo11n_coco_hardware_int8.onnx"),
            ppocr_v6_tiny_det: root.join("ppocr_v6_tiny_det.onnx"),
            ppocr_v6_tiny_rec: root.join("ppocr_v6_tiny_rec.onnx"),
            silero_vad_onnx: root.join("silero_vad.onnx"),
            parakeet_tdt_v3_dir: root.join("parakeet-tdt-0.6b-v3-int8"),
            thumbnails_dir: base.join("ultima/search/thumbnails"),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FaceTemplate {
    pub contact_name: String,
    pub embedding: Vec<f32>,
}

#[derive(Debug, Clone, Default)]
pub struct Tier1EnrichmentOutput {
    pub people: Vec<String>,
    pub objects: Vec<String>,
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

/// Match an `EdgeFace-XXS` embedding vector against known local contact templates.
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
    objects: Vec<String>,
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
    for obj in parsed.objects {
        let clean = obj.trim().to_lowercase();
        if !clean.is_empty() && !out.objects.contains(&clean) {
            out.objects.push(clean);
        }
    }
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

fn run_vision_worker(
    path: &Path,
    models: &Tier1ModelPaths,
    templates: &[FaceTemplate],
    timestamp_sec: Option<i64>,
) -> Tier1EnrichmentOutput {
    let mut cmd = Command::new("ultima-vision-worker");
    cmd.arg(path);
    if models.yolo_onnx.exists() {
        cmd.args(["--yolo", &models.yolo_onnx.to_string_lossy()]);
    }
    if models.yunet_onnx.exists() {
        cmd.args(["--yunet", &models.yunet_onnx.to_string_lossy()]);
    }
    if models.edgeface_xxs_onnx.exists() {
        cmd.args(["--edgeface", &models.edgeface_xxs_onnx.to_string_lossy()]);
    }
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

fn run_image_ocr(path: &Path) -> Option<String> {
    for (bin, extra) in [
        ("oar-ocr", vec![]),
        ("ppocr-cli", vec![]),
        ("tesseract", vec!["stdout", "--oem", "1", "-l", "eng"]),
    ] {
        let mut cmd = Command::new(bin);
        cmd.arg(path);
        for a in extra {
            cmd.arg(a);
        }
        if let Ok(out) = cmd.output() {
            if out.status.success() {
                let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
                if !text.is_empty() {
                    return Some(text);
                }
            }
        }
    }
    None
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

fn run_audio_asr(path: &Path, models: &Tier1ModelPaths) -> Vec<ChunkRecord> {
    let sidecar = load_sidecar_transcript(path);
    if !sidecar.is_empty() {
        return sidecar;
    }

    let wav_opt = transcode_to_wav_16k(path);
    let input = wav_opt.as_deref().unwrap_or(path);
    let mut result = Vec::new();

    if models.parakeet_tdt_v3_dir.exists() {
        if let Ok(out) = Command::new("ultima-parakeet-asr")
            .args(["--model-dir", &models.parakeet_tdt_v3_dir.to_string_lossy()])
            .arg(input)
            .output()
        {
            if out.status.success() {
                result = parse_timestamped_transcript(&String::from_utf8_lossy(&out.stdout));
            }
        }
        if result.is_empty() {
            let mut cmd = Command::new("sherpa-onnx-offline");
            cmd.arg(format!("--tokens={}/tokens.txt", models.parakeet_tdt_v3_dir.display()));
            if models.silero_vad_onnx.exists() {
                cmd.arg(format!("--silero-vad-model={}", models.silero_vad_onnx.display()));
            }
            cmd.arg(input);
            if let Ok(out) = cmd.output() {
                if out.status.success() {
                    result = parse_timestamped_transcript(&String::from_utf8_lossy(&out.stdout));
                }
            }
        }
    }

    if result.is_empty() {
        if let Ok(out) = Command::new("whisper-cli").arg("-f").arg(input).output() {
            if out.status.success() {
                result = parse_timestamped_transcript(&String::from_utf8_lossy(&out.stdout));
            }
        }
    }

    if let Some(wav) = wav_opt {
        let _ = fs::remove_file(wav);
    }
    result
}

/// Extract a single representative video thumbnail via `ffmpeg -ss 00:00:02 -frames:v 1`.
pub fn extract_video_thumbnail(
    path: &Path,
    blake3_hash: &str,
    thumb_dir: &Path,
) -> Option<PathBuf> {
    fs::create_dir_all(thumb_dir).ok()?;
    let short_hash: String = blake3_hash.chars().take(16).collect();
    let out_path = thumb_dir.join(format!("{short_hash}.jpg"));
    if out_path.is_file() {
        return Some(out_path);
    }
    let ok = Command::new("ffmpeg")
        .args(["-y", "-loglevel", "error", "-ss", "00:00:02", "-i"])
        .arg(path)
        .args(["-frames:v", "1", "-q:v", "4"])
        .arg(&out_path)
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    if ok && out_path.is_file() {
        Some(out_path)
    } else {
        None
    }
}

pub fn run_tier1_for_file(
    path: &Path,
    file_type: &str,
    blake3_hash: &str,
    models: &Tier1ModelPaths,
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
            let vis = run_vision_worker(path, models, &templates, None);
            out.people.extend(vis.people);
            out.objects.extend(vis.objects);
            out.faces.extend(vis.faces);
            out.chunks.extend(vis.chunks);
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
            out.chunks.extend(run_audio_asr(path, models));
        }
        "videos" => {
            out.chunks.extend(run_audio_asr(path, models));
            if let Some(thumb) = extract_video_thumbnail(path, blake3_hash, &models.thumbnails_dir)
            {
                let vis = run_vision_worker(&thumb, models, &templates, Some(2));
                out.people.extend(vis.people);
                out.objects.extend(vis.objects);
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
            "objects": ["Dog", "beach", "dog"],
            "faces": [
                { "embedding": [0.95, 0.05, 0.0] },
                { "embedding": [0.0, 0.0, 1.0] }
            ],
            "caption": "Golden retriever running on beach"
        }"#;
        let out = parse_vision_worker_json(json, &templates, Some(5));
        assert_eq!(out.objects, vec!["dog", "beach"]);
        assert_eq!(out.people, vec!["Alex M."]);
        assert_eq!(out.faces.len(), 1);
        assert_eq!(out.faces[0].0, "Alex M.");
        assert_eq!(out.chunks.len(), 1);
        assert_eq!(out.chunks[0].chunk_type, ChunkType::VideoScene);
        assert!(needs_scanned_pdf_ocr(5));
        assert!(!needs_scanned_pdf_ocr(120));
    }
}
