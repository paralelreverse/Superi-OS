// SPDX-License-Identifier: GPL-3.0-only
//! Ultima Store backend for sandboxed Windows apps (`bottle:<slug>`).
//!
//! - Populates the Store catalog from `/usr/share/ultima/winhandler/catalog.json`
//!   (and `~/.local/share/ultima/winhandler/catalog.json`, plus a built-in seed).
//! - Lists installed Windows apps in the Store's **Installed** tab by scanning
//!   `~/.local/share/applications/ultima-winapp-*.desktop`.
//! - Uninstalls through `org.ultima.Secpak.Uninstall(app_id, keep_data)` so Store,
//!   Start Menu, and Settings share one uninstall path.

use cosmic::widget;
use serde::Deserialize;
use std::{
    collections::{BTreeMap, HashMap},
    error::Error,
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::Arc,
};

use super::{Backend, Package};
use crate::{AppId, AppInfo, AppstreamCache, Operation, OperationKind};

pub const SOURCE_ID: &str = "ultima-bottle";
pub const SOURCE_NAME: &str = "Windows Apps · Sandboxed";

#[derive(Debug, Clone, Deserialize)]
pub struct BottleCatalogEntry {
    pub slug: String,
    pub display_name: String,
    #[serde(default)]
    pub installer_url: Option<String>,
    #[serde(default)]
    pub sha256: Option<String>,
    #[serde(default)]
    pub notes: String,
    #[serde(default)]
    pub category: Option<String>,
}

fn builtin_catalog() -> Vec<BottleCatalogEntry> {
    vec![
        BottleCatalogEntry {
            slug: "notepadpp".into(),
            display_name: "Notepad++".into(),
            installer_url: None,
            sha256: None,
            notes: "Download the installer from notepad-plus-plus.org and open it.".into(),
            category: Some("Development".into()),
        },
        BottleCatalogEntry {
            slug: "7zip".into(),
            display_name: "7-Zip".into(),
            installer_url: None,
            sha256: None,
            notes: "Packs and unpacks files. Download the installer from 7-zip.org and open it.".into(),
            category: Some("Utility".into()),
        },
        BottleCatalogEntry {
            slug: "irfanview".into(),
            display_name: "IrfanView".into(),
            installer_url: None,
            sha256: None,
            notes: "Quick picture viewer. Download the installer from irfanview.com and open it.".into(),
            category: Some("Graphics".into()),
        },
        BottleCatalogEntry {
            slug: "foobar2000".into(),
            display_name: "foobar2000".into(),
            installer_url: None,
            sha256: None,
            notes: "Music player. Download the installer from foobar2000.org and open it.".into(),
            category: Some("AudioVideo".into()),
        },
        BottleCatalogEntry {
            slug: "ltspice".into(),
            display_name: "LTspice".into(),
            installer_url: None,
            sha256: None,
            notes: "Simulates electronic circuits. Download the installer from analog.com and open it.".into(),
            category: Some("Utility".into()),
        },
    ]
}

fn parse_catalog_yaml_or_json(raw: &str) -> Vec<BottleCatalogEntry> {
    serde_yaml::from_str::<Vec<BottleCatalogEntry>>(raw).unwrap_or_default()
}

fn load_catalog_entries() -> Vec<BottleCatalogEntry> {
    let mut by_slug: BTreeMap<String, BottleCatalogEntry> = BTreeMap::new();
    for entry in builtin_catalog() {
        by_slug.insert(entry.slug.clone(), entry);
    }
    let mut paths = vec![PathBuf::from("/usr/share/ultima/winhandler/catalog.json")];
    if let Some(data_local) = dirs::data_local_dir() {
        paths.push(data_local.join("ultima/winhandler/catalog.json"));
    }
    for p in paths {
        if let Ok(raw) = fs::read_to_string(&p) {
            for entry in parse_catalog_yaml_or_json(&raw) {
                if !entry.slug.trim().is_empty() && !entry.display_name.trim().is_empty() {
                    by_slug.insert(entry.slug.clone(), entry);
                }
            }
        }
    }
    by_slug.into_values().collect()
}

