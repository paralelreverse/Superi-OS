// SPDX-License-Identifier: GPL-3.0-only

//! Client of the `ultima-alarmd` daemon (`org.ultima.Alarms`), which stores the alarms
//! and rings them even when this window is closed. The wire format is documented in
//! `ultima-apps/crates/ultima-alarmd/README.md`.

use crate::alarms::{Alarm, AlarmDay};
use cosmic::iced::{
    Subscription,
    futures::{SinkExt, StreamExt, channel::mpsc::Sender, stream as fstream},
    stream,
};
use serde::{Deserialize, Serialize};
use std::any::TypeId;

#[zbus::proxy(
    interface = "org.ultima.Alarms",
    default_service = "org.ultima.Alarms",
    default_path = "/org/ultima/Alarms",
    gen_blocking = false
)]
pub trait Alarms {
    fn list_alarms(&self) -> zbus::Result<String>;
    fn add_alarm(&self, alarm_json: &str) -> zbus::Result<String>;
    fn set_alarm(
        &self,
        label: &str,
        hour: u32,
        minute: u32,
        repeat_weekdays: &[u32],
    ) -> zbus::Result<String>;
    fn update_alarm(&self, alarm_json: &str) -> zbus::Result<bool>;
    fn remove_alarm(&self, id: &str) -> zbus::Result<bool>;
    fn set_enabled(&self, id: &str, enabled: bool) -> zbus::Result<bool>;
    fn snooze(&self, id: &str) -> zbus::Result<bool>;
    fn dismiss(&self, id: &str) -> zbus::Result<bool>;
    fn list_ringing(&self) -> zbus::Result<String>;
    fn start_timer(&self, label: &str, seconds: u32) -> zbus::Result<String>;

    #[zbus(property)]
    fn wake_supported(&self) -> zbus::Result<bool>;

    #[zbus(signal)]
    fn alarms_changed(&self) -> zbus::Result<()>;

    #[zbus(signal)]
    fn ringing_changed(&self, ringing_json: &str) -> zbus::Result<()>;
}

const fn default_true() -> bool {
    true
}

const fn default_snooze_minutes() -> u32 {
    5
}

/// An alarm as `ultima-alarmd` stores it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DaemonAlarm {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub label: String,
    pub hour: u32,
    pub minute: u32,
    #[serde(default)]
    pub repeat_weekdays: Vec<u32>,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default = "default_true")]
    pub snooze_enabled: bool,
    #[serde(default = "default_snooze_minutes")]
    pub snooze_minutes: u32,
    #[serde(default)]
    pub ringtone: String,
    #[serde(default = "default_true")]
    pub wake_system: bool,
    /// Unix seconds of the next ring (read-only, from `ListAlarms`).
    #[serde(default, skip_serializing)]
    pub next_fire: Option<i64>,
    /// Unix seconds a pending snooze ends (read-only).
    #[serde(default, skip_serializing)]
    pub snoozed_until: Option<i64>,
}

impl DaemonAlarm {
    /// The daemon's form of `alarm`, keeping daemon-only fields from `base`.
    #[must_use]
    pub fn from_alarm(alarm: &Alarm, base: Option<&Self>) -> Self {
        Self {
            id: base.map(|base| base.id.clone()).unwrap_or_default(),
            label: alarm.label.clone(),
            hour: u32::from(alarm.hour),
            minute: u32::from(alarm.minute),
            repeat_weekdays: alarm
                .repeat_days()
                .iter()
                .map(|day| iso_weekday(*day))
                .collect(),
            enabled: alarm.enabled,
            snooze_enabled: alarm.snooze_enabled,
            snooze_minutes: u32::from(alarm.snooze_minutes),
            ringtone: base.map(|base| base.ringtone.clone()).unwrap_or_default(),
            wake_system: base.is_none_or(|base| base.wake_system),
            next_fire: None,
            snoozed_until: None,
        }
    }

