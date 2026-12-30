//! Who plays sound, and who listens to the microphone?
//!
//! A program can call itself what it likes. What counts is the sandbox or the group of processes it runs in.

use crate::monitor::extract_app_id_from_scope;
use std::collections::HashMap;
use std::process::Command;
use ultima_security_core::focus::resolve_scope_from_pid;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stream {
    pub number: u32,
    /// It records.
    pub listens: bool,
    /// It is open, but paused.
    pub stopped: bool,
    pub muted: bool,
    /// The app in Settings it belongs to.
    pub app: Option<String>,
}

pub fn now() -> Vec<Stream> {
    // Without a language, so that the words below are the right ones.
    match Command::new("pactl").arg("list").env("LC_ALL", "C").output() {
        Ok(out) if out.status.success() => read(&String::from_utf8_lossy(&out.stdout), resolve_scope_from_pid),
        _ => Vec::new(),
    }
}

/// Reads the answer of `pactl list`. `scope` finds the group a process runs in.
pub fn read(text: &str, scope: impl Fn(u32) -> Option<String>) -> Vec<Stream> {
    #[derive(Default)]
    struct Part<'a> {
        title: &'a str,
        number: u32,
        lines: HashMap<&'a str, &'a str>,
    }
    let mut parts: Vec<Part> = Vec::new();
    for line in text.lines() {
        if !line.starts_with(char::is_whitespace) {
            if let Some((title, number)) = line.split_once(" #") {
                parts.push(Part { title, number: number.trim().parse().unwrap_or(u32::MAX), lines: HashMap::new() });
            }
        } else if let (Some(part), Some((key, value))) = (parts.last_mut(), line.split_once(" = ").or_else(|| line.split_once(": "))) {
            part.lines.entry(key.trim()).or_insert(value.trim().trim_matches('"'));
        }
    }
    let clients: HashMap<u32, &Part> = parts.iter().filter(|p| p.title == "Client").map(|p| (p.number, p)).collect();
    let app = |stream: &Part| {
        let about: Vec<&Part> = [Some(stream), stream.lines.get("Client").and_then(|c| clients.get(&c.parse().ok()?).copied())].into_iter().flatten().collect();
        let find = |key: &str| about.iter().find_map(|p| p.lines.get(key)).filter(|v| !v.is_empty()).copied();
        find("pipewire.access.portal.app_id")
            .map(String::from)
            .or_else(|| ["pipewire.sec.pid", "application.process.id"].iter().find_map(|k| extract_app_id_from_scope(&scope(find(k)?.parse().ok()?)?)))
            // Android apps cannot reach the sound server; `ultima-androidbox` plays for them, outside of their box.
            // Whoever else says this about itself only keeps that app from being paused.
            .or_else(|| find("application.icon_name").filter(|_| stream.title == "Sink Input")?.strip_prefix("ultima-android-").map(|p| format!("android:{p}")))
    };
    parts
        .iter()
        .filter(|p| matches!(p.title, "Sink Input" | "Source Output"))
        .map(|p| Stream {
            number: p.number,
            listens: p.title == "Source Output",
            stopped: p.lines.get("Corked") == Some(&"yes"),
            muted: p.lines.get("Mute") == Some(&"yes"),
            app: app(p),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_who_plays_and_who_listens() {
        let text = "Sink Input #61\n\tDriver: PipeWire\n\tClient: 60\n\tCorked: no\n\tMute: no\n\tProperties:\n\t\tapplication.name = \"Firefox\"\n\t\tapplication.process.id = \"2\"\n\n\
Sink Input #70\n\tClient: 69\n\tCorked: yes\n\tMute: no\n\tProperties:\n\t\tapplication.process.id = \"900\"\n\n\
Sink Input #72\n\tClient: 71\n\tCorked: no\n\tMute: no\n\tProperties:\n\t\tapplication.icon_name = \"ultima-android-org.lichess.mobileV2\"\n\t\tapplication.process.id = \"902\"\n\n\
Source Output #88\n\tClient: 87\n\tCorked: no\n\tMute: yes\n\tProperties:\n\t\tapplication.id = \"org.mozilla.firefox\"\n\n\
Client #60\n\tDriver: PipeWire\n\tProperties:\n\t\tpipewire.access.portal.app_id = \"org.mozilla.firefox\"\n\n\
Client #87\n\tProperties:\n\t\tapplication.process.id = \"901\"\n";
        let scope = |pid| (pid == 900).then(|| "app-ultima-android-org.videolan.vlc.scope".to_string());
        let s = |number, listens, stopped, muted, app: Option<&str>| Stream { number, listens, stopped, muted, app: app.map(String::from) };
        // The last one only says that it is Firefox.
        assert_eq!(read(text, scope), [s(61, false, false, false, Some("org.mozilla.firefox")), s(70, false, true, false, Some("android:org.videolan.vlc")), s(72, false, false, false, Some("android:org.lichess.mobileV2")), s(88, true, false, true, None)]);
        assert!(read("", scope).is_empty());
    }
}
