//! Library scanning: walks the music folders, reads tags, falls back to names derived from
//! the path (`Artist/Album/01 - Title.flac`), and groups tracks into albums and artists.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

pub const AUDIO_EXTENSIONS: &[&str] = &[
    "mp3", "flac", "ogg", "oga", "opus", "m4a", "m4b", "aac", "wav", "wv", "ape", "aif", "aiff",
    "mka", "mpc", "spx", "wma",
];
pub const PLAYLIST_EXTENSIONS: &[&str] = &["m3u", "m3u8"];
const ART_STEMS: &[&str] = &["cover", "folder", "front", "album", "albumart"];
const ART_EXTENSIONS: &[&str] = &["jpg", "jpeg", "png", "webp"];
const MAX_DEPTH: usize = 16;

pub const UNKNOWN_ARTIST: &str = "Unknown Artist";
pub const UNKNOWN_ALBUM: &str = "Unknown Album";

/// Where a track was found. Albums and Artists only show `Music`; Local Audio shows both.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TrackSource {
    Music,
    LocalAudio,
}

/// Tags read from the file. Every field is optional; the path fills the gaps.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TagInfo {
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub album_artist: Option<String>,
    pub track_no: Option<u32>,
    pub disc_no: Option<u32>,
    pub year: Option<u32>,
    pub duration_ms: Option<u64>,
    pub has_embedded_art: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Track {
    pub path: PathBuf,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub album_artist: Option<String>,
    pub track_no: Option<u32>,
    pub disc_no: Option<u32>,
    pub year: Option<u32>,
    pub duration_ms: Option<u64>,
    pub has_embedded_art: bool,
    pub folder_art: Option<PathBuf>,
    pub lrc_path: Option<PathBuf>,
    pub has_transcript: bool,
    pub source: TrackSource,
}

impl Track {
    /// Artist the album is filed under.
    pub fn album_artist(&self) -> &str {
        self.album_artist.as_deref().unwrap_or(&self.artist)
    }

    fn album_key(&self) -> (String, String) {
        (self.album_artist().to_lowercase(), self.album.to_lowercase())
    }

    pub fn file_name(&self) -> String {
        self.path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default()
    }

    fn matches(&self, terms: &[String]) -> bool {
        let hay = format!(
            "{} {} {} {}",
            self.title,
            self.artist,
            self.album,
            self.file_name()
        )
        .to_lowercase();
        terms.iter().all(|t| hay.contains(t.as_str()))
    }
}

/// Reads tags from a file. A trait so scanning can be tested without real audio files.
pub trait TagReader {
    fn read(&self, path: &Path) -> Option<TagInfo>;
}

/// Reader that knows nothing: names come from the path only.
#[cfg(test)]
pub struct PathOnly;

#[cfg(test)]
impl TagReader for PathOnly {
    fn read(&self, _path: &Path) -> Option<TagInfo> {
        None
    }
}