fn parse_winapp_desktop_entry(content: &str) -> Option<(String, String, String)> {
    let mut app_id = None;
    let mut name = None;
    let mut icon = "application-x-ms-dos-executable".to_string();
    for line in content.lines() {
        let trimmed = line.trim();
        if let Some(v) = trimmed.strip_prefix("X-Ultima-AppId=") {
            if v.starts_with("bottle:") {
                app_id = Some(v.to_string());
            }
        } else if let Some(v) = trimmed.strip_prefix("Name=") {
            if !v.trim().is_empty() {
                name = Some(v.trim().to_string());
            }
        } else if let Some(v) = trimmed.strip_prefix("Icon=") {
            if !v.trim().is_empty() {
                icon = v.trim().to_string();
            }
        }
    }
    Some((app_id?, name?, icon))
}

fn scan_installed_winapps(apps_dir: &Path) -> Vec<(String, String, String)> {
    let mut out = Vec::new();
    let Ok(entries) = fs::read_dir(apps_dir) else {
        return out;
    };
    for entry in entries.flatten() {
        let fname = entry.file_name().to_string_lossy().to_string();
        if !fname.starts_with("ultima-winapp-") || !fname.ends_with(".desktop") || fname.contains("--") {
            continue;
        }
        if let Ok(raw) = fs::read_to_string(entry.path()) {
            if let Some(parsed) = parse_winapp_desktop_entry(&raw) {
                out.push(parsed);
            }
        }
    }
    out.sort_by(|a, b| a.1.cmp(&b.1));
    out
}

pub fn keep_data_flag(purge_data: bool) -> &'static str {
    if purge_data { "false" } else { "true" }
}

#[derive(Debug)]
pub struct Bottle {
    appstream_caches: Vec<AppstreamCache>,
    recipes: HashMap<String, BottleCatalogEntry>,
}

impl Bottle {
    pub fn new(locale: &str) -> Result<Self, Box<dyn Error>> {
        let mut backend = Self {
            appstream_caches: vec![AppstreamCache {
                source_id: SOURCE_ID.to_string(),
                source_name: SOURCE_NAME.to_string(),
                locale: locale.to_string(),
                ..AppstreamCache::default()
            }],
            recipes: HashMap::new(),
        };
        backend.load_caches(false)?;
        Ok(backend)
    }
}

impl Backend for Bottle {
    fn load_caches(&mut self, _refresh: bool) -> Result<(), Box<dyn Error>> {
        let entries = load_catalog_entries();
        let cache = &mut self.appstream_caches[0];
        cache.infos.clear();
        self.recipes.clear();
        for entry in entries {
            let app_id_str = format!("bottle:{}", entry.slug);
            let id = AppId::new(&app_id_str);
            let summary = if entry.notes.trim().is_empty() {
                "Windows app running inside an isolated ProtOS Winbox sandbox.".to_string()
            } else {
                entry.notes.clone()
            };
            let cat = entry.category.clone().unwrap_or_else(|| "Utility".into());
            let info = Arc::new(AppInfo {
                source_id: SOURCE_ID.to_string(),
                source_name: SOURCE_NAME.to_string(),
                name: entry.display_name.clone(),
                summary: summary.clone(),
                description: format!(
                    "{summary}\n\nIsolated per-app Wine prefix via ultima-winbox (zero default ~/ access)."
                ),
                categories: vec![cat],
                ..Default::default()
            });
            cache.infos.insert(id, info);
            self.recipes.insert(app_id_str, entry);
        }
        Ok(())
    }

    fn info_caches(&self) -> &[AppstreamCache] {
        &self.appstream_caches
    }

    fn installed(&self) -> Result<Vec<Package>, Box<dyn Error>> {
        let apps_dir = dirs::data_local_dir()
            .unwrap_or_else(|| PathBuf::from("/tmp"))
            .join("applications");
        let mut packages = Vec::new();
        for (app_id_str, name, icon_name) in scan_installed_winapps(&apps_dir) {
            let info = self.appstream_caches[0]
                .infos
                .get(&AppId::new(&app_id_str))
                .cloned()
                .unwrap_or_else(|| {
                    Arc::new(AppInfo {
                        source_id: SOURCE_ID.to_string(),
                        source_name: SOURCE_NAME.to_string(),
                        name: name.clone(),
                        summary: "Installed sandboxed Windows app".to_string(),
                        ..Default::default()
                    })
                });
            packages.push(Package {
                id: AppId::new(&app_id_str),
                icon: widget::icon::from_name(icon_name).size(128).handle(),
                info,
                version: String::new(),
                extra: HashMap::new(),
            });
        }
        Ok(packages)
    }

    fn updates(&self) -> Result<Vec<Package>, Box<dyn Error>> {
        Ok(Vec::new())
    }

