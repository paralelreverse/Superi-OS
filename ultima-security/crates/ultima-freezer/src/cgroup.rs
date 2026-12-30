//! `cgroup v2` freezer policy engine:
//! - Freezes unfocused apps (`background_access == false`) on battery after
//!   >= 10 min unfocused AND >= 0.85 W power draw -> writes `1` to `cgroup.freeze` (0% CPU).
//! - Exempts active PipeWire audio playback, active downloads, and Background grants.
//! - Mandatory pre-sleep thaw (`systemd#37590`) writing `0` to all frozen cgroups
//!   before system suspend.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const IDLE_FREEZE_MIN_UNFOCUSED: Duration = Duration::from_secs(10 * 60);
pub const IDLE_FREEZE_MIN_WATTS: f32 = 0.85;

#[derive(Debug, Clone)]
pub struct TrackedAppCgroup {
    pub app_id: String,
    pub cgroup_dir: PathBuf,
    /// One of its windows can be seen.
    pub focused: bool,
    pub unfocused_for: Duration,
    pub estimated_watts: f32,
    pub background_access: bool,
    pub active_pipewire_audio: bool,
    pub active_download: bool,
    /// One of its windows was seen, so it is known when the person looks at it.
    pub window_known: bool,
    /// What it had written to the disk the last time.
    pub written: u64,
    pub frozen: bool,
}

/// Evaluate whether an unfocused app scope should be frozen to 0% CPU.
/// Requires `focus_tracking_online == true` so an active foreground app is NEVER
/// frozen when compositor focus reporting is unavailable.
pub fn should_freeze(app: &TrackedAppCgroup, on_battery: bool, focus_tracking_online: bool) -> bool {
    if !focus_tracking_online
        || !app.window_known
        || !on_battery
        || app.focused
        || app.background_access
        || app.active_pipewire_audio
        || app.active_download
    {
        return false;
    }
    app.unfocused_for >= IDLE_FREEZE_MIN_UNFOCUSED && app.estimated_watts >= IDLE_FREEZE_MIN_WATTS
}

/// More than this in 15 seconds is a download or something else that must not stop.
pub const BUSY_WRITING: u64 = 300_000;

/// What all processes of the app have written to the disk so far.
pub fn written(cgroup_dir: &Path) -> u64 {
    let mut total = 0;
    let mut todo = vec![cgroup_dir.to_path_buf()];
    while let Some(dir) = todo.pop() {
        for pid in fs::read_to_string(dir.join("cgroup.procs")).unwrap_or_default().lines() {
            let io = fs::read_to_string(format!("/proc/{pid}/io")).unwrap_or_default();
            total += io.lines().find_map(|l| l.strip_prefix("write_bytes: ")).and_then(|n| n.parse::<u64>().ok()).unwrap_or(0);
        }
        todo.extend(fs::read_dir(&dir).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_dir()));
    }
    total
}

pub fn set_cgroup_freeze(cgroup_dir: &PathBuf, freeze: bool) -> std::io::Result<()> {
    let target = cgroup_dir.join("cgroup.freeze");
    fs::write(target, if freeze { "1" } else { "0" })
}

/// Mandatory pre-sleep hook (defends against `systemd#37590`): thaws ALL frozen
/// cgroups immediately when `org.freedesktop.login1.Manager::PrepareForSleep(true)` fires.
pub fn thaw_all_for_sleep(apps: &mut [TrackedAppCgroup]) -> usize {
    let mut thawed = 0;
    for app in apps.iter_mut() {
        if app.frozen {
            let _ = set_cgroup_freeze(&app.cgroup_dir, false);
            app.frozen = false;
            thawed += 1;
        }
    }
    thawed
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_app() -> TrackedAppCgroup {
        TrackedAppCgroup {
            app_id: "org.mozilla.firefox".into(),
            cgroup_dir: PathBuf::from("/tmp/ultima-test-nonexistent-cgroup"),
            focused: false,
            unfocused_for: Duration::from_secs(650),
            estimated_watts: 1.2,
            background_access: false,
            active_pipewire_audio: false,
            active_download: false,
            window_known: true,
            written: 0,
            frozen: false,
        }
    }

    #[test]
    fn freezes_only_after_10m_and_085w_with_focus_tracking_and_respects_exemptions() {
        let mut app = sample_app();
        assert!(!should_freeze(&app, true, false)); // Never freeze when focus tracking offline!
        assert!(should_freeze(&app, true, true));
        assert!(!should_freeze(&app, false, true)); // AC power

        app.active_pipewire_audio = true;
        assert!(!should_freeze(&app, true, true)); // Playing audio exempt
        app.active_pipewire_audio = false;
        app.window_known = false;
        assert!(!should_freeze(&app, true, true)); // Nobody would know when it is needed again
        app.window_known = true;

        app.active_download = true;
        assert!(!should_freeze(&app, true, true)); // Active download exempt
        app.active_download = false;

        app.background_access = true;
        assert!(!should_freeze(&app, true, true)); // Explicit Background Access ON
    }

    #[test]
    fn pre_sleep_hook_thaws_all_frozen_cgroups_preventing_systemd_37590() {
        let mut app = sample_app();
        app.frozen = true;
        let mut list = vec![app];
        let count = thaw_all_for_sleep(&mut list);
        assert_eq!(count, 1);
        assert!(!list[0].frozen);
    }
}
