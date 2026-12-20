//! Zorin OS `zorin-exec-guard-app-db` compatible database parser & curated fallback seed.
//!
//! Attribution: Database schema compatible with Zorin OS's `zorin-exec-guard-app-db`
//! (GPL-2.0-or-later). Entries that only specify an unmapped Debian/Ubuntu `apt` package are
//! skipped on Ultima OS (Fedora COSMIC Atomic) in favor of Flatpak IDs or official web URLs.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NativeAlternative {
    pub windows_app: String,
    pub match_patterns: Vec<String>,
    pub native_name: String,
    pub flatpak_id: Option<String>,
    pub web_url: Option<String>,
    pub source: String,
}

#[derive(Debug, Clone, Deserialize)]
struct ZorinRawEntry {
    #[serde(default)]
    name: String,
    #[serde(default)]
    installer_patterns: Vec<String>,
    #[serde(default)]
    alternative_name: Option<String>,
    #[serde(default)]
    flatpak: Option<String>,
    #[serde(default)]
    apt: Option<String>,
    #[serde(default)]
    url: Option<String>,
}

/// Parse a Zorin `zorin-exec-guard-app-db` style JSON array, filtering out entries that only
/// reference an unmapped `apt` package (no Flatpak ID and no web URL).
pub fn parse_zorin_db_json(json: &str) -> Result<Vec<NativeAlternative>, serde_json::Error> {
    let raw: Vec<ZorinRawEntry> = serde_json::from_str(json)?;
    Ok(raw
        .into_iter()
        .filter_map(|e| {
            let has_flatpak = e.flatpak.as_deref().is_some_and(|s| !s.trim().is_empty());
            let has_url = e.url.as_deref().is_some_and(|s| !s.trim().is_empty());
            if !has_flatpak && !has_url {
                let _ = e.apt;
                return None;
            }
            if e.name.trim().is_empty() || e.installer_patterns.is_empty() {
                return None;
            }
            Some(NativeAlternative {
                native_name: e.alternative_name.unwrap_or_else(|| e.name.clone()),
                windows_app: e.name,
                match_patterns: e
                    .installer_patterns
                    .into_iter()
                    .map(|p| p.to_ascii_lowercase())
                    .collect(),
                flatpak_id: e.flatpak.filter(|s| !s.trim().is_empty()),
                web_url: e.url.filter(|s| !s.trim().is_empty()),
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
            native_name: (*native).into(),
            flatpak_id: fp.map(str::to_string),
            web_url: url.map(str::to_string),
            source: "ultima-curated-seed".into(),
        })
        .collect()
}

/// Find the first native alternative matching an installer filename (case-insensitive substring).
pub fn find_native_alternative<'a>(
    db: &'a [NativeAlternative],
    filename: &str,
) -> Option<&'a NativeAlternative> {
    let lower = filename.to_ascii_lowercase();
    db.iter()
        .find(|entry| entry.match_patterns.iter().any(|p| !p.is_empty() && lower.contains(p)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_out_unmapped_apt_only_entries() {
        let json = r#"[
            { "name": "AptOnlyApp", "installer_patterns": ["aptonly"], "apt": "aptonly-deb" },
            { "name": "Firefox", "installer_patterns": ["FirefoxSetup"], "flatpak": "org.mozilla.firefox", "apt": "firefox" },
            { "name": "WebTool", "installer_patterns": ["webtool"], "url": "https://example.org" }
        ]"#;
        let parsed = parse_zorin_db_json(json).unwrap();
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].flatpak_id.as_deref(), Some("org.mozilla.firefox"));
        assert_eq!(parsed[0].match_patterns, vec!["firefoxsetup"]);
        assert_eq!(parsed[1].web_url.as_deref(), Some("https://example.org"));
    }

    #[test]
    fn matches_common_windows_installers_from_seed() {
        let seed = builtin_native_alternatives();
        let hit = find_native_alternative(&seed, "DiscordSetup.exe").unwrap();
        assert_eq!(hit.flatpak_id.as_deref(), Some("com.discordapp.Discord"));
        assert!(find_native_alternative(&seed, "RandomVendorTool_1.0.exe").is_none());
    }
}
