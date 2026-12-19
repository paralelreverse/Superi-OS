//! Entry point for `ultima-secpakd` (`org.ultima.Secpak` session D-Bus service).
//! Automatically sweeps & watches Flatpak install directories, persists unified
//! Flatpak + Bottles/Wine policies, and generates `~/Games`-only `ultima-umu-run`.

use notify::{RecommendedWatcher, RecursiveMode, Watcher};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use ultima_secpakd::auditor::generate_per_app_override;
use ultima_secpakd::overrides::{
    default_override_backup_dir, default_preexisting_apps_path, write_managed_override,
    OverrideWrite, PreexistingApps,
};
use ultima_secpakd::store::{
    default_policy_store_path, write_bottle_hardening, write_umu_games_wrapper, PolicyStore,
};
use ultima_secpakd::watcher::{
    discover_installed_flatpaks, flatpak_app_roots, sweep_installed_flatpaks, SweepMode,
};
use ultima_security_core::policy::{AppPermissionPolicy, AppRuntimeKind, StoragePreset};
use ultima_security_core::validate::{
    is_safe_flatpak_fs_entry, is_valid_flatpak_app_id, is_valid_policy_app_id,
};
use zbus::{interface, ConnectionBuilder};

struct SecpakService {
    overrides_dir: PathBuf,
    backup_dir: PathBuf,
    bottles_meta_dir: PathBuf,
    store: Arc<Mutex<PolicyStore>>,
}

/// Reject policies whose app ID or custom folder could escape a file path or inject
/// extra keys into an override file.
fn policy_is_acceptable(pol: &AppPermissionPolicy, must_be_flatpak: bool) -> bool {
    let id_ok = if must_be_flatpak {
        is_valid_flatpak_app_id(&pol.app_id)
    } else {
        is_valid_policy_app_id(&pol.app_id)
    };
    let folder_ok = match &pol.storage_preset {
        StoragePreset::CustomFolder(path) => is_safe_flatpak_fs_entry(path),
        _ => true,
    };
    if !(id_ok && folder_ok) {
        tracing::warn!(app_id = ?pol.app_id, "Rejected policy with unsafe app ID or folder");
    }
    id_ok && folder_ok
}

impl SecpakService {
    /// Explicit requests from Settings may replace a user-written override, after backing it up.
    fn write_override(&self, app_id: &str, text: &str) -> bool {
        match write_managed_override(&self.overrides_dir, &self.backup_dir, app_id, text, true) {
            Ok(OverrideWrite::Written) => true,
            Ok(OverrideWrite::SkippedUserOwned) => false,
            Err(err) => {
                tracing::warn!(%app_id, %err, "Could not write Flatpak override");
                false
            }
        }
    }
}

#[interface(name = "org.ultima.Secpak")]
impl SecpakService {
    fn audit_all_installed(&self) -> u32 {
        let mut guard = self.store.lock().expect("secpak store lock");
        sweep_installed_flatpaks(
            &self.overrides_dir,
            &self.backup_dir,
            &mut guard,
            SweepMode::UserRequested,
        ) as u32
    }

    fn audit_and_harden(&self, app_id: &str, metadata_ini: &str) -> bool {
        if !is_valid_flatpak_app_id(app_id) {
            tracing::warn!(?app_id, "Rejected invalid Flatpak app ID");
            return false;
        }
        let mut guard = self.store.lock().expect("secpak store lock");
        let pol = guard
            .get(app_id)
            .cloned()
            .unwrap_or_else(|| AppPermissionPolicy::default_hardened(app_id, AppRuntimeKind::Flatpak));
        let override_text = generate_per_app_override(metadata_ini, &pol);
        let ok = self.write_override(app_id, &override_text);
        if ok {
            let _ = guard.upsert(pol);
        }
        ok
    }

    fn apply_policy_json(&self, metadata_ini: &str, policy_json: &str) -> bool {
        let Ok(pol) = serde_json::from_str::<AppPermissionPolicy>(policy_json) else {
            return false;
        };
        if !policy_is_acceptable(&pol, true) {
            return false;
        }
        let override_text = generate_per_app_override(metadata_ini, &pol);
        let ok = self.write_override(&pol.app_id, &override_text);
        if ok {
            let mut guard = self.store.lock().expect("secpak store lock");
            let _ = guard.upsert(pol);
        }
        ok
    }

