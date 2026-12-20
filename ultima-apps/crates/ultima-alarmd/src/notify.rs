//! Desktop notifications for ringing alarms and timers, with Snooze / Dismiss actions.

use futures_util::StreamExt;
use std::collections::HashMap;
use tokio::sync::mpsc;
use ultima_alarmd::model::{RingKind, RingingItem};
use ultima_alarmd::CLOCK_APP_ID;
use zbus::zvariant::Value;
use zbus::Connection;

#[zbus::proxy(
    interface = "org.freedesktop.Notifications",
    default_service = "org.freedesktop.Notifications",
    default_path = "/org/freedesktop/Notifications",
    gen_blocking = false
)]
trait Notifications {
    #[allow(clippy::too_many_arguments)]
    fn notify(
        &self,
        app_name: &str,
        replaces_id: u32,
        app_icon: &str,
        summary: &str,
        body: &str,
        actions: &[&str],
        hints: HashMap<&str, Value<'_>>,
        expire_timeout: i32,
    ) -> zbus::Result<u32>;

    fn close_notification(&self, id: u32) -> zbus::Result<()>;

    #[zbus(signal)]
    fn action_invoked(&self, id: u32, action_key: String) -> zbus::Result<()>;

    #[zbus(signal)]
    fn notification_closed(&self, id: u32, reason: u32) -> zbus::Result<()>;
}

/// What the user did with one of our notifications, resolved to a ringing item id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UserAction {
    Snooze(String),
    Dismiss(String),
}

/// `NotificationClosed` reason: dismissed by the user.
const CLOSED_BY_USER: u32 = 2;

pub struct Notifier {
    proxy: NotificationsProxy<'static>,
    /// notification id -> ringing item
    shown: HashMap<u32, RingingItem>,
}

impl Notifier {
    /// Connects to the notification server and forwards our notifications' raw events
    /// (id, action key or `None` for "closed by user") into `events`.
    pub async fn new(conn: &Connection, events: mpsc::Sender<(u32, Option<String>)>) -> zbus::Result<Self> {
        let proxy = NotificationsProxy::new(conn).await?;
        let mut invoked = proxy.receive_action_invoked().await?;
        let mut closed = proxy.receive_notification_closed().await?;
        let invoked_events = events.clone();
        tokio::spawn(async move {
            while let Some(signal) = invoked.next().await {
                if let Ok(args) = signal.args() {
                    let _ = invoked_events
                        .send((*args.id(), Some(args.action_key().clone())))
                        .await;
                }
            }
        });
        tokio::spawn(async move {
            while let Some(signal) = closed.next().await {
                if let Ok(args) = signal.args() {
                    if *args.reason() == CLOSED_BY_USER {
                        let _ = events.send((*args.id(), None)).await;
                    }
                }
            }
        });
        Ok(Self {
            proxy,
            shown: HashMap::new(),
        })
    }

    /// Maps a raw notification event to an action on the ringing item it belongs to.
    pub fn resolve(&mut self, id: u32, action: Option<&str>) -> Option<UserAction> {
        let item = self.shown.get(&id)?;
        let resolved = match action {
            Some("snooze") => UserAction::Snooze(item.id.clone()),
            // The body click snoozes when snoozing is possible, like the Clock app.
            Some("default") if item.snooze_minutes.is_some() => UserAction::Snooze(item.id.clone()),
            Some("default" | "dismiss") | None => UserAction::Dismiss(item.id.clone()),
            Some(_) => return None,
        };
        self.shown.remove(&id);
        Some(resolved)
    }

    /// Shows notifications for newly ringing items and closes those that stopped.
    pub async fn sync(&mut self, ringing: &[RingingItem]) {
        let stale: Vec<u32> = self
            .shown
            .iter()
            .filter(|(_, shown)| !ringing.iter().any(|item| same_item(item, shown)))
            .map(|(id, _)| *id)
            .collect();
        for id in stale {
            self.shown.remove(&id);
            let _ = self.proxy.close_notification(id).await;
        }
        for item in ringing {
            if self.shown.values().any(|shown| same_item(item, shown)) {
                continue;
            }
            match self.show(item).await {
                Ok(id) => {
                    self.shown.insert(id, item.clone());
                }
                Err(error) => tracing::warn!(%error, "failed to show alarm notification"),
            }
        }
    }

    async fn show(&self, item: &RingingItem) -> zbus::Result<u32> {
        let (summary, body) = notification_text(item);
        let snooze_label = item
            .snooze_minutes
            .map(|minutes| format!("Snooze {minutes} min"));
        let mut actions: Vec<&str> = Vec::new();
        match item.kind {
            RingKind::Alarm => {
                // Clicking the notification body does what its first button does.
                if let Some(label) = &snooze_label {
                    actions.extend(["default", label.as_str()]);
                } else {
                    actions.extend(["default", "Dismiss"]);
                }
                if let Some(label) = &snooze_label {
                    actions.extend(["snooze", label.as_str()]);
                }
                actions.extend(["dismiss", "Dismiss"]);
            }
            RingKind::Timer => actions.extend(["default", "Stop", "dismiss", "Stop"]),
        }
        let mut hints: HashMap<&str, Value<'_>> = HashMap::new();
        hints.insert("urgency", Value::U8(2));
        hints.insert("category", Value::from("alarm"));
        hints.insert("desktop-entry", Value::from(CLOCK_APP_ID));
        hints.insert("resident", Value::Bool(true));
        hints.insert("suppress-sound", Value::Bool(true));
        self.proxy
            .notify("Ultima Clock", 0, CLOCK_APP_ID, &summary, &body, &actions, hints, 0)
            .await
    }
}

fn same_item(a: &RingingItem, b: &RingingItem) -> bool {
    a.kind == b.kind && a.id == b.id && a.since == b.since
}

fn notification_text(item: &RingingItem) -> (String, String) {
    match item.kind {
        RingKind::Alarm => {
            let body = if item.label.is_empty() {
                item.time.clone()
            } else {
                format!("{} · {}", item.time, item.label)
            };
            ("Alarm".to_owned(), body)
        }
        RingKind::Timer => {
            let body = if item.label.is_empty() {
                "Time is up".to_owned()
            } else {
                item.label.clone()
            };
            ("Timer finished".to_owned(), body)
        }
    }
}
