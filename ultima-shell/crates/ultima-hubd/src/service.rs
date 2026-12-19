//! D-Bus services hosted by `ultima-hubd`:
//! 1. `org.freedesktop.Notifications` (spec 1.2): universal capture, actions,
//!    `inline-reply`, `NotificationClosed` / `ActionInvoked` / `NotificationReplied`.
//! 2. `org.ultima.Hub`: snapshot + revision for the panel applet, Reply, InvokeAction,
//!    1-click EDS Confirm, Dismiss, ClearEarlier, DND, Bottles bridge.

use crate::capture::{classify_source, flatpak_app_installed, read_process_info, IncomingNotification};
use crate::eds_client::EdsClient;
use crate::eds_sync::{append_to_outbox, event_from_proposal, future_items, load_outbox_events, CalendarEvent, FutureEventItem};
use crate::persistence::{load_persisted_state, save_persisted_state, PersistedHubState};
use crate::ranker::{
    classify_section, merge_ai_ranking, query_ai_ranker, rank_incoming,
    sort_hub_notifications, AiRankingPayload, HubNotification, HubSection, NotificationClass,
    NotificationSource,
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use zbus::{interface, object_server::SignalContext};

pub const FDO_PATH: &str = "/org/freedesktop/Notifications";
pub const HUB_PATH: &str = "/org/ultima/Hub";
/// `EARLIER` items sent to the applet (the rest stay in history).
pub const SNAPSHOT_EARLIER_LIMIT: usize = 60;
/// Transient notifications show as a banner, then leave the drawer.
pub const TRANSIENT_VISIBLE_SECS: i64 = 30;

/// `NotificationClosed` reasons (spec 1.2).
pub mod close_reason {
    pub const EXPIRED: u32 = 1;
    pub const DISMISSED: u32 = 2;
    pub const CLOSED_BY_CALL: u32 = 3;
}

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
    /// Changes whenever anything the applet shows changes.
    #[serde(default)]
    pub revision: u64,
    /// The Hub currently owns `org.freedesktop.Notifications`.
    #[serde(default)]
    pub capture_active: bool,
    /// The last calendar sync reached Evolution Data Server.
    #[serde(default)]
    pub eds_online: bool,
    #[serde(default)]
    pub generated_at_unix: i64,
}

pub struct HubState {
    next_id: u32,
    dnd_enabled: bool,
    notifications: Vec<HubNotification>,
    store_path: PathBuf,
    outbox_path: PathBuf,
    eds_events: Vec<CalendarEvent>,
    eds_online: bool,
    capture_active: bool,
    revision: u64,
}

impl HubState {
    pub fn load(store_path: PathBuf, outbox_path: PathBuf) -> Self {
        let persisted = load_persisted_state(&store_path);
        Self {
            next_id: persisted.next_id,
            dnd_enabled: persisted.dnd_enabled,
            notifications: persisted.notifications,
            store_path,
            outbox_path,
            eds_events: Vec::new(),
            eds_online: false,
            capture_active: false,
            // Start from the clock so a restarted daemon never repeats a revision.
            revision: chrono::Utc::now().timestamp_millis().max(1) as u64,
        }
    }

    /// Re-read the store, e.g. after taking over from another instance.
    pub fn reload_from_disk(&mut self) {
        let persisted = load_persisted_state(&self.store_path);
        self.next_id = self.next_id.max(persisted.next_id);
        self.dnd_enabled = persisted.dnd_enabled;
        self.notifications = persisted.notifications;
        self.bump();
    }

