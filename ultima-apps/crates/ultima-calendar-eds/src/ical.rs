//! Small RFC 5545 helpers: line (un)folding, property parsing, text escaping and
//! splitting a calendar into its components.
//!
//! EDS hands out and accepts iCalendar components as strings. These helpers are just
//! enough to route them (by UID, RECURRENCE-ID and TZID) without a full parser; apps
//! that need a full model (Ultima Calendar uses `icalendar`) parse the strings themselves.

use std::collections::BTreeSet;

/// One content line split into name, parameters and value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Property {
    /// Upper-cased property name, e.g. `DTSTART`.
    pub name: String,
    /// Parameters as (upper-cased name, value with quotes removed).
    pub params: Vec<(String, String)>,
    /// Raw value (still escaped for TEXT values).
    pub value: String,
}

impl Property {
    pub fn param(&self, name: &str) -> Option<&str> {
        self.params
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }
}

/// A top-level component (`VEVENT`, `VTODO`, `VTIMEZONE`, ...) with its text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Component {
    /// Upper-cased component name, e.g. `VEVENT`.
    pub kind: String,
    /// `BEGIN:...` to `END:...`, folded, CRLF line endings.
    pub text: String,
}

impl Component {
    /// First property `name` at this component's own level (not in nested `VALARM`s).
    pub fn property(&self, name: &str) -> Option<Property> {
        own_properties(&self.text).find(|property| property.name.eq_ignore_ascii_case(name))
    }

    pub fn uid(&self) -> Option<String> {
        self.property("UID").map(|property| property.value)
    }

    pub fn recurrence_id(&self) -> Option<String> {
        self.property("RECURRENCE-ID").map(|property| property.value)
    }

    /// Every `TZID` parameter used anywhere in the component.
    pub fn tzids(&self) -> BTreeSet<String> {
        tzids(&self.text)
    }
}

/// Undo RFC 5545 line folding. Accepts CRLF or LF line endings.
pub fn unfold(text: &str) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    for raw in text.split('\n') {
        let raw = raw.strip_suffix('\r').unwrap_or(raw);
        if let Some(rest) = raw.strip_prefix(' ').or_else(|| raw.strip_prefix('\t')) {
            if let Some(last) = lines.last_mut() {
                last.push_str(rest);
                continue;
            }
        }
        if !raw.is_empty() {
            lines.push(raw.to_string());
        }
    }
    lines
}

/// Fold one content line at 75 octets without splitting UTF-8 characters.
pub fn fold_line(line: &str) -> String {
    let mut out = String::with_capacity(line.len() + line.len() / 74 * 3);
    let mut width = 0;
    for ch in line.chars() {
        let len = ch.len_utf8();
        if width + len > 75 {
            out.push_str("\r\n ");
            width = 1;
        }
        out.push(ch);
        width += len;
    }
    out
}

/// Parse an unfolded content line.
pub fn parse_property(line: &str) -> Option<Property> {
    // The value starts at the first ':' that is not inside a quoted parameter value.
    let mut in_quotes = false;
    let mut split = None;
    for (index, ch) in line.char_indices() {
        match ch {
            '"' => in_quotes = !in_quotes,
            ':' if !in_quotes => {
                split = Some(index);
                break;
            }
            _ => {}
        }
    }
    let split = split?;
    let (head, value) = (&line[..split], &line[split + 1..]);
    let mut parts = split_unquoted(head, ';').into_iter();
    let name = parts.next()?.trim().to_ascii_uppercase();
    if name.is_empty() {
        return None;
    }
    let params = parts
        .filter_map(|part| {
            let (key, value) = part.split_once('=')?;
            Some((
                key.trim().to_ascii_uppercase(),
                value.trim().trim_matches('"').to_string(),
            ))
        })
        .collect();
    Some(Property {
        name,
        params,
        value: value.to_string(),
    })
}

fn split_unquoted(text: &str, separator: char) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut in_quotes = false;
    let mut start = 0;
    for (index, ch) in text.char_indices() {
        if ch == '"' {
            in_quotes = !in_quotes;
        } else if ch == separator && !in_quotes {
            parts.push(&text[start..index]);
            start = index + ch.len_utf8();
        }
    }
    parts.push(&text[start..]);
    parts
}

/// Escape a TEXT value (RFC 5545 §3.3.11).
pub fn escape_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            ';' => out.push_str("\\;"),
            ',' => out.push_str("\\,"),
            '\n' => out.push_str("\\n"),
            '\r' => {}
            other => out.push(other),
        }
    }
    out
}

/// Reverse [`escape_text`].
pub fn unescape_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(ch) = chars.next() {
        if ch != '\\' {
            out.push(ch);
            continue;
        }
        match chars.next() {
            Some('n') | Some('N') => out.push('\n'),
            Some(other) => out.push(other),
            None => out.push('\\'),
        }
    }
    out
}

