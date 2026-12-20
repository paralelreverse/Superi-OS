// SPDX-License-Identifier: GPL-3.0-only
//! Where captions, events and tags come from: the `user.ultima.*` extended attributes
//! that the Ultima indexer writes on the file, then its search database
//! (`$XDG_DATA_HOME/ultima/search/search.db`). Nothing found means no captions and no
//! markers. The player only writes `user.ultima.tags` (Tag Video).

use std::path::{Path, PathBuf};
use std::time::Duration;

use super::timeline::{self, Cue, Event, Timeline};

/// Timestamped ASR transcript, `[mm:ss - mm:ss] text` lines or JSON.
pub const XATTR_TRANSCRIPT: &str = "user.ultima.transcript";
/// Timeline events / chapters, `mm:ss Label` lines or JSON.
pub const XATTR_EVENTS: &str = "user.ultima.events";
pub const XATTR_CHAPTERS: &str = "user.ultima.chapters";
/// Comma-separated tags, shared with Files, Photos and search (`", "` separator).
pub const XATTR_TAGS: &str = "user.ultima.tags";

/// `ultima-search-core` chunk types used here.
const CHUNK_TRANSCRIPT: &str = "audio_transcript";
const CHUNK_SCENE: &str = "video_scene";

pub fn search_db_path() -> Option<PathBuf> {
    let data_home = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share")))?;
    Some(data_home.join("ultima/search/search.db"))
}

/// Everything the indexer knows about `path`, or an empty timeline.
pub fn load_timeline(path: &Path) -> Timeline {
    let mut timeline = Timeline::default();

    if let Some(raw) = read_xattr(path, XATTR_TRANSCRIPT) {
        timeline.cues = timeline::parse_transcript(&raw);
    }
    for key in [XATTR_EVENTS, XATTR_CHAPTERS] {
        if timeline.events.is_empty()
            && let Some(raw) = read_xattr(path, key)
        {
            timeline.events = timeline::parse_events(&raw);
        }
    }

    if (timeline.cues.is_empty() || timeline.events.is_empty())
        && let Some(db) = search_db_path().filter(|db| db.is_file())
    {
        match read_search_db(&db, path) {
            Ok((cues, events)) => {
                if timeline.cues.is_empty() {
                    timeline.cues = cues;
                }
                if timeline.events.is_empty() {
                    timeline.events = events;
                }
            }
            Err(err) => log::info!("no transcript in {}: {err}", db.display()),
        }
    }

    timeline.normalize();
    timeline
}

fn read_search_db(db: &Path, path: &Path) -> rusqlite::Result<(Vec<Cue>, Vec<Event>)> {
    use rusqlite::{Connection, OpenFlags, params};

    let conn = Connection::open_with_flags(
        db,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    conn.busy_timeout(Duration::from_millis(250))?;
    let mut stmt = conn.prepare(
        "SELECT c.chunk_type, c.text, c.start_sec, c.end_sec
         FROM chunks c JOIN files f ON f.id = c.file_id
         WHERE f.path = ?1 AND c.chunk_type IN (?2, ?3) AND c.start_sec IS NOT NULL
         ORDER BY c.start_sec, c.chunk_index",
    )?;
    let rows = stmt.query_map(
        params![path.to_string_lossy(), CHUNK_TRANSCRIPT, CHUNK_SCENE],
        |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, i64>(2)?,
                row.get::<_, Option<i64>>(3)?,
            ))
        },
    )?;

    let mut cues = Vec::new();
    let mut events = Vec::new();
    for row in rows {
        let (kind, text, start, end) = row?;
        let text = text.trim().to_string();
        if kind == CHUNK_TRANSCRIPT {
            cues.push(Cue {
                start: start as f64,
                end: end.map_or(f64::NAN, |end| end as f64),
                text,
            });
        } else {
            events.push(Event {
                start: start as f64,
                label: text,
            });
        }
    }
    Ok((cues, events))
}

#[cfg(unix)]
fn read_xattr(path: &Path, key: &str) -> Option<String> {
    match xattr::get(path, key) {
        Ok(Some(value)) if !value.is_empty() => Some(String::from_utf8_lossy(&value).into_owned()),
        Ok(_) => None,
        Err(err) => {
            log::debug!("cannot read {key} on {}: {err}", path.display());
            None
        }
    }
}