    pub fn outbox_path(&self) -> PathBuf {
        self.outbox_path.clone()
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn dnd_enabled(&self) -> bool {
        self.dnd_enabled
    }

    pub fn bump(&mut self) {
        self.revision = self.revision.wrapping_add(1);
    }

    pub fn persist(&mut self) {
        self.bump();
        let snap = PersistedHubState {
            next_id: self.next_id,
            dnd_enabled: self.dnd_enabled,
            notifications: self.notifications.clone(),
        };
        if let Err(e) = save_persisted_state(&self.store_path, &snap) {
            tracing::warn!(error = %e, "Failed to persist Hub notification store");
        }
    }

    pub fn set_capture_active(&mut self, active: bool) {
        if self.capture_active != active {
            self.capture_active = active;
            self.bump();
        }
    }

    pub fn set_future(&mut self, eds_events: Vec<CalendarEvent>, online: bool) {
        if self.eds_events != eds_events || self.eds_online != online {
            self.eds_events = eds_events;
            self.eds_online = online;
            self.bump();
        }
    }

    pub fn get(&self, id: u32) -> Option<&HubNotification> {
        self.notifications.iter().find(|n| n.id == id)
    }

    fn get_mut(&mut self, id: u32) -> Option<&mut HubNotification> {
        self.notifications.iter_mut().find(|n| n.id == id)
    }

    /// Store a ranked notification and return its id. `replaces_id` is honoured
    /// only when it names a notification The Hub knows.
    pub fn push(
        &mut self,
        replaces_id: u32,
        incoming: &IncomingNotification,
        ranking: AiRankingPayload,
        source: NotificationSource,
    ) -> u32 {
        let id = if replaces_id > 0 && self.get(replaces_id).is_some() {
            replaces_id
        } else {
            let assigned = self.next_id;
            self.next_id = self.next_id.checked_add(1).unwrap_or(1);
            assigned
        };
        let notif = HubNotification {
            id,
            app_name: incoming.app_name.clone(),
            summary: incoming.summary.clone(),
            body: incoming.body.clone(),
            class: ranking.class,
            base_urgency: ranking.urgency_score,
            effective_score: f32::from(ranking.urgency_score),
            created_at_unix: chrono::Utc::now().timestamp(),
            replied: false,
            confirmed: false,
            dismissed: false,
            inline_reply_supported: incoming.inline_reply,
            proposed_event: ranking.proposed_event,
            source,
            app_icon: incoming.display_icon(),
            desktop_entry: incoming.desktop_entry.clone(),
            urgency: incoming.urgency,
            actions: incoming.actions.clone(),
            has_default_action: incoming.has_default_action,
            reply_placeholder: incoming.reply_placeholder.clone(),
            actioned: false,
            resident: incoming.resident,
            transient: incoming.transient,
            ai_ranked: false,
        };
        self.notifications.retain(|n| n.id != id);
        self.notifications.push(notif);
        self.persist();
        id
    }

    /// Apply a later AI verdict, unless the user already acted on the item.
    pub fn refine(&mut self, id: u32, ranking: AiRankingPayload) {
        let Some(n) = self.get_mut(id) else { return };
        if n.completed() || n.dismissed {
            return;
        }
        n.class = ranking.class;
        n.base_urgency = ranking.urgency_score;
        if n.proposed_event.is_none() {
            n.proposed_event = ranking.proposed_event;
        }
        n.ai_ranked = true;
        self.persist();
    }

    /// Mark dismissed. Returns false for unknown or already dismissed ids.
    pub fn dismiss(&mut self, id: u32) -> bool {
        match self.get_mut(id) {
            Some(n) if !n.dismissed => {
                n.dismissed = true;
                self.persist();
                true
            }
            _ => false,
        }
    }

    pub fn clear_earlier(&mut self) -> Vec<u32> {
        let now = chrono::Utc::now().timestamp();
        let mut cleared = Vec::new();
        for n in &mut self.notifications {
            if !n.dismissed && classify_section(n, now) == HubSection::Earlier {
                n.dismissed = true;
                cleared.push(n.id);
            }
        }
        if !cleared.is_empty() {
            self.persist();
        }
        cleared
    }

    pub fn mark_replied(&mut self, id: u32) {
        if let Some(n) = self.get_mut(id) {
            n.replied = true;
            self.persist();
        }
    }

    pub fn mark_actioned(&mut self, id: u32) {
        if let Some(n) = self.get_mut(id) {
            n.actioned = true;
            self.persist();
        }
    }

    pub fn mark_confirmed(&mut self, id: u32) {
        if let Some(n) = self.get_mut(id) {
            n.confirmed = true;
            self.persist();
        }
    }

    pub fn set_dnd(&mut self, enabled: bool) {
        self.dnd_enabled = enabled;
        self.persist();
    }

    pub fn build_snapshot(&self) -> HubSnapshot {
        let now = chrono::Utc::now().timestamp();
        let mut sorted: Vec<HubNotification> = self
            .notifications
            .iter()
            .filter(|n| !n.dismissed && !(n.transient && now - n.created_at_unix > TRANSIENT_VISIBLE_SECS))
            .cloned()
            .collect();
        sort_hub_notifications(&mut sorted, now);

        let mut counts = HubCounts::default();
        let mut now_today = Vec::new();
        let mut earlier = Vec::new();
        for item in sorted {
            match item.class {
                NotificationClass::Action => counts.messages += 1,
                NotificationClass::Live | NotificationClass::Passive => counts.alerts += 1,
                NotificationClass::System => counts.system += 1,
            }
            counts.all += 1;
            match classify_section(&item, now) {
                HubSection::NowToday => now_today.push(item),
                HubSection::Earlier if earlier.len() < SNAPSHOT_EARLIER_LIMIT => earlier.push(item),
                HubSection::Earlier => {}
            }
        }

        let local_now = chrono::Local::now();
        let mut events = self.eds_events.clone();
        events.extend(load_outbox_events(&self.outbox_path, local_now));
        let future = future_items(&events, local_now);
        counts.future = future.len();

        HubSnapshot {
            dnd_enabled: self.dnd_enabled,
            counts,
            future,
            now_today,
            earlier,
            revision: self.revision,
            capture_active: self.capture_active,
            eds_online: self.eds_online,
            generated_at_unix: now,
        }
    }
}

pub type SharedState = Arc<Mutex<HubState>>;
pub type SharedEds = Arc<tokio::sync::Mutex<EdsClient>>;

pub fn lock(state: &SharedState) -> std::sync::MutexGuard<'_, HubState> {
    // A panic elsewhere must not take notifications down with it.
    state.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Rank instantly, store, then let the AI refine in the background.
pub fn capture(
    state: &SharedState,
    conn: Option<zbus::Connection>,
    replaces_id: u32,
    incoming: IncomingNotification,
    source: NotificationSource,
) -> u32 {
    let instant = rank_incoming(&incoming);
    let id = lock(state).push(replaces_id, &incoming, instant.clone(), source);
    if let Some(conn) = conn {
        let state = state.clone();
        tokio::spawn(async move {
            if let Some(ai) = query_ai_ranker(&conn, &incoming.app_name, &incoming.summary, &incoming.body).await {
                let merged = merge_ai_ranking(&instant, &ai, &incoming);
                if merged != instant {
                    lock(&state).refine(id, merged);
                }
            }
        });
    }
    id
}

async fn sender_pid(conn: &zbus::Connection, header: &zbus::message::Header<'_>) -> Option<u32> {
    let sender = header.sender()?;
    let dbus = zbus::fdo::DBusProxy::new(conn).await.ok()?;
    dbus.get_connection_unix_process_id(zbus::names::BusName::from(sender.clone()))
        .await
        .ok()
}

async fn emit_closed(conn: &zbus::Connection, id: u32, reason: u32) {
    if let Ok(ctxt) = SignalContext::new(conn, FDO_PATH) {
        let _ = FdoNotificationsService::notification_closed(&ctxt, id, reason).await;
    }
}

pub struct FdoNotificationsService {
    pub state: SharedState,
}

#[interface(name = "org.freedesktop.Notifications")]
impl FdoNotificationsService {
    fn get_capabilities(&self) -> Vec<String> {
        ["actions", "body", "body-markup", "body-hyperlinks", "icon-static", "inline-reply", "persistence"]
            .iter()
            .map(|s| s.to_string())
            .collect()
    }

