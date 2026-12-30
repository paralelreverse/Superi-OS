//! Entry point for `ultima-freezer` (`org.ultima.Freezer` D-Bus service).
//! - Runs a 15-second battery/power & `app.slice` cgroup v2 freeze evaluation loop
//! - Subscribes to system D-Bus `org.freedesktop.login1.Manager::PrepareForSleep(true)`
//!   to thaw ALL frozen cgroups prior to suspend (`systemd#37590` defense)
//! - Reports live frozen counts to Control Dashboard's `AI Freezer` tile & footer.

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use ultima_freezer::cgroup::{
    set_cgroup_freeze, should_freeze, thaw_all_for_sleep, written, TrackedAppCgroup, BUSY_WRITING,
};
use ultima_freezer::focus::Look;
use ultima_freezer::monitor::{
    detect_active_audio_apps, read_battery_power_state, scan_app_slice_cgroups,
};
use ultima_security_core::policy::AppPermissionPolicy;
use zbus::{interface, ConnectionBuilder};

fn default_policy_store_path() -> PathBuf {
    if let Some(xdg) = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from) {
        if xdg.is_absolute() {
            return xdg.join("ultima/security/policies.json");
        }
    }
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/tmp"));
    home.join(".local/share/ultima/security/policies.json")
}

fn load_background_access_map(path: &Path) -> HashMap<String, bool> {
    fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str::<BTreeMap<String, AppPermissionPolicy>>(&s).ok())
        .map(|m| m.into_iter().map(|(k, p)| (k, p.background_access)).collect())
        .unwrap_or_default()
}

#[zbus::proxy(
    interface = "org.freedesktop.login1.Manager",
    default_service = "org.freedesktop.login1",
    default_path = "/org/freedesktop/login1"
)]
trait Login1Manager {
    #[zbus(signal)]
    fn prepare_for_sleep(&self, start: bool) -> zbus::Result<()>;
}

struct FreezerState {
    focus_tracking_online: bool,
    /// Apps with a window.
    windows: BTreeMap<String, Look>,
    background_access_prefs: HashMap<String, bool>,
    tracked: Vec<TrackedAppCgroup>,
}

struct FreezerService {
    state: Arc<Mutex<FreezerState>>,
}

#[interface(name = "org.ultima.Freezer")]
impl FreezerService {
    fn get_frozen_count(&self) -> u32 {
        let guard = self.state.lock().expect("freezer lock");
        guard.tracked.iter().filter(|a| a.frozen).count() as u32
    }

    fn set_background_access(&self, app_id: &str, allowed: bool) -> bool {
        let mut guard = self.state.lock().expect("freezer lock");
        guard
            .background_access_prefs
            .insert(app_id.to_string(), allowed);
        if let Some(app) = guard.tracked.iter_mut().find(|a| a.app_id == app_id) {
            app.background_access = allowed;
            if allowed && app.frozen {
                let _ = set_cgroup_freeze(&app.cgroup_dir, false);
                app.frozen = false;
            }
            return true;
        }
        true
    }

    fn forget_app(&self, app_id: &str) -> bool {
        let mut guard = self.state.lock().expect("freezer lock");
        let before = guard.tracked.len();
        for app in guard.tracked.iter_mut() {
            if app.app_id == app_id && app.frozen {
                let _ = set_cgroup_freeze(&app.cgroup_dir, false);
                app.frozen = false;
            }
        }
        guard.tracked.retain(|a| a.app_id != app_id);
        guard.background_access_prefs.remove(app_id);
        guard.tracked.len() != before
    }

    fn list_tracked_json(&self) -> String {
        let guard = self.state.lock().expect("freezer lock");
        let rows: Vec<serde_json::Value> = guard
            .tracked
            .iter()
            .map(|a| {
                serde_json::json!({
                    "app_id": a.app_id,
                    "frozen": a.frozen,
                    "background_access": a.background_access,
                    "focused": a.focused,
                })
            })
            .collect();
        serde_json::Value::Array(rows).to_string()
    }