#[derive(Debug, Clone)]
pub struct ScanRoot {
    pub path: PathBuf,
    pub source: TrackSource,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Playlist {
    pub name: String,
    pub path: PathBuf,
    pub entries: Vec<PathBuf>,
    pub modified: Option<SystemTime>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AlbumSummary {
    pub title: String,
    pub artist: String,
    pub year: Option<u32>,
    pub tracks: Vec<usize>,
    pub duration_ms: u64,
    pub art: Option<PathBuf>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ArtistSummary {
    pub name: String,
    pub albums: Vec<usize>,
    pub tracks: Vec<usize>,
}

#[derive(Debug, Clone, Default)]
pub struct Library {
    pub tracks: Vec<Track>,
    pub playlists: Vec<Playlist>,
    by_path: HashMap<PathBuf, usize>,
}

fn has_extension(path: &Path, list: &[&str]) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| list.iter().any(|x| x.eq_ignore_ascii_case(e)))
}

pub fn is_audio_file(path: &Path) -> bool {
    has_extension(path, AUDIO_EXTENSIONS)
}

pub fn is_playlist_file(path: &Path) -> bool {
    has_extension(path, PLAYLIST_EXTENSIONS)
}

fn is_art_file(path: &Path) -> bool {
    has_extension(path, ART_EXTENSIONS)
        && path
            .file_stem()
            .and_then(|s| s.to_str())
            .is_some_and(|s| ART_STEMS.iter().any(|a| a.eq_ignore_ascii_case(s)))
}

/// Split a leading track number off a file stem: `01 - Title`, `1. Title`, `03_Title`,
/// `1-02 Title` (disc 1, track 2).
fn split_track_number(stem: &str) -> (Option<u32>, Option<u32>, &str) {
    let digits_end = stem.find(|c: char| !c.is_ascii_digit()).unwrap_or(stem.len());
    if digits_end == 0 || digits_end > 3 || digits_end == stem.len() {
        return (None, None, stem);
    }
    let first: u32 = stem[..digits_end].parse().unwrap_or(0);
    let mut rest = &stem[digits_end..];
    let mut disc = None;
    let mut track = first;
    // `1-02 Title`: disc-track.
    if let Some(after) = rest.strip_prefix('-') {
        let d2 = after.find(|c: char| !c.is_ascii_digit()).unwrap_or(after.len());
        if (1..=3).contains(&d2) && d2 < after.len() && after[d2..].starts_with([' ', '.', '-', '_']) {
            disc = Some(first);
            track = after[..d2].parse().unwrap_or(0);
            rest = &after[d2..];
        }
    }
    if !rest.starts_with([' ', '.', '-', '_']) {
        return (None, None, stem);
    }
    let title = rest.trim_start_matches([' ', '.', '-', '_']);
    if title.is_empty() {
        return (None, None, stem);
    }
    (Some(track), disc, title)
}

fn dir_name(path: &Path) -> Option<String> {
    path.file_name().map(|n| n.to_string_lossy().into_owned())
}

/// Names derived from where the file sits below `root`.
pub fn tags_from_path(path: &Path, root: &Path) -> TagInfo {
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let (track_no, disc_no, rest) = split_track_number(&stem);
    let (mut artist, title) = match rest.split_once(" - ") {
        Some((a, t)) if !a.trim().is_empty() && !t.trim().is_empty() => {
            (Some(a.trim().to_string()), t.trim().to_string())
        }
        _ => (None, rest.trim().to_string()),
    };

    let parent = path.parent().filter(|p| *p != root && p.starts_with(root));
    let album = parent.and_then(dir_name);
    if artist.is_none() {
        artist = parent
            .and_then(Path::parent)
            .filter(|g| *g != root && g.starts_with(root))
            .and_then(dir_name);
    }
    TagInfo {
        title: Some(title),
        artist,
        album,
        track_no,
        disc_no,
        ..TagInfo::default()
    }
}

fn clean(value: Option<String>) -> Option<String> {
    value.map(|v| v.trim().to_string()).filter(|v| !v.is_empty())
}

fn merge(tags: Option<TagInfo>, fallback: TagInfo) -> TagInfo {
    let Some(t) = tags else {
        return fallback;
    };
    TagInfo {
        title: clean(t.title).or(fallback.title),
        artist: clean(t.artist).or(fallback.artist),
        album: clean(t.album).or(fallback.album),
        album_artist: clean(t.album_artist),
        track_no: t.track_no.filter(|n| *n > 0).or(fallback.track_no),
        disc_no: t.disc_no.filter(|n| *n > 0).or(fallback.disc_no),
        year: t.year.filter(|y| *y > 0),
        duration_ms: t.duration_ms.filter(|d| *d > 0),
        has_embedded_art: t.has_embedded_art,
    }
}

fn build_track(path: PathBuf, root: &ScanRoot, folder_art: Option<PathBuf>, reader: &dyn TagReader) -> Track {
    let info = merge(reader.read(&path), tags_from_path(&path, &root.path));
    Track {
        title: info.title.unwrap_or_else(|| "Untitled".into()),
        artist: info.artist.unwrap_or_else(|| UNKNOWN_ARTIST.into()),
        album: info.album.unwrap_or_else(|| UNKNOWN_ALBUM.into()),
        album_artist: info.album_artist,
        track_no: info.track_no,
        disc_no: info.disc_no,
        year: info.year,
        duration_ms: info.duration_ms,
        has_embedded_art: info.has_embedded_art,
        folder_art,
        lrc_path: crate::lyrics::find_sidecar_lrc(&path),
        has_transcript: crate::lyrics::has_transcript_xattr(&path),
        source: root.source,
        path,
    }
}

/// A track for a file outside the scanned folders (opened from Files or the Start Menu).
pub fn track_for_file(path: &Path, reader: &dyn TagReader) -> Track {
    let dir = path.parent().unwrap_or(Path::new("/"));
    let folder_art = fs::read_dir(dir).ok().and_then(|rd| {
        rd.filter_map(|e| e.ok().map(|e| e.path()))
            .find(|p| is_art_file(p))
    });
    // Treat the folder above the parent as the root so the parent names the album.
    let root = ScanRoot {
        path: dir.parent().unwrap_or(dir).to_path_buf(),
        source: TrackSource::LocalAudio,
    };
    build_track(path.to_path_buf(), &root, folder_art, reader)
}

#[derive(Default)]
struct Walk {
    visited_dirs: HashSet<PathBuf>,
    seen_files: HashSet<PathBuf>,
    tracks: Vec<Track>,
    playlists: Vec<PathBuf>,
}

fn walk(dir: &Path, root: &ScanRoot, depth: usize, reader: &dyn TagReader, w: &mut Walk) {
    if depth > MAX_DEPTH {
        return;
    }
    // Canonical paths guard against symlink loops and roots that overlap.
    let Ok(canonical) = dir.canonicalize() else {
        return;
    };
    if !w.visited_dirs.insert(canonical) {
        return;
    }
    let Ok(read) = fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<PathBuf> = read.filter_map(|e| e.ok().map(|e| e.path())).collect();
    entries.sort();

    let mut audio = Vec::new();
    let mut subdirs = Vec::new();
    let mut folder_art = None;
    for path in entries {
        if path
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.starts_with('.'))
        {
            continue;
        }
        if path.is_dir() {
            subdirs.push(path);
        } else if is_audio_file(&path) {
            audio.push(path);
        } else if is_playlist_file(&path) {
            w.playlists.push(path);
        } else if folder_art.is_none() && is_art_file(&path) {
            folder_art = Some(path);
        }
    }