    fn get_server_information(&self) -> (String, String, String, String) {
        (
            "Ultima The Hub".into(),
            "Ultima OS".into(),
            env!("CARGO_PKG_VERSION").into(),
            "1.2".into(),
        )
    }

    #[allow(clippy::too_many_arguments)]
    async fn notify(
        &self,
        #[zbus(connection)] conn: &zbus::Connection,
        #[zbus(header)] header: zbus::message::Header<'_>,
        app_name: &str,
        replaces_id: u32,
        app_icon: &str,
        summary: &str,
        body: &str,
        actions: Vec<String>,
        hints: HashMap<String, zbus::zvariant::OwnedValue>,
        _expire_timeout: i32,
    ) -> u32 {
        let mut incoming = IncomingNotification::from_dbus(app_name, app_icon, summary, body, actions, &hints);
        if incoming.sender_pid.is_none() {
            incoming.sender_pid = sender_pid(conn, &header).await;
        }
        let (cgroup, comm) = incoming.sender_pid.map(read_process_info).unwrap_or((None, None));
        let flatpak = incoming.desktop_entry.as_deref().is_some_and(flatpak_app_installed);
        let source = classify_source(
            &incoming.app_name,
            incoming.desktop_entry.as_deref(),
            cgroup.as_deref(),
            comm.as_deref(),
            flatpak,
        );
        capture(&self.state, Some(conn.clone()), replaces_id, incoming, source)
    }