    /// The upstream model of this alarm, for the existing views and form.
    #[must_use]
    pub fn to_alarm(&self) -> Option<Alarm> {
        let mut alarm = Alarm::new(
            self.label.clone(),
            u8::try_from(self.hour).ok()?,
            u8::try_from(self.minute).ok()?,
        )?;
        alarm.enabled = self.enabled;
        for day in AlarmDay::ALL_MONDAY_FIRST {
            alarm.set_repeat_day(day, self.repeat_weekdays.contains(&iso_weekday(day)));
        }
        alarm.snooze_enabled = self.snooze_enabled;
        alarm.snooze_minutes = u16::try_from(self.snooze_minutes.clamp(1, 60)).unwrap_or(5);
        Some(alarm)
    }

    /// Same user-editable fields (ignores id and the read-only times).
    #[must_use]
    pub fn same_settings(&self, other: &Self) -> bool {
        self.label == other.label
            && self.hour == other.hour
            && self.minute == other.minute
            && self.repeat_weekdays == other.repeat_weekdays
            && self.enabled == other.enabled
            && self.snooze_enabled == other.snooze_enabled
            && self.snooze_minutes == other.snooze_minutes
            && self.ringtone == other.ringtone
            && self.wake_system == other.wake_system
    }

    #[must_use]
    pub fn to_json(&self) -> String {
        serde_json::to_string(self).unwrap_or_else(|_| "{}".to_owned())
    }
}

fn iso_weekday(day: AlarmDay) -> u32 {
    AlarmDay::ALL_MONDAY_FIRST
        .iter()
        .position(|candidate| *candidate == day)
        .map_or(1, |index| index as u32 + 1)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RingKind {
    Alarm,
    Timer,
}

/// Something ringing in the daemon.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RingingItem {
    pub kind: RingKind,
    pub id: String,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub snooze_minutes: Option<u32>,
}

#[must_use]
pub fn parse_alarms(json: &str) -> Vec<DaemonAlarm> {
    serde_json::from_str(json).unwrap_or_else(|error| {
        tracing::warn!(%error, "ultima-alarmd sent unreadable alarms");
        Vec::new()
    })
}

#[must_use]
pub fn parse_ringing(json: &str) -> Vec<RingingItem> {
    serde_json::from_str(json).unwrap_or_default()
}

/// Handle used to call the daemon from `update`.
#[derive(Clone)]
pub struct Client(pub AlarmsProxy<'static>);

impl std::fmt::Debug for Client {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ultima-alarmd client")
    }
}

#[derive(Clone, Debug)]
pub enum DaemonEvent {
    /// The daemon is (back) on the bus; full state.
    Online {
        client: Client,
        alarms: Vec<DaemonAlarm>,
        ringing: Vec<RingingItem>,
        wake_supported: bool,
    },
    Alarms(Vec<DaemonAlarm>),
    Ringing(Vec<RingingItem>),
    /// Not running and not activatable; the app keeps ringing alarms itself.
    Offline,
}

/// Connection state kept by the app.
#[derive(Debug, Default)]
pub struct DaemonState {
    pub client: Option<Client>,
    pub wake_supported: bool,
    /// The daemon's alarms, index-aligned with the app's `alarms` while online.
    pub alarms: Vec<DaemonAlarm>,
    pub ringing: Vec<RingingItem>,
    /// Id of an alarm the user just removed, sent once `update` has run.
    pub pending_remove: Option<String>,
}

impl DaemonState {
    #[must_use]
    pub const fn online(&self) -> bool {
        self.client.is_some()
    }
}

async fn snapshot(proxy: &AlarmsProxy<'static>) -> DaemonEvent {
    // The first call also starts the daemon through D-Bus activation.
    let alarms = match proxy.list_alarms().await {
        Ok(json) => parse_alarms(&json),
        Err(error) => {
            tracing::info!(%error, "ultima-alarmd is not available");
            return DaemonEvent::Offline;
        }
    };
    let ringing = proxy
        .list_ringing()
        .await
        .map(|json| parse_ringing(&json))
        .unwrap_or_default();
    DaemonEvent::Online {
        client: Client(proxy.clone()),
        alarms,
        ringing,
        wake_supported: proxy.wake_supported().await.unwrap_or(false),
    }
}

enum BusEvent {
    Owner(bool),
    AlarmsChanged,
    Ringing(String),
}

