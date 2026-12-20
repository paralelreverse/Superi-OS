//! `.m3u` / `.m3u8` playlists: found while scanning, and saved by the app to
//! `$XDG_DATA_HOME/ultima-music/playlists/`.

use crate::library::Playlist;
use std::path::{Path, PathBuf};

/// Parse M3U text. Relative entries resolve against `base_dir`; `file://` URIs are decoded;
/// other URLs and comments are skipped. Returns the `#PLAYLIST:` title if present.
pub fn parse_m3u(text: &str, base_dir: &Path) -> (Option<String>, Vec<PathBuf>) {
    let mut title = None;
    let mut entries = Vec::new();
    for line in text.lines() {
        let line = line.trim().trim_start_matches('\u{feff}');
        if line.is_empty() {
            continue;
        }
        if let Some(rest) = line.strip_prefix("#PLAYLIST:") {
            let t = rest.trim();
            if !t.is_empty() {
                title = Some(t.to_string());
            }
            continue;
        }
        if line.starts_with('#') {
            continue;
        }
        if let Some(uri_path) = line.strip_prefix("file://") {
            // Drop an optional host (`file://localhost/…`).
            let path_part = match uri_path.find('/') {
                Some(0) => uri_path,
                Some(i) => &uri_path[i..],
                None => continue,
            };
            entries.push(PathBuf::from(percent_decode(path_part)));
            continue;
        }
        if line.contains("://") {
            continue;
        }
        let p = PathBuf::from(line);
        entries.push(if p.is_absolute() { p } else { base_dir.join(p) });
    }
    (title, entries)
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && bytes[i + 1].is_ascii_hexdigit()
            && bytes[i + 2].is_ascii_hexdigit()
        {
            let hex = |b: u8| (b as char).to_digit(16).unwrap_or(0) as u8;
            out.push(hex(bytes[i + 1]) * 16 + hex(bytes[i + 2]));
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Extended M3U text for `entries`, with an optional title.
pub fn write_m3u(title: Option<&str>, entries: &[PathBuf]) -> String {
    let mut out = String::from("#EXTM3U\n");
    if let Some(t) = title {
        out.push_str(&format!("#PLAYLIST:{t}\n"));
    }
    for e in entries {
        out.push_str(&e.to_string_lossy());
        out.push('\n');
    }
    out
}

pub fn load(path: &Path) -> Option<Playlist> {
    let bytes = std::fs::read(path).ok()?;
    let text = String::from_utf8_lossy(&bytes);
    let (title, entries) = parse_m3u(&text, path.parent().unwrap_or(Path::new("/")));
    let name = title.unwrap_or_else(|| {
        path.file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "Playlist".into())
    });
    Some(Playlist {
        name,
        path: path.to_path_buf(),
        entries,
        modified: std::fs::metadata(path).and_then(|m| m.modified()).ok(),
    })
}

/// Where the app saves playlists. Scanned along with the music roots.
pub fn user_playlist_dir() -> PathBuf {
    dirs::data_dir()
        .unwrap_or_else(|| PathBuf::from("/tmp"))
        .join("ultima-music/playlists")
}

/// A file name in `dir` for `base` that is not taken yet: `base.m3u8`, `base 2.m3u8`, …
pub fn free_playlist_path(dir: &Path, base: &str) -> PathBuf {
    let safe: String = base
        .chars()
        .map(|c| if c == '/' || c == '\0' { '-' } else { c })
        .collect();
    let mut n = 1;
    loop {
        let name = if n == 1 { format!("{safe}.m3u8") } else { format!("{safe} {n}.m3u8") };
        let p = dir.join(name);
        if !p.exists() {
            return p;
        }
        n += 1;
    }
}

/// Save `entries` as a new playlist named `name` in the user playlist directory.
pub fn save_new(name: &str, entries: &[PathBuf]) -> std::io::Result<PathBuf> {
    let dir = user_playlist_dir();
    std::fs::create_dir_all(&dir)?;
    let path = free_playlist_path(&dir, name);
    std::fs::write(&path, write_m3u(Some(name), entries))?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_relative_absolute_and_file_uris() {
        let text = "\u{feff}#EXTM3U\n#PLAYLIST:Road Trip\n#EXTINF:123,Artist - Song\n\
                    Artist/Song.mp3\n\n/abs/Other.flac\nfile:///music/My%20Song.ogg\n\
                    file://localhost/music/b.ogg\nhttps://radio.example/stream\n";
        let (title, entries) = parse_m3u(text, Path::new("/home/u/Music"));
        assert_eq!(title.as_deref(), Some("Road Trip"));
        assert_eq!(
            entries,
            vec![
                PathBuf::from("/home/u/Music/Artist/Song.mp3"),
                PathBuf::from("/abs/Other.flac"),
                PathBuf::from("/music/My Song.ogg"),
                PathBuf::from("/music/b.ogg"),
            ]
        );
    }

    #[test]
    fn round_trips_written_playlists() {
        let entries = vec![PathBuf::from("/m/a.mp3"), PathBuf::from("/m/b c.flac")];
        let text = write_m3u(Some("Saved Queue"), &entries);
        let (title, parsed) = parse_m3u(&text, Path::new("/elsewhere"));
        assert_eq!(title.as_deref(), Some("Saved Queue"));
        assert_eq!(parsed, entries);
    }

    #[test]
    fn decodes_percent_escapes_safely() {
        assert_eq!(percent_decode("/a%20b%2Fc"), "/a b/c");
        assert_eq!(percent_decode("/50%"), "/50%");
        assert_eq!(percent_decode("/x%zz"), "/x%zz");
    }

    #[test]
    fn picks_free_file_names() {
        let dir = std::env::temp_dir().join(format!("ultima-music-pl-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let first = free_playlist_path(&dir, "Mix/1");
        assert_eq!(first, dir.join("Mix-1.m3u8"));
        std::fs::write(&first, "").unwrap();
        assert_eq!(free_playlist_path(&dir, "Mix/1"), dir.join("Mix-1 2.m3u8"));
        let loaded = load(&first).unwrap();
        assert_eq!(loaded.name, "Mix-1");
        assert!(loaded.entries.is_empty());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
