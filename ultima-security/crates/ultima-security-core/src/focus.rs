//! Compositor focus snapshot & `/proc/<pid>/cgroup` scope resolver shared by
//! `ultima-perm-guard` and `ultima-freezer`.

use serde::{Deserialize, Serialize};
use std::fs;
use std::path::Path;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FocusSnapshot {
    /// Must be `true` (actively updated by compositor/D-Bus) before `ultima-freezer`
    /// may freeze any unfocused background app.
    pub tracking_online: bool,
    pub focused_app_id: Option<String>,
    pub focused_scope: Option<String>,
    pub updated_at_unix: i64,
}

/// Extract the `app.slice` systemd scope name from `/proc/<pid>/cgroup` contents.
pub fn parse_scope_from_proc_cgroup(cgroup_text: &str) -> Option<String> {
    for line in cgroup_text.lines() {
        let path = line.rsplit(':').next().unwrap_or("");
        for segment in path.split('/') {
            if segment.ends_with(".scope") {
                return Some(segment.to_string());
            }
        }
    }
    None
}

pub fn resolve_scope_from_pid(pid: u32) -> Option<String> {
    let raw = fs::read_to_string(format!("/proc/{pid}/cgroup")).ok()?;
    parse_scope_from_proc_cgroup(&raw)
}

pub fn load_focus_snapshot(path: &Path) -> FocusSnapshot {
    fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

pub fn save_focus_snapshot(path: &Path, snap: &FocusSnapshot) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, serde_json::to_string(snap).unwrap_or_default())?;
    fs::rename(&tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_flatpak_and_bottle_scope_from_proc_cgroup() {
        let cgroup = "0::/user.slice/user-1000.slice/user@1000.service/app.slice/app-flatpak-org.mozilla.firefox-4821.scope\n";
        assert_eq!(
            parse_scope_from_proc_cgroup(cgroup).as_deref(),
            Some("app-flatpak-org.mozilla.firefox-4821.scope")
        );
    }
}