async fn run(output: &mut Sender<DaemonEvent>) -> zbus::Result<()> {
    let conn = zbus::Connection::session().await?;
    let proxy = AlarmsProxy::builder(&conn)
        .cache_properties(zbus::proxy::CacheProperties::No)
        .build()
        .await?;
    let owner = proxy
        .inner()
        .receive_owner_changed()
        .await?
        .map(|owner| BusEvent::Owner(owner.is_some()));
    let alarms = proxy
        .receive_alarms_changed()
        .await?
        .map(|_| BusEvent::AlarmsChanged);
    let ringing = proxy.receive_ringing_changed().await?.map(|signal| {
        BusEvent::Ringing(
            signal
                .args()
                .map(|args| args.ringing_json().to_string())
                .unwrap_or_default(),
        )
    });
    let mut events = Box::pin(fstream::select(owner, fstream::select(alarms, ringing)));

    let _ = output.send(snapshot(&proxy).await).await;
    while let Some(event) = events.next().await {
        let message = match event {
            BusEvent::Owner(true) => snapshot(&proxy).await,
            BusEvent::Owner(false) => DaemonEvent::Offline,
            BusEvent::AlarmsChanged => match proxy.list_alarms().await {
                Ok(json) => DaemonEvent::Alarms(parse_alarms(&json)),
                Err(_) => continue,
            },
            BusEvent::Ringing(json) => DaemonEvent::Ringing(parse_ringing(&json)),
        };
        if output.send(message).await.is_err() {
            break;
        }
    }
    Ok(())
}

/// Follows the daemon: its alarms, what rings, and whether it is on the bus.
pub fn subscription() -> Subscription<DaemonEvent> {
    struct AlarmdSubscription;

    Subscription::run_with(TypeId::of::<AlarmdSubscription>(), |_| {
        stream::channel(16, |mut output: Sender<DaemonEvent>| async move {
            if let Err(error) = run(&mut output).await {
                tracing::warn!(%error, "cannot follow ultima-alarmd");
                let _ = output.send(DaemonEvent::Offline).await;
            }
            std::future::pending::<()>().await;
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn alarms_round_trip_through_the_daemon_format() {
        let mut alarm = Alarm::new("Gym", 6, 15).unwrap();
        alarm.set_repeat_day(AlarmDay::Monday, true);
        alarm.set_repeat_day(AlarmDay::Sunday, true);
        alarm.snooze_minutes = 9;
        let wire = DaemonAlarm::from_alarm(&alarm, None);
        assert_eq!(wire.repeat_weekdays, vec![1, 7]);
        assert_eq!(wire.to_alarm(), Some(alarm));
    }

    #[test]
    fn daemon_only_fields_survive_an_edit() {
        let mut base = DaemonAlarm::from_alarm(&Alarm::new("A", 7, 0).unwrap(), None);
        base.id = "alarm-4".into();
        base.ringtone = "/usr/share/sounds/bell.oga".into();
        base.wake_system = false;
        let edited = DaemonAlarm::from_alarm(&Alarm::new("B", 8, 0).unwrap(), Some(&base));
        assert_eq!(edited.id, "alarm-4");
        assert_eq!(edited.ringtone, base.ringtone);
        assert!(!edited.wake_system);
        assert!(!edited.same_settings(&base));
    }

    #[test]
    fn daemon_json_parses_with_read_only_fields() {
        let alarms = parse_alarms(
            r#"[{"id":"alarm-1","label":"Up","hour":7,"minute":5,"repeat_weekdays":[1],
                 "enabled":true,"next_fire":1700000000,"snoozed_until":null}]"#,
        );
        assert_eq!(alarms[0].next_fire, Some(1_700_000_000));
        assert!(!alarms[0].to_json().contains("next_fire"));
        let ringing = parse_ringing(
            r#"[{"kind":"alarm","id":"alarm-1","label":"Up","time":"07:05",
                 "since":"2026-12-14T07:05:00Z","snooze_minutes":5,"ringtone":""}]"#,
        );
        assert_eq!(ringing[0].kind, RingKind::Alarm);
        assert_eq!(ringing[0].snooze_minutes, Some(5));
    }
}
