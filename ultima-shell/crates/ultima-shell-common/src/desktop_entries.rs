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
    /// Policy app ID from `X-Ultima-AppId` (e.g. `bottle:cad-tool` or `umu:game`).
    #[serde(default)]
    pub ultima_app_id: Option<String>,
    /// Runtime hint from `X-Ultima-Runtime` (e.g. `Windows`).
    #[serde(default)]
    pub runtime: Option<String>,
    /// True for system RPM entries under `/usr/share/applications` (not uninstallable from UI).
    #[serde(default)]
    pub is_system_app: bool,
}

impl DesktopAppEntry {
    /// True when this launcher belongs to a sandboxed Windows app (`ultima-winbox`).
    pub fn is_windows_app(&self) -> bool {
        self.runtime
            .as_deref()
            .is_some_and(|r| r.eq_ignore_ascii_case("windows"))
            || self
                .ultima_app_id
                .as_deref()
                .is_some_and(|id| id.starts_with("bottle:") || id.starts_with("umu:"))
            || self.categories.iter().any(|c| c == "wine")
    }

    /// Canonical app ID used by `ultima-secpakd`, `ultima-settings-app --app`, and Start Menu pins.
    pub fn policy_app_id(&self) -> &str {
        self.ultima_app_id.as_deref().unwrap_or(&self.id)
    }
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

fn names_this_desktop(list: &str) -> bool {
    list.split(';').any(|d| d.trim().eq_ignore_ascii_case("COSMIC"))
}

/// Parse a single `.desktop` file into a `DesktopAppEntry`. Skips `NoDisplay=true` and COSMIC applets.
pub fn parse_desktop_file(id: &str, content: &str) -> Option<DesktopAppEntry> {
    parse_desktop_file_from_source(id, content, false)
}

/// Parse a `.desktop` file knowing whether it came from a system RPM directory.
pub fn parse_desktop_file_from_source(
    id: &str,
    content: &str,
    from_system_dir: bool,
) -> Option<DesktopAppEntry> {
    let mut in_entry = false;
    let mut name: Option<String> = None;
    let mut exec_raw: Option<String> = None;
    let mut icon_name = String::from("application-x-executable");
    let mut categories = Vec::new();
    let mut no_display = false;
    let mut is_applet = false;
    let mut entry_type = String::new();
    let mut for_this_desktop = true;
    let mut ultima_app_id: Option<String> = None;
    let mut runtime: Option<String> = None;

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
                "NoDisplay" | "Hidden" => no_display |= v.trim().eq_ignore_ascii_case("true"),
                // Some programs bring a second entry for other desktops. Showing it lists them twice.
                "OnlyShowIn" => for_this_desktop &= names_this_desktop(v),
                "NotShowIn" => for_this_desktop &= !names_this_desktop(v),
                "X-CosmicApplet" => is_applet = v.trim().eq_ignore_ascii_case("true"),
                "X-Ultima-AppId" => {
                    let val = v.trim();
                    if !val.is_empty() {
                        ultima_app_id = Some(val.to_string());
                    }
                }
                "X-Ultima-Runtime" => {
                    let val = v.trim();
                    if !val.is_empty() {
                        runtime = Some(val.to_string());
                    }
                }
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

    if entry_type != "Application" || no_display || is_applet || !for_this_desktop {
        return None;
    }

    let exec_cmd = sanitize_desktop_exec(&exec_raw?);
    if exec_cmd.is_empty() {
        return None;
    }

    let is_windows_override = ultima_app_id
        .as_deref()
        .is_some_and(|aid| ["bottle:", "umu:", "android:"].iter().any(|k| aid.starts_with(k)));
    let is_system_app = from_system_dir && !is_windows_override;

    Some(DesktopAppEntry {
        id: id.to_string(),
        name: name?,
        exec_cmd,
        icon_name,
        categories,
        ultima_app_id,
        runtime,
        is_system_app,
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
        (PathBuf::from("/usr/share/applications"), true),
        (PathBuf::from("/var/lib/flatpak/exports/share/applications"), false),
    ];
    if let Some(local) = dirs::data_local_dir() {
        dirs.push((local.join("applications"), false));
        dirs.push((local.join("flatpak/exports/share/applications"), false));
    }

    let mut apps = Vec::new();
    for (dir, is_system_dir) in dirs {
        scan_dir_into(&dir, is_system_dir, &mut apps);
    }
    apps.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    apps.dedup_by(|a, b| a.id == b.id);
    apps
}

fn scan_dir_into(dir: &Path, is_system_dir: bool, out: &mut Vec<DesktopAppEntry>) {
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
            if let Some(parsed) = parse_desktop_file_from_source(&id, &raw, is_system_dir) {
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
    let started = if trimmed.contains("://") {
        Command::new("xdg-open").arg(trimmed).spawn()
    } else {
        Command::new("sh").args(["-c", &format!("exec {trimmed}")]).spawn()
    };
    if let Ok(mut child) = started {
        std::thread::spawn(move || {
            let _ = child.wait();
        });
    }
}

/// Apps whose name fits what was typed, the best match first.
pub fn search_apps<'a>(apps: &'a [DesktopAppEntry], query: &str) -> Vec<&'a DesktopAppEntry> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return Vec::new();
    }
    let mut found: Vec<(u8, &DesktopAppEntry)> = apps
        .iter()
        .filter_map(|a| {
            let name = a.name.to_lowercase();
            let rank = if name.starts_with(&q) {
                0
            } else if name.split_whitespace().any(|w| w.starts_with(&q)) {
                1
            } else if name.contains(&q) || a.id.to_lowercase().contains(&q) {
                2
            } else if q.len() > 3 && a.categories.iter().any(|c| c.starts_with(&q)) {
                3
            } else {
                return None;
            };
            Some((rank, a))
        })
        .collect();
    found.sort_by(|a, b| (a.0, a.1.name.to_lowercase()).cmp(&(b.0, b.1.name.to_lowercase())));
    found.into_iter().map(|(_, a)| a).collect()
}