    for path in audio {
        let canonical = path.canonicalize().unwrap_or_else(|_| path.clone());
        if !w.seen_files.insert(canonical) {
            continue;
        }
        w.tracks.push(build_track(path, root, folder_art.clone(), reader));
    }

    for sub in subdirs {
        walk(&sub, root, depth + 1, reader, w);
    }
}

fn sort_key(t: &Track) -> (String, String, u32, u32, String) {
    (
        t.album_artist().to_lowercase(),
        t.album.to_lowercase(),
        t.disc_no.unwrap_or(1),
        t.track_no.unwrap_or(u32::MAX),
        t.title.to_lowercase(),
    )
}

/// Scan every root. A file reachable from two roots is listed once, under the first.
pub fn scan(roots: &[ScanRoot], reader: &dyn TagReader) -> Library {
    let mut w = Walk::default();
    for root in roots {
        walk(&root.path, root, 0, reader, &mut w);
    }
    w.tracks.sort_by_cached_key(sort_key);
    let mut playlists: Vec<Playlist> = w
        .playlists
        .iter()
        .filter_map(|p| crate::playlist::load(p))
        .collect();
    playlists.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    Library::new(w.tracks, playlists)
}

impl Library {
    pub fn new(tracks: Vec<Track>, playlists: Vec<Playlist>) -> Self {
        let by_path = tracks
            .iter()
            .enumerate()
            .map(|(i, t)| (t.path.clone(), i))
            .collect();
        Self { tracks, playlists, by_path }
    }

    pub fn index_of(&self, path: &Path) -> Option<usize> {
        self.by_path.get(path).copied()
    }

    /// Add a track (or find it if present) and return its index.
    pub fn push(&mut self, track: Track) -> usize {
        if let Some(i) = self.index_of(&track.path) {
            return i;
        }
        let i = self.tracks.len();
        self.by_path.insert(track.path.clone(), i);
        self.tracks.push(track);
        i
    }