    async fn close_notification(&self, #[zbus(signal_context)] ctxt: SignalContext<'_>, id: u32) {
        let dismissed = lock(&self.state).dismiss(id);
        if dismissed {
            let _ = Self::notification_closed(&ctxt, id, close_reason::CLOSED_BY_CALL).await;
        }
    }

    #[zbus(signal)]
    async fn notification_closed(ctxt: &SignalContext<'_>, id: u32, reason: u32) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn action_invoked(ctxt: &SignalContext<'_>, id: u32, action_key: &str) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn notification_replied(ctxt: &SignalContext<'_>, id: u32, text: &str) -> zbus::Result<()>;
}

pub struct UltimaHubService {
    pub state: SharedState,
    pub eds: SharedEds,
    pub eds_refresh: Arc<tokio::sync::Notify>,
}

#[interface(name = "org.ultima.Hub")]
impl UltimaHubService {
    fn get_snapshot(&self) -> String {
        let snap = lock(&self.state).build_snapshot();
        serde_json::to_string(&snap).unwrap_or_else(|_| "{}".into())
    }

    /// Cheap change detector: poll this, fetch the snapshot when it moves.
    fn get_revision(&self) -> u64 {
        lock(&self.state).revision()
    }

    /// Send an inline reply. Only works for apps that offered `inline-reply`.
    async fn reply_notification(&self, #[zbus(connection)] conn: &zbus::Connection, id: u32, reply_text: &str) -> bool {
        let text = reply_text.trim();
        let supported = lock(&self.state).get(id).is_some_and(|n| n.inline_reply_supported);
        if !supported || text.is_empty() {
            return false;
        }
        if let Ok(ctxt) = SignalContext::new(conn, FDO_PATH) {
            let _ = FdoNotificationsService::notification_replied(&ctxt, id, text).await;
        }
        lock(&self.state).mark_replied(id);
        true
    }

    /// Invoke one of the app's actions (`default` = the card itself).
    async fn invoke_action(&self, #[zbus(connection)] conn: &zbus::Connection, id: u32, action_key: &str) -> bool {
        let (valid, resident) = match lock(&self.state).get(id) {
            Some(n) => (
                (action_key == "default" && n.has_default_action) || n.actions.iter().any(|a| a.key == action_key),
                n.resident,
            ),
            None => (false, false),
        };
        if !valid {
            return false;
        }
        if let Ok(ctxt) = SignalContext::new(conn, FDO_PATH) {
            let _ = FdoNotificationsService::action_invoked(&ctxt, id, action_key).await;
        }
        lock(&self.state).mark_actioned(id);
        if !resident {
            // The app treats the notification as finished; The Hub keeps it in EARLIER.
            emit_closed(conn, id, close_reason::DISMISSED).await;
        }
        true
    }

    /// 1-click `Confirm (Add … to Future)`: write the proposed event to EDS, or
    /// to the local outbox when EDS is unreachable.
    async fn confirm_calendar_event(&self, id: u32) -> bool {
        let (proposal, outbox) = {
            let guard = lock(&self.state);
            match guard.get(id) {
                Some(n) if !n.confirmed => (n.proposed_event.clone(), guard.outbox_path()),
                _ => return false,
            }
        };
        let Some(proposal) = proposal else { return false };
        let Some((uid, vevent, _event)) = event_from_proposal(&proposal, chrono::Local::now()) else {
            return false;
        };
        let in_eds = self.eds.lock().await.create_event(&vevent).await;
        if !in_eds {
            if let Err(e) = append_to_outbox(&outbox, &vevent) {
                tracing::warn!(error = %e, "could not write the calendar outbox");
                return false;
            }
        }
        tracing::info!(%uid, in_eds, "confirmed Hub proposal as a calendar event");
        lock(&self.state).mark_confirmed(id);
        self.eds_refresh.notify_one();
        true
    }

    async fn dismiss_notification(&self, #[zbus(connection)] conn: &zbus::Connection, id: u32) -> bool {
        let dismissed = lock(&self.state).dismiss(id);
        if dismissed {
            emit_closed(conn, id, close_reason::DISMISSED).await;
        }
        dismissed
    }

