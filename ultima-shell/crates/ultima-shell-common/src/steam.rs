//! Automatic Steam `appmanifest_*.acf` scanner for populating the Start Menu
//! `Games` category without manual desktop-entry editing.

use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SteamGame {
    pub app_id: u32,
    pub name: String,
    pub install_dir: String,
    pub launch_uri: String,
}

/// Extract quoted key/value pairs from Valve VDF / ACF text lines.
fn parse_vdf_kv_line(line: &str) -> Option<(String, String)> {
    let trimmed = line.trim();
    if !trimmed.starts_with('"') {
        return None;
    }
    let mut parts = Vec::with_capacity(2);
    let mut in_quotes = false;
    let mut escaped = false;
    let mut current = String::new();

    for ch in trimmed.chars() {
        if escaped {
            current.push(ch);
            escaped = false;
            continue;
        }
        match ch {
            '\\' if in_quotes => escaped = true,
            '"' => {
                if in_quotes {
                    parts.push(std::mem::take(&mut current));
                    in_quotes = false;
                } else {
                    in_quotes = true;
                }
            }
            _ if in_quotes => current.push(ch),
            _ => {}
        }
    }

    if parts.len() == 2 {
        Some((parts[0].clone(), parts[1].clone()))
    } else {
        None
    }
}

/// Parse Steam `libraryfolders.vdf` to find all configured Steam library roots.
pub fn parse_library_folders(vdf_content: &str) -> Vec<PathBuf> {
    let mut roots = Vec::new();
    for line in vdf_content.lines() {
        if let Some((key, val)) = parse_vdf_kv_line(line) {
            if key.eq_ignore_ascii_case("path") && !val.is_empty() {
                roots.push(PathBuf::from(val));
            }
        }
    }
    roots
}

/// Parse a single `appmanifest_<appid>.acf` file into a `SteamGame`.
/// Skips Proton runtimes / redistributables / uninstalled entries (`StateFlags` bit 4 = installed).
pub fn parse_app_manifest(acf_content: &str) -> Option<SteamGame> {
    let mut app_id: Option<u32> = None;
    let mut name: Option<String> = None;
    let mut install_dir: Option<String> = None;
    let mut state_flags: u32 = 4;

    for line in acf_content.lines() {
        if let Some((key, val)) = parse_vdf_kv_line(line) {
            match key.as_str() {
                "appid" => app_id = val.parse::<u32>().ok(),
                "name" => name = Some(val),
                "installdir" => install_dir = Some(val),
                "StateFlags" => {
                    if let Ok(flags) = val.parse::<u32>() {
                        state_flags = flags;
                    }
                }
                _ => {}
            }
        }
    }

    let app_id = app_id?;
    let name = name?;
    let install_dir = install_dir.unwrap_or_default();

    // Filter out Steam Linux Runtime / Proton compatibility tools from the Games grid.
    let lower = name.to_ascii_lowercase();
    if lower.starts_with("proton ")
        || lower.starts_with("steam linux runtime")
        || lower.contains("steamworks common redistributables")
    {
        return None;
    }

    // Bit 4 (0x4) = Fully Installed in Steam ACF StateFlags.
    if (state_flags & 4) == 0 {
        return None;
    }

    Some(SteamGame {
        app_id,
        name,
        install_dir,
        launch_uri: format!("steam://rungameid/{app_id}"),
    })
}

/// Scan default XDG / Flatpak Steam paths (and any extra library roots from `libraryfolders.vdf`)
/// for installed games.
pub fn discover_steam_games() -> Vec<SteamGame> {
    let mut candidate_steam_dirs = Vec::new();
    if let Some(home) = dirs::home_dir() {
        candidate_steam_dirs.push(home.join(".local/share/Steam"));
        candidate_steam_dirs.push(home.join(".var/app/com.valvesoftware.Steam/.local/share/Steam"));
        candidate_steam_dirs.push(home.join("Games/Steam"));
    }

    let mut steamapps_dirs: Vec<PathBuf> = Vec::new();
    for root in candidate_steam_dirs {
        let primary = root.join("steamapps");
        if primary.is_dir() {
            let vdf_path = primary.join("libraryfolders.vdf");
            if let Ok(content) = fs::read_to_string(&vdf_path) {
                for lib_root in parse_library_folders(&content) {
                    let lib_apps = lib_root.join("steamapps");
                    if lib_apps.is_dir() && !steamapps_dirs.contains(&lib_apps) {
                        steamapps_dirs.push(lib_apps);
                    }
                }
            }
            if !steamapps_dirs.contains(&primary) {
                steamapps_dirs.push(primary);
            }
        }
    }

    let mut games = Vec::new();
    for dir in steamapps_dirs {
        games.extend(scan_steamapps_dir(&dir));
    }
    games.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    games.dedup_by_key(|g| g.app_id);
    games
}

fn scan_steamapps_dir(dir: &Path) -> Vec<SteamGame> {
    let mut found = Vec::new();
    let Ok(entries) = fs::read_dir(dir) else {
        return found;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(fname) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if fname.starts_with("appmanifest_") && fname.ends_with(".acf") {
            if let Ok(content) = fs::read_to_string(&path) {
                if let Some(game) = parse_app_manifest(&content) {
                    found.push(game);
                }
            }
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_library_folders_vdf() {
        let vdf = r#"
        "libraryfolders"
        {
            "0"
            {
                "path"      "/home/alex/Games/Steam"
            }
            "1"
            {
                "path"      "/mnt/nvme/SteamLibrary"
            }
        }
        "#;
        let libs = parse_library_folders(vdf);
        assert_eq!(libs.len(), 2);
        assert_eq!(libs[0], PathBuf::from("/home/alex/Games/Steam"));
        assert_eq!(libs[1], PathBuf::from("/mnt/nvme/SteamLibrary"));
    }

    #[test]
    fn parses_installed_game_and_skips_proton_tool() {
        let game_acf = r#"
        "AppState"
        {
            "appid"         "620"
            "name"          "Portal 2"
            "StateFlags"    "4"
            "installdir"    "Portal 2"
        }
        "#;
        let parsed = parse_app_manifest(game_acf).expect("should parse Portal 2");
        assert_eq!(parsed.app_id, 620);
        assert_eq!(parsed.name, "Portal 2");
        assert_eq!(parsed.launch_uri, "steam://rungameid/620");

        let proton_acf = r#"
        "AppState"
        {
            "appid"         "2805730"
            "name"          "Proton 9.0"
            "StateFlags"    "4"
            "installdir"    "Proton 9.0"
        }
        "#;
        assert!(parse_app_manifest(proton_acf).is_none());
    }
}
