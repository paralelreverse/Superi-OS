//! Persistent unified `AppPermissionPolicy` store (`~/.local/share/ultima/security/policies.json`)
//! covering BOTH Flatpak apps and Bottles/Wine apps, plus Bottle YAML & `~/Games`-only
//! `ultima-umu-run` wrapper generation.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use ultima_security_core::policy::AppPermissionPolicy;
use ultima_security_core::windows_sandbox::{
    build_bottle_scoped_launch_args, generate_bottle_isolation_spec, render_winapp_desktop_entry,
    sanitize_winapp_slug,
};

pub fn default_policy_store_path() -> PathBuf {
    dirs::data_local_dir()
        .unwrap_or_else(|| PathBuf::from("/tmp"))
        .join("ultima/security/policies.json")
}

#[derive(Debug, Clone)]
pub struct PolicyStore {
    path: PathBuf,
    policies: BTreeMap<String, AppPermissionPolicy>,
}

impl PolicyStore {
    pub fn load_or_empty(path: PathBuf) -> Self {
        let policies = fs::read_to_string(&path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        Self { path, policies }
    }

    pub fn save(&self) -> std::io::Result<()> {
        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent)?;
        }
        let tmp = self.path.with_extension("json.tmp");
        let json = serde_json::to_string_pretty(&self.policies).unwrap_or_else(|_| "{}".into());
        fs::write(&tmp, json)?;
        fs::rename(&tmp, &self.path)?;
        Ok(())
    }

    pub fn get(&self, app_id: &str) -> Option<&AppPermissionPolicy> {
        self.policies.get(app_id)
    }

    pub fn upsert(&mut self, policy: AppPermissionPolicy) -> std::io::Result<()> {
        self.policies.insert(policy.app_id.clone(), policy);
        self.save()
    }

    pub fn remove(&mut self, app_id: &str) -> std::io::Result<Option<AppPermissionPolicy>> {
        let removed = self.policies.remove(app_id);
        if removed.is_some() {
            self.save()?;
        }
        Ok(removed)
    }

    pub fn all(&self) -> Vec<&AppPermissionPolicy> {
        self.policies.values().collect()
    }
}

/// Write a hardened Ultima isolation config + scoped `ultima-winbox` launcher script and Start
/// Menu `.desktop` entry for a Bottles Windows app.
pub fn write_bottle_hardening(
    bottles_meta_dir: &Path,
    bottle_name: &str,
    exe_name: &str,
    policy: &AppPermissionPolicy,
) -> std::io::Result<PathBuf> {
    fs::create_dir_all(bottles_meta_dir)?;
    let spec = generate_bottle_isolation_spec(bottle_name, policy);
    let json_path = bottles_meta_dir.join(format!("{}.ultima-policy.json", spec.systemd_scope_unit));
    fs::write(&json_path, serde_json::to_string_pretty(&spec).unwrap_or_default())?;

    let launch_args = build_bottle_scoped_launch_args(&spec, exe_name);
    let launcher_path = bottles_meta_dir.join(format!("{}.sh", spec.systemd_scope_unit));
    let script = format!(
        "#!/usr/bin/env bash\nset -euo pipefail\nexec {}\n",
        launch_args
            .iter()
            .map(|a| format!("'{}'", a.replace('\'', "'\\''")))
            .collect::<Vec<_>>()
            .join(" ")
    );
    fs::write(&launcher_path, script)?;

    let slug = sanitize_winapp_slug(bottle_name);
    let display = policy
        .display_name
        .as_deref()
        .unwrap_or(bottle_name);
    let desktop_path = bottles_meta_dir.join(format!("ultima-winapp-{slug}.desktop"));
    let desktop = render_winapp_desktop_entry(&slug, display, "application-x-ms-dos-executable");
    let _ = fs::write(&desktop_path, desktop);

    Ok(launcher_path)
}

/// Write the hardened `~/Games`-only `ultima-umu-run` wrapper preventing anti-cheat/DRM
/// from snooping `~/Documents`, `~/.ssh`, or browser profiles (W8: delegates to `ultima-winbox umu`).
pub fn write_umu_games_wrapper(bin_dir: &Path) -> std::io::Result<PathBuf> {
    fs::create_dir_all(bin_dir)?;
    let target = bin_dir.join("ultima-umu-run");
    let script = "#!/usr/bin/env bash\n\
# Ultima OS Anti-DRM Snooping Sandbox for Proton / umu-launcher (~/Games ONLY)\n\
set -euo pipefail\n\
mkdir -p \"${HOME}/Games\"\n\
GAME_ID=\"${GAMEID:-umu-game}\"\n\
EXE=\"${1:-}\"\n\
if [[ -z \"${EXE}\" ]]; then\n\
  echo \"Usage: ultima-umu-run <game.exe>\" >&2\n\
  exit 1\n\
fi\n\
exec ultima-winbox umu --game-id \"${GAME_ID}\" --games-dir \"${HOME}/Games\" --exe \"${EXE}\"\n";
    fs::write(&target, script)?;
    Ok(target)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ultima_security_core::policy::AppRuntimeKind;

    #[test]
    fn persists_policies_and_generates_bottle_and_umu_wrappers() {
        let dir = std::env::temp_dir().join("ultima_secpak_store_test");
        let _ = fs::remove_dir_all(&dir);
        let mut store = PolicyStore::load_or_empty(dir.join("policies.json"));
        let pol = AppPermissionPolicy::default_hardened("bottle:freecad-win", AppRuntimeKind::BottlesWine);
        store.upsert(pol.clone()).unwrap();

        let reloaded = PolicyStore::load_or_empty(dir.join("policies.json"));
        assert_eq!(reloaded.all().len(), 1);

        let launcher = write_bottle_hardening(&dir.join("bottles"), "CAD", "cad.exe", &pol).unwrap();
        let text = fs::read_to_string(launcher).unwrap();
        assert!(text.contains("systemd-run"));
        assert!(text.contains("--scope"));
        assert!(text.contains("ultima-winbox"));
        let desktop = fs::read_to_string(dir.join("bottles/ultima-winapp-cad.desktop")).unwrap();
        assert!(desktop.contains("X-Ultima-Runtime=Windows"));

        let umu = write_umu_games_wrapper(&dir.join("bin")).unwrap();
        let umu_text = fs::read_to_string(umu).unwrap();
        assert!(umu_text.contains("ultima-winbox umu"));
        assert!(umu_text.contains("--games-dir \"${HOME}/Games\""));
        assert!(!umu_text.contains("org.ultima.UmuRunner"));

        assert!(store.remove("bottle:freecad-win").unwrap().is_some());
        assert_eq!(PolicyStore::load_or_empty(dir.join("policies.json")).all().len(), 0);
        let _ = fs::remove_dir_all(&dir);
    }
}
