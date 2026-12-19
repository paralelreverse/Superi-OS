//! Entry point for `ultima-secpakd` (`org.ultima.Secpak` session D-Bus service).
//! Automatically sweeps & watches Flatpak install directories, persists unified
//! Flatpak + Bottles/Wine policies, and generates `~/Games`-only `ultima-umu-run`.

use notify::{RecommendedWatcher, RecursiveMode, Watcher};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use ultima_secpakd::auditor::generate_per_app_override;
use ultima_secpakd::store::{
    default_policy_store_path, write_bottle_hardening, write_umu_games_wrapper, PolicyStore,
};
use ultima_secpakd::watcher::{flatpak_app_roots, sweep_installed_flatpaks};
use ultima_security_core::policy::{AppPermissionPolicy, AppRuntimeKind};
use zbus::{interface, ConnectionBuilder};

struct SecpakService {
    overrides_dir: PathBuf,
    bottles_meta_dir: PathBuf,
    store: Arc<Mutex<PolicyStore>>,
}

#[interface(name = "org.ultima.Secpak")]
impl SecpakService {
    fn audit_all_installed(&self) -> u32 {
        let mut guard = self.store.lock().expect("secpak store lock");
        sweep_installed_flatpaks(&self.overrides_dir, &mut guard) as u32
    }

    fn audit_and_harden(&self, app_id: &str, metadata_ini: &str) -> bool {
        let mut guard = self.store.lock().expect("secpak store lock");
        let pol = guard
            .get(app_id)
            .cloned()
            .unwrap_or_else(|| AppPermissionPolicy::default_hardened(app_id, AppRuntimeKind::Flatpak));
        let override_text = generate_per_app_override(metadata_ini, &pol);
        if std::fs::create_dir_all(&self.overrides_dir).is_err() {
            return false;
        }
        let ok = std::fs::write(self.overrides_dir.join(app_id), override_text).is_ok();
        if ok {
            let _ = guard.upsert(pol);
        }
        ok
    }

    fn apply_policy_json(&self, metadata_ini: &str, policy_json: &str) -> bool {
        let Ok(pol) = serde_json::from_str::<AppPermissionPolicy>(policy_json) else {
            return false;
        };
        let override_text = generate_per_app_override(metadata_ini, &pol);
        if std::fs::create_dir_all(&self.overrides_dir).is_err() {
            return false;
        }
        let ok = std::fs::write(self.overrides_dir.join(&pol.app_id), override_text).is_ok();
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
        let mut guard = self.store.lock().expect("secpak store lock");
        let _ = guard.upsert(pol.clone());
        write_bottle_hardening(&self.bottles_meta_dir, bottle_name, exe_name, &pol)
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_default()
    }

    fn toggle_compat_persist(&self, app_id: &str, metadata_ini: &str, enabled: bool) -> bool {
        let mut guard = self.store.lock().expect("secpak store lock");
        let mut pol = guard
            .get(app_id)
            .cloned()
            .unwrap_or_else(|| AppPermissionPolicy::default_hardened(app_id, AppRuntimeKind::Flatpak));
        pol.persist_compat_reset = enabled;
        let override_text = generate_per_app_override(metadata_ini, &pol);
        if std::fs::create_dir_all(&self.overrides_dir).is_err() {
            return false;
        }
        let ok = std::fs::write(self.overrides_dir.join(app_id), override_text).is_ok();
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
    let bottles_meta_dir = data_local.join("ultima/security/bottles");
    let bin_dir = dirs::home_dir()
        .unwrap_or_else(|| PathBuf::from("/tmp"))
        .join(".local/bin");

    // Ensure hardened ~/Games-only UMU launcher wrapper is present.
    let _ = write_umu_games_wrapper(&bin_dir);

    let store = Arc::new(Mutex::new(PolicyStore::load_or_empty(
        default_policy_store_path(),
    )));

    // Startup sweep of existing Flatpaks
    {
        let mut guard = store.lock().expect("secpak store lock");
        let count = sweep_installed_flatpaks(&overrides_dir, &mut guard);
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
        let count = sweep_installed_flatpaks(&overrides_dir, &mut guard);
        tracing::info!(count, "Re-audited Flatpak installs after filesystem event");
    }

    Ok(())
}