/// Breaks an app name into at most two lines of `width` characters, so that no name is cut in the
/// middle of nowhere: "Backup & Recovery" -> "Backup &\nRecovery".
pub fn two_line_label(name: &str, width: usize) -> String {
    let shorten = |s: &str| -> String {
        if s.chars().count() <= width {
            s.to_string()
        } else {
            s.chars().take(width.saturating_sub(1)).collect::<String>().trim_end().to_string() + "…"
        }
    };
    if name.chars().count() <= width {
        return name.to_string();
    }
    let mut first = String::new();
    let mut words = name.split_whitespace().peekable();
    while let Some(w) = words.peek() {
        let longer = if first.is_empty() { w.to_string() } else { format!("{first} {w}") };
        if longer.chars().count() > width {
            break;
        }
        first = longer;
        words.next();
    }
    let rest = words.collect::<Vec<_>>().join(" ");
    if first.is_empty() {
        shorten(name)
    } else {
        format!("{first}\n{}", shorten(&rest))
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

    #[test]
    fn entries_for_other_desktops_are_left_out() {
        let entry = |extra: &str| format!("[Desktop Entry]\nType=Application\nName=System Monitor\nExec=monitor\n{extra}\n");
        assert!(parse_desktop_file("a", &entry("NotShowIn=KDE;")).is_some());
        assert!(parse_desktop_file("a", &entry("OnlyShowIn=COSMIC;GNOME;")).is_some());
        assert!(parse_desktop_file("a", &entry("OnlyShowIn=KDE;")).is_none());
        assert!(parse_desktop_file("a", &entry("NotShowIn=COSMIC;")).is_none());
        assert!(parse_desktop_file("a", &entry("Hidden=true")).is_none());
    }

    #[test]
    fn finds_apps_by_name() {
        let app = |id: &str, name: &str| {
            parse_desktop_file(id, &format!("[Desktop Entry]\nType=Application\nName={name}\nExec=x\n")).unwrap()
        };
        let apps = [app("a", "Text Editor"), app("b", "Terminal"), app("c", "Contacts"), app("org.x.Editor", "Writer")];
        let names = |q: &str| search_apps(&apps, q).iter().map(|a| a.name.clone()).collect::<Vec<_>>();
        assert_eq!(names("te"), ["Terminal", "Text Editor", "Writer"]);
        assert_eq!(names("edit"), ["Text Editor", "Writer"]);
        assert!(names(" ").is_empty());
    }

    #[test]
    fn long_names_get_a_second_line() {
        assert_eq!(two_line_label("Files", 14), "Files");
        assert_eq!(two_line_label("Backup & Recovery", 14), "Backup &\nRecovery");
        assert_eq!(two_line_label("NVIDIA X Server Settings Panel", 14), "NVIDIA X\nServer Settin…");
        assert_eq!(two_line_label("Donaudampfschifffahrt", 14), "Donaudampfsch…");
    }

    #[test]
    fn parses_ultima_windows_metadata_and_system_flag() {
        let win = r#"
[Desktop Entry]
Type=Application
Name=CAD Tool
Exec=ultima-winbox run cad-tool
Icon=application-x-ms-dos-executable
Categories=Wine;Application;
X-Ultima-AppId=bottle:cad-tool
X-Ultima-Runtime=Windows
"#;
        let parsed = parse_desktop_file_from_source("ultima-winapp-cad-tool", win, false).unwrap();
        assert!(parsed.is_windows_app());
        assert!(!parsed.is_system_app);
        assert_eq!(parsed.policy_app_id(), "bottle:cad-tool");

        let sys = parse_desktop_file_from_source(
            "cosmic-files",
            "[Desktop Entry]\nType=Application\nName=Files\nExec=cosmic-files\n",
            true,
        )
        .unwrap();
        assert!(sys.is_system_app);
        assert!(!sys.is_windows_app());
        assert_eq!(sys.policy_app_id(), "cosmic-files");
    }
}