    fn thaw_all(&self) -> u32 {
        let mut guard = self.state.lock().expect("freezer lock");
        thaw_all_for_sleep(&mut guard.tracked) as u32
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt()
        .with_env_filter("ultima_freezer=info")
        .init();

    let uid = ultima_security_core::sys::current_uid().unwrap_or_else(|| {
        tracing::warn!("Could not read UID from /proc/self/status; assuming 1000");
        1000
    });
    let policy_path = default_policy_store_path();
    let background_access_prefs = load_background_access_map(&policy_path);
    tracing::info!(
        prefs = background_access_prefs.len(),
        "Loaded persisted background_access preferences"
    );
    let state = Arc::new(Mutex::new(FreezerState {
        focus_tracking_online: false,
        windows: BTreeMap::new(),
        background_access_prefs,
        tracked: Vec::new(),
    }));

    // Who is in front? Asked again if the window manager starts anew.
    let focus_state = state.clone();
    std::thread::spawn(move || loop {
        let tell = |now: BTreeMap<String, Look>| {
            let mut guard = focus_state.lock().expect("freezer lock");
            guard.focus_tracking_online = true;
            for app in &mut guard.tracked {
                let state = now.get(&app.app_id).copied();
                app.window_known |= state.is_some();
                app.focused = state.is_some_and(|l| l.visible);
                if app.focused {
                    app.unfocused_for = Duration::ZERO;
                    if app.frozen {
                        let _ = set_cgroup_freeze(&app.cgroup_dir, false);
                        app.frozen = false;
                    }
                }
            }
            guard.windows = now;
        };
        let why = ultima_freezer::focus::watch(tell);
        {
            let mut guard = focus_state.lock().expect("freezer lock");
            guard.focus_tracking_online = false;
            thaw_all_for_sleep(&mut guard.tracked);
        }
        tracing::warn!("Nobody says which window is in use, so no app is paused: {why:?}");
        std::thread::sleep(Duration::from_secs(20));
    });

    // A paused app cannot save anything, so none may be left behind when the session ends.
    let end_state = state.clone();
    tokio::spawn(async move {
        use tokio::signal::unix::{signal, SignalKind};
        let (Ok(mut term), Ok(mut int)) = (signal(SignalKind::terminate()), signal(SignalKind::interrupt())) else { return };
        tokio::select! { _ = term.recv() => {}, _ = int.recv() => {} }
        thaw_all_for_sleep(&mut end_state.lock().expect("freezer lock").tracked);
        std::process::exit(0);
    });

    // Spawn mandatory system D-Bus PrepareForSleep listener defending against systemd#37590.
    let sleep_state = state.clone();
    tokio::spawn(async move {
        if let Ok(sys_conn) = zbus::Connection::system().await {
            if let Ok(proxy) = Login1ManagerProxy::new(&sys_conn).await {
                if let Ok(mut stream) = proxy.receive_prepare_for_sleep().await {
                    use zbus::export::futures_util::StreamExt;
                    while let Some(sig) = stream.next().await {
                        if let Ok(args) = sig.args() {
                            if args.start {
                                let mut guard = sleep_state.lock().expect("freezer lock");
                                let n = thaw_all_for_sleep(&mut guard.tracked);
                                tracing::info!(thawed = n, "PrepareForSleep(true): thawed all frozen cgroups");
                            }
                        }
                    }
                }
            }
        }
    });

    let _conn = ConnectionBuilder::session()?
        .name("org.ultima.Freezer")?
        .serve_at("/org/ultima/Freezer", FreezerService { state: state.clone() })?
        .build()
        .await?;

    tracing::info!("ultima-freezer listening on org.ultima.Freezer (15s app.slice loop + PrepareForSleep)");

    let mut tick = tokio::time::interval(Duration::from_secs(15));
    loop {
        tick.tick().await;
        let power = read_battery_power_state(Path::new("/sys/class/power_supply"));
        // On mains nothing is paused, so there is nothing to look after either.
        let audio_apps = if power.on_battery { detect_active_audio_apps() } else { Default::default() };
        let scopes = scan_app_slice_cgroups(uid);

        let mut guard = state.lock().expect("freezer lock");
        let focus_online = guard.focus_tracking_online;
        guard.tracked.retain(|a| a.cgroup_dir.exists());
        for (app_id, dir) in scopes {
            if !guard.tracked.iter().any(|a| a.cgroup_dir == dir) {
                let bg = guard
                    .background_access_prefs
                    .get(&app_id)
                    .copied()
                    .unwrap_or(false);
                let window = guard.windows.get(&app_id).copied();
                guard.tracked.push(TrackedAppCgroup {
                    app_id,
                    cgroup_dir: dir,
                    focused: window.is_some_and(|l| l.visible),
                    unfocused_for: Duration::ZERO,
                    estimated_watts: power.total_watts,
                    background_access: bg,
                    active_pipewire_audio: false,
                    active_download: false,
                    window_known: window.is_some(),
                    written: 0,
                    frozen: false,
                });
            }
        }

        for app in guard.tracked.iter_mut() {
            app.estimated_watts = power.total_watts;
            app.active_pipewire_audio = audio_apps.contains(&app.app_id);
            let written = if power.on_battery { written(&app.cgroup_dir) } else { 0 };
            app.active_download = written.saturating_sub(app.written) > BUSY_WRITING;
            app.written = written;
            if power.on_battery && !app.focused && focus_online && !app.active_download && !app.active_pipewire_audio {
                app.unfocused_for += Duration::from_secs(15);
            } else {
                app.unfocused_for = Duration::ZERO;
            }

            if should_freeze(app, power.on_battery, focus_online) && !app.frozen {
                if set_cgroup_freeze(&app.cgroup_dir, true).is_ok() {
                    app.frozen = true;
                    tracing::info!(app_id = %app.app_id, "Frozen idle background app (0% CPU)");
                }
            } else if (!power.on_battery || app.focused || app.active_pipewire_audio) && app.frozen {
                let _ = set_cgroup_freeze(&app.cgroup_dir, false);
                app.frozen = false;
            }
        }
    }
}
