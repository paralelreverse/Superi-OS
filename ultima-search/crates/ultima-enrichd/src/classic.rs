//! Classic synchronous metadata extraction: file type classification, pure-Rust
//! JPEG EXIF TIFF/IFD GPS + DateTimeOriginal parser (`II`/`MM`), audio tag/sidecar
//! extraction (`.lrc`, FLAC `VORBIS_COMMENT`, ID3v2), PDF (`pdftotext`), DOCX/ODT XML
//! text extraction, CAD auto-tagging, hemisphere-aware season, offline GeoNames city,
//! and ~400-token overlapping chunking.

use std::fs;
use std::path::Path;
use std::process::Command;
use ultima_search_core::db::{ChunkRecord, ChunkType, FileRecord};
use ultima_search_core::geo::{compute_season, reverse_geocode_offline};
use ultima_search_core::xattr_store::{compute_head_tail_fingerprint, file_identity};

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct ExifMetadata {
    pub month: Option<u32>,
    pub gps: Option<(f64, f64)>,
}

pub fn classify_file_type(path: &Path) -> (&'static str, &'static str) {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();

    match ext.as_str() {
        "txt" | "md" | "pdf" | "docx" | "odt" | "ods" | "odp" | "rs" | "py" | "toml"
        | "json" | "yaml" | "yml" | "csv" | "xml" | "html" | "htm" | "srt" | "vtt"
        | "fcstd" | "step" | "stp" | "stl" => ("docs", "text/plain"),
        "jpg" | "jpeg" | "png" | "webp" | "heic" => ("photos", "image/jpeg"),
        "flac" | "mp3" | "m4a" | "ogg" | "opus" | "wav" => ("audio", "audio/flac"),
        "mp4" | "mov" | "mkv" | "webm" => ("videos", "video/mp4"),
        _ => ("other", "application/octet-stream"),
    }
}

/// Strip XML/HTML tags from `.docx`/`.odt`/`.html` content to recover plain text.
pub fn extract_xml_text(xml: &str) -> String {
    let mut out = String::with_capacity(xml.len() / 2);
    let mut in_tag = false;
    for ch in xml.chars() {
        match ch {
            '<' => {
                in_tag = true;
                if !out.ends_with(' ') {
                    out.push(' ');
                }
            }
            '>' => in_tag = false,
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Extract text from plain text/code, `.pdf` (`pdftotext`), `.docx` (`word/document.xml`),
/// `.odt`/`.ods`/`.odp` (`content.xml`), and `.html`/`.htm`.
pub fn extract_document_text(path: &Path) -> Option<String> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();

    match ext.as_str() {
        "fcstd" | "step" | "stp" | "stl" => None,
        "pdf" => Command::new("pdftotext")
            .args(["-q", "-layout"])
            .arg(path)
            .arg("-")
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).to_string())
            .filter(|s| !s.trim().is_empty()),
        "docx" => Command::new("unzip")
            .arg("-p")
            .arg(path)
            .arg("word/document.xml")
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| extract_xml_text(&String::from_utf8_lossy(&o.stdout)))
            .filter(|s| !s.is_empty()),
        "odt" | "ods" | "odp" => Command::new("unzip")
            .arg("-p")
            .arg(path)
            .arg("content.xml")
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| extract_xml_text(&String::from_utf8_lossy(&o.stdout)))
            .filter(|s| !s.is_empty()),
        "html" | "htm" | "xml" => fs::read_to_string(path)
            .ok()
            .map(|s| extract_xml_text(&s))
            .filter(|s| !s.is_empty()),
        _ => fs::read_to_string(path).ok(),
    }
}

fn read_u16(buf: &[u8], off: usize, le: bool) -> Option<u16> {
    let s = buf.get(off..off + 2)?;
    Some(if le {
        u16::from_le_bytes([s[0], s[1]])
    } else {
        u16::from_be_bytes([s[0], s[1]])
    })
}