    /// Albums of `Music` tracks, sorted by artist then title; tracks in disc/track order.
    pub fn albums(&self) -> Vec<AlbumSummary> {
        let mut groups: BTreeMap<(String, String), Vec<usize>> = BTreeMap::new();
        for (i, t) in self.tracks.iter().enumerate() {
            if t.source == TrackSource::Music {
                groups.entry(t.album_key()).or_default().push(i);
            }
        }
        groups
            .into_values()
            .map(|tracks| {
                let first = &self.tracks[tracks[0]];
                AlbumSummary {
                    title: first.album.clone(),
                    artist: first.album_artist().to_string(),
                    year: tracks.iter().find_map(|&i| self.tracks[i].year),
                    duration_ms: tracks.iter().filter_map(|&i| self.tracks[i].duration_ms).sum(),
                    art: tracks.iter().find_map(|&i| self.tracks[i].folder_art.clone()),
                    tracks,
                }
            })
            .collect()
    }

    /// Artists (by album artist) with indices into `albums`.
    pub fn artists(&self, albums: &[AlbumSummary]) -> Vec<ArtistSummary> {
        let mut groups: BTreeMap<String, ArtistSummary> = BTreeMap::new();
        for (ai, album) in albums.iter().enumerate() {
            let entry = groups
                .entry(album.artist.to_lowercase())
                .or_insert_with(|| ArtistSummary {
                    name: album.artist.clone(),
                    albums: Vec::new(),
                    tracks: Vec::new(),
                });
            entry.albums.push(ai);
            entry.tracks.extend(&album.tracks);
        }
        groups.into_values().collect()
    }

    /// Tracks matching every whitespace-separated term (title, artist, album, file name).
    pub fn search(&self, query: &str) -> Vec<usize> {
        let terms: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
        if terms.is_empty() {
            return Vec::new();
        }
        (0..self.tracks.len())
            .filter(|&i| self.tracks[i].matches(&terms))
            .collect()
    }

    /// Every track grouped by folder, folders sorted, files sorted by name.
    pub fn folders(&self) -> Vec<(PathBuf, Vec<usize>)> {
        let mut groups: BTreeMap<PathBuf, Vec<usize>> = BTreeMap::new();
        for (i, t) in self.tracks.iter().enumerate() {
            let dir = t.path.parent().map(Path::to_path_buf).unwrap_or_default();
            groups.entry(dir).or_default().push(i);
        }
        groups
            .into_iter()
            .map(|(dir, mut tracks)| {
                tracks.sort_by_key(|&i| self.tracks[i].file_name().to_lowercase());
                (dir, tracks)
            })
            .collect()
    }

    /// Library tracks of a playlist, in playlist order (entries not in the library skipped).
    pub fn playlist_tracks(&self, playlist: &Playlist) -> Vec<usize> {
        playlist
            .entries
            .iter()
            .filter_map(|p| {
                self.index_of(p)
                    .or_else(|| p.canonicalize().ok().and_then(|c| self.index_of(&c)))
            })
            .collect()
    }

    /// Playlists by last change, newest first.
    pub fn recent_playlists(&self, n: usize) -> Vec<usize> {
        let mut idx: Vec<usize> = (0..self.playlists.len()).collect();
        idx.sort_by(|&a, &b| self.playlists[b].modified.cmp(&self.playlists[a].modified));
        idx.truncate(n);
        idx
    }
}

