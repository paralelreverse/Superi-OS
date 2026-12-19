//! Filesystem watcher and sorting logic for the Aqua Downloads Stack (`~/Downloads`).

use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DownloadItem {
    pub path: PathBuf,
    pub filename: String,
    pub size_bytes: u64,
    pub modified: SystemTime,
}

/// Returns true if a filename represents an incomplete browser download or hidden dotfile.
pub fn is_ignored_download(filename: &str) -> bool {
    if filename.starts_with('.') {
        return true;
    }
    let lower = filename.to_ascii_lowercase();
    lower.ends_with(".part")
        || lower.ends_with(".crdownload")
        || lower.ends_with(".tmp")
        || lower.ends_with(".download")
}

/// Scan a downloads directory and return the `limit` most recently modified completed items.
pub fn scan_recent_downloads(dir: &Path, limit: usize) -> Vec<DownloadItem> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut items = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(filename) = path.file_name().and_then(|n| n.to_str()).map(String::from) else {
            continue;
        };
        if is_ignored_download(&filename) {
            continue;
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        let modified = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
        items.push(DownloadItem {
            path,
            filename,
            size_bytes: meta.len(),
            modified,
        });
    }
    items.sort_by(|a, b| b.modified.cmp(&a.modified));
    items.truncate(limit);
    items
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ignores_hidden_and_partial_downloads() {
        assert!(is_ignored_download(".DS_Store"));
        assert!(is_ignored_download("fedora.iso.part"));
        assert!(is_ignored_download("archive.zip.crdownload"));
        assert!(!is_ignored_download("chassis_bracket_v2.fcstd"));
    }
}
