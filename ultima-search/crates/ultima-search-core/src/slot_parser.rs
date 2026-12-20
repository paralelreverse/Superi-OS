//! Deterministic slot parser converting natural queries into SQL `WHERE` filters
//! (`date_range`, `season`, `location`, `people`, `objects`, `file_type`) + clean residual FTS text.

use crate::geo::resolve_city_alias;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ParsedQuerySlots {
    pub file_type: Option<String>,
    pub season: Option<String>,
    pub location: Option<String>,
    pub people: Vec<String>,
    pub objects: Vec<String>,
    pub date_hint: Option<String>,
    pub residual_text: String,
}

const KNOWN_OBJECTS: &[&str] = &[
    "dog", "cat", "car", "person", "laptop", "beach", "cake", "birthday",
    "screw", "bolt", "nut", "washer", "bracket", "gear",
    "bearing", "spring", "flange", "shaft", "pcb", "resistor", "capacitor",
    "bicycle", "bike", "mountain", "sunset", "ocean", "surf", "candle",
    "guitar", "keyboard", "phone", "watch", "chair", "table", "tree", "flower",
];

const STOP_WORDS: &[&str] = &[
    "and", "or", "the", "a", "an", "in", "on", "at", "of", "for", "to",
    "from", "with", "my", "me", "all", "last", "that", "this", "is", "was",
    "are", "were", "by", "about", "near", "around", "into",
];

const FILE_TYPE_WORDS: &[(&str, &str)] = &[
    ("video", "videos"),
    ("videos", "videos"),
    ("clip", "videos"),
    ("clips", "videos"),
    ("movie", "videos"),
    ("photo", "photos"),
    ("photos", "photos"),
    ("picture", "photos"),
    ("pictures", "photos"),
    ("selfie", "photos"),
    ("selfies", "photos"),
    ("image", "photos"),
    ("images", "photos"),
    ("song", "audio"),
    ("songs", "audio"),
    ("lyrics", "audio"),
    ("audio", "audio"),
    ("music", "audio"),
    ("track", "audio"),
    ("document", "docs"),
    ("documents", "docs"),
    ("doc", "docs"),
    ("docs", "docs"),
    ("pdf", "docs"),
    ("pdfs", "docs"),
];

fn map_season_word(clean: &str) -> Option<&'static str> {
    match clean {
        "summer" | "sommer" | "leto" | "léto" => Some("summer"),
        "winter" | "zima" => Some("winter"),
        "spring" | "frühling" | "jaro" => Some("spring"),
        "autumn" | "fall" | "herbst" | "podzim" => Some("autumn"),
        _ => None,
    }
}

