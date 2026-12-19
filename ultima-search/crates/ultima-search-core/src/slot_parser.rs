//! Deterministic slot parser converting natural queries into SQL `WHERE` filters
//! (`date_range`, `season`, `location`, `people`, `objects`, `file_type`) + residual FTS text.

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
];

pub fn parse_query_slots(query: &str, known_contacts: &[String]) -> ParsedQuerySlots {
    let mut slots = ParsedQuerySlots::default();
    let lower = query.to_lowercase();

    // Detect explicit file_type hints.
    if lower.contains("video") || lower.contains("clip") || lower.contains(".mp4") {
        slots.file_type = Some("videos".into());
    } else if lower.contains("photo") || lower.contains("picture") || lower.contains("selfie") {
        slots.file_type = Some("photos".into());
    } else if lower.contains("song") || lower.contains("lyrics") || lower.contains("audio") {
        slots.file_type = Some("audio".into());
    } else if lower.contains("document") || lower.contains("pdf") || lower.contains("spec") {
        slots.file_type = Some("docs".into());
    }

    // Detect relative date hints.
    for hint in ["yesterday", "today", "last week", "last month"] {
        if lower.contains(hint) {
            slots.date_hint = Some(hint.into());
            break;
        }
    }

    // Match known local Contacts names.
    for contact in known_contacts {
        let c_lower = contact.to_lowercase();
        let first = c_lower.split_whitespace().next().unwrap_or("");
        if !first.is_empty() && lower.split_whitespace().any(|w| w.trim_matches(|c: char| !c.is_alphanumeric()) == first) {
            slots.people.push(contact.clone());
        }
    }

    // Scan tokens for multilingual seasons, city aliases, and object classes.
    let mut residual = Vec::new();
    for raw_tok in query.split_whitespace() {
        let clean = raw_tok
            .trim_matches(|c: char| !c.is_alphanumeric())
            .to_lowercase();

        if slots.season.is_none() {
            let mapped = match clean.as_str() {
                "summer" | "sommer" | "leto" | "léto" => Some("summer"),
                "winter" | "zima" => Some("winter"),
                "spring" | "frühling" | "jaro" => Some("spring"),
                "autumn" | "fall" | "herbst" | "podzim" => Some("autumn"),
                _ => None,
            };
            if let Some(s) = mapped {
                slots.season = Some(s.into());
            }
        }

        if slots.location.is_none() {
            if let Some(city) = resolve_city_alias(&clean) {
                slots.location = Some(city.into());
            }
        }

        if KNOWN_OBJECTS.contains(&clean.as_str()) && !slots.objects.contains(&clean) {
            slots.objects.push(clean.clone());
        }

        residual.push(raw_tok);
    }

    slots.residual_text = residual.join(" ");
    slots
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_slots_from_multimodal_queries() {
        let contacts = vec!["Alex M.".to_string(), "David K.".to_string()];
        let parsed = parse_query_slots("dog and Alex on a beach in Praha last summer", &contacts);
        assert_eq!(parsed.location.as_deref(), Some("Prague"));
        assert_eq!(parsed.season.as_deref(), Some("summer"));
        assert_eq!(parsed.people, vec!["Alex M."]);
        assert!(parsed.objects.contains(&"dog".to_string()));
        assert!(parsed.objects.contains(&"beach".to_string()));
    }
}