    fn apply_bottle_policy_json(
        &self,
        bottle_name: &str,
        exe_name: &str,
        policy_json: &str,
    ) -> String {
        let Ok(pol) = serde_json::from_str::<AppPermissionPolicy>(policy_json) else {
            return String::new();
        };
        if !policy_is_acceptable(&pol, false) {
            return String::new();
        }
        let mut guard = self.store.lock().expect("secpak store lock");
        let _ = guard.upsert(pol.clone());
        write_bottle_hardening(&self.bottles_meta_dir, bottle_name, exe_name, &pol)
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_default()
    }

    fn toggle_compat_persist(&self, app_id: &str, metadata_ini: &str, enabled: bool) -> bool {
        if !is_valid_flatpak_app_id(app_id) {
            tracing::warn!(?app_id, "Rejected invalid Flatpak app ID");
            return false;
        }
        let mut guard = self.store.lock().expect("secpak store lock");
        let mut pol = guard
            .get(app_id)
            .cloned()
            .unwrap_or_else(|| AppPermissionPolicy::default_hardened(app_id, AppRuntimeKind::Flatpak));
        pol.persist_compat_reset = enabled;
        let override_text = generate_per_app_override(metadata_ini, &pol);
        let ok = self.write_override(app_id, &override_text);
        if ok {
            let _ = guard.upsert(pol);
        }
        ok
    }

    fn list_policies(&self) -> String {
        let guard = self.store.lock().expect("secpak store lock");
        serde_json::to_string(&guard.all()).unwrap_or_else(|_| "[]".into())
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt()
        .with_env_filter("ultima_secpakd=info")
        .init();

    let data_local = dirs::data_local_dir().unwrap_or_else(|| PathBuf::from("/tmp"));
    let overrides_dir = data_local.join("flatpak/overrides");
    let backup_dir = default_override_backup_dir();
    let bottles_meta_dir = data_local.join("ultima/security/bottles");
    let bin_dir = dirs::home_dir()
        .unwrap_or_else(|| PathBuf::from("/tmp"))
        .join(".local/bin");

    // Ensure hardened ~/Games-only UMU launcher wrapper is present.
    let _ = write_umu_games_wrapper(&bin_dir);

    let store = Arc::new(Mutex::new(PolicyStore::load_or_empty(
        default_policy_store_path(),
    )));

    // Apps already installed the first time secpakd runs are recorded and left alone by
    // automatic sweeps; only apps installed afterwards are hardened without asking.
    let preexisting = PreexistingApps::load_or_record(
        &default_preexisting_apps_path(),
        &discover_installed_flatpaks(&flatpak_app_roots()),
    );

    // Startup sweep of existing Flatpaks
    {
        let mut guard = store.lock().expect("secpak store lock");
        let count = sweep_installed_flatpaks(
            &overrides_dir,
            &backup_dir,
            &mut guard,
            SweepMode::Automatic(&preexisting),
        );
        tracing::info!(count, "Startup Flatpak Secpak audit complete");
    }

    // Watch Flatpak install roots for newly installed apps
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<()>();
    let mut watcher: Option<RecommendedWatcher> = notify::recommended_watcher(move |res: Result<notify::Event, notify::Error>| {
        if res.is_ok() {
            let _ = tx.send(());
        }
    })
    .ok();
    if let Some(ref mut w) = watcher {
        for root in flatpak_app_roots() {
            if root.exists() {
                let _ = w.watch(&root, RecursiveMode::NonRecursive);
            }
        }
    }

    let svc = SecpakService {
        overrides_dir: overrides_dir.clone(),
        backup_dir: backup_dir.clone(),
        bottles_meta_dir,
        store: store.clone(),
    };

    let _conn = ConnectionBuilder::session()?
        .name("org.ultima.Secpak")?
        .serve_at("/org/ultima/Secpak", svc)?
        .build()
        .await?;

    tracing::info!("ultima-secpakd listening on org.ultima.Secpak");

    // Debounced re-sweep whenever a Flatpak install directory changes
    while rx.recv().await.is_some() {
        tokio::time::sleep(Duration::from_secs(2)).await;
        while rx.try_recv().is_ok() {}
        let mut guard = store.lock().expect("secpak store lock");
        let count = sweep_installed_flatpaks(
            &overrides_dir,
            &backup_dir,
            &mut guard,
            SweepMode::Automatic(&preexisting),
        );
        tracing::info!(count, "Re-audited Flatpak installs after filesystem event");
    }

    Ok(())
}