fn read_u32(buf: &[u8], off: usize, le: bool) -> Option<u32> {
    let s = buf.get(off..off + 4)?;
    Some(if le {
        u32::from_le_bytes([s[0], s[1], s[2], s[3]])
    } else {
        u32::from_be_bytes([s[0], s[1], s[2], s[3]])
    })
}

fn read_rational(tiff: &[u8], off: usize, le: bool) -> Option<f64> {
    let num = read_u32(tiff, off, le)? as f64;
    let den = read_u32(tiff, off + 4, le)? as f64;
    if den == 0.0 {
        None
    } else {
        Some(num / den)
    }
}

fn read_gps_dms(tiff: &[u8], off: usize, le: bool) -> Option<f64> {
    let deg = read_rational(tiff, off, le)?;
    let min = read_rational(tiff, off + 8, le)?;
    let sec = read_rational(tiff, off + 16, le)?;
    Some(deg + min / 60.0 + sec / 3600.0)
}

fn parse_exif_date_month(bytes: &[u8]) -> Option<u32> {
    if bytes.len() < 10 {
        return None;
    }
    if bytes[4] == b':' && bytes[7] == b':' {
        let m_str = std::str::from_utf8(&bytes[5..7]).ok()?;
        let m = m_str.parse::<u32>().ok()?;
        if (1..=12).contains(&m) {
            return Some(m);
        }
    }
    None
}

fn find_exif_tiff_slice(bytes: &[u8]) -> Option<&[u8]> {
    let window = &bytes[..bytes.len().min(65536)];
    let marker = b"Exif\0\0";
    let pos = window.windows(marker.len()).position(|w| w == marker)?;
    window.get(pos + marker.len()..)
}

fn parse_tiff_exif(tiff: &[u8]) -> ExifMetadata {
    let mut meta = ExifMetadata::default();
    if tiff.len() < 8 {
        return meta;
    }
    let le = match &tiff[0..2] {
        b"II" => true,
        b"MM" => false,
        _ => return meta,
    };
    if read_u16(tiff, 2, le) != Some(42) {
        return meta;
    }
    let Some(ifd0_off) = read_u32(tiff, 4, le).map(|v| v as usize) else {
        return meta;
    };
    let Some(entry_count) = read_u16(tiff, ifd0_off, le).map(|v| v as usize) else {
        return meta;
    };

    let mut exif_ifd_off: Option<usize> = None;
    let mut gps_ifd_off: Option<usize> = None;

    for i in 0..entry_count.min(128) {
        let base = ifd0_off + 2 + i * 12;
        let (Some(tag), Some(val_off)) = (read_u16(tiff, base, le), read_u32(tiff, base + 8, le))
        else {
            break;
        };
        match tag {
            0x8769 => exif_ifd_off = Some(val_off as usize),
            0x8825 => gps_ifd_off = Some(val_off as usize),
            0x0132 if meta.month.is_none() => {
                if let Some(slice) = tiff.get(val_off as usize..) {
                    meta.month = parse_exif_date_month(slice);
                }
            }
            _ => {}
        }
    }

    // Exif SubIFD: DateTimeOriginal (0x9003)
    if let Some(off) = exif_ifd_off {
        if let Some(count) = read_u16(tiff, off, le).map(|v| v as usize) {
            for i in 0..count.min(128) {
                let base = off + 2 + i * 12;
                let (Some(tag), Some(val_off)) =
                    (read_u16(tiff, base, le), read_u32(tiff, base + 8, le))
                else {
                    break;
                };
                if tag == 0x9003 {
                    if let Some(slice) = tiff.get(val_off as usize..) {
                        if let Some(m) = parse_exif_date_month(slice) {
                            meta.month = Some(m);
                        }
                    }
                }
            }
        }
    }

    // GPS Info IFD: LatRef(1), Lat(2), LonRef(3), Lon(4)
    if let Some(off) = gps_ifd_off {
        if let Some(count) = read_u16(tiff, off, le).map(|v| v as usize) {
            let mut lat_ref: Option<char> = None;
            let mut lon_ref: Option<char> = None;
            let mut lat_val: Option<f64> = None;
            let mut lon_val: Option<f64> = None;
            for i in 0..count.min(64) {
                let base = off + 2 + i * 12;
                let (Some(tag), Some(val_off)) =
                    (read_u16(tiff, base, le), read_u32(tiff, base + 8, le))
                else {
                    break;
                };
                match tag {
                    0x0001 => {
                        lat_ref = tiff.get(base + 8).map(|&b| b as char);
                    }
                    0x0002 => {
                        lat_val = read_gps_dms(tiff, val_off as usize, le);
                    }
                    0x0003 => {
                        lon_ref = tiff.get(base + 8).map(|&b| b as char);
                    }
                    0x0004 => {
                        lon_val = read_gps_dms(tiff, val_off as usize, le);
                    }
                    _ => {}
                }
            }
            if let (Some(mut lat), Some(mut lon)) = (lat_val, lon_val) {
                if lat_ref.is_some_and(|c| c == 'S' || c == 's') {
                    lat = -lat;
                }
                if lon_ref.is_some_and(|c| c == 'W' || c == 'w') {
                    lon = -lon;
                }
                if (-90.0..=90.0).contains(&lat) && (-180.0..=180.0).contains(&lon) {
                    meta.gps = Some((lat, lon));
                }
            }
        }
    }

    meta
}

