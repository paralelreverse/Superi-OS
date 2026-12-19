//! BLAKE3 content hash shown in the inspector (`blake3: …`).

use std::fs::File;
use std::io::{self, Read};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

/// Hex BLAKE3 hash of the file at `path`, read in 64 KiB chunks.
pub fn blake3_file(path: &Path) -> io::Result<String> {
    let never = AtomicBool::new(false);
    blake3_file_cancellable(path, &never)?
        .ok_or_else(|| io::Error::new(io::ErrorKind::Interrupted, "hash cancelled"))
}

/// Like [`blake3_file`], but stops early and returns `Ok(None)` once `cancel` is set
/// (checked between chunks). Used by the inspector when the selection changes.
pub fn blake3_file_cancellable(path: &Path, cancel: &AtomicBool) -> io::Result<Option<String>> {
    let mut file = File::open(path)?;
    let mut hasher = blake3::Hasher::new();
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Ok(None);
        }
        match file.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                hasher.update(&buf[..n]);
            }
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(err) => return Err(err),
        }
    }
    Ok(Some(hasher.finalize().to_hex().to_string()))
}

/// Short form for narrow panes: the first `n` hex digits followed by `…`.
pub fn short_hash(hex: &str, n: usize) -> String {
    if hex.len() <= n {
        hex.to_string()
    } else {
        format!("{}…", &hex[..n])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hashes_known_vector() {
        let path = std::env::temp_dir().join(format!("ultima-blake3-{}.txt", std::process::id()));
        std::fs::write(&path, b"").unwrap();
        // BLAKE3 of the empty input.
        assert_eq!(
            blake3_file(&path).unwrap(),
            "af1349b9f5f9a1a6a0404dea36dcc9499bcb25c9adc112b7cc9a93cae41f3262"
        );
        let cancelled = AtomicBool::new(true);
        assert_eq!(blake3_file_cancellable(&path, &cancelled).unwrap(), None);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn short_hash_truncates() {
        assert_eq!(short_hash("abcdef", 4), "abcd…");
        assert_eq!(short_hash("abc", 4), "abc");
    }
}
