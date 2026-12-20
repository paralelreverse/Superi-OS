//! Atomic JSON persistence for `ultima-hubd` notifications and DND state
//! (`~/.local/share/ultima/hub/notifications.json`).
//!
//! Dismissed items older than 7 days are pruned, transient notifications are
//! never written, and the history is capped so the file stays small.

use crate::ranker::HubNotification;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

pub const PRUNE_AGE_SECS: i64 = 7 * 24 * 3600;
/// Most notifications kept on disk (newest win).
pub const MAX_STORED: usize = 400;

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
        .unwrap_or_default();
    if state.next_id == 0 {
        state.next_id = 1;
    }
    // Ids must stay unique even if the counter was lost.
    let max_id = state.notifications.iter().map(|n| n.id).max().unwrap_or(0);
    if state.next_id <= max_id {
        state.next_id = max_id.saturating_add(1);
    }
    state
}

/// Drop what should not be kept: old dismissed items, transient items, overflow.
pub fn prune(notifications: &[HubNotification], now_unix: i64) -> Vec<HubNotification> {
    let mut kept: Vec<HubNotification> = notifications
        .iter()
        .filter(|n| !n.transient && !(n.dismissed && now_unix - n.created_at_unix > PRUNE_AGE_SECS))
        .cloned()
        .collect();
    if kept.len() > MAX_STORED {
        kept.sort_by_key(|n| n.created_at_unix);
        let excess = kept.len() - MAX_STORED;
        kept.drain(..excess);
    }
    kept
}

pub fn save_persisted_state(path: &Path, state: &PersistedHubState) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let pruned = PersistedHubState {
        next_id: state.next_id,
        dnd_enabled: state.dnd_enabled,
        notifications: prune(&state.notifications, chrono::Utc::now().timestamp()),
    };
    let tmp = path.with_extension("json.tmp");
    let json = serde_json::to_string_pretty(&pruned).map_err(std::io::Error::other)?;
    fs::write(&tmp, json)?;
    fs::rename(&tmp, path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ranker::{test_notification, NotificationClass};

    #[test]
    fn saves_reloads_and_prunes_old_dismissed_and_transient_notifications() {
        let tmp = std::env::temp_dir().join(format!("ultima_hub_persist_{}.json", std::process::id()));
        let _ = fs::remove_file(&tmp);
        let now = chrono::Utc::now().timestamp();
        let keep = test_notification(1, NotificationClass::Action, 80, 0, now);
        let mut old = test_notification(2, NotificationClass::Passive, 40, PRUNE_AGE_SECS + 100, now);
        old.dismissed = true;
        let mut transient = test_notification(3, NotificationClass::System, 50, 0, now);
        transient.transient = true;
        let state = PersistedHubState {
            next_id: 5,
            dnd_enabled: true,
            notifications: vec![keep, old, transient],
        };
        save_persisted_state(&tmp, &state).unwrap();
        let loaded = load_persisted_state(&tmp);
        assert_eq!(loaded.next_id, 5);
        assert!(loaded.dnd_enabled);
        assert_eq!(loaded.notifications.len(), 1);
        assert_eq!(loaded.notifications[0].id, 1);
        let _ = fs::remove_file(&tmp);
    }

    #[test]
    fn caps_history_and_repairs_the_id_counter() {
        let now = 1_800_000_000;
        let many: Vec<_> = (0..(MAX_STORED as u32 + 10))
            .map(|i| test_notification(i + 1, NotificationClass::Passive, 50, i64::from(1000 - i), now))
            .collect();
        let kept = prune(&many, now);
        assert_eq!(kept.len(), MAX_STORED);
        assert!(kept.iter().all(|n| n.id > 10), "the oldest items go first");

        let tmp = std::env::temp_dir().join(format!("ultima_hub_ids_{}.json", std::process::id()));
        let state = PersistedHubState { next_id: 2, dnd_enabled: false, notifications: kept };
        fs::write(&tmp, serde_json::to_string(&state).unwrap()).unwrap();
        assert_eq!(load_persisted_state(&tmp).next_id, MAX_STORED as u32 + 11);
        let _ = fs::remove_file(&tmp);
    }

    #[test]
    fn reads_stores_written_before_the_new_fields() {
        let old_json = r#"{"next_id":3,"dnd_enabled":false,"notifications":[{"id":2,"app_name":"Slack","summary":"s","body":"b","class":"Action","base_urgency":80,"effective_score":80.0,"created_at_unix":1,"replied":false,"confirmed":false,"dismissed":false,"inline_reply_supported":true,"proposed_event":{"title":"Meet","time_label":"20:00","button_label":"Confirm"},"source":"Native"}]}"#;
        let state: PersistedHubState = serde_json::from_str(old_json).unwrap();
        assert_eq!(state.notifications[0].urgency, 1);
        assert!(state.notifications[0].proposed_event.as_ref().unwrap().date.is_none());
    }
}
