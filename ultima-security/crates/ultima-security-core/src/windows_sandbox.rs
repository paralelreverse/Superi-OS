//! Isolated Windows Compatibility layer helpers (§3.4):
//! 1. Desktop Windows Software -> Bottles (v67+ Eagle Analyzer) with per-app isolated prefix,
//!    zero default `~/` mapping, and dedicated systemd `cgroup v2` scope for live network kill switch.
//! 2. Windows Games -> Proton / `umu-launcher` strictly sandboxed to `~/Games` ONLY
//!    (`--nofilesystem=home`, `--filesystem=~/Games`) to prevent anti-cheat/DRM snooping.

use crate::policy::{AppPermissionPolicy, StoragePreset};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BottleIsolationSpec {
    pub bottle_name: String,
    pub systemd_scope_unit: String,
    pub expose_home_dir: bool,
    pub expose_z_root: bool,
    pub eagle_analyzer: bool,
    pub scoped_binds: Vec<String>,
    pub network_enabled: bool,
}

/// Generate an isolated per-app Bottle spec inheriting Ultima's permission matrix.
pub fn generate_bottle_isolation_spec(
    bottle_name: &str,
    policy: &AppPermissionPolicy,
) -> BottleIsolationSpec {
    let slug: String = bottle_name
        .to_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();

    let (expose_home_dir, scoped_binds) = match &policy.storage_preset {
        StoragePreset::NoFiles => (false, Vec::new()),
        StoragePreset::MusicRo => (false, vec!["xdg-music:ro".into()]),
        StoragePreset::MusicRw => (false, vec!["xdg-music:rw".into()]),
        StoragePreset::MediaRo => (false, vec!["xdg-pictures:ro".into(), "xdg-videos:ro".into()]),
        StoragePreset::CustomFolder(dir) => (false, vec![dir.clone()]),
        StoragePreset::FullHome => (true, vec!["home".into()]),
    };

    BottleIsolationSpec {
        bottle_name: bottle_name.to_string(),
        systemd_scope_unit: format!("app-ultima-bottle-{slug}.scope"),
        expose_home_dir,
        expose_z_root: false,
        eagle_analyzer: true,
        scoped_binds,
        network_enabled: policy.network_enabled,
    }
}

/// Build the `systemd-run --user --scope` wrapper args launching a Bottles Windows app
/// inside its own `cgroup v2` scope so `ultima-perm-guard` can toggle internet live via `nftables`.
pub fn build_bottle_scoped_launch_args(spec: &BottleIsolationSpec, exe_name: &str) -> Vec<String> {
    vec![
        "systemd-run".into(),
        "--user".into(),
        "--scope".into(),
        format!("--unit={}", spec.systemd_scope_unit),
        "bottles-cli".into(),
        "run".into(),
        "-b".into(),
        spec.bottle_name.clone(),
        "-p".into(),
        exe_name.to_string(),
    ]
}

/// Build the hardened anti-DRM-snooping sandbox command for Proton / `umu-launcher` games:
/// restricts filesystem access strictly to `~/Games` (blocking `~/Documents`, `~/.ssh`, browsers).
pub fn build_umu_game_sandbox_args(
    game_id: &str,
    exe_path: &str,
    games_dir: &str,
) -> Vec<String> {
    vec![
        "flatpak".into(),
        "run".into(),
        "--nofilesystem=home".into(),
        format!("--filesystem={games_dir}"),
        "--env=PROTON_VERB=waitforexitandrun".into(),
        format!("--env=GAMEID={game_id}"),
        "org.ultima.UmuRunner".into(),
        "umu-run".into(),
        exe_path.to_string(),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::policy::AppRuntimeKind;

    #[test]
    fn bottle_isolation_disables_home_and_z_drive_and_assigns_cgroup_scope() {
        let pol = AppPermissionPolicy::default_hardened("bottle:photoshop", AppRuntimeKind::BottlesWine);
        let spec = generate_bottle_isolation_spec("Photo Editor", &pol);
        assert!(!spec.expose_home_dir);
        assert!(!spec.expose_z_root);
        assert!(spec.eagle_analyzer);
        assert_eq!(spec.systemd_scope_unit, "app-ultima-bottle-photo-editor.scope");
        let args = build_bottle_scoped_launch_args(&spec, "editor.exe");
        assert!(args.iter().any(|a| a == "--unit=app-ultima-bottle-photo-editor.scope"));
    }

    #[test]
    fn umu_game_sandbox_restricts_access_strictly_to_games_dir() {
        let args = build_umu_game_sandbox_args("umu-1234", "/home/alex/Games/demo/game.exe", "~/Games");
        assert!(args.contains(&"--nofilesystem=home".to_string()));
        assert!(args.contains(&"--filesystem=~/Games".to_string()));
        assert!(!args.iter().any(|a| a.contains(".ssh") || a.contains("Documents")));
    }
}
