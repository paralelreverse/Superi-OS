// SPDX-License-Identifier: GPL-3.0-only
//! Timed captions (ASR transcript cues) and timeline events (chapters), plus the
//! parsers for the text forms the Ultima indexer writes.
//!
//! Accepted transcript forms (one cue per line, as `ultima-enrichd` emits them):
//!   `[00:14 - 00:26] Yesterday, all my troubles…`
//!   `[1:02:03.5 - 1:02:07] text`
//! or a JSON array: `[{"start": 14.0, "end": 26.0, "text": "…"}]`.
//!
//! Accepted event forms (one event per line):
//!   `0:12 Singing`, `[0:28] Cake Blowout`, `[0:54 - 1:10] Presents`
//! or a JSON array: `[{"start": 12, "label": "Singing"}]` (`time`/`title`/`text` also accepted).

use serde::Deserialize;

/// How long a cue stays on screen when its source gives no end time.
const DEFAULT_CUE_SECS: f64 = 5.0;

#[derive(Clone, Debug, PartialEq)]
pub struct Cue {
    pub start: f64,
    pub end: f64,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Event {
    pub start: f64,
    pub label: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Timeline {
    pub cues: Vec<Cue>,
    pub events: Vec<Event>,
}

impl Timeline {
    pub fn is_empty(&self) -> bool {
        self.cues.is_empty() && self.events.is_empty()
    }

    /// Sort, drop duplicates and fill in missing cue end times.
    pub fn normalize(&mut self) {
        self.cues.retain(|cue| cue.start.is_finite() && !cue.text.trim().is_empty());
        self.cues
            .sort_by(|a, b| a.start.partial_cmp(&b.start).unwrap_or(std::cmp::Ordering::Equal));
        self.cues.dedup_by(|b, a| a.start == b.start && a.text == b.text);
        let starts: Vec<f64> = self.cues.iter().map(|cue| cue.start).collect();
        for (i, cue) in self.cues.iter_mut().enumerate() {
            if !(cue.end > cue.start) {
                let next = starts.get(i + 1).copied().filter(|next| *next > cue.start);
                cue.end = next.map_or(cue.start + DEFAULT_CUE_SECS, |next| {
                    next.min(cue.start + DEFAULT_CUE_SECS)
                });
            }
        }

        self.events
            .retain(|event| event.start.is_finite() && !event.label.trim().is_empty());
        self.events
            .sort_by(|a, b| a.start.partial_cmp(&b.start).unwrap_or(std::cmp::Ordering::Equal));
        self.events
            .dedup_by(|b, a| (a.start - b.start).abs() < 0.5 && a.label == b.label);
    }

    /// The caption showing at `t` seconds, if any.
    pub fn cue_at(&self, t: f64) -> Option<&Cue> {
        // Cues are sorted by start: find the last cue that started at or before `t`.
        let idx = self.cues.partition_point(|cue| cue.start <= t);
        let cue = self.cues.get(idx.checked_sub(1)?)?;
        (t < cue.end).then_some(cue)
    }

    /// Index of the chapter playing at `t`: the last event that started at or before `t`.
    pub fn event_index_at(&self, t: f64) -> Option<usize> {
        self.events
            .partition_point(|event| event.start <= t + 0.05)
            .checked_sub(1)
    }

    /// Where "previous chapter" goes from `t`: the start of the current chapter if
    /// more than two seconds in, otherwise the start of the one before it.
    pub fn previous_event_start(&self, t: f64) -> Option<f64> {
        let idx = self.event_index_at(t)?;
        let current = self.events[idx].start;
        if t - current > 2.0 || idx == 0 {
            Some(current)
        } else {
            Some(self.events[idx - 1].start)
        }
    }

    pub fn next_event_start(&self, t: f64) -> Option<f64> {
        self.events
            .iter()
            .map(|event| event.start)
            .find(|start| *start > t + 0.05)
    }

    /// Start and end of chapter `idx`; the last chapter runs to `duration`.
    pub fn chapter_range(&self, idx: usize, duration: f64) -> Option<(f64, f64)> {
        let start = self.events.get(idx)?.start;
        let end = self
            .events
            .get(idx + 1)
            .map_or(duration, |next| next.start)
            .max(start);
        let end = if end - start < 1.0 {
            (start + 10.0).min(duration.max(start + 1.0))
        } else {
            end
        };
        Some((start, end))
    }
}

/// Parse `12`, `0:12`, `01:02:03`, `00:14.5` or `00:00:14,500` into seconds.
pub fn parse_timestamp(raw: &str) -> Option<f64> {
    let raw = raw.trim().replace(',', ".");
    if raw.is_empty() {
        return None;
    }
    let mut secs = 0.0;
    let parts: Vec<&str> = raw.split(':').collect();
    if parts.len() > 3 {
        return None;
    }
    for (i, part) in parts.iter().enumerate() {
        let value: f64 = part.trim().parse().ok()?;
        if !value.is_finite() || value < 0.0 {
            return None;
        }
        // Every field but the first must be below 60.
        if i > 0 && value >= 60.0 {
            return None;
        }
        secs = secs * 60.0 + value;
    }
    Some(secs)
}

/// Format seconds the way the mockups label events: `0:12`, `12:05`, `1:02:03`.
pub fn format_timestamp(secs: f64) -> String {
    let total = secs.max(0.0).floor() as u64;
    let (h, m, s) = (total / 3600, (total / 60) % 60, total % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

/// Split a `[start - end] text` or `[start] text` line. `-`, `–` and `-->` all separate the range.
fn split_bracketed(line: &str) -> Option<(f64, Option<f64>, &str)> {
    let rest = line.strip_prefix('[')?;
    let (range, text) = rest.split_once(']')?;
    let (start, end) = split_range(range)?;
    Some((start, end, text.trim()))
}

fn split_range(range: &str) -> Option<(f64, Option<f64>)> {
    for sep in ["-->", " - ", "–", "-"] {
        if let Some((a, b)) = range.split_once(sep) {
            return Some((parse_timestamp(a)?, parse_timestamp(b)));
        }
    }
    Some((parse_timestamp(range)?, None))
}

#[derive(Deserialize)]
struct JsonEntry {
    #[serde(alias = "start_sec", alias = "time", alias = "t")]
    start: Option<f64>,
    #[serde(alias = "end_sec")]
    end: Option<f64>,
    #[serde(alias = "label", alias = "title")]
    text: Option<String>,
}

fn parse_json(raw: &str) -> Option<Vec<JsonEntry>> {
    // `[00:14 - …]` lines also start with `[`, so only `[{…}]` (or `[]`) is treated as JSON.
    let trimmed = raw.trim();
    let inner = trimmed.strip_prefix('[')?.trim_start();
    if !inner.starts_with('{') && !inner.starts_with(']') {
        return None;
    }
    serde_json::from_str(trimmed).ok()
}

pub fn parse_transcript(raw: &str) -> Vec<Cue> {
    if let Some(entries) = parse_json(raw) {
        return entries
            .into_iter()
            .filter_map(|entry| {
                Some(Cue {
                    start: entry.start?,
                    end: entry.end.unwrap_or(f64::NAN),
                    text: entry.text?.trim().to_string(),
                })
            })
            .collect();
    }
    raw.lines()
        .filter_map(|line| {
            let (start, end, text) = split_bracketed(line.trim())?;
            (!text.is_empty()).then(|| Cue {
                start,
                end: end.unwrap_or(f64::NAN),
                text: text.to_string(),
            })
        })
        .collect()
}

pub fn parse_events(raw: &str) -> Vec<Event> {
    if let Some(entries) = parse_json(raw) {
        return entries
            .into_iter()
            .filter_map(|entry| {
                Some(Event {
                    start: entry.start?,
                    label: entry.text?.trim().to_string(),
                })
            })
            .collect();
    }
    raw.lines()
        .filter_map(|line| {
            let line = line.trim();
            if let Some((start, _end, label)) = split_bracketed(line) {
                return Some(Event {
                    start,
                    label: label.to_string(),
                });
            }
            // `0:12 Singing` or `0:12 - Singing`
            let (time, label) = line.split_once(char::is_whitespace)?;
            let label = label.trim().trim_start_matches(['-', '–', '·']).trim();
            Some(Event {
                start: parse_timestamp(time)?,
                label: label.to_string(),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_timestamps() {
        assert_eq!(parse_timestamp("12"), Some(12.0));
        assert_eq!(parse_timestamp("0:12"), Some(12.0));
        assert_eq!(parse_timestamp("01:02:03"), Some(3723.0));
        assert_eq!(parse_timestamp("00:14.5"), Some(14.5));
        assert_eq!(parse_timestamp("00:00:14,500"), Some(14.5));
        assert_eq!(parse_timestamp("0:75"), None);
        assert_eq!(parse_timestamp("abc"), None);
        assert_eq!(parse_timestamp(""), None);
    }

    #[test]
    fn formats_timestamps_like_the_mockup() {
        assert_eq!(format_timestamp(12.4), "0:12");
        assert_eq!(format_timestamp(28.0), "0:28");
        assert_eq!(format_timestamp(725.0), "12:05");
        assert_eq!(format_timestamp(3723.0), "1:02:03");
    }

    #[test]
    fn parses_indexer_transcript_lines() {
        let cues = parse_transcript(
            "[00:14 - 00:26] Yesterday, all my troubles seemed so far away\n\
             \n\
             [00:26 - 00:31] Now it looks as though they're here to stay\n\
             untimed line is skipped",
        );
        assert_eq!(cues.len(), 2);
        assert_eq!(cues[0].start, 14.0);
        assert_eq!(cues[0].end, 26.0);
        assert_eq!(cues[1].text, "Now it looks as though they're here to stay");
    }

    #[test]
    fn parses_json_transcript() {
        let cues = parse_transcript(r#"[{"start": 1.5, "end": 3, "text": "Happy birthday"}]"#);
        assert_eq!(
            cues,
            vec![Cue {
                start: 1.5,
                end: 3.0,
                text: "Happy birthday".into()
            }]
        );
    }

    #[test]
    fn parses_events_in_every_form() {
        let events = parse_events("0:12 Singing\n[0:28] Cake Blowout\n[0:54 - 1:10] Presents\n");
        let labels: Vec<_> = events.iter().map(|e| (e.start, e.label.as_str())).collect();
        assert_eq!(
            labels,
            vec![(12.0, "Singing"), (28.0, "Cake Blowout"), (54.0, "Presents")]
        );

        let json = parse_events(r#"[{"time": 12, "label": "Singing"}, {"start": 28, "title": "Cake"}]"#);
        assert_eq!(json.len(), 2);
        assert_eq!(json[1].label, "Cake");
    }

    fn sample() -> Timeline {
        let mut timeline = Timeline {
            cues: parse_transcript("[0:02] Happy birthday to you\n[0:20 - 0:24] Make a wish!"),
            events: parse_events("0:54 Presents\n0:12 Singing\n0:28 Cake Blowout"),
        };
        timeline.normalize();
        timeline
    }

    #[test]
    fn finds_the_active_cue() {
        let timeline = sample();
        // The untimed end is filled in (at most DEFAULT_CUE_SECS, never past the next cue).
        assert_eq!(timeline.cues[0].end, 7.0);
        assert_eq!(timeline.cue_at(3.0).unwrap().text, "Happy birthday to you");
        assert!(timeline.cue_at(10.0).is_none());
        assert_eq!(timeline.cue_at(21.0).unwrap().text, "Make a wish!");
        assert!(timeline.cue_at(24.0).is_none());
        assert!(timeline.cue_at(0.5).is_none());
    }

    #[test]
    fn navigates_chapters() {
        let timeline = sample();
        assert_eq!(timeline.events[0].label, "Singing");
        assert_eq!(timeline.event_index_at(5.0), None);
        assert_eq!(timeline.event_index_at(30.0), Some(1));
        assert_eq!(timeline.next_event_start(30.0), Some(54.0));
        assert_eq!(timeline.next_event_start(60.0), None);
        // More than 2 s into a chapter: back to its start. Otherwise: the chapter before.
        assert_eq!(timeline.previous_event_start(40.0), Some(28.0));
        assert_eq!(timeline.previous_event_start(29.0), Some(12.0));
        assert_eq!(timeline.chapter_range(1, 90.0), Some((28.0, 54.0)));
        assert_eq!(timeline.chapter_range(2, 90.0), Some((54.0, 90.0)));
        assert_eq!(timeline.chapter_range(3, 90.0), None);
    }
}
