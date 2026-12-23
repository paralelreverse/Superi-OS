//! GLib key files, the format of an EDS source's `Data` property:
//!
//! ```text
//! [Data Source]
//! DisplayName=Personal
//! Enabled=true
//! Parent=local-stub
//!
//! [Calendar]
//! BackendName=local
//! Color=#D4A853
//! Selected=true
//! ```
//!
//! Group and key order, comments and unknown keys are kept, so writing a source
//! back does not drop settings other apps (Evolution, GNOME Online Accounts) stored.

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct KeyFile {
    /// `None` group name holds lines before the first group (comments).
    groups: Vec<(Option<String>, Vec<Line>)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Line {
    Entry(String, String),
    Other(String),
}

impl KeyFile {
    pub fn parse(text: &str) -> Self {
        let mut groups: Vec<(Option<String>, Vec<Line>)> = vec![(None, Vec::new())];
        for raw in text.lines() {
            let line = raw.trim_end_matches('\r');
            let trimmed = line.trim();
            if trimmed.starts_with('[') && trimmed.ends_with(']') {
                groups.push((Some(trimmed[1..trimmed.len() - 1].to_string()), Vec::new()));
                continue;
            }
            let entry = (!trimmed.starts_with('#'))
                .then(|| trimmed.split_once('='))
                .flatten()
                .map(|(key, value)| Line::Entry(key.trim().to_string(), unescape(value.trim_start())));
            let group = &mut groups.last_mut().expect("at least one group").1;
            group.push(entry.unwrap_or_else(|| Line::Other(line.to_string())));
        }
        Self { groups }
    }

    pub fn has_group(&self, group: &str) -> bool {
        self.groups.iter().any(|(name, _)| name.as_deref() == Some(group))
    }

    pub fn get(&self, group: &str, key: &str) -> Option<&str> {
        self.groups
            .iter()
            .filter(|(name, _)| name.as_deref() == Some(group))
            .flat_map(|(_, lines)| lines.iter())
            .find_map(|line| match line {
                Line::Entry(name, value) if name == key => Some(value.as_str()),
                _ => None,
            })
    }

    /// A boolean value, `default` when missing or not a boolean.
    pub fn get_bool(&self, group: &str, key: &str, default: bool) -> bool {
        match self.get(group, key).map(str::trim) {
            Some("true") | Some("1") => true,
            Some("false") | Some("0") => false,
            _ => default,
        }
    }

    pub fn set(&mut self, group: &str, key: &str, value: &str) {
        let index = match self.groups.iter().position(|(name, _)| name.as_deref() == Some(group)) {
            Some(index) => index,
            None => {
                self.groups.push((Some(group.to_string()), Vec::new()));
                self.groups.len() - 1
            }
        };
        let lines = &mut self.groups[index].1;
        for line in lines.iter_mut() {
            if let Line::Entry(name, existing) = line {
                if name == key {
                    *existing = value.to_string();
                    return;
                }
            }
        }
        // Keep a trailing blank line after the new entry.
        let at = lines
            .iter()
            .rposition(|line| !matches!(line, Line::Other(text) if text.trim().is_empty()))
            .map_or(0, |index| index + 1);
        lines.insert(at, Line::Entry(key.to_string(), value.to_string()));
    }

    pub fn set_bool(&mut self, group: &str, key: &str, value: bool) {
        self.set(group, key, if value { "true" } else { "false" });
    }
}

impl std::fmt::Display for KeyFile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        for (name, lines) in &self.groups {
            if let Some(name) = name {
                writeln!(f, "[{name}]")?;
            }
            for line in lines {
                match line {
                    Line::Entry(key, value) => writeln!(f, "{key}={}", escape(value))?,
                    Line::Other(text) => writeln!(f, "{text}")?,
                }
            }
        }
        Ok(())
    }
}

fn unescape(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut chars = value.chars();
    while let Some(ch) = chars.next() {
        if ch != '\\' {
            out.push(ch);
            continue;
        }
        match chars.next() {
            Some('s') => out.push(' '),
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('r') => out.push('\r'),
            Some(other) => out.push(other),
            None => {}
        }
    }
    out
}

fn escape(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for (index, ch) in value.chars().enumerate() {
        match ch {
            ' ' if index == 0 => out.push_str("\\s"),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            '\r' => out.push_str("\\r"),
            other => out.push(other),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const SOURCE: &str = "[Data Source]\nDisplayName=Personal\nEnabled=true\nParent=local-stub\n\n\
                          [Calendar]\nBackendName=local\nColor=#62a0ea\nSelected=true\n\n\
                          [Alarms]\nIncludeMe=true\n";

    #[test]
    fn reads_values() {
        let file = KeyFile::parse(SOURCE);
        assert!(file.has_group("Calendar"));
        assert_eq!(file.get("Data Source", "DisplayName"), Some("Personal"));
        assert_eq!(file.get("Calendar", "Color"), Some("#62a0ea"));
        assert!(file.get_bool("Calendar", "Selected", false));
        assert!(!file.get_bool("Calendar", "Missing", false));
    }

    #[test]
    fn writes_back_without_losing_unknown_groups() {
        let mut file = KeyFile::parse(SOURCE);
        file.set("Calendar", "Color", "#D4A853");
        file.set("Data Source", "DisplayName", "Work\nstuff");
        file.set_bool("Data Source", "Enabled", false);
        file.set("ProtOS", "Description", "notes");
        let text = file.to_string();
        let again = KeyFile::parse(&text);
        assert_eq!(again.get("Calendar", "Color"), Some("#D4A853"));
        assert_eq!(again.get("Data Source", "DisplayName"), Some("Work\nstuff"));
        assert!(!again.get_bool("Data Source", "Enabled", true));
        assert_eq!(again.get("Alarms", "IncludeMe"), Some("true"));
        assert_eq!(again.get("ProtOS", "Description"), Some("notes"));
    }
}
