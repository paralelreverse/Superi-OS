//! Turning a raw `org.freedesktop.Notifications.Notify` call into something The
//! Hub can rank: hints, actions, plain-text body and the sending app's origin
//! (native, Flatpak, browser or Bottles/Wine).

use crate::ranker::NotificationSource;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::Path;
use zbus::zvariant::{OwnedValue, Value};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HubAction {
    pub key: String,
    pub label: String,
}

/// A notification as it arrived, before ranking.
#[derive(Debug, Clone, Default)]
pub struct IncomingNotification {
    pub app_name: String,
    pub app_icon: String,
    pub summary: String,
    pub body: String,
    pub actions: Vec<HubAction>,
    pub has_default_action: bool,
    pub inline_reply: bool,
    pub reply_placeholder: Option<String>,
    pub urgency: u8,
    pub category: Option<String>,
    pub desktop_entry: Option<String>,
    pub image_path: Option<String>,
    pub sender_pid: Option<u32>,
    pub resident: bool,
    pub transient: bool,
}

impl IncomingNotification {
    pub fn from_dbus(
        app_name: &str,
        app_icon: &str,
        summary: &str,
        body: &str,
        actions: Vec<String>,
        hints: &HashMap<String, OwnedValue>,
    ) -> Self {
        let (actions, has_default_action, inline_reply) = parse_actions(actions);
        let desktop_entry = hint_str(hints, "desktop-entry").filter(|s| !s.is_empty());
        let app_name = if app_name.trim().is_empty() {
            desktop_entry
                .as_deref()
                .and_then(|d| d.rsplit('.').next())
                .unwrap_or("Unknown app")
                .to_string()
        } else {
            app_name.trim().to_string()
        };
        Self {
            app_name,
            app_icon: app_icon.to_string(),
            summary: strip_markup(summary),
            body: strip_markup(body),
            actions,
            has_default_action,
            inline_reply,
            reply_placeholder: hint_str(hints, "x-kde-reply-placeholder-text"),
            urgency: hint_uint(hints, "urgency").map(|u| u.min(2) as u8).unwrap_or(1),
            category: hint_str(hints, "category").filter(|s| !s.is_empty()),
            desktop_entry,
            image_path: hint_str(hints, "image-path").or_else(|| hint_str(hints, "image_path")),
            sender_pid: hint_uint(hints, "sender-pid").and_then(|p| u32::try_from(p).ok()),
            resident: hint_bool(hints, "resident"),
            transient: hint_bool(hints, "transient"),
        }
    }

    /// The icon the UI should show: explicit icon, then image, then the app's id.
    pub fn display_icon(&self) -> String {
        if !self.app_icon.is_empty() {
            return self.app_icon.clone();
        }
        if let Some(p) = &self.image_path {
            return p.clone();
        }
        self.desktop_entry.clone().unwrap_or_default()
    }

    #[cfg(test)]
    pub fn test(app_name: &str, summary: &str, body: &str) -> Self {
        Self {
            app_name: app_name.into(),
            summary: summary.into(),
            body: body.into(),
            urgency: 1,
            ..Default::default()
        }
    }
}

fn hint_str(hints: &HashMap<String, OwnedValue>, key: &str) -> Option<String> {
    match hints.get(key).map(|v| &**v) {
        Some(Value::Str(s)) => Some(s.as_str().to_string()),
        _ => None,
    }
}

fn hint_uint(hints: &HashMap<String, OwnedValue>, key: &str) -> Option<u64> {
    match hints.get(key).map(|v| &**v)? {
        Value::U8(v) => Some(u64::from(*v)),
        Value::U16(v) => Some(u64::from(*v)),
        Value::U32(v) => Some(u64::from(*v)),
        Value::U64(v) => Some(*v),
        Value::I16(v) => u64::try_from(*v).ok(),
        Value::I32(v) => u64::try_from(*v).ok(),
        Value::I64(v) => u64::try_from(*v).ok(),
        _ => None,
    }
}

fn hint_bool(hints: &HashMap<String, OwnedValue>, key: &str) -> bool {
    matches!(hints.get(key).map(|v| &**v), Some(Value::Bool(true)))
}