    async fn clear_earlier(&self, #[zbus(connection)] conn: &zbus::Connection) -> u32 {
        let cleared = lock(&self.state).clear_earlier();
        for id in &cleared {
            emit_closed(conn, *id, close_reason::DISMISSED).await;
        }
        cleared.len() as u32
    }

    fn set_dnd(&self, enabled: bool) -> bool {
        lock(&self.state).set_dnd(enabled);
        enabled
    }

    fn get_dnd(&self) -> bool {
        lock(&self.state).dnd_enabled()
    }

    /// For Windows apps that cannot reach D-Bus themselves (see also the
    /// bridge inbox folder).
    async fn notify_bottles_bridge(
        &self,
        #[zbus(connection)] conn: &zbus::Connection,
        bottle_name: &str,
        app_name: &str,
        summary: &str,
        body: &str,
    ) -> u32 {
        capture(
            &self.state,
            Some(conn.clone()),
            0,
            bridge_incoming(bottle_name, app_name, summary, body),
            NotificationSource::BottlesWine,
        )
    }
}

/// A Bottles/Wine toast as an incoming notification.
pub fn bridge_incoming(bottle: &str, app_name: &str, summary: &str, body: &str) -> IncomingNotification {
    let mut n = IncomingNotification::from_dbus(
        &format!("{app_name} ({bottle})"),
        "com.usebottles.bottles",
        summary,
        body,
        Vec::new(),
        &HashMap::new(),
    );
    n.desktop_entry = Some("com.usebottles.bottles".into());
    n
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_state(tag: &str) -> HubState {
        let dir = std::env::temp_dir().join(format!("ultima_hub_state_{tag}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        HubState::load(dir.join("notifications.json"), dir.join("outbox.ics"))
    }

    #[test]
    fn push_replace_dismiss_and_snapshot() {
        let mut state = temp_state("push");
        let msg = IncomingNotification::test("Signal", "Alex M.", "Sure, let's meet at 8.");
        let id = state.push(0, &msg, rank_incoming(&msg), NotificationSource::Flatpak);
        let rev = state.revision();

        // Unknown replaces_id gets a fresh id; a known one is replaced in place.
        let other = IncomingNotification::test("AliExpress", "AliExpress", "Package out for delivery");
        let id2 = state.push(999, &other, rank_incoming(&other), NotificationSource::Browser);
        assert_ne!(id2, 999);
        let id3 = state.push(id2, &other, rank_incoming(&other), NotificationSource::Browser);
        assert_eq!(id3, id2);
        assert!(state.revision() > rev);

        let snap = state.build_snapshot();
        assert_eq!(snap.counts.all, 2);
        assert_eq!(snap.counts.messages, 1);
        assert_eq!(snap.counts.alerts, 1);
        assert_eq!(snap.now_today[0].id, id);
        assert!(snap.now_today[0].proposed_event.is_some());

        assert!(state.dismiss(id));
        assert!(!state.dismiss(id));
        assert_eq!(state.build_snapshot().counts.all, 1);
    }

    #[test]
    fn refine_skips_completed_items() {
        let mut state = temp_state("refine");
        let n = IncomingNotification::test("Some App", "Hi", "there");
        let id = state.push(0, &n, rank_incoming(&n), NotificationSource::Native);
        let ai = AiRankingPayload {
            class: NotificationClass::System,
            urgency_score: 70,
            suggested_reply: false,
            proposed_event: None,
        };
        state.refine(id, ai.clone());
        assert_eq!(state.get(id).unwrap().class, NotificationClass::System);
        state.mark_actioned(id);
        state.refine(id, AiRankingPayload { class: NotificationClass::Live, ..ai });
        assert_eq!(state.get(id).unwrap().class, NotificationClass::System);
    }

    #[test]
    fn transient_items_leave_the_drawer() {
        let mut state = temp_state("transient");
        let mut n = IncomingNotification::test("Volume", "Volume", "50%");
        n.transient = true;
        let id = state.push(0, &n, rank_incoming(&n), NotificationSource::Native);
        assert_eq!(state.build_snapshot().counts.all, 1);
        state.get_mut(id).unwrap().created_at_unix -= TRANSIENT_VISIBLE_SECS + 1;
        assert_eq!(state.build_snapshot().counts.all, 0);
    }
}