/// Default roots: the XDG music folder for the library, plus Downloads and ~/Recordings
/// for Local Audio (voice memos, podcasts, recordings with spoken transcripts).
pub fn default_roots() -> Vec<ScanRoot> {
    let home = dirs::home_dir().unwrap_or_else(|| PathBuf::from("/"));
    let music = dirs::audio_dir().unwrap_or_else(|| home.join("Music"));
    let mut roots = vec![ScanRoot { path: music, source: TrackSource::Music }];
    for dir in [dirs::download_dir(), Some(home.join("Recordings"))]
        .into_iter()
        .flatten()
    {
        if dir.is_dir() {
            roots.push(ScanRoot { path: dir, source: TrackSource::LocalAudio });
        }
    }
    roots
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("ultima-music-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        fn touch(&self, rel: &str) -> PathBuf {
            let p = self.0.join(rel);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(&p, b"").unwrap();
            p
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn music(path: &Path) -> Vec<ScanRoot> {
        vec![ScanRoot { path: path.to_path_buf(), source: TrackSource::Music }]
    }

    #[test]
    fn recognises_audio_and_playlist_extensions() {
        assert!(is_audio_file(Path::new("a/b.FLAC")));
        assert!(is_audio_file(Path::new("song.opus")));
        assert!(!is_audio_file(Path::new("song.lrc")));
        assert!(!is_audio_file(Path::new("cover.jpg")));
        assert!(!is_audio_file(Path::new("noext")));
        assert!(is_playlist_file(Path::new("Road Trip.M3U8")));
        assert!(is_art_file(Path::new("x/Cover.JPG")));
        assert!(!is_art_file(Path::new("x/photo.jpg")));
    }

    #[test]
    fn splits_track_numbers() {
        assert_eq!(split_track_number("01 - Title"), (Some(1), None, "Title"));
        assert_eq!(split_track_number("7. Intro"), (Some(7), None, "Intro"));
        assert_eq!(split_track_number("03_Song"), (Some(3), None, "Song"));
        assert_eq!(split_track_number("1-02 Two"), (Some(2), Some(1), "Two"));
        assert_eq!(split_track_number("1999"), (None, None, "1999"));
        assert_eq!(split_track_number("2Pac Song"), (None, None, "2Pac Song"));
        assert_eq!(split_track_number("Plain"), (None, None, "Plain"));
    }

    #[test]
    fn derives_names_from_artist_album_layout() {
        let root = Path::new("/home/u/Music");
        let t = tags_from_path(Path::new("/home/u/Music/Nina/Blue Hour/01 - Dawn.flac"), root);
        assert_eq!(t.artist.as_deref(), Some("Nina"));
        assert_eq!(t.album.as_deref(), Some("Blue Hour"));
        assert_eq!(t.title.as_deref(), Some("Dawn"));
        assert_eq!(t.track_no, Some(1));

        let t = tags_from_path(Path::new("/home/u/Music/Nina - Dusk.mp3"), root);
        assert_eq!(t.artist.as_deref(), Some("Nina"));
        assert_eq!(t.title.as_deref(), Some("Dusk"));
        assert_eq!(t.album, None, "file directly in the root has no album");

        let t = tags_from_path(Path::new("/home/u/Music/Mixtape/3. Intro.ogg"), root);
        assert_eq!(t.album.as_deref(), Some("Mixtape"));
        assert_eq!(t.artist, None, "the root is not an artist folder");
        assert_eq!(t.track_no, Some(3));
    }

    #[test]
    fn scans_folders_with_sidecars_art_and_playlists() {
        let tmp = TempDir::new("scan");
        tmp.touch("Nina/Blue Hour/10 - Ten.flac");
        tmp.touch("Nina/Blue Hour/02 - Two.flac");
        tmp.touch("Nina/Blue Hour/02 - Two.lrc");
        tmp.touch("Nina/Blue Hour/cover.jpg");
        tmp.touch("Nina/Blue Hour/notes.txt");
        tmp.touch(".hidden/secret.mp3");
        tmp.touch("Other - Single.mp3");
        fs::write(tmp.0.join("Mix.m3u8"), "#EXTM3U\nNina/Blue Hour/10 - Ten.flac\nOther - Single.mp3\nmissing.mp3\n").unwrap();

        let lib = scan(&music(&tmp.0), &PathOnly);
        let titles: Vec<&str> = lib.tracks.iter().map(|t| t.title.as_str()).collect();
        assert_eq!(titles, vec!["Two", "Ten", "Single"], "numeric track order, hidden dirs skipped");

        let two = &lib.tracks[0];
        assert_eq!(two.artist, "Nina");
        assert_eq!(two.lrc_path, Some(tmp.0.join("Nina/Blue Hour/02 - Two.lrc")));
        assert_eq!(two.folder_art, Some(tmp.0.join("Nina/Blue Hour/cover.jpg")));
        assert_eq!(lib.tracks[1].lrc_path, None);
        assert_eq!(lib.tracks[2].album, UNKNOWN_ALBUM);

        assert_eq!(lib.playlists.len(), 1);
        assert_eq!(lib.playlists[0].name, "Mix");
        let in_list = lib.playlist_tracks(&lib.playlists[0]);
        assert_eq!(in_list, vec![1, 2], "playlist order kept, missing entries skipped");
        assert_eq!(lib.recent_playlists(3), vec![0]);
    }

    struct FakeTags;

    impl TagReader for FakeTags {
        fn read(&self, path: &Path) -> Option<TagInfo> {
            let name = path.file_name()?.to_str()?;
            match name {
                "a.mp3" => Some(TagInfo {
                    title: Some("Tagged A".into()),
                    artist: Some("Feat Artist".into()),
                    album_artist: Some("Band".into()),
                    album: Some("Record".into()),
                    track_no: Some(2),
                    duration_ms: Some(60_000),
                    year: Some(2024),
                    ..TagInfo::default()
                }),
                "b.mp3" => Some(TagInfo {
                    title: Some("  ".into()),
                    artist: Some("Band".into()),
                    album: Some("record".into()),
                    track_no: Some(1),
                    duration_ms: Some(30_000),
                    ..TagInfo::default()
                }),
                _ => None,
            }
        }
    }

    #[test]
    fn tags_override_path_names_and_group_albums() {
        let tmp = TempDir::new("tags");
        tmp.touch("x/a.mp3");
        tmp.touch("x/b.mp3");
        tmp.touch("Solo/Demo/01 - First.ogg");
        let lib = scan(&music(&tmp.0), &FakeTags);

        let b = lib.tracks.iter().find(|t| t.path.ends_with("b.mp3")).unwrap();
        assert_eq!(b.title, "b", "blank tag falls back to the file name");

        let albums = lib.albums();
        assert_eq!(albums.len(), 2);
        let record = &albums[0];
        assert_eq!(record.artist, "Band");
        assert_eq!(record.tracks.len(), 2, "album artist and case-insensitive title group together");
        assert_eq!(lib.tracks[record.tracks[0]].title, "b", "track 1 first");
        assert_eq!(record.duration_ms, 90_000);
        assert_eq!(record.year, Some(2024));

        let artists = lib.artists(&albums);
        let names: Vec<&str> = artists.iter().map(|a| a.name.as_str()).collect();
        assert_eq!(names, vec!["Band", "Solo"]);
        assert_eq!(artists[0].tracks.len(), 2);
    }

    #[test]
    fn local_audio_is_kept_out_of_albums_and_deduplicated() {
        let tmp = TempDir::new("local");
        tmp.touch("Music/Artist/Album/01 - Song.mp3");
        tmp.touch("Recordings/Lecture 3.m4a");
        let roots = vec![
            ScanRoot { path: tmp.0.join("Music"), source: TrackSource::Music },
            ScanRoot { path: tmp.0.join("Recordings"), source: TrackSource::LocalAudio },
            // Overlapping root: the song must not be listed twice.
            ScanRoot { path: tmp.0.clone(), source: TrackSource::LocalAudio },
        ];
        let lib = scan(&roots, &PathOnly);
        assert_eq!(lib.tracks.len(), 2);
        assert_eq!(lib.albums().len(), 1);
        let lecture = lib.tracks.iter().find(|t| t.title == "Lecture 3").unwrap();
        assert_eq!(lecture.source, TrackSource::LocalAudio);
        let folders = lib.folders();
        assert_eq!(folders.len(), 2);
        let song = lib.tracks.iter().find(|t| t.title == "Song").unwrap();
        assert_eq!(song.source, TrackSource::Music);
    }

    #[cfg(unix)]
    #[test]
    fn survives_symlink_loops() {
        let tmp = TempDir::new("loop");
        tmp.touch("A/song.mp3");
        std::os::unix::fs::symlink(&tmp.0, tmp.0.join("A/loop")).unwrap();
        let lib = scan(&music(&tmp.0), &PathOnly);
        assert_eq!(lib.tracks.len(), 1);
    }

    #[test]
    fn search_matches_all_terms_case_insensitively() {
        let tmp = TempDir::new("search");
        tmp.touch("Nina/Blue Hour/01 - Dawn.flac");
        tmp.touch("Nina/Blue Hour/02 - Dusk.flac");
        tmp.touch("Max/Red/01 - Dawn Chorus.flac");
        let lib = scan(&music(&tmp.0), &PathOnly);
        let titles = |q: &str| -> Vec<String> {
            lib.search(q).into_iter().map(|i| lib.tracks[i].title.clone()).collect()
        };
        assert_eq!(titles("dawn"), vec!["Dawn Chorus", "Dawn"]);
        assert_eq!(titles("DAWN nina"), vec!["Dawn"]);
        assert_eq!(titles("blue"), vec!["Dawn", "Dusk"]);
        assert!(titles("   ").is_empty());
        assert!(titles("zzz").is_empty());
    }
}
