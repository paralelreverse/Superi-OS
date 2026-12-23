//! Zorin OS `zorin-exec-guard-app-db` database parser & curated fallback seed.
//!
//! Attribution: Ships upstream `ZorinOS/zorin-exec-guard-app-db` (`GPL-2.0-or-later`,
//! see `/usr/share/ultima/winhandler/LICENSE_GPL`). Entries that only specify an unmapped
//! Debian/Ubuntu `apt` package are skipped on Ultima OS (Fedora COSMIC Atomic) in favor of
//! Flatpak IDs or official web URLs.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NativeAlternative {
    pub windows_app: String,
    pub match_patterns: Vec<String>,
    /// The file name of the installer as a pattern, from its beginning.
    #[serde(default)]
    pub name_pattern: Option<String>,
    pub native_name: String,
    pub flatpak_id: Option<String>,
    pub web_url: Option<String>,
    pub source: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
enum ZorinFlatpak {
    Id(String),
    Obj {
        #[serde(default)]
        id: String,
    },
}

impl ZorinFlatpak {
    fn id(&self) -> Option<String> {
        let s = match self {
            ZorinFlatpak::Id(s) => s.as_str(),
            ZorinFlatpak::Obj { id } => id.as_str(),
        }
        .trim();
        if s.is_empty() { None } else { Some(s.to_string()) }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
enum ZorinWebLink {
    Url(String),
    Obj {
        #[serde(default)]
        href: String,
    },
}

impl ZorinWebLink {
    fn href(&self) -> Option<String> {
        let s = match self {
            ZorinWebLink::Url(s) => s.as_str(),
            ZorinWebLink::Obj { href } => href.as_str(),
        }
        .trim();
        if s.is_empty() { None } else { Some(s.to_string()) }
    }
}

#[derive(Debug, Clone, Deserialize)]
struct ZorinRegex {
    #[serde(default)]
    windows: String,
}

#[derive(Debug, Clone, Deserialize)]
struct ZorinAlternativeMeta {
    #[serde(default)]
    name: String,
}

#[derive(Debug, Clone, Deserialize)]
struct ZorinRawEntry {
    #[serde(default)]
    name: String,
    #[serde(default)]
    installer_patterns: Vec<String>,
    #[serde(default)]
    regex: Option<ZorinRegex>,
    #[serde(default)]
    alternative_name: Option<String>,
    #[serde(default)]
    alternative: Option<ZorinAlternativeMeta>,
    #[serde(default)]
    flatpak: Option<ZorinFlatpak>,
    #[serde(default)]
    apt: Option<serde_json::Value>,
    #[serde(default)]
    url: Option<String>,
    #[serde(rename = "webLink", default)]
    web_link: Option<ZorinWebLink>,
}

/// Parse upstream Zorin `app_db.json` (or simplified legacy JSON arrays), filtering out
/// entries that only reference an unmapped `apt` package (no Flatpak ID and no web URL).
pub fn parse_zorin_db_json(json: &str) -> Result<Vec<NativeAlternative>, serde_json::Error> {
    let raw: Vec<ZorinRawEntry> = serde_json::from_str(json)?;
    Ok(raw
        .into_iter()
        .filter_map(|e| {
            let flatpak_id = e.flatpak.and_then(|f| f.id());
            let web_url = e
                .web_link
                .and_then(|w| w.href())
                .or_else(|| e.url.filter(|s| !s.trim().is_empty()));
            if flatpak_id.is_none() && web_url.is_none() {
                let _ = e.apt;
                return None;
            }
            if e.name.trim().is_empty() {
                return None;
            }
            let patterns: Vec<String> = e
                .installer_patterns
                .into_iter()
                .map(|p| p.trim().to_ascii_lowercase())
                .filter(|p| !p.is_empty())
                .collect();
            let name_pattern = e
                .regex
                .map(|rx| rx.windows.trim().to_ascii_lowercase())
                .filter(|p| !p.is_empty());
            if patterns.is_empty() && name_pattern.is_none() {
                return None;
            }
            let native_name = e
                .alternative
                .and_then(|a| {
                    let n = a.name.trim();
                    if n.is_empty() { None } else { Some(n.to_string()) }
                })
                .or(e.alternative_name)
                .unwrap_or_else(|| e.name.clone());
            Some(NativeAlternative {
                windows_app: e.name,
                match_patterns: patterns,
                name_pattern,
                native_name,
                flatpak_id,
                web_url,
                source: "zorin-exec-guard-app-db".into(),
            })
        })
        .collect())
}

/// Built-in curated seed so Ultima OS immediately steers common Windows installers to verified
/// native Flatpaks even offline or before a refreshed DB file is installed.
pub fn builtin_native_alternatives() -> Vec<NativeAlternative> {
    let rows: &[(&str, &[&str], &str, Option<&str>, Option<&str>)] = &[
        ("Mozilla Firefox", &["firefox", "mozilla"], "Firefox", Some("org.mozilla.firefox"), Some("https://www.mozilla.org/firefox/")),
        ("Google Chrome", &["chromesetup", "chrome_installer", "googlechrome"], "Google Chrome", Some("com.google.Chrome"), Some("https://www.google.com/chrome/")),
        ("VLC Media Player", &["vlc-"], "VLC", Some("org.videolan.VLC"), Some("https://www.videolan.org/vlc/")),
        ("GIMP", &["gimp-"], "GIMP", Some("org.gimp.GIMP"), Some("https://www.gimp.org/")),
        ("Blender", &["blender-"], "Blender", Some("org.blender.Blender"), Some("https://www.blender.org/")),
        ("Visual Studio Code", &["vscode", "code-setup"], "Visual Studio Code", Some("com.visualstudio.code"), Some("https://code.visualstudio.com/")),
        ("OBS Studio", &["obs-studio"], "OBS Studio", Some("com.obsproject.Studio"), Some("https://obsproject.com/")),
        ("LibreOffice", &["libreoffice"], "LibreOffice", Some("org.libreoffice.LibreOffice"), Some("https://www.libreoffice.org/")),
        ("Discord", &["discordsetup", "discord"], "Discord", Some("com.discordapp.Discord"), Some("https://discord.com/")),
        ("Spotify", &["spotifysetup", "spotify"], "Spotify", Some("com.spotify.Client"), Some("https://open.spotify.com/")),
        ("Steam", &["steamsetup"], "Steam", Some("com.valvesoftware.Steam"), Some("https://store.steampowered.com/")),
        ("7-Zip", &["7z", "7-zip"], "PeaZip", Some("io.github.peazip.PeaZip"), Some("https://peazip.github.io/")),
    ];
    rows.iter()
        .map(|(win, pats, native, fp, url)| NativeAlternative {
            windows_app: (*win).into(),
            match_patterns: pats.iter().map(|p| (*p).to_string()).collect(),
            name_pattern: None,
            native_name: (*native).into(),
            flatpak_id: fp.map(str::to_string),
            web_url: url.map(str::to_string),
            source: "ultima-curated-seed".into(),
        })
        .collect()
}

fn name_fits(pattern: &str, filename: &str) -> bool {
    match regex_automata::meta::Regex::new(&format!("^(?:{pattern})")) {
        Ok(regex) => regex.is_match(filename),
        Err(_) => false,
    }
}

/// Find the first native alternative matching an installer filename (case-insensitive).
pub fn find_native_alternative<'a>(
    db: &'a [NativeAlternative],
    filename: &str,
) -> Option<&'a NativeAlternative> {
    let lower = filename.to_ascii_lowercase().replace(['_', '-'], " ");
    let raw_lower = filename.to_ascii_lowercase();
    db.iter().find(|entry| {
        entry.match_patterns.iter().any(|p| {
            !p.is_empty() && (raw_lower.contains(p) || lower.contains(p))
        }) || entry.name_pattern.as_deref().is_some_and(|p| name_fits(p, &raw_lower))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_both_upstream_zorin_and_legacy_schemas_filtering_apt_only() {
        let json = r#"[
            { "name": "AptOnlyApp", "installer_patterns": ["aptonly"], "apt": "aptonly-deb" },
            { "name": "Mozilla Firefox", "regex": { "windows": "firefox\\s+setup.*.(exe|msi)" }, "flatpak": { "remote": "flathub", "id": "org.mozilla.firefox" } },
            { "name": "Internet Explorer", "regex": { "windows": "(eie11|ie11).*.(exe|msi)" }, "flatpak": { "remote": "flathub", "id": "com.microsoft.Edge" }, "alternative": { "name": "Microsoft Edge" } },
            { "name": "Google Chrome", "regex": { "windows": "chrome.*.exe" }, "webLink": { "href": "https://www.google.com/chrome/" } }
        ]"#;
        let parsed = parse_zorin_db_json(json).unwrap();
        assert_eq!(parsed.len(), 3);
        assert_eq!(parsed[0].flatpak_id.as_deref(), Some("org.mozilla.firefox"));
        assert_eq!(parsed[1].native_name, "Microsoft Edge");
        assert_eq!(parsed[2].web_url.as_deref(), Some("https://www.google.com/chrome/"));
        assert!(find_native_alternative(&parsed, "Firefox Setup 128.exe").is_some());
        assert!(find_native_alternative(&parsed, "ChromeSetup.exe").is_some());
    }

    #[test]
    fn an_unknown_program_gets_no_suggestion() {
        let db = parse_zorin_db_json(r#"[
            { "name": "Affinity", "regex": { "windows": "affinity.*.(msix|exe)" }, "webLink": { "href": "https://example.org" } },
            { "name": "Simplenote", "regex": { "windows": "simplenote.*.(win|installer).*.exe" }, "webLink": { "href": "https://example.org" } },
            { "name": "Opera", "regex": { "windows": " opera(.*.|)setup.*.(exe|msi)" }, "flatpak": { "id": "com.opera.Opera" } },
            { "name": "Clip Studio", "regex": { "windows": "csp_\\d+w_setup.*.exe" }, "webLink": { "href": "https://example.org" } }
        ]"#)
        .unwrap();
        for name in ["program.exe", "installer.exe", "setup.exe", "my-game.msi", "win.exe", "update.exe"] {
            assert_eq!(find_native_alternative(&db, name).map(|a| &a.windows_app), None, "{name}");
        }
        for (name, app) in [("affinity-photo-2.msix", "Affinity"), ("Simplenote-win-2.2.exe", "Simplenote"), ("OperaSetup.exe", "Opera"), ("CSP_301w_setup.exe", "Clip Studio")] {
            assert_eq!(find_native_alternative(&db, name).map(|a| a.windows_app.as_str()), Some(app), "{name}");
        }
    }
}
