//! Automatic Flatpak installation sweep & `notify` watcher auditing newly installed
//! Flatpak apps via `flatpak info --show-metadata` and applying strict per-app overrides.

use crate::auditor::generate_per_app_override;
use crate::store::PolicyStore;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use ultima_security_core::policy::{AppPermissionPolicy, AppRuntimeKind};

pub fn flatpak_app_roots() -> Vec<PathBuf> {
    let mut roots = vec![PathBuf::from("/var/lib/flatpak/app")];
    if let Some(data_dir) = dirs::data_local_dir() {
        roots.push(data_dir.join("flatpak/app"));
    }
    roots
}

/// Discover installed Flatpak app IDs across system and user installations.
pub fn discover_installed_flatpaks(roots: &[PathBuf]) -> Vec<String> {
    let mut ids = Vec::new();
    for root in roots {
        let Ok(entries) = fs::read_dir(root) else {
            continue;
        };
        for entry in entries.flatten() {
            if entry.path().is_dir() {
                if let Some(name) = entry.file_name().to_str() {
                    if name.contains('.') && !ids.iter().any(|x| x == name) {
                        ids.push(name.to_string());
                    }
                }
            }
        }
    }
    ids.sort();
    ids
}

/// Query `flatpak info --show-metadata <app_id>` and write a hardened per-app override.
pub fn audit_single_flatpak(
    app_id: &str,
    overrides_dir: &Path,
    store: &mut PolicyStore,
) -> bool {
    let metadata_ini = Command::new("flatpak")
        .args(["info", "--show-metadata", app_id])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).to_string())
        .unwrap_or_default();

    let policy = store
        .get(app_id)
        .cloned()
        .unwrap_or_else(|| AppPermissionPolicy::default_hardened(app_id, AppRuntimeKind::Flatpak));

    let override_text = generate_per_app_override(&metadata_ini, &policy);
    if fs::create_dir_all(overrides_dir).is_err() {
        return false;
    }
    if fs::write(overrides_dir.join(app_id), override_text).is_err() {
        return false;
    }
    let _ = store.upsert(policy);
    true
}

/// Audit all installed Flatpak applications on startup or watch event.
pub fn sweep_installed_flatpaks(overrides_dir: &Path, store: &mut PolicyStore) -> usize {
    let apps = discover_installed_flatpaks(&flatpak_app_roots());
    let mut hardened = 0;
    for app_id in apps {
        if audit_single_flatpak(&app_id, overrides_dir, store) {
            hardened += 1;
        }
    }
    hardened
}