/// Pure-Rust JPEG EXIF extractor supporting both TIFF/IFD (`II` LE & `MM` BE) for
/// `DateTimeOriginal` + GPS DMS coordinates, and ASCII date fallback.
pub fn extract_exif_metadata_from_bytes(bytes: &[u8]) -> ExifMetadata {
    let mut meta = find_exif_tiff_slice(bytes)
        .map(parse_tiff_exif)
        .unwrap_or_default();
    if meta.month.is_none() {
        meta.month = extract_exif_month_from_bytes(bytes);
    }
    meta
}

/// Pure-Rust EXIF ASCII date scanner (`YYYY:MM:DD HH:MM:SS`) from JPEG APP1 header bytes.
pub fn extract_exif_month_from_bytes(bytes: &[u8]) -> Option<u32> {
    let window = &bytes[..bytes.len().min(65536)];
    let text = String::from_utf8_lossy(window);
    for slice in text.as_bytes().windows(19) {
        if slice[4] == b':' && slice[7] == b':' && slice[10] == b' ' && slice[13] == b':' {
            let m_str = std::str::from_utf8(&slice[5..7]).ok()?;
            if let Ok(m) = m_str.parse::<u32>() {
                if (1..=12).contains(&m) {
                    return Some(m);
                }
            }
        }
    }
    None
}

/// Parse FLAC `VORBIS_COMMENT` metadata block bytes into `(key, value)` pairs.
pub fn parse_flac_vorbis_comments(bytes: &[u8]) -> Vec<(String, String)> {
    let mut out = Vec::new();
    if !bytes.starts_with(b"fLaC") {
        return out;
    }
    let mut pos = 4usize;
    while pos + 4 <= bytes.len() {
        let header = bytes[pos];
        let is_last = (header & 0x80) != 0;
        let block_type = header & 0x7f;
        let len = u32::from_be_bytes([0, bytes[pos + 1], bytes[pos + 2], bytes[pos + 3]]) as usize;
        pos += 4;
        let Some(block) = bytes.get(pos..pos.saturating_add(len)) else {
            break;
        };
        if block_type == 4 && block.len() >= 8 {
            let mut bp = 0usize;
            let vendor_len =
                u32::from_le_bytes([block[0], block[1], block[2], block[3]]) as usize;
            bp += 4 + vendor_len;
            if bp + 4 <= block.len() {
                let count = u32::from_le_bytes([
                    block[bp],
                    block[bp + 1],
                    block[bp + 2],
                    block[bp + 3],
                ]) as usize;
                bp += 4;
                for _ in 0..count.min(256) {
                    if bp + 4 > block.len() {
                        break;
                    }
                    let c_len = u32::from_le_bytes([
                        block[bp],
                        block[bp + 1],
                        block[bp + 2],
                        block[bp + 3],
                    ]) as usize;
                    bp += 4;
                    let Some(raw) = block.get(bp..bp.saturating_add(c_len)) else {
                        break;
                    };
                    bp += c_len;
                    if let Ok(s) = std::str::from_utf8(raw) {
                        if let Some((k, v)) = s.split_once('=') {
                            let key = k.trim().to_ascii_uppercase();
                            if matches!(key.as_str(), "TITLE" | "ARTIST" | "ALBUM" | "LYRICS") {
                                let val = v.trim();
                                if !val.is_empty() {
                                    out.push((key, val.to_string()));
                                }
                            }
                        }
                    }
                }
            }
        }
        pos += len;
        if is_last {
            break;
        }
    }
    out
}