pub fn parse_query_slots(query: &str, known_contacts: &[String]) -> ParsedQuerySlots {
    let mut slots = ParsedQuerySlots::default();
    let lower = query.to_lowercase();
    let word_tokens: Vec<String> = lower
        .split_whitespace()
        .map(|w| w.trim_matches(|c: char| !c.is_alphanumeric()).to_string())
        .filter(|s| !s.is_empty())
        .collect();

    // Detect explicit file_type hints.
    for tok in &word_tokens {
        if let Some((_, ftype)) = FILE_TYPE_WORDS.iter().find(|(w, _)| *w == tok.as_str()) {
            slots.file_type = Some((*ftype).to_string());
            break;
        }
    }
    if slots.file_type.is_none() && lower.contains(".mp4") {
        slots.file_type = Some("videos".into());
    }

    // Detect relative date hints without hijacking lyric phrases like
    // "yesterday all my troubles seemed so far away".
    let mut consumed_date_words: Vec<&'static str> = Vec::new();
    if lower.contains("last week") {
        slots.date_hint = Some("last week".into());
        consumed_date_words.extend(["last", "week"]);
    } else if lower.contains("last month") {
        slots.date_hint = Some("last month".into());
        consumed_date_words.extend(["last", "month"]);
    } else {
        for single in ["today", "yesterday"] {
            let explicit_temporal = lower.contains(&format!("from {single}"))
                || lower.contains(&format!("on {single}"))
                || lower.contains(&format!("modified {single}"))
                || lower.contains(&format!("created {single}"))
                || lower.contains(&format!("saved {single}"))
                || lower.contains(&format!("{single}'s"));
            if explicit_temporal
                || (word_tokens.len() <= 5 && word_tokens.iter().any(|t| t == single))
            {
                slots.date_hint = Some(single.into());
                consumed_date_words.push(single);
                break;
            }
        }
    }

    // Match known local Contacts names and collect consumed first/last name tokens.
    let mut consumed_contact_tokens: Vec<String> = Vec::new();
    for contact in known_contacts {
        let c_lower = contact.to_lowercase();
        let parts: Vec<String> = c_lower
            .split_whitespace()
            .map(|p| p.trim_matches(|c: char| !c.is_alphanumeric()).to_string())
            .filter(|p| p.len() >= 2)
            .collect();
        if let Some(first) = parts.first() {
            if word_tokens.iter().any(|w| w == first) {
                if !slots.people.contains(contact) {
                    slots.people.push(contact.clone());
                }
                consumed_contact_tokens.push(first.clone());
                if let Some(last) = parts.get(1) {
                    if word_tokens.iter().any(|w| w == last) {
                        consumed_contact_tokens.push(last.clone());
                    }
                }
            }
        }
    }

    // Scan tokens for multilingual seasons, city aliases, object classes, and residual text.
    let mut residual = Vec::new();
    for raw_tok in query.split_whitespace() {
        let clean = raw_tok
            .trim_matches(|c: char| !c.is_alphanumeric())
            .to_lowercase();
        if clean.is_empty() {
            continue;
        }

        let mut consumed = false;

        if let Some(s) = map_season_word(&clean) {
            if slots.season.is_none() {
                slots.season = Some(s.into());
            }
            consumed = true;
        }

        if let Some(city) = resolve_city_alias(&clean) {
            if slots.location.is_none() {
                slots.location = Some(city.into());
            }
            consumed = true;
        }

        if KNOWN_OBJECTS.contains(&clean.as_str()) {
            if !slots.objects.contains(&clean) {
                slots.objects.push(clean.clone());
            }
            // Keep object words in residual only? No, keep non-stop/non-slot keywords for FTS fallback,
            // wait: stripping consumed slot words makes pure slot queries cleanly trigger direct SQL scans!
            consumed = true;
        }

        if FILE_TYPE_WORDS.iter().any(|(w, _)| *w == clean.as_str()) {
            consumed = true;
        }
        if consumed_date_words.contains(&clean.as_str()) {
            consumed = true;
        }
        if consumed_contact_tokens.iter().any(|c| c == &clean) {
            consumed = true;
        }
        if STOP_WORDS.contains(&clean.as_str()) {
            consumed = true;
        }

        if !consumed {
            residual.push(raw_tok);
        }
    }

    slots.residual_text = residual.join(" ");
    slots
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_slots_from_multimodal_queries_and_cleans_residual() {
        let contacts = vec!["Alex M.".to_string(), "David K.".to_string()];
        let parsed = parse_query_slots("dog and Alex on a beach in Praha last summer", &contacts);
        assert_eq!(parsed.location.as_deref(), Some("Prague"));
        assert_eq!(parsed.season.as_deref(), Some("summer"));
        assert_eq!(parsed.people, vec!["Alex M."]);
        assert!(parsed.objects.contains(&"dog".to_string()));
        assert!(parsed.objects.contains(&"beach".to_string()));
        assert!(parsed.residual_text.is_empty());
    }

    #[test]
    fn handles_pure_slot_queries() {
        let parsed = parse_query_slots("photos from Praha last summer", &[]);
        assert_eq!(parsed.file_type.as_deref(), Some("photos"));
        assert_eq!(parsed.location.as_deref(), Some("Prague"));
        assert_eq!(parsed.season.as_deref(), Some("summer"));
        assert!(parsed.residual_text.is_empty());
    }

    #[test]
    fn handles_all_four_mockup_queries() {
        let docs = parse_query_slots("chassis bracket design document", &[]);
        assert_eq!(docs.file_type.as_deref(), Some("docs"));
        assert_eq!(docs.objects, vec!["bracket"]);
        assert_eq!(docs.residual_text, "chassis design");

        let lyrics = parse_query_slots("yesterday all my troubles seemed so far away", &[]);
        assert_eq!(lyrics.date_hint, None);
        assert!(lyrics.residual_text.contains("yesterday"));
        assert!(lyrics.residual_text.contains("troubles"));

        let beach = parse_query_slots("dog and friend on a beach", &[]);
        assert_eq!(beach.objects, vec!["dog", "beach"]);
        assert_eq!(beach.residual_text, "friend");

        let birthday = parse_query_slots("birthday video cake", &[]);
        assert_eq!(birthday.file_type.as_deref(), Some("videos"));
        assert!(birthday.objects.contains(&"birthday".to_string()));
        assert!(birthday.objects.contains(&"cake".to_string()));
        assert!(birthday.residual_text.is_empty());
    }
}
