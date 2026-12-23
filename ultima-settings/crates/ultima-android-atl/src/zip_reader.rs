//! Pure-Rust ZIP Central Directory reader for `.apk` inspection, plus `unzip -p`
//! fallback for deflated entries and a stored-ZIP builder helper for tests.

use crate::AtlError;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::Path;
use std::process::Command;

const EOCD_SIG: u32 = 0x0605_4b50;
const CDH_SIG: u32 = 0x0201_4b50;
const LFH_SIG: u32 = 0x0403_4b50;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ZipEntry {
    pub name: String,
    pub compression_method: u16,
    pub compressed_size: u32,
    pub uncompressed_size: u32,
    pub local_header_offset: u32,
}

fn read_u16_le(bytes: &[u8], off: usize) -> Option<u16> {
    Some(u16::from_le_bytes(bytes.get(off..off + 2)?.try_into().ok()?))
}

fn read_u32_le(bytes: &[u8], off: usize) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(off..off + 4)?.try_into().ok()?))
}

/// Lists all entries from a ZIP/APK Central Directory without external tools.
pub fn list_zip_entries(bytes: &[u8]) -> Result<Vec<ZipEntry>, AtlError> {
    if bytes.len() < 22 {
        return Err(AtlError::InvalidZip("archive smaller than EOCD header".into()));
    }
    let search_start = bytes.len().saturating_sub(65_557);
    let mut eocd_pos = None;
    for pos in (search_start..=bytes.len() - 22).rev() {
        if read_u32_le(bytes, pos) == Some(EOCD_SIG) {
            eocd_pos = Some(pos);
            break;
        }
    }
    let eocd = eocd_pos.ok_or_else(|| AtlError::InvalidZip("EOCD record not found".into()))?;
    let total_entries = read_u16_le(bytes, eocd + 10)
        .ok_or_else(|| AtlError::InvalidZip("truncated EOCD count".into()))? as usize;
    let cd_offset = read_u32_le(bytes, eocd + 16)
        .ok_or_else(|| AtlError::InvalidZip("truncated EOCD offset".into()))? as usize;

    let mut entries = Vec::with_capacity(total_entries);
    let mut off = cd_offset;
    for _ in 0..total_entries {
        if read_u32_le(bytes, off) != Some(CDH_SIG) {
            return Err(AtlError::InvalidZip("bad central directory header signature".into()));
        }
        let compression_method = read_u16_le(bytes, off + 10)
            .ok_or_else(|| AtlError::InvalidZip("truncated CDH method".into()))?;
        let compressed_size = read_u32_le(bytes, off + 20)
            .ok_or_else(|| AtlError::InvalidZip("truncated CDH csize".into()))?;
        let uncompressed_size = read_u32_le(bytes, off + 24)
            .ok_or_else(|| AtlError::InvalidZip("truncated CDH usize".into()))?;
        let name_len = read_u16_le(bytes, off + 28)
            .ok_or_else(|| AtlError::InvalidZip("truncated CDH name len".into()))? as usize;
        let extra_len = read_u16_le(bytes, off + 30)
            .ok_or_else(|| AtlError::InvalidZip("truncated CDH extra len".into()))? as usize;
        let comment_len = read_u16_le(bytes, off + 32)
            .ok_or_else(|| AtlError::InvalidZip("truncated CDH comment len".into()))? as usize;
        let local_header_offset = read_u32_le(bytes, off + 42)
            .ok_or_else(|| AtlError::InvalidZip("truncated CDH local offset".into()))?;

        let name_bytes = bytes
            .get(off + 46..off + 46 + name_len)
            .ok_or_else(|| AtlError::InvalidZip("truncated CDH entry name".into()))?;
        let name = String::from_utf8_lossy(name_bytes).to_string();
        entries.push(ZipEntry {
            name,
            compression_method,
            compressed_size,
            uncompressed_size,
            local_header_offset,
        });
        off = off + 46 + name_len + extra_len + comment_len;
    }

    Ok(entries)
}

/// Extracts an uncompressed (method 0 / STORE) entry directly in pure Rust.
pub fn extract_stored_entry(bytes: &[u8], entry_name: &str) -> Result<Vec<u8>, AtlError> {
    let entries = list_zip_entries(bytes)?;
    let entry = entries
        .into_iter()
        .find(|e| e.name == entry_name)
        .ok_or_else(|| AtlError::EntryNotFound(entry_name.to_string()))?;
    if entry.compression_method != 0 {
        return Err(AtlError::InvalidZip(format!(
            "entry `{entry_name}` uses compression method {}; use read_apk_entry_bytes",
            entry.compression_method
        )));
    }
    let lfh = entry.local_header_offset as usize;
    if read_u32_le(bytes, lfh) != Some(LFH_SIG) {
        return Err(AtlError::InvalidZip("bad local file header signature".into()));
    }
    let name_len = read_u16_le(bytes, lfh + 26)
        .ok_or_else(|| AtlError::InvalidZip("truncated LFH name len".into()))? as usize;
    let extra_len = read_u16_le(bytes, lfh + 28)
        .ok_or_else(|| AtlError::InvalidZip("truncated LFH extra len".into()))? as usize;
    let data_start = lfh + 30 + name_len + extra_len;
    let data_end = data_start + entry.uncompressed_size as usize;
    bytes
        .get(data_start..data_end)
        .map(|s| s.to_vec())
        .ok_or_else(|| AtlError::InvalidZip("truncated entry payload".into()))
}