#[cfg(not(unix))]
fn read_xattr(_path: &Path, _key: &str) -> Option<String> {
    None
}

/// Add `tag` to `user.ultima.tags` (kept as `a, b, c`). Returns the full tag list.
pub fn add_tag(path: &Path, tag: &str) -> Result<Vec<String>, String> {
    let tag = tag.trim();
    if tag.is_empty() {
        return Err("empty tag".into());
    }
    let mut tags = split_tags(read_xattr(path, XATTR_TAGS).as_deref().unwrap_or_default());
    if !tags.iter().any(|existing| existing.eq_ignore_ascii_case(tag)) {
        tags.push(tag.to_string());
    }
    write_tags(path, &tags)?;
    Ok(tags)
}

pub fn split_tags(raw: &str) -> Vec<String> {
    raw.split(',')
        .map(str::trim)
        .filter(|tag| !tag.is_empty())
        .map(str::to_string)
        .collect()
}

#[cfg(unix)]
fn write_tags(path: &Path, tags: &[String]) -> Result<(), String> {
    xattr::set(path, XATTR_TAGS, tags.join(", ").as_bytes()).map_err(|err| err.to_string())
}

#[cfg(not(unix))]
fn write_tags(_path: &Path, _tags: &[String]) -> Result<(), String> {
    Err("extended attributes are not supported here".into())
}

/// Tell `ultima-searchd` about new tags so search sees them at once. Best effort:
/// the xattr is already written, and the indexer picks it up on its next pass anyway.
pub async fn notify_search_tags(path: String, tags: Vec<String>) {
    let result = async {
        let conn = zbus::Connection::session().await?;
        conn.call_method(
            Some("org.ultima.Search"),
            "/org/ultima/Search",
            Some("org.ultima.Search"),
            "SetTags",
            &(path, tags),
        )
        .await
    }
    .await;
    if let Err(err) = result {
        log::info!("org.ultima.Search.SetTags not reached: {err}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_tags_like_the_indexer_writes_them() {
        assert_eq!(split_tags("birthday, family,  ,cake"), vec!["birthday", "family", "cake"]);
        assert!(split_tags("").is_empty());
    }

    #[test]
    fn search_db_lives_under_xdg_data_home() {
        if let Some(path) = search_db_path() {
            assert!(path.ends_with("ultima/search/search.db"));
        }
    }

    #[test]
    fn reads_transcript_and_scenes_from_the_search_db() {
        use rusqlite::Connection;
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("search.db");
        let conn = Connection::open(&db).unwrap();
        // The columns this reader relies on, as `ultima-search-core` creates them.
        conn.execute_batch(
            "CREATE TABLE files (id INTEGER PRIMARY KEY, path TEXT NOT NULL UNIQUE);
             CREATE TABLE chunks (id INTEGER PRIMARY KEY, file_id INTEGER NOT NULL,
                 chunk_type TEXT NOT NULL, chunk_index INTEGER NOT NULL, text TEXT NOT NULL,
                 start_sec INTEGER, end_sec INTEGER);
             INSERT INTO files (id, path) VALUES (1, '/home/alex/Videos/birthday.mp4');
             INSERT INTO chunks (file_id, chunk_type, chunk_index, text, start_sec, end_sec) VALUES
                 (1, 'audio_transcript', 2001, 'Happy birthday to you', 2, 6),
                 (1, 'video_scene', 3000, 'Singing', 12, NULL),
                 (1, 'video_scene', 3001, 'Cake Blowout', 28, NULL),
                 (1, 'doc_text', 1, 'not a caption', 0, 1),
                 (1, 'audio_transcript', 2002, 'untimed', NULL, NULL);",
        )
        .unwrap();
        drop(conn);

        let (cues, events) = read_search_db(&db, Path::new("/home/alex/Videos/birthday.mp4")).unwrap();
        assert_eq!(cues.len(), 1);
        assert_eq!(cues[0].text, "Happy birthday to you");
        assert_eq!((cues[0].start, cues[0].end), (2.0, 6.0));
        let labels: Vec<_> = events.iter().map(|e| e.label.as_str()).collect();
        assert_eq!(labels, vec!["Singing", "Cake Blowout"]);

        let (cues, events) = read_search_db(&db, Path::new("/elsewhere.mp4")).unwrap();
        assert!(cues.is_empty() && events.is_empty());
    }
}