/// Split the flat `[key, label, key, label, …]` list. Returns the visible
/// actions, whether a `default` action exists and whether `inline-reply` does.
pub fn parse_actions(flat: Vec<String>) -> (Vec<HubAction>, bool, bool) {
    let mut actions = Vec::new();
    let mut has_default = false;
    let mut inline_reply = false;
    for pair in flat.chunks(2) {
        let key = pair[0].clone();
        let label = pair.get(1).cloned().unwrap_or_default();
        match key.as_str() {
            "default" => has_default = true,
            "inline-reply" => inline_reply = true,
            _ if label.trim().is_empty() => {}
            _ => actions.push(HubAction { key, label: strip_markup(&label) }),
        }
    }
    (actions, has_default, inline_reply)
}

/// Body markup (`<b>`, `<i>`, `<a href>`, `<img alt>`) to plain text. The Hub
/// advertises `body-markup`, so apps may send it, but it renders plain text.
pub fn strip_markup(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '<' => {
                let mut tag = String::new();
                for t in chars.by_ref() {
                    if t == '>' {
                        break;
                    }
                    tag.push(t);
                }
                let lower = tag.to_lowercase();
                if lower == "br" || lower == "br/" || lower == "br /" {
                    out.push('\n');
                } else if lower.starts_with("img") {
                    if let Some(alt) = attr_value(&tag, "alt") {
                        out.push_str(&alt);
                    }
                }
            }
            '&' => {
                let mut entity = String::new();
                while let Some(&n) = chars.peek() {
                    if n == ';' || entity.len() > 8 {
                        break;
                    }
                    entity.push(n);
                    chars.next();
                }
                if chars.peek() == Some(&';') {
                    chars.next();
                    match decode_entity(&entity) {
                        Some(ch) => out.push(ch),
                        None => {
                            out.push('&');
                            out.push_str(&entity);
                            out.push(';');
                        }
                    }
                } else {
                    out.push('&');
                    out.push_str(&entity);
                }
            }
            _ => out.push(c),
        }
    }
    out.trim().to_string()
}

fn attr_value(tag: &str, name: &str) -> Option<String> {
    let lower = tag.to_lowercase();
    let start = lower.find(&format!("{name}="))? + name.len() + 1;
    let rest = &tag[start..];
    let quote = rest.chars().next()?;
    if quote == '"' || quote == '\'' {
        rest[1..].split(quote).next().map(str::to_string)
    } else {
        rest.split_whitespace().next().map(str::to_string)
    }
}

fn decode_entity(entity: &str) -> Option<char> {
    match entity {
        "amp" => Some('&'),
        "lt" => Some('<'),
        "gt" => Some('>'),
        "quot" => Some('"'),
        "apos" => Some('\''),
        "nbsp" => Some(' '),
        _ => {
            let num = entity.strip_prefix('#')?;
            let code = if let Some(hex) = num.strip_prefix('x').or_else(|| num.strip_prefix('X')) {
                u32::from_str_radix(hex, 16).ok()?
            } else {
                num.parse().ok()?
            };
            char::from_u32(code)
        }
    }
}

const BROWSER_IDS: &[&str] = &[
    "firefox", "librewolf", "floorp", "zen-browser", "zen_browser", "waterfox", "chromium", "chrome",
    "brave", "vivaldi", "opera", "msedge", "microsoft-edge", "epiphany", "falkon", "midori",
    "ungoogled", "thorium", "mullvad-browser", "mullvadbrowser", "torbrowser", "tor browser",
];

const BOTTLES_IDS: &[&str] = &["com.usebottles.bottles", "bottles", "wine"];