/// Reads an APK entry: pure-Rust for STORE (method 0), `unzip -p` fallback for Deflate (method 8).
pub fn read_apk_entry_bytes(apk_path: &Path, entry_name: &str) -> Result<Vec<u8>, AtlError> {
    let archive = fs::read(apk_path)?;
    let entries = list_zip_entries(&archive)?;
    let entry = entries
        .into_iter()
        .find(|e| e.name == entry_name)
        .ok_or_else(|| AtlError::EntryNotFound(entry_name.to_string()))?;
    if entry.compression_method == 0 {
        return extract_stored_entry(&archive, entry_name);
    }
    let out = Command::new("unzip")
        .args(["-p", &apk_path.display().to_string(), entry_name])
        .output()?;
    if !out.status.success() {
        return Err(AtlError::InvalidZip(format!(
            "failed to inflate `{entry_name}` with unzip: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        )));
    }
    Ok(out.stdout)
}

/// Builds a valid uncompressed (STORE) ZIP archive from `(name, bytes)` pairs.
pub fn build_stored_zip(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut cd = Vec::new();

    for (name, data) in files {
        let offset = out.len() as u32;
        let name_bytes = name.as_bytes();
        let len = data.len() as u32;

        // Local file header
        out.extend_from_slice(&LFH_SIG.to_le_bytes());
        out.extend_from_slice(&20u16.to_le_bytes()); // version needed
        out.extend_from_slice(&0u16.to_le_bytes()); // flags
        out.extend_from_slice(&0u16.to_le_bytes()); // method STORE
        out.extend_from_slice(&0u16.to_le_bytes()); // mod time
        out.extend_from_slice(&0u16.to_le_bytes()); // mod date
        out.extend_from_slice(&0u32.to_le_bytes()); // crc32 (unused by reader)
        out.extend_from_slice(&len.to_le_bytes());
        out.extend_from_slice(&len.to_le_bytes());
        out.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // extra len
        out.extend_from_slice(name_bytes);
        out.extend_from_slice(data);

        // Central directory header
        cd.extend_from_slice(&CDH_SIG.to_le_bytes());
        cd.extend_from_slice(&20u16.to_le_bytes()); // version made by
        cd.extend_from_slice(&20u16.to_le_bytes()); // version needed
        cd.extend_from_slice(&0u16.to_le_bytes()); // flags
        cd.extend_from_slice(&0u16.to_le_bytes()); // method STORE
        cd.extend_from_slice(&0u16.to_le_bytes()); // mod time
        cd.extend_from_slice(&0u16.to_le_bytes()); // mod date
        cd.extend_from_slice(&0u32.to_le_bytes()); // crc32
        cd.extend_from_slice(&len.to_le_bytes());
        cd.extend_from_slice(&len.to_le_bytes());
        cd.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
        cd.extend_from_slice(&0u16.to_le_bytes()); // extra len
        cd.extend_from_slice(&0u16.to_le_bytes()); // comment len
        cd.extend_from_slice(&0u16.to_le_bytes()); // disk number
        cd.extend_from_slice(&0u16.to_le_bytes()); // internal attr
        cd.extend_from_slice(&0u32.to_le_bytes()); // external attr
        cd.extend_from_slice(&offset.to_le_bytes());
        cd.extend_from_slice(name_bytes);
    }

    let cd_offset = out.len() as u32;
    let cd_size = cd.len() as u32;
    out.extend_from_slice(&cd);

    // End of central directory
    out.extend_from_slice(&EOCD_SIG.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&(files.len() as u16).to_le_bytes());
    out.extend_from_slice(&(files.len() as u16).to_le_bytes());
    out.extend_from_slice(&cd_size.to_le_bytes());
    out.extend_from_slice(&cd_offset.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrips_stored_zip_entries() {
        let zip = build_stored_zip(&[
            ("AndroidManifest.xml", b"manifest-bytes"),
            ("classes.dex", b"dex"),
            ("lib/x86_64/libdemo.so", b"so"),
        ]);
        let entries = list_zip_entries(&zip).unwrap();
        assert_eq!(entries.len(), 3);
        assert_eq!(
            extract_stored_entry(&zip, "AndroidManifest.xml").unwrap(),
            b"manifest-bytes"
        );
        assert!(extract_stored_entry(&zip, "missing.txt").is_err());
    }
}