fn decode_synchsafe(b: &[u8]) -> usize {
    ((b[0] as usize & 0x7f) << 21)
        | ((b[1] as usize & 0x7f) << 14)
        | ((b[2] as usize & 0x7f) << 7)
        | (b[3] as usize & 0x7f)
}

/// Parse basic ID3v2.3/v2.4 text frames (`TIT2`, `TPE1`, `TALB`, `USLT`) from MP3 headers.
pub fn parse_id3v2_frames(bytes: &[u8]) -> Vec<(String, String)> {
    let mut out = Vec::new();
    if bytes.len() < 10 || !bytes.starts_with(b"ID3") {
        return out;
    }
    let version = bytes[3];
    let tag_size = decode_synchsafe(&bytes[6..10]);
    let end = (10 + tag_size).min(bytes.len());
    let mut pos = 10usize;
    while pos + 10 <= end {
        let frame_id = &bytes[pos..pos + 4];
        if frame_id[0] == 0 {
            break;
        }
        let Ok(id_str) = std::str::from_utf8(frame_id) else {
            break;
        };
        let frame_size = if version == 4 {
            decode_synchsafe(&bytes[pos + 4..pos + 8])
        } else {
            u32::from_be_bytes([bytes[pos + 4], bytes[pos + 5], bytes[pos + 6], bytes[pos + 7]])
                as usize
        };
        pos += 10;
        let Some(payload) = bytes.get(pos..pos.saturating_add(frame_size).min(end)) else {
            break;
        };
        pos += frame_size;
        if !matches!(id_str, "TIT2" | "TPE1" | "TALB" | "USLT") || payload.len() < 2 {
            continue;
        }
        let encoding = payload[0];
        let body = if id_str == "USLT" && payload.len() > 4 {
            // Skip encoding(1) + lang(3) + description terminator
            let after_lang = &payload[4..];
            if let Some(z) = after_lang.iter().position(|&b| b == 0) {
                &after_lang[z + 1..]
            } else {
                after_lang
            }
        } else {
            &payload[1..]
        };
        let text = if encoding == 1 || encoding == 2 {
            String::from_utf8_lossy(body).replace('\0', "")
        } else {
            String::from_utf8_lossy(body).trim_end_matches('\0').to_string()
        };
        let clean = text.trim();
        if !clean.is_empty() {
            out.push((id_str.to_string(), clean.to_string()));
        }
    }
    out
}

