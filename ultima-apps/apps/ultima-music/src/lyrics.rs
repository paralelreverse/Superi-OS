//! Lyrics & spoken transcripts, synced to the playback position.
//!
//! Sources, best first:
//! 1. a sidecar `.lrc` file next to the track (`Song.flac` + `Song.lrc`);
//! 2. synced (LRC-formatted) lyrics embedded in the file's tags;
//! 3. a Phase 4 transcript stored by `ultima-enrichd` in a `user.ultima.*` xattr;
//! 4. plain embedded lyrics (shown, but not synced).

use std::path::{Path, PathBuf};

/// xattrs that may hold a timestamped transcript or lyrics, tried in order.
pub const TRANSCRIPT_XATTRS: &[&str] = &["user.ultima.transcript", "user.ultima.lyrics"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LyricLine {
    pub start_ms: u64,
    /// When the line stops being active. `None`: it stays active until the next line starts.
    pub end_ms: Option<u64>,
    pub text: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum LyricsSource {
    #[default]
    None,
    LrcFile(PathBuf),
    EmbeddedSynced,
    EmbeddedPlain,
    Transcript { xattr: String },
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Lyrics {
    pub lines: Vec<LyricLine>,
    pub synced: bool,
    pub source: LyricsSource,
}

impl Lyrics {
    pub fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }

    /// Index of the line to highlight at `pos_ms`, if any.
    pub fn active_index(&self, pos_ms: u64) -> Option<usize> {
        if !self.synced {
            return None;
        }
        active_line(&self.lines, pos_ms)
    }

    pub fn is_transcript(&self) -> bool {
        matches!(self.source, LyricsSource::Transcript { .. })
    }

    /// Footer text for the lyrics panel.
    pub fn source_label(&self) -> String {
        match &self.source {
            LyricsSource::None => "No lyrics or transcript for this track yet".into(),
            LyricsSource::LrcFile(path) => format!(
                "Synced from {}",
                path.file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "an .lrc file".into())
            ),
            LyricsSource::EmbeddedSynced => "Synced lyrics embedded in the file".into(),
            LyricsSource::EmbeddedPlain => "Embedded lyrics · not time-synced".into(),
            LyricsSource::Transcript { xattr } => format!("Processed via local ASR · {xattr}"),
        }
    }
}

/// Index of the last line that started at or before `pos_ms`. `None` before the first line,
/// and in a gap after a line's explicit end (silence in a spoken transcript).
/// `lines` must be sorted by `start_ms`.
pub fn active_line(lines: &[LyricLine], pos_ms: u64) -> Option<usize> {
    let started = lines.partition_point(|l| l.start_ms <= pos_ms);
    if started == 0 {
        return None;
    }
    let idx = started - 1;
    match lines[idx].end_ms {
        Some(end) if pos_ms >= end => None,
        _ => Some(idx),
    }
}

/// Parse a timestamp: `mm:ss`, `mm:ss.f`, `mm:ss.ff`, `mm:ss.fff`, or `h:mm:ss[.fff]`.
pub fn parse_time_ms(raw: &str) -> Option<u64> {
    let raw = raw.trim();
    let parts: Vec<&str> = raw.split(':').collect();
    let (hours, minutes, secs) = match parts.as_slice() {
        [m, s] => ("0", *m, *s),
        [h, m, s] => (*h, *m, *s),
        _ => return None,
    };
    let num = |s: &str| -> Option<u64> {
        if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        s.parse().ok()
    };
    let h = num(hours)?;
    let m = num(minutes)?;
    let (whole, frac) = match secs.split_once('.') {
        Some((w, f)) => (w, Some(f)),
        None => (secs, None),
    };
    let s = num(whole)?;
    let frac_ms = match frac {
        None => 0,
        Some(f) => {
            let digits: String = f.chars().take(3).collect();
            let value = num(&digits)?;
            match digits.len() {
                1 => value * 100,
                2 => value * 10,
                _ => value,
            }
        }
    };
    Some(((h * 60 + m) * 60 + s) * 1000 + frac_ms)
}

/// Remove enhanced-LRC word timestamps such as `<00:12.50>`.
fn strip_word_stamps(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(open) = rest.find('<') {
        let after = &rest[open + 1..];
        match after.find('>') {
            Some(close) if parse_time_ms(&after[..close]).is_some() => {
                out.push_str(&rest[..open]);
                rest = &after[close + 1..];
            }
            _ => {
                out.push_str(&rest[..=open]);
                rest = after;
            }
        }
    }
    out.push_str(rest);
    // Word stamps leave doubled spaces behind.
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// True when the text has at least one `[mm:ss…]` timed line.
pub fn looks_like_lrc(text: &str) -> bool {
    text.lines().any(|line| {
        let line = line.trim_start();
        line.strip_prefix('[')
            .and_then(|r| r.split_once(']'))
            .is_some_and(|(tag, _)| parse_time_ms(tag).is_some())
    })
}

/// Parse LRC text. Supports several timestamps per line, `[offset:±ms]`, metadata tags
/// (ignored) and enhanced word timestamps (stripped). Each line ends when the next later one
/// starts; blank timed lines are kept so an instrumental break clears the highlight.
pub fn parse_lrc(text: &str) -> Vec<LyricLine> {
    let mut offset_ms: i64 = 0;
    let mut timed: Vec<(u64, String)> = Vec::new();

    for raw_line in text.lines() {
        let mut rest = raw_line.trim();
        let mut stamps = Vec::new();
        while let Some(after) = rest.strip_prefix('[') {
            let Some((tag, tail)) = after.split_once(']') else {
                break;
            };
            if let Some(ms) = parse_time_ms(tag) {
                stamps.push(ms);
                rest = tail;
            } else {
                if let Some(value) = tag.trim().strip_prefix("offset:") {
                    if let Ok(v) = value.trim().parse::<i64>() {
                        offset_ms = v;
                    }
                }
                break;
            }
        }
        if stamps.is_empty() {
            continue;
        }
        let text = strip_word_stamps(rest.trim());
        for ms in stamps {
            timed.push((ms, text.clone()));
        }
    }

    // A positive offset makes lyrics appear earlier.
    let mut lines: Vec<LyricLine> = timed
        .into_iter()
        .map(|(ms, text)| LyricLine {
            start_ms: (ms as i64 - offset_ms).max(0) as u64,
            end_ms: None,
            text,
        })
        .collect();
    lines.sort_by_key(|l| l.start_ms);
    for i in 0..lines.len() {
        let start = lines[i].start_ms;
        lines[i].end_ms = lines[i + 1..]
            .iter()
            .find(|l| l.start_ms > start)
            .map(|l| l.start_ms);
    }
    lines
}

#[derive(serde::Deserialize)]
struct JsonSegment {
    start: f64,
    #[serde(default)]
    end: Option<f64>,
    text: String,
}

#[derive(serde::Deserialize)]
struct JsonTranscript {
    segments: Vec<JsonSegment>,
}

fn secs_to_ms(s: f64) -> u64 {
    if s.is_finite() && s > 0.0 {
        (s * 1000.0).round() as u64
    } else {
        0
    }
}

/// Parse a spoken transcript. Accepts the `ultima-enrichd` line format
/// `[00:14 - 00:26] text`, a JSON array (or `{"segments": [...]}`) of
/// `{start, end, text}` in seconds, or LRC.
pub fn parse_transcript(text: &str) -> Vec<LyricLine> {
    let trimmed = text.trim();
    if trimmed.starts_with('[') || trimmed.starts_with('{') {
        let segments = serde_json::from_str::<Vec<JsonSegment>>(trimmed)
            .ok()
            .or_else(|| serde_json::from_str::<JsonTranscript>(trimmed).ok().map(|t| t.segments));
        if let Some(segments) = segments {
            let mut lines: Vec<LyricLine> = segments
                .into_iter()
                .filter(|s| !s.text.trim().is_empty())
                .map(|s| LyricLine {
                    start_ms: secs_to_ms(s.start),
                    end_ms: s.end.map(secs_to_ms),
                    text: s.text.trim().to_string(),
                })
                .collect();
            lines.sort_by_key(|l| l.start_ms);
            return lines;
        }
    }

    let mut ranged = Vec::new();
    for line in trimmed.lines() {
        let line = line.trim();
        let Some((range, body)) = line.strip_prefix('[').and_then(|r| r.split_once(']')) else {
            continue;
        };
        let Some((a, b)) = range.split_once('-') else {
            continue;
        };
        let (Some(start), Some(end)) = (parse_time_ms(a), parse_time_ms(b)) else {
            continue;
        };
        let body = body.trim();
        if !body.is_empty() {
            ranged.push(LyricLine {
                start_ms: start,
                end_ms: Some(end.max(start)),
                text: body.to_string(),
            });
        }
    }
    if !ranged.is_empty() {
        ranged.sort_by_key(|l| l.start_ms);
        return ranged;
    }
    parse_lrc(trimmed)
}

/// Unsynced lyrics: one line per non-empty text line.
pub fn plain_lines(text: &str) -> Vec<LyricLine> {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(|l| LyricLine {
            start_ms: 0,
            end_ms: None,
            text: l.to_string(),
        })
        .collect()
}

/// Pick the best source from what was found for a track (no I/O; see [`load_for_track`]).
pub fn choose_lyrics(
    lrc_file: Option<(PathBuf, String)>,
    embedded: Option<String>,
    transcript: Option<(String, String)>,
) -> Lyrics {
    if let Some((path, text)) = lrc_file {
        let lines = parse_lrc(&text);
        if !lines.is_empty() {
            return Lyrics { lines, synced: true, source: LyricsSource::LrcFile(path) };
        }
    }
    if let Some(text) = embedded.as_deref().filter(|t| looks_like_lrc(t)) {
        let lines = parse_lrc(text);
        if !lines.is_empty() {
            return Lyrics { lines, synced: true, source: LyricsSource::EmbeddedSynced };
        }
    }
    if let Some((xattr, text)) = transcript {
        let lines = parse_transcript(&text);
        if !lines.is_empty() {
            return Lyrics { lines, synced: true, source: LyricsSource::Transcript { xattr } };
        }
    }
    if let Some(text) = embedded {
        let lines = plain_lines(&text);
        if !lines.is_empty() {
            return Lyrics { lines, synced: false, source: LyricsSource::EmbeddedPlain };
        }
    }
    Lyrics::default()
}

/// The `.lrc` next to `track` (same stem, extension `lrc` in any case).
pub fn find_sidecar_lrc(track: &Path) -> Option<PathBuf> {
    let stem = track.file_stem()?;
    let dir = track.parent()?;
    // Build the name by hand: `with_extension` would cut a stem that contains a dot.
    ["lrc", "LRC", "Lrc"].into_iter().find_map(|ext| {
        let mut name = stem.to_os_string();
        name.push(".");
        name.push(ext);
        let candidate = dir.join(name);
        candidate.is_file().then_some(candidate)
    })
}

/// Read a transcript from the track's `user.ultima.*` xattrs.
pub fn read_transcript_xattr(track: &Path) -> Option<(String, String)> {
    #[cfg(unix)]
    {
        for key in TRANSCRIPT_XATTRS {
            if let Ok(Some(raw)) = xattr::get(track, key) {
                let text = String::from_utf8_lossy(&raw).trim().to_string();
                if !text.is_empty() {
                    return Some((key.to_string(), text));
                }
            }
        }
        None
    }
    #[cfg(not(unix))]
    {
        let _ = track;
        None
    }
}

/// Whether the track carries a Phase 4 transcript xattr (cheap; used while scanning).
pub fn has_transcript_xattr(track: &Path) -> bool {
    #[cfg(unix)]
    {
        TRANSCRIPT_XATTRS
            .iter()
            .any(|key| matches!(xattr::get(track, key), Ok(Some(v)) if !v.is_empty()))
    }
    #[cfg(not(unix))]
    {
        let _ = track;
        false
    }
}

/// Parse `busctl --user -j call ... GetFileTranscript` output (`{"type":"s","data":["..."]}`).
pub fn parse_searchd_transcript_busctl_json(raw: &str) -> Option<String> {
    let val = serde_json::from_str::<serde_json::Value>(raw).ok()?;
    let text = val
        .get("data")?
        .as_array()?
        .first()?
        .as_str()?
        .trim();
    if text.is_empty() {
        None
    } else {
        Some(text.to_string())
    }
}

/// Fallback for transcripts > 2 KB that spilled out of `user.ultima.transcript` into
/// `ultima-searchd` / `metadata_store.db`.
pub fn read_transcript_from_searchd(track: &Path) -> Option<(String, String)> {
    let out = std::process::Command::new("busctl")
        .args([
            "--user",
            "-j",
            "call",
            "org.ultima.Search",
            "/org/ultima/Search",
            "org.ultima.Search",
            "GetFileTranscript",
            "s",
        ])
        .arg(track)
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let text = parse_searchd_transcript_busctl_json(&String::from_utf8_lossy(&out.stdout))?;
    Some(("org.ultima.Search".to_string(), text))
}

/// Load lyrics for a track from every source. `embedded` is the tag text read with the art.
pub fn load_for_track(track: &Path, lrc_hint: Option<&Path>, embedded: Option<String>) -> Lyrics {
    let lrc_path = lrc_hint
        .filter(|p| p.is_file())
        .map(Path::to_path_buf)
        .or_else(|| find_sidecar_lrc(track));
    let lrc_file = lrc_path.and_then(|p| {
        let bytes = std::fs::read(&p).ok()?;
        Some((p, String::from_utf8_lossy(&bytes).into_owned()))
    });
    let transcript = read_transcript_xattr(track).or_else(|| read_transcript_from_searchd(track));
    choose_lyrics(lrc_file, embedded, transcript)
}

/// `mm:ss` (or `h:mm:ss`) for display.
pub fn format_ms(ms: u64) -> String {
    let total = ms / 1000;
    let (h, m, s) = (total / 3600, (total / 60) % 60, total % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m:02}:{s:02}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(start_ms: u64, end_ms: Option<u64>, text: &str) -> LyricLine {
        LyricLine { start_ms, end_ms, text: text.into() }
    }

    #[test]
    fn parses_timestamp_formats() {
        assert_eq!(parse_time_ms("01:14"), Some(74_000));
        assert_eq!(parse_time_ms("01:14.5"), Some(74_500));
        assert_eq!(parse_time_ms("01:14.05"), Some(74_050));
        assert_eq!(parse_time_ms("01:14.123"), Some(74_123));
        assert_eq!(parse_time_ms("01:14.1239"), Some(74_123));
        assert_eq!(parse_time_ms("1:02:03"), Some(3_723_000));
        assert_eq!(parse_time_ms(" 00:28 "), Some(28_000));
        assert_eq!(parse_time_ms("ar:Someone"), None);
        assert_eq!(parse_time_ms("aa:bb"), None);
        assert_eq!(parse_time_ms("12"), None);
        assert_eq!(parse_time_ms("-1:00"), None);
    }

    #[test]
    fn parses_lrc_with_metadata_offset_and_repeats() {
        let lrc = "[ar:Artist]\n[ti:Song]\n[offset:500]\n\
                   [00:10.00]First line\n\
                   [00:20.00][00:40.00]Chorus\n\
                   [00:30.00]\n\
                   not a lyric line\n";
        let lines = parse_lrc(lrc);
        let starts: Vec<u64> = lines.iter().map(|l| l.start_ms).collect();
        assert_eq!(starts, vec![9_500, 19_500, 29_500, 39_500]);
        assert_eq!(lines[0].text, "First line");
        assert_eq!(lines[1].text, "Chorus");
        assert_eq!(lines[2].text, "", "blank timed line kept for instrumental breaks");
        assert_eq!(lines[3].text, "Chorus");
        assert_eq!(lines[0].end_ms, Some(19_500));
        assert_eq!(lines[3].end_ms, None);
    }

    #[test]
    fn negative_offset_delays_and_unsorted_input_is_sorted() {
        let lines = parse_lrc("[offset:-250]\n[00:05.00]B\n[00:01.00]A\n");
        assert_eq!(lines[0], line(1_250, Some(5_250), "A"));
        assert_eq!(lines[1], line(5_250, None, "B"));
    }

    #[test]
    fn strips_enhanced_word_timestamps() {
        let lines = parse_lrc("[00:01.00]<00:01.00>Hello <00:01.50>world <b>x</b>");
        assert_eq!(lines[0].text, "Hello world <b>x</b>");
    }

    #[test]
    fn duet_lines_with_same_timestamp_both_end_at_next_later_line() {
        let lines = parse_lrc("[00:01.00]Him\n[00:01.00]Her\n[00:03.00]Both");
        assert_eq!(lines[0].end_ms, Some(3_000));
        assert_eq!(lines[1].end_ms, Some(3_000));
    }

    #[test]
    fn active_line_follows_playback() {
        let lines = parse_lrc("[00:10.00]a\n[00:20.00]b\n[00:30.00]c\n");
        assert_eq!(active_line(&lines, 0), None);
        assert_eq!(active_line(&lines, 9_999), None);
        assert_eq!(active_line(&lines, 10_000), Some(0));
        assert_eq!(active_line(&lines, 19_999), Some(0));
        assert_eq!(active_line(&lines, 20_000), Some(1));
        assert_eq!(active_line(&lines, 74_000), Some(2), "last line stays active");
        assert_eq!(active_line(&[], 5_000), None);
    }

    #[test]
    fn active_line_clears_in_transcript_gaps() {
        let lines = vec![line(14_000, Some(26_000), "Yesterday"), line(28_000, Some(34_000), "Happy")];
        assert_eq!(active_line(&lines, 20_000), Some(0));
        assert_eq!(active_line(&lines, 26_000), None, "silence between segments");
        assert_eq!(active_line(&lines, 28_000), Some(1));
        assert_eq!(active_line(&lines, 40_000), None);
    }

    #[test]
    fn parses_enrichd_transcript_format() {
        let raw = "[00:14 - 00:26] Yesterday, all my troubles seemed so far away\n\
                   [00:28 - 00:34] Happy 30th birthday!\n\
                   stray line\n";
        let lines = parse_transcript(raw);
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0], line(14_000, Some(26_000), "Yesterday, all my troubles seemed so far away"));
        assert_eq!(lines[1].start_ms, 28_000);
    }

    #[test]
    fn parses_json_transcripts() {
        let arr = r#"[{"start": 1.5, "end": 3.0, "text": " Hi "}, {"start": 0.25, "text": "Intro"}, {"start": 4, "text": ""}]"#;
        let lines = parse_transcript(arr);
        assert_eq!(lines, vec![line(250, None, "Intro"), line(1_500, Some(3_000), "Hi")]);
        let obj = r#"{"segments": [{"start": 2, "end": 4, "text": "Hello"}]}"#;
        assert_eq!(parse_transcript(obj), vec![line(2_000, Some(4_000), "Hello")]);
    }

    #[test]
    fn transcript_falls_back_to_lrc() {
        let lines = parse_transcript("[00:01.00]one\n[00:02.00]two");
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[1].start_ms, 2_000);
    }

    #[test]
    fn source_priority() {
        let lrc = Some((PathBuf::from("/m/Song.lrc"), "[00:01.00]from lrc".to_string()));
        let embedded_synced = Some("[00:01.00]embedded synced".to_string());
        let embedded_plain = Some("plain one\n\nplain two".to_string());
        let transcript = Some(("user.ultima.transcript".to_string(), "[00:01 - 00:02] asr".to_string()));

        let l = choose_lyrics(lrc.clone(), embedded_synced.clone(), transcript.clone());
        assert_eq!(l.source, LyricsSource::LrcFile(PathBuf::from("/m/Song.lrc")));
        assert!(l.synced);

        let l = choose_lyrics(None, embedded_synced, transcript.clone());
        assert_eq!(l.source, LyricsSource::EmbeddedSynced);

        let l = choose_lyrics(None, embedded_plain.clone(), transcript);
        assert!(l.is_transcript());
        assert_eq!(l.source_label(), "Processed via local ASR · user.ultima.transcript");
        assert_eq!(l.active_index(1_500), Some(0));

        let l = choose_lyrics(None, embedded_plain, None);
        assert_eq!(l.source, LyricsSource::EmbeddedPlain);
        assert!(!l.synced);
        assert_eq!(l.lines.len(), 2);
        assert_eq!(l.active_index(1_500), None, "unsynced lyrics never highlight");

        let l = choose_lyrics(Some((PathBuf::from("/m/e.lrc"), "no timestamps".into())), None, None);
        assert!(l.is_empty());
        assert_eq!(l.source, LyricsSource::None);
    }

    #[test]
    fn finds_sidecar_lrc_with_dotted_stem() {
        let dir = std::env::temp_dir().join(format!("ultima-music-lrc-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let track = dir.join("01. Intro.v2.flac");
        std::fs::write(&track, b"").unwrap();
        assert_eq!(find_sidecar_lrc(&track), None);
        let lrc = dir.join("01. Intro.v2.lrc");
        std::fs::write(&lrc, "[00:01.00]hi").unwrap();
        assert_eq!(find_sidecar_lrc(&track), Some(lrc.clone()));
        let lyrics = load_for_track(&track, None, None);
        assert_eq!(lyrics.source, LyricsSource::LrcFile(lrc));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn parses_large_searchd_busctl_transcript_response() {
        let body = (0..60)
            .map(|i| format!("[{:02}:00 - {:02}:30] Long spoken lyric segment number {i} for overflow testing", i / 2, i / 2))
            .collect::<Vec<_>>()
            .join("\n");
        assert!(body.len() > 2048);
        let payload = serde_json::json!({ "type": "s", "data": [body] }).to_string();
        let parsed = parse_searchd_transcript_busctl_json(&payload).unwrap();
        let lyrics = choose_lyrics(None, None, Some(("org.ultima.Search".into(), parsed)));
        assert!(lyrics.is_transcript());
        assert_eq!(lyrics.lines.len(), 60);
        assert_eq!(lyrics.source_label(), "Processed via local ASR · org.ultima.Search");
    }

    #[test]
    fn formats_times() {
        assert_eq!(format_ms(74_000), "01:14");
        assert_eq!(format_ms(999), "00:00");
        assert_eq!(format_ms(3_723_000), "1:02:03");
    }
}