    fn file_packages(&self, _path: &str) -> Result<Vec<Package>, Box<dyn Error>> {
        Ok(Vec::new())
    }

    fn operation(
        &self,
        op: &Operation,
        mut f: Box<dyn FnMut(f32) + 'static>,
    ) -> Result<(), Box<dyn Error>> {
        let Some(app_id) = op.package_ids.first() else {
            return Err("No Windows app ID provided".into());
        };
        let app_id_str = app_id.normalized().to_string();
        let slug = app_id_str
            .strip_prefix("bottle:")
            .unwrap_or(&app_id_str)
            .to_string();

        match op.kind {
            OperationKind::Uninstall { purge_data } => {
                f(20.0);
                let keep = keep_data_flag(purge_data);
                let out = Command::new("busctl")
                    .args([
                        "--user",
                        "call",
                        "org.ultima.Secpak",
                        "/org/ultima/Secpak",
                        "org.ultima.Secpak",
                        "Uninstall",
                        "sb",
                        &format!("bottle:{slug}"),
                        keep,
                    ])
                    .output()
                    .map_err(|e| format!("Failed to invoke org.ultima.Secpak.Uninstall: {e}"))?;
                if !out.status.success() {
                    return Err(format!(
                        "Uninstall failed ({}): {}",
                        out.status,
                        String::from_utf8_lossy(&out.stderr).trim()
                    )
                    .into());
                }
                f(100.0);
                Ok(())
            }
            OperationKind::Install => {
                let Some(recipe) = self.recipes.get(&format!("bottle:{slug}")) else {
                    return Err(format!(
                        "No recipe found for {slug}. Double-click the .exe/.msi installer file in Files to install it safely."
                    )
                    .into());
                };
                let (Some(url), Some(expected_sha)) = (&recipe.installer_url, &recipe.sha256) else {
                    return Err(format!(
                        "{} uses a bring-your-own installer. Download the official .exe/.msi and double-click it in Files to launch the sandboxed installer.",
                        recipe.display_name
                    )
                    .into());
                };
                f(10.0);
                let tmp_path = std::env::temp_dir().join(format!("ultima-store-{slug}.exe"));
                let dl = Command::new("curl")
                    .args(["-fsSL", url, "-o"])
                    .arg(&tmp_path)
                    .status()
                    .map_err(|e| format!("curl unavailable: {e}"))?;
                if !dl.success() {
                    return Err(format!("Failed to download installer for {}", recipe.display_name).into());
                }
                f(50.0);
                let sha_out = Command::new("sha256sum")
                    .arg(&tmp_path)
                    .output()
                    .map_err(|e| format!("sha256sum unavailable: {e}"))?;
                let actual_sha = String::from_utf8_lossy(&sha_out.stdout)
                    .split_whitespace()
                    .next()
                    .unwrap_or("")
                    .to_ascii_lowercase();
                if actual_sha != expected_sha.trim().to_ascii_lowercase() {
                    let _ = fs::remove_file(&tmp_path);
                    return Err("Installer SHA-256 verification failed; aborting install.".into());
                }
                f(70.0);
                let status = Command::new("ultima-winbox")
                    .args(["install-exe", &slug])
                    .arg(&tmp_path)
                    .args(["--name", &recipe.display_name])
                    .status()
                    .map_err(|e| format!("ultima-winbox unavailable: {e}"))?;
                let _ = fs::remove_file(&tmp_path);
                if !status.success() {
                    return Err(format!("ultima-winbox failed with status {status}").into());
                }
                f(100.0);
                Ok(())
            }
            _ => Err("Operation not supported for Windows apps".into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_catalog_and_installed_winapp_desktop_entries() {
        let raw = r#"[{"slug":"demo","display_name":"Demo App","notes":"Test note"}]"#;
        let entries = parse_catalog_yaml_or_json(raw);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].slug, "demo");

        let desktop = "[Desktop Entry]\nName=Demo App\nIcon=demo\nX-Ultima-AppId=bottle:demo\n";
        let parsed = parse_winapp_desktop_entry(desktop).unwrap();
        assert_eq!(parsed.0, "bottle:demo");
        assert_eq!(parsed.1, "Demo App");
        assert_eq!(parsed.2, "demo");

        assert_eq!(keep_data_flag(false), "true");
        assert_eq!(keep_data_flag(true), "false");
    }
}