/// Extract audio metadata chunks from FLAC `VORBIS_COMMENT`, ID3v2 headers, and `.lrc` sidecars.
pub fn extract_audio_metadata(path: &Path) -> Vec<ChunkRecord> {
    let mut chunks = Vec::new();
    let mut idx = 1i64;
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();

    if let Ok(bytes) = fs::read(path) {
        let cap = bytes.len().min(256 * 1024);
        let pairs = match ext.as_str() {
            "flac" => parse_flac_vorbis_comments(&bytes[..cap]),
            "mp3" => parse_id3v2_frames(&bytes[..cap]),
            _ => Vec::new(),
        };
        let mut header_parts = Vec::new();
        for (k, v) in pairs {
            if k == "LYRICS" || k == "USLT" {
                chunks.push(ChunkRecord {
                    chunk_type: ChunkType::AudioTranscript,
                    chunk_index: idx,
                    text: v,
                    start_sec: None,
                    end_sec: None,
                });
                idx += 1;
            } else {
                header_parts.push(v);
            }
        }
        if !header_parts.is_empty() {
            chunks.push(ChunkRecord {
                chunk_type: ChunkType::DocText,
                chunk_index: idx,
                text: header_parts.join(" "),
                start_sec: None,
                end_sec: None,
            });
            idx += 1;
        }
    }

    let lrc_path = path.with_extension("lrc");
    if lrc_path.is_file() {
        if let Ok(raw) = fs::read_to_string(&lrc_path) {
            let text: Vec<&str> = raw
                .lines()
                .map(|l| {
                    if let Some(rest) = l.split_once(']') {
                        rest.1.trim()
                    } else {
                        l.trim()
                    }
                })
                .filter(|s| !s.is_empty())
                .collect();
            if !text.is_empty() {
                chunks.push(ChunkRecord {
                    chunk_type: ChunkType::AudioTranscript,
                    chunk_index: idx,
                    text: text.join(" "),
                    start_sec: None,
                    end_sec: None,
                });
            }
        }
    }

    chunks
}

/// Split document text into ~400-word overlapping chunks (`overlap = 64`).
pub fn chunk_text_overlapping(text: &str, max_tokens: usize, overlap: usize) -> Vec<String> {
    let words: Vec<&str> = text.split_whitespace().collect();
    if words.is_empty() {
        return Vec::new();
    }
    let step = max_tokens.saturating_sub(overlap).max(1);
    let mut chunks = Vec::new();
    let mut start = 0;
    while start < words.len() {
        let end = (start + max_tokens).min(words.len());
        chunks.push(words[start..end].join(" "));
        if end == words.len() {
            break;
        }
        start += step;
    }
    chunks
}