/// Where a notification came from. `cgroup` is `/proc/<pid>/cgroup` of the
/// sender, `comm` its process name, `flatpak_installed` whether the
/// `desktop-entry` names an installed Flatpak app.
pub fn classify_source(
    app_name: &str,
    desktop_entry: Option<&str>,
    cgroup: Option<&str>,
    comm: Option<&str>,
    flatpak_installed: bool,
) -> NotificationSource {
    let app = app_name.to_lowercase();
    let entry = desktop_entry.unwrap_or("").to_lowercase();
    let cg = cgroup.unwrap_or("").to_lowercase();
    let comm = comm.unwrap_or("").to_lowercase();
    let flatpak_app = cg
        .split("app-flatpak-")
        .nth(1)
        .map(|rest| rest.split(['-', '.']).take(3).collect::<Vec<_>>().join("."))
        .unwrap_or_default();

    let any = |needles: &[&str]| {
        needles.iter().any(|n| {
            app.contains(n) || entry.contains(n) || comm.contains(n) || cg.contains(&format!("app-flatpak-{n}"))
        })
    };

    if any(BOTTLES_IDS) || comm.ends_with(".exe") || flatpak_app.contains("usebottles") {
        NotificationSource::BottlesWine
    } else if any(BROWSER_IDS) || flatpak_app.contains("firefox") || flatpak_app.contains("chrom") {
        NotificationSource::Browser
    } else if cg.contains("app-flatpak-") || flatpak_installed {
        NotificationSource::Flatpak
    } else {
        NotificationSource::Native
    }
}

/// Read the sender's cgroup and process name; `None`s when it is gone.
pub fn read_process_info(pid: u32) -> (Option<String>, Option<String>) {
    let base = Path::new("/proc").join(pid.to_string());
    let cgroup = std::fs::read_to_string(base.join("cgroup")).ok();
    let comm = std::fs::read_to_string(base.join("comm")).ok().map(|s| s.trim().to_string());
    (cgroup, comm)
}

/// Whether `desktop_entry` is an installed Flatpak app (system or user).
pub fn flatpak_app_installed(desktop_entry: &str) -> bool {
    if desktop_entry.is_empty() || desktop_entry.contains('/') {
        return false;
    }
    let file = format!("{desktop_entry}.desktop");
    let mut roots = vec![
        std::path::PathBuf::from("/var/lib/flatpak/exports/share/applications"),
        std::path::PathBuf::from("/usr/lib/protos/flatpak/exports/share/applications"),
    ];
    if let Some(data) = dirs::data_dir() {
        roots.push(data.join("flatpak/exports/share/applications"));
    }
    roots.iter().any(|r| r.join(&file).exists())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_markup_and_entities() {
        assert_eq!(strip_markup("<b>Alex</b> &amp; <i>Sam</i>"), "Alex & Sam");
        assert_eq!(strip_markup("a<br/>b"), "a\nb");
        assert_eq!(strip_markup("<a href=\"https://x\">link</a> &#8212; ok"), "link — ok");
        assert_eq!(strip_markup("<img src=\"x.png\" alt=\"[photo]\"/>"), "[photo]");
        assert_eq!(strip_markup("Tom & Jerry"), "Tom & Jerry");
        assert_eq!(strip_markup("&unknown; stays"), "&unknown; stays");
    }

    #[test]
    fn splits_actions() {
        let (actions, default, reply) = parse_actions(vec![
            "default".into(),
            "".into(),
            "inline-reply".into(),
            "Reply".into(),
            "mark-read".into(),
            "Mark as read".into(),
        ]);
        assert!(default);
        assert!(reply);
        assert_eq!(actions, vec![HubAction { key: "mark-read".into(), label: "Mark as read".into() }]);
    }

    #[test]
    fn classifies_sources() {
        let flatpak_cg = "0::/user.slice/user-1000.slice/user@1000.service/app.slice/app-flatpak-org.signal.Signal-12345.scope";
        assert_eq!(classify_source("Signal", None, Some(flatpak_cg), Some("signal-desktop"), false), NotificationSource::Flatpak);
        let ff_cg = "0::/user.slice/app-flatpak-org.mozilla.firefox-999.scope";
        assert_eq!(classify_source("GitHub", None, Some(ff_cg), None, false), NotificationSource::Browser);
        assert_eq!(classify_source("Firefox", Some("firefox"), None, None, false), NotificationSource::Browser);
        let bottles_cg = "0::/app.slice/app-flatpak-com.usebottles.bottles-42.scope";
        assert_eq!(classify_source("Notepad++", None, Some(bottles_cg), Some("notepad++.exe"), false), NotificationSource::BottlesWine);
        assert_eq!(classify_source("Thunderbird", Some("org.mozilla.Thunderbird"), None, None, true), NotificationSource::Flatpak);
        assert_eq!(classify_source("cosmic-settings", None, Some("0::/user.slice/app.slice/x.scope"), None, false), NotificationSource::Native);
    }
}