/// Properties at the top level of one component's text (nested components skipped).
fn own_properties(text: &str) -> impl Iterator<Item = Property> {
    let mut depth = 0usize;
    unfold(text).into_iter().filter_map(move |line| {
        let upper = line.to_ascii_uppercase();
        if upper.starts_with("BEGIN:") {
            depth += 1;
            return None;
        }
        if upper.starts_with("END:") {
            depth = depth.saturating_sub(1);
            return None;
        }
        (depth == 1).then(|| parse_property(&line)).flatten()
    })
}

/// Every `TZID` parameter in `text`.
pub fn tzids(text: &str) -> BTreeSet<String> {
    unfold(text)
        .iter()
        .filter_map(|line| parse_property(line))
        .filter(|property| property.name != "TZID")
        .filter_map(|property| property.param("TZID").map(str::to_string))
        .collect()
}

/// Split `text` into its components. `text` may be a whole `VCALENDAR` (its children
/// are returned) or one or more bare components such as EDS returns.
pub fn components(text: &str) -> Vec<Component> {
    let mut out = Vec::new();
    let mut depth = 0usize;
    let mut current: Option<(String, Vec<String>)> = None;
    for line in unfold(text) {
        let upper = line.to_ascii_uppercase();
        if let Some(kind) = upper.strip_prefix("BEGIN:") {
            let kind = kind.trim().to_string();
            if depth == 0 && kind == "VCALENDAR" {
                // Children of the calendar become top level.
                continue;
            }
            depth += 1;
            if depth == 1 {
                current = Some((kind, Vec::new()));
            }
        } else if let Some(kind) = upper.strip_prefix("END:") {
            if depth == 0 && kind.trim() == "VCALENDAR" {
                continue;
            }
            if depth == 1 {
                if let Some((kind, mut lines)) = current.take() {
                    lines.push(line);
                    let text = lines
                        .iter()
                        .map(|line| fold_line(line) + "\r\n")
                        .collect::<String>();
                    out.push(Component { kind, text });
                }
                depth = 0;
                continue;
            }
            depth = depth.saturating_sub(1);
        }
        if let Some((_, lines)) = current.as_mut() {
            lines.push(line);
        }
    }
    out
}

/// Wrap component texts into one `VCALENDAR` document.
pub fn wrap_calendar<'a>(components: impl IntoIterator<Item = &'a str>) -> String {
    let mut out = String::from("BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//Ultima OS//Calendar EDS//EN\r\n");
    for component in components {
        out.push_str(component.trim_end_matches(['\r', '\n']));
        out.push_str("\r\n");
    }
    out.push_str("END:VCALENDAR\r\n");
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unfolds_and_parses_params() {
        let lines = unfold("DTSTART;TZID=\"Europe/Prague\":20261217T\r\n 123000\r\nSUMMARY:a\n");
        assert_eq!(lines.len(), 2);
        let property = parse_property(&lines[0]).unwrap();
        assert_eq!(property.name, "DTSTART");
        assert_eq!(property.param("tzid"), Some("Europe/Prague"));
        assert_eq!(property.value, "20261217T123000");
    }

    #[test]
    fn quoted_colons_stay_in_params() {
        let property = parse_property("ATTENDEE;CN=\"A: B\":mailto:a@b.c").unwrap();
        assert_eq!(property.param("CN"), Some("A: B"));
        assert_eq!(property.value, "mailto:a@b.c");
    }

    #[test]
    fn text_escaping_round_trips() {
        let text = "Lunch; with Ana, Ben\nand \\ more";
        assert_eq!(unescape_text(&escape_text(text)), text);
    }

    #[test]
    fn folding_keeps_utf8_intact() {
        let line = format!("SUMMARY:{}", "é".repeat(80));
        let folded = fold_line(&line);
        assert!(folded.split("\r\n").all(|part| part.len() <= 75));
        assert_eq!(unfold(&folded)[0], line);
    }

    #[test]
    fn splits_components_and_skips_nested_ones() {
        let ics = "BEGIN:VCALENDAR\r\nBEGIN:VTIMEZONE\r\nTZID:X\r\nEND:VTIMEZONE\r\n\
                   BEGIN:VEVENT\r\nUID:1\r\nDTSTART;TZID=X:20260101T100000\r\n\
                   BEGIN:VALARM\r\nUID:alarm\r\nEND:VALARM\r\nEND:VEVENT\r\n\
                   BEGIN:VEVENT\r\nUID:1\r\nRECURRENCE-ID;TZID=X:20260108T100000\r\nEND:VEVENT\r\n\
                   END:VCALENDAR\r\n";
        let parts = components(ics);
        assert_eq!(
            parts.iter().map(|c| c.kind.as_str()).collect::<Vec<_>>(),
            ["VTIMEZONE", "VEVENT", "VEVENT"]
        );
        assert_eq!(parts[1].uid().as_deref(), Some("1"));
        assert!(parts[1].text.contains("BEGIN:VALARM"));
        assert_eq!(parts[1].recurrence_id(), None);
        assert_eq!(parts[2].recurrence_id().as_deref(), Some("20260108T100000"));
        assert_eq!(parts[1].tzids().into_iter().collect::<Vec<_>>(), ["X"]);
        assert_eq!(components(&wrap_calendar(parts.iter().map(|c| c.text.as_str()))), parts);
    }
}