pub fn extract_classic_record(
    path: &Path,
    gps_override: Option<(f64, f64)>,
) -> std::io::Result<(FileRecord, Vec<ChunkRecord>)> {
    let meta = fs::metadata(path)?;
    let id = file_identity(path)?;
    let blake3_hash = compute_head_tail_fingerprint(path)?;
    let filename = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("unknown")
        .to_string();
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    let (file_type, mime_type) = classify_file_type(path);

    let modified_at = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let created_at = meta
        .created()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs() as i64)
        .unwrap_or(modified_at);

    let exif = if file_type == "photos" {
        fs::read(path)
            .ok()
            .map(|b| extract_exif_metadata_from_bytes(&b))
            .unwrap_or_default()
    } else {
        ExifMetadata::default()
    };
    let effective_gps = gps_override.or(exif.gps);

    let dt = chrono::DateTime::from_timestamp(created_at, 0).unwrap_or_default();
    let month = exif.month.unwrap_or_else(|| chrono::Datelike::month(&dt));
    let season = Some(compute_season(month, effective_gps.map(|(lat, _)| lat)).to_string());
    let (location_city, location_country) = effective_gps
        .and_then(|(lat, lon)| reverse_geocode_offline(lat, lon, 60.0))
        .map(|(c, co)| (Some(c.to_string()), Some(co.to_string())))
        .unwrap_or((None, None));

    let mut chunks = vec![ChunkRecord {
        chunk_type: ChunkType::Filename,
        chunk_index: 0,
        text: filename.clone(),
        start_sec: None,
        end_sec: None,
    }];

    if file_type == "docs" && meta.len() <= 16 * 1024 * 1024 {
        if let Some(raw) = extract_document_text(path) {
            for (idx, body) in chunk_text_overlapping(&raw, 400, 64).into_iter().enumerate() {
                chunks.push(ChunkRecord {
                    chunk_type: ChunkType::DocText,
                    chunk_index: (idx + 1) as i64,
                    text: body,
                    start_sec: None,
                    end_sec: None,
                });
            }
        }
    } else if file_type == "audio" {
        chunks.extend(extract_audio_metadata(path));
    }

    let tags_csv = if matches!(ext.as_str(), "fcstd" | "step" | "stp" | "stl") {
        "cad, engineering".to_string()
    } else {
        String::new()
    };

    let thumbnail_path = if file_type == "photos" {
        Some(path.to_string_lossy().to_string())
    } else {
        None
    };

    let record = FileRecord {
        path: path.to_string_lossy().to_string(),
        filename,
        device_id: id.device_id as i64,
        inode: id.inode as i64,
        blake3_hash,
        mime_type: mime_type.to_string(),
        file_type: file_type.to_string(),
        size_bytes: meta.len() as i64,
        created_at,
        modified_at,
        season,
        location_city,
        location_country,
        summary: None,
        tags_csv,
        objects_csv: String::new(),
        people_csv: String::new(),
        thumbnail_path,
    };

    Ok((record, chunks))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn build_synthetic_exif_jpeg(le: bool, date: &[u8; 20], lat_ref: u8, lat: (u32, u32, u32), lon_ref: u8, lon: (u32, u32, u32)) -> Vec<u8> {
        let mut tiff = Vec::new();
        let push_u16 = |v: &mut Vec<u8>, x: u16| {
            v.extend_from_slice(&if le { x.to_le_bytes() } else { x.to_be_bytes() });
        };
        let push_u32 = |v: &mut Vec<u8>, x: u32| {
            v.extend_from_slice(&if le { x.to_le_bytes() } else { x.to_be_bytes() });
        };
        let push_entry = |v: &mut Vec<u8>, tag: u16, ty: u16, cnt: u32, val: u32| {
            push_u16(v, tag);
            push_u16(v, ty);
            push_u32(v, cnt);
            push_u32(v, val);
        };

        // TIFF header (8 bytes)
        tiff.extend_from_slice(if le { b"II" } else { b"MM" });
        push_u16(&mut tiff, 42);
        push_u32(&mut tiff, 8);

        // IFD0 at 8: 2 entries (2 + 24 + 4 = 30 -> ends at 38)
        let exif_off = 38u32;
        let gps_off = 38u32 + 2 + 12 + 4; // 56
        let date_off = gps_off + 2 + 4 * 12 + 4; // 110
        let lat_off = date_off + 20; // 130
        let lon_off = lat_off + 24; // 154

        push_u16(&mut tiff, 2);
        push_entry(&mut tiff, 0x8769, 4, 1, exif_off);
        push_entry(&mut tiff, 0x8825, 4, 1, gps_off);
        push_u32(&mut tiff, 0);

        // Exif SubIFD at 38: 1 entry (DateTimeOriginal)
        assert_eq!(tiff.len(), exif_off as usize);
        push_u16(&mut tiff, 1);
        push_entry(&mut tiff, 0x9003, 2, 20, date_off);
        push_u32(&mut tiff, 0);

        // GPS IFD at 56: 4 entries
        assert_eq!(tiff.len(), gps_off as usize);
        push_u16(&mut tiff, 4);
        let ref_val = |ch: u8| -> u32 {
            if le { ch as u32 } else { (ch as u32) << 24 }
        };
        push_entry(&mut tiff, 0x0001, 2, 2, ref_val(lat_ref));
        push_entry(&mut tiff, 0x0002, 5, 3, lat_off);
        push_entry(&mut tiff, 0x0003, 2, 2, ref_val(lon_ref));
        push_entry(&mut tiff, 0x0004, 5, 3, lon_off);
        push_u32(&mut tiff, 0);

        // DateTimeOriginal
        assert_eq!(tiff.len(), date_off as usize);
        tiff.extend_from_slice(date);

        // Lat DMS rationals (deg, min, sec)
        assert_eq!(tiff.len(), lat_off as usize);
        push_u32(&mut tiff, lat.0); push_u32(&mut tiff, 1);
        push_u32(&mut tiff, lat.1); push_u32(&mut tiff, 1);
        push_u32(&mut tiff, lat.2); push_u32(&mut tiff, 1);

        // Lon DMS rationals
        assert_eq!(tiff.len(), lon_off as usize);
        push_u32(&mut tiff, lon.0); push_u32(&mut tiff, 1);
        push_u32(&mut tiff, lon.1); push_u32(&mut tiff, 1);
        push_u32(&mut tiff, lon.2); push_u32(&mut tiff, 1);

        let mut jpeg = vec![0xff, 0xd8, 0xff, 0xe1, 0x00, 0x00];
        jpeg.extend_from_slice(b"Exif\0\0");
        jpeg.extend_from_slice(&tiff);
        jpeg
    }

    #[test]
    fn parses_little_and_big_endian_exif_gps_and_season_flip() {
        // Prague (50°04'32" N, 14°26'16" E) in July -> summer
        let prague = build_synthetic_exif_jpeg(true, b"2026:07:12 14:32:00\0", b'N', (50, 4, 32), b'E', (14, 26, 16));
        let pm = extract_exif_metadata_from_bytes(&prague);
        assert_eq!(pm.month, Some(7));
        let (lat, lon) = pm.gps.unwrap();
        assert!((lat - 50.0755).abs() < 0.01);
        assert!((lon - 14.4378).abs() < 0.01);
        assert_eq!(compute_season(pm.month.unwrap(), Some(lat)), "summer");

        // Sydney (33°52'08" S, 151°12'33" E) in July -> winter
        let sydney = build_synthetic_exif_jpeg(false, b"2026:07:12 14:32:00\0", b'S', (33, 52, 8), b'E', (151, 12, 33));
        let sm = extract_exif_metadata_from_bytes(&sydney);
        assert_eq!(sm.month, Some(7));
        let (slat, slon) = sm.gps.unwrap();
        assert!((slat + 33.8688).abs() < 0.01);
        assert!((slon - 151.2093).abs() < 0.01);
        assert_eq!(compute_season(sm.month.unwrap(), Some(slat)), "winter");
    }

    #[test]
    fn extracts_flac_vorbis_comments_and_xml_text() {
        let mut flac = b"fLaC".to_vec();
        let comments = [b"TITLE=Yesterday".as_slice(), b"ARTIST=The Beatles".as_slice()];
        let mut block = Vec::new();
        let vendor = b"ultima";
        block.extend_from_slice(&(vendor.len() as u32).to_le_bytes());
        block.extend_from_slice(vendor);
        block.extend_from_slice(&(comments.len() as u32).to_le_bytes());
        for c in comments {
            block.extend_from_slice(&(c.len() as u32).to_le_bytes());
            block.extend_from_slice(c);
        }
        flac.push(0x84); // is_last=1, type=4 (VORBIS_COMMENT)
        let len_be = (block.len() as u32).to_be_bytes();
        flac.extend_from_slice(&len_be[1..4]);
        flac.extend_from_slice(&block);

        let parsed = parse_flac_vorbis_comments(&flac);
        assert!(parsed.contains(&("TITLE".into(), "Yesterday".into())));
        assert!(parsed.contains(&("ARTIST".into(), "The Beatles".into())));

        let odt_xml = "<text:p>Bracket <text:span>Tolerances</text:span></text:p>";
        assert_eq!(extract_xml_text(odt_xml), "Bracket Tolerances");
    }

    #[test]
    fn chunks_long_text_with_overlap() {
        let words: Vec<String> = (0..900).map(|i| format!("tok{i}")).collect();
        let text = words.join(" ");
        let chunks = chunk_text_overlapping(&text, 400, 64);
        assert_eq!(chunks.len(), 3);
    }
}
