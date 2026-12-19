//! D-Bus services hosted by `ultima-hubd`:
//! 1. `org.freedesktop.Notifications` (universal capture + `NotificationClosed`/`ActionInvoked` signals)
//! 2. `org.ultima.Hub` (snapshot, inline Reply, 1-click EDS Confirm, Dismiss, ClearEarlier, DND, Bottles bridge)

use crate::eds_sync::{confirm_and_inject_event, load_future_events, FutureEventItem};
use crate::persistence::{load_persisted_state, save_persisted_state, PersistedHubState};
use crate::ranker::{
    classify_section, rank_notification_with_fallback, sort_hub_notifications, HubNotification,
    HubSection, NotificationClass, NotificationSource,
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use zbus::{interface, object_server::SignalContext};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct HubCounts {
    pub all: usize,
    pub future: usize,
    pub messages: usize,
    pub alerts: usize,
    pub system: usize,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct HubSnapshot {
    pub dnd_enabled: bool,
    pub counts: HubCounts,
    pub future: Vec<FutureEventItem>,
    pub now_today: Vec<HubNotification>,
    pub earlier: Vec<HubNotification>,
}

pub struct HubState {
    next_id: u32,
    dnd_enabled: bool,
    notifications: Vec<HubNotification>,
    eds_ics_path: PathBuf,
    store_path: PathBuf,
}

impl HubState {
    pub fn load(eds_ics_path: PathBuf, store_path: PathBuf) -> Self {
        let persisted = load_persisted_state(&store_path);
        Self {
            next_id: persisted.next_id,
            dnd_enabled: persisted.dnd_enabled,
            notifications: persisted.notifications,
            eds_ics_path,
            store_path,
        }
    }

    pub fn persist(&self) {
        let snap = PersistedHubState {
            next_id: self.next_id,
            dnd_enabled: self.dnd_enabled,
            notifications: self.notifications.clone(),
        };
        if let Err(e) = save_persisted_state(&self.store_path, &snap) {
            tracing::warn!(error = %e, "Failed to persist Hub notification store");
        }
    }

    pub fn push_ranked(
        &mut self,
        replaces_id: u32,
        app_name: String,
        summary: String,
        body: String,
        ranking: crate::ranker::AiRankingPayload,
        source: NotificationSource,
    ) -> u32 {
        let id = if replaces_id > 0 {
            replaces_id
        } else {
            let assigned = self.next_id;
            self.next_id += 1;
            assigned
        };

        let notif = HubNotification {
            id,
            app_name,
            summary,
            body,
            class: ranking.class,
            base_urgency: ranking.urgency_score,
            effective_score: ranking.urgency_score as f32,
            created_at_unix: chrono::Utc::now().timestamp(),
            replied: false,
            confirmed: false,
            dismissed: false,
            inline_reply_supported: ranking.suggested_reply,
            proposed_event: ranking.proposed_event,
            source,
        };

        self.notifications.retain(|n| n.id != id);
        self.notifications.push(notif);
        self.persist();
        id
    }

    pub fn build_snapshot(&mut self) -> HubSnapshot {
        let now = chrono::Utc::now().timestamp();
        let mut sorted: Vec<HubNotification> = self
            .notifications
            .iter()
            .filter(|n| !n.dismissed)
            .cloned()
            .collect();
        sort_hub_notifications(&mut sorted, now);

        let mut now_today = Vec::new();
        let mut earlier = Vec::new();
        let mut messages = 0;
        let mut alerts = 0;
        let mut system = 0;

        for item in sorted {
            match item.class {
                NotificationClass::Action => messages += 1,
                NotificationClass::Live | NotificationClass::Passive => alerts += 1,
                NotificationClass::System => system += 1,
            }
            match classify_section(&item, now) {
                HubSection::NowToday => now_today.push(item),
                HubSection::Earlier => earlier.push(item),
            }
        }

        let future = load_future_events(&self.eds_ics_path);
        let counts = HubCounts {
            all: now_today.len() + earlier.len(),
            future: future.len(),
            messages,
            alerts,
            system,
        };

        HubSnapshot {
            dnd_enabled: self.dnd_enabled,
            counts,
            future,
            now_today,
            earlier,
        }
    }
}

pub struct FdoNotificationsService {
    pub state: Arc<Mutex<HubState>>,
}

#[interface(name = "org.freedesktop.Notifications")]
impl FdoNotificationsService {
    fn get_capabilities(&self) -> Vec<String> {
        vec![
            "actions".into(),
            "body".into(),
            "body-markup".into(),
            "inline-reply".into(),
            "persistence".into(),
        ]
    }

    fn get_server_information(&self) -> (String, String, String, String) {
        (
            "Ultima The Hub".into(),
            "Ultima OS".into(),
            "0.1.0".into(),
            "1.2".into(),
        )
    }

    #[allow(clippy::too_many_arguments)]
    async fn notify(
        &self,
        app_name: &str,
        replaces_id: u32,
        _app_icon: &str,
        summary: &str,
        body: &str,
        _actions: Vec<String>,
        hints: HashMap<String, zbus::zvariant::OwnedValue>,
        _expire_timeout: i32,
    ) -> u32 {
        let ranking = rank_notification_with_fallback(app_name, summary, body).await;
        let source = if app_name.to_lowercase().contains("wine")
            || app_name.to_lowercase().contains("bottles")
        {
            NotificationSource::BottlesWine
        } else if hints.contains_key("desktop-entry") {
            NotificationSource::Native
        } else {
            NotificationSource::Flatpak
        };

        let mut guard = self.state.lock().expect("hub state lock");
        guard.push_ranked(
            replaces_id,
            app_name.to_string(),
            summary.to_string(),
            body.to_string(),
            ranking,
            source,
        )
    }

    async fn close_notification(
        &self,
        #[zbus(signal_context)] ctxt: SignalContext<'_>,
        id: u32,
    ) {
        {
            let mut guard = self.state.lock().expect("hub state lock");
            if let Some(n) = guard.notifications.iter_mut().find(|n| n.id == id) {
                n.dismissed = true;
                guard.persist();
            }
        }
        let _ = Self::notification_closed(&ctxt, id, 3).await;
    }

    #[zbus(signal)]
    async fn notification_closed(
        ctxt: &SignalContext<'_>,
        id: u32,
        reason: u32,
    ) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn action_invoked(
        ctxt: &SignalContext<'_>,
        id: u32,
        action_key: &str,
    ) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn notification_replied(
        ctxt: &SignalContext<'_>,
        id: u32,
        text: &str,
    ) -> zbus::Result<()>;
}

pub struct UltimaHubService {
    pub state: Arc<Mutex<HubState>>,
}

#[interface(name = "org.ultima.Hub")]
impl UltimaHubService {
    fn get_snapshot(&self) -> String {
        let mut guard = self.state.lock().expect("hub state lock");
        let snap = guard.build_snapshot();
        serde_json::to_string(&snap).unwrap_or_else(|_| "{}".into())
    }

    async fn reply_notification(
        &self,
        #[zbus(connection)] conn: &zbus::Connection,
        id: u32,
        reply_text: &str,
    ) -> bool {
        let found = {
            let mut guard = self.state.lock().expect("hub state lock");
            if let Some(n) = guard.notifications.iter_mut().find(|n| n.id == id) {
                n.replied = true;
                guard.persist();
                true
            } else {
                false
            }
        };
        if found {
            if let Ok(ctxt) = SignalContext::new(conn, "/org/freedesktop/Notifications") {
                let _ = FdoNotificationsService::notification_replied(&ctxt, id, reply_text).await;
                let _ = FdoNotificationsService::action_invoked(&ctxt, id, "inline-reply").await;
            }
        }
        found
    }

    fn confirm_calendar_event(&self, id: u32) -> bool {
        let mut guard = self.state.lock().expect("hub state lock");
        let ics_path = guard.eds_ics_path.clone();
        if let Some(n) = guard.notifications.iter_mut().find(|n| n.id == id) {
            if let Some(prop) = n.proposed_event.clone() {
                if confirm_and_inject_event(&ics_path, &prop).is_ok() {
                    n.confirmed = true;
                    guard.persist();
                    return true;
                }
            }
        }
        false
    }

    fn dismiss_notification(&self, id: u32) -> bool {
        let mut guard = self.state.lock().expect("hub state lock");
        if let Some(n) = guard.notifications.iter_mut().find(|n| n.id == id) {
            n.dismissed = true;
            guard.persist();
            return true;
        }
        false
    }

    fn clear_earlier(&self) -> u32 {
        let now = chrono::Utc::now().timestamp();
        let mut guard = self.state.lock().expect("hub state lock");
        let mut cleared = 0u32;
        for n in &mut guard.notifications {
            if !n.dismissed && classify_section(n, now) == HubSection::Earlier {
                n.dismissed = true;
                cleared += 1;
            }
        }
        if cleared > 0 {
            guard.persist();
        }
        cleared
    }

    fn set_dnd(&self, enabled: bool) -> bool {
        let mut guard = self.state.lock().expect("hub state lock");
        guard.dnd_enabled = enabled;
        guard.persist();
        enabled
    }

    fn get_dnd(&self) -> bool {
        let guard = self.state.lock().expect("hub state lock");
        guard.dnd_enabled
    }

    async fn notify_bottles_bridge(
        &self,
        bottle_name: &str,
        app_name: &str,
        summary: &str,
        body: &str,
    ) -> u32 {
        let label = format!("{app_name} ({bottle_name})");
        let ranking = rank_notification_with_fallback(&label, summary, body).await;
        let mut guard = self.state.lock().expect("hub state lock");
        guard.push_ranked(
            0,
            label,
            summary.to_string(),
            body.to_string(),
            ranking,
            NotificationSource::BottlesWine,
        )
    }
}
