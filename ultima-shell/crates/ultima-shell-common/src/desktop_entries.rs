//! Real FreeDesktop `.desktop` entry scanner and safe launcher for the Start Menu.

use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DesktopAppEntry {
    pub id: String,
    pub name: String,
    pub exec_cmd: String,
    pub icon_name: String,
    pub categories: Vec<String>,
}

/// Strip FreeDesktop Exec field codes (`%u`, `%U`, `%f`, `%F`, `%i`, `%c`, `%k`).
pub fn sanitize_desktop_exec(raw_exec: &str) -> String {
    raw_exec
        .split_whitespace()
        .filter(|tok| {
            !matches!(
                *tok,
                "%u" | "%U" | "%f" | "%F" | "%i" | "%c" | "%k" | "%d" | "%D" | "%n" | "%N"
            )
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Parse a single `.desktop` file into a `DesktopAppEntry`. Skips `NoDisplay=true` and COSMIC applets.
pub fn parse_desktop_file(id: &str, content: &str) -> Option<DesktopAppEntry> {
    let mut in_entry = false;
    let mut name: Option<String> = None;
    let mut exec_raw: Option<String> = None;
    let mut icon_name = String::from("application-x-executable");
    let mut categories = Vec::new();
    let mut no_display = false;
    let mut is_applet = false;
    let mut entry_type = String::new();

    for raw in content.lines() {
        let line = raw.trim();
        if line.starts_with('[') && line.ends_with(']') {
            in_entry = line == "[Desktop Entry]";
            continue;
        }
        if !in_entry || line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some((k, v)) = line.split_once('=') {
            match k.trim() {
                "Type" => entry_type = v.trim().to_string(),
                "Name" if name.is_none() => name = Some(v.trim().to_string()),
                "Exec" => exec_raw = Some(v.trim().to_string()),
                "Icon" => icon_name = v.trim().to_string(),
                "NoDisplay" => no_display = v.trim().eq_ignore_ascii_case("true"),
                "X-CosmicApplet" => is_applet = v.trim().eq_ignore_ascii_case("true"),
                "Categories" => {
                    categories = v
                        .split(';')
                        .map(|s| s.trim().to_lowercase())
                        .filter(|s| !s.is_empty())
                        .collect();
                }
                _ => {}
            }
        }
    }

    if entry_type != "Application" || no_display || is_applet {
        return None;
    }

    let exec_cmd = sanitize_desktop_exec(&exec_raw?);
    if exec_cmd.is_empty() {
        return None;
    }

    Some(DesktopAppEntry {
        id: id.to_string(),
        name: name?,
        exec_cmd,
        icon_name,
        categories,
    })
}

/// Map a `.desktop` entry's FreeDesktop categories to Ultima Start Menu tab IDs.
pub fn matches_ultima_tab(entry: &DesktopAppEntry, tab_id: &str) -> bool {
    match tab_id {
        "home" => true,
        "docs" => entry.categories.iter().any(|c| c == "office" || c == "texteditor" || c == "viewer"),
        "chat" => entry.categories.iter().any(|c| c == "instantmessaging" || c == "chat" || c == "email" || c == "network"),
        "games" => entry.categories.iter().any(|c| c == "game"),
        "ai" => entry.id.contains("Assistant") || entry.name.to_lowercase().contains("ultima") || entry.name.to_lowercase().contains("ai"),
        "work" => entry.categories.iter().any(|c| c == "development" || c == "graphics" || c == "engineering" || c == "science" || c == "office"),
        _ => true,
    }
}

/// Scan standard XDG & Flatpak desktop entry directories.
pub fn scan_desktop_entries() -> Vec<DesktopAppEntry> {
    let mut dirs = vec![
        PathBuf::from("/usr/share/applications"),
        PathBuf::from("/var/lib/flatpak/exports/share/applications"),
    ];
    if let Some(local) = dirs::data_local_dir() {
        dirs.push(local.join("applications"));
        dirs.push(local.join("flatpak/exports/share/applications"));
    }

    let mut apps = Vec::new();
    for dir in dirs {
        scan_dir_into(&dir, &mut apps);
    }
    apps.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    apps.dedup_by(|a, b| a.id == b.id);
    apps
}

fn scan_dir_into(dir: &Path, out: &mut Vec<DesktopAppEntry>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("desktop") {
            continue;
        }
        let id = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("app")
            .to_string();
        if let Ok(raw) = fs::read_to_string(&path) {
            if let Some(parsed) = parse_desktop_file(&id, &raw) {
                out.push(parsed);
            }
        }
    }
}

/// Launch a desktop `Exec=` command or `steam://` / `http://` URI properly.
pub fn launch_desktop_exec(exec_or_uri: &str) {
    let trimmed = exec_or_uri.trim();
    if trimmed.is_empty() {
        return;
    }
    if trimmed.contains("://") {
        let _ = Command::new("xdg-open").arg(trimmed).spawn();
    } else {
        let _ = Command::new("sh").args(["-c", trimmed]).spawn();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_desktop_file_and_strips_exec_field_codes_and_applets() {
        let ff = r#"
[Desktop Entry]
Type=Application
Name=Firefox
Exec=firefox %u
Icon=firefox
Categories=Network;WebBrowser;
"#;
        let parsed = parse_desktop_file("firefox", ff).expect("valid app");
        assert_eq!(parsed.exec_cmd, "firefox");
        assert!(matches_ultima_tab(&parsed, "chat"));

        let applet = r#"
[Desktop Entry]
Type=Application
Name=Ultima Start
Exec=ultima-applet-start
NoDisplay=true
X-CosmicApplet=true
"#;
        assert!(parse_desktop_file("org.ultima.Shell.StartMenu", applet).is_none());
    }
}
