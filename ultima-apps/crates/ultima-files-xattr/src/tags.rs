//! `user.ultima.tags`: a comma-separated list of tag names.

use crate::{get_xattr, set_xattr, XATTR_TAGS};
use std::path::Path;

/// Longest tag name accepted, in characters.
pub const MAX_TAG_LEN: usize = 64;

/// Split a stored value into tag names: trimmed, empty entries dropped, duplicates
/// (case-insensitive) removed, first spelling kept.
pub fn parse_tags(value: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for tag in value.split(',') {
        if let Some(tag) = normalize_tag(tag) {
            if !out.iter().any(|t| t.eq_ignore_ascii_case(&tag)) {
                out.push(tag);
            }
        }
    }
    out
}

/// Clean one tag name for storage: trimmed, no commas or control characters,
/// at most [`MAX_TAG_LEN`] characters. `None` when nothing is left.
pub fn normalize_tag(tag: &str) -> Option<String> {
    let cleaned: String = tag
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .filter(|c| *c != ',')
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let cleaned: String = cleaned.chars().take(MAX_TAG_LEN).collect();
    let cleaned = cleaned.trim_end().to_string();
    (!cleaned.is_empty()).then_some(cleaned)
}

pub fn format_tags(tags: &[String]) -> String {
    parse_tags(&tags.join(",")).join(", ")
}

/// Tags on `path`; empty when the attribute is missing.
pub fn read_tags(path: &Path) -> std::io::Result<Vec<String>> {
    Ok(get_xattr(path, XATTR_TAGS)?
        .map(|v| parse_tags(&v))
        .unwrap_or_default())
}

/// Replace the tags on `path`. An empty list removes the attribute.
pub fn write_tags(path: &Path, tags: &[String]) -> std::io::Result<()> {
    let value = format_tags(tags);
    set_xattr(path, XATTR_TAGS, (!value.is_empty()).then_some(value.as_str()))
}

/// True when `path` carries `tag` (case-insensitive).
pub fn has_tag(path: &Path, tag: &str) -> bool {
    read_tags(path)
        .map(|tags| tags.iter().any(|t| t.eq_ignore_ascii_case(tag)))
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_trims_dedupes_and_drops_empty() {
        assert_eq!(
            parse_tags(" cad, Draft,, draft ,  engineering  "),
            vec!["cad", "Draft", "engineering"]
        );
        assert!(parse_tags("").is_empty());
        assert!(parse_tags(" , ,").is_empty());
    }

    #[test]
    fn normalize_strips_commas_controls_and_collapses_spaces() {
        assert_eq!(normalize_tag("  a,b\tc  d "), Some("ab c d".into()));
        assert_eq!(normalize_tag(" \n "), None);
        assert_eq!(normalize_tag(&"x".repeat(100)).unwrap().len(), MAX_TAG_LEN);
    }

    #[test]
    fn format_round_trips() {
        let tags = vec!["cad".to_string(), "draft".to_string(), "CAD".to_string()];
        assert_eq!(format_tags(&tags), "cad, draft");
        assert_eq!(parse_tags(&format_tags(&tags)), vec!["cad", "draft"]);
    }
}
