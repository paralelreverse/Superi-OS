//! Atomic JSON persistence for `ultima-hubd` notifications and DND state
//! (`~/.local/share/ultima/hub/notifications.json`), pruning dismissed items > 7 days old.

use crate::ranker::HubNotification;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

const PRUNE_AGE_SECS: i64 = 7 * 24 * 3600;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PersistedHubState {
    pub next_id: u32,
    pub dnd_enabled: bool,
    pub notifications: Vec<HubNotification>,
}

pub fn default_hub_store_path() -> PathBuf {
    dirs::data_local_dir()
        .unwrap_or_else(|| PathBuf::from("/tmp"))
        .join("ultima/hub/notifications.json")
}

pub fn default_bottles_bridge_inbox() -> PathBuf {
    dirs::data_local_dir()
        .unwrap_or_else(|| PathBuf::from("/tmp"))
        .join("ultima/hub/bridge-inbox")
}

pub fn load_persisted_state(path: &Path) -> PersistedHubState {
    let mut state: PersistedHubState = fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_else(|| PersistedHubState {
            next_id: 1,
            dnd_enabled: false,
            notifications: Vec::new(),
        });
    if state.next_id == 0 {
        state.next_id = 1;
    }
    state
}

pub fn save_persisted_state(path: &Path, state: &PersistedHubState) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let now = chrono::Utc::now().timestamp();
    let pruned = PersistedHubState {
        next_id: state.next_id,
        dnd_enabled: state.dnd_enabled,
        notifications: state
            .notifications
            .iter()
            .filter(|n| !(n.dismissed && now - n.created_at_unix > PRUNE_AGE_SECS))
            .cloned()
            .collect(),
    };
    let tmp = path.with_extension("json.tmp");
    let json = serde_json::to_string_pretty(&pruned).unwrap_or_else(|_| "{}".into());
    fs::write(&tmp, json)?;
    fs::rename(&tmp, path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ranker::{NotificationClass, NotificationSource};

    #[test]
    fn saves_reloads_and_prunes_old_dismissed_notifications() {
        let tmp = std::env::temp_dir().join("ultima_hub_persist_test.json");
        let _ = fs::remove_file(&tmp);
        let now = chrono::Utc::now().timestamp();
        let state = PersistedHubState {
            next_id: 5,
            dnd_enabled: true,
            notifications: vec![
                HubNotification {
                    id: 1,
                    app_name: "Slack".into(),
                    summary: "Design".into(),
                    body: "New comment".into(),
                    class: NotificationClass::Action,
                    base_urgency: 80,
                    effective_score: 80.0,
                    created_at_unix: now,
                    replied: false,
                    confirmed: false,
                    dismissed: false,
                    inline_reply_supported: true,
                    proposed_event: None,
                    source: NotificationSource::Native,
                },
                HubNotification {
                    id: 2,
                    app_name: "Old".into(),
                    summary: "Old".into(),
                    body: "Expired".into(),
                    class: NotificationClass::Passive,
                    base_urgency: 40,
                    effective_score: 0.0,
                    created_at_unix: now - PRUNE_AGE_SECS - 100,
                    replied: false,
                    confirmed: false,
                    dismissed: true,
                    inline_reply_supported: false,
                    proposed_event: None,
                    source: NotificationSource::Native,
                },
            ],
        };
        save_persisted_state(&tmp, &state).unwrap();
        let loaded = load_persisted_state(&tmp);
        assert_eq!(loaded.next_id, 5);
        assert!(loaded.dnd_enabled);
        assert_eq!(loaded.notifications.len(), 1);
        assert_eq!(loaded.notifications[0].id, 1);
        let _ = fs::remove_file(&tmp);
    }
}
