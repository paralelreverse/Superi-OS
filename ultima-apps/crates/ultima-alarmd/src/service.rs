//! The `org.ultima.Alarms` D-Bus object.

use crate::Shared;
use chrono::Local;
use std::sync::Arc;
use tokio::sync::Notify;
use ultima_alarmd::model::AlarmEntry;
use zbus::{fdo, interface, SignalContext};

pub struct AlarmsService {
    pub engine: Shared,
    /// Wakes the main loop to re-arm the wake timer and sync sound/notifications.
    pub changed: Arc<Notify>,
    pub wake_supported: bool,
}

impl AlarmsService {
    fn with_engine<T>(&self, f: impl FnOnce(&mut ultima_alarmd::engine::Engine) -> T) -> T {
        let mut engine = self.engine.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let result = f(&mut engine);
        drop(engine);
        self.changed.notify_one();
        result
    }

    fn read<T>(&self, f: impl FnOnce(&ultima_alarmd::engine::Engine) -> T) -> T {
        let engine = self.engine.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        f(&engine)
    }
}

fn to_json<T: serde::Serialize>(value: &T) -> String {
    serde_json::to_string(value).unwrap_or_else(|_| "null".into())
}

fn parse_alarm(alarm_json: &str) -> fdo::Result<AlarmEntry> {
    serde_json::from_str(alarm_json)
        .map_err(|error| fdo::Error::InvalidArgs(format!("invalid alarm JSON: {error}")))
}

#[interface(name = "org.ultima.Alarms")]
impl AlarmsService {
    /// JSON array of alarms, each with `next_fire` / `snoozed_until` (Unix seconds).
    fn list_alarms(&self) -> String {
        self.read(|engine| to_json(&engine.alarm_views(&Local::now())))
    }

    /// Creates an alarm from JSON (`id` is ignored) and returns its id.
    async fn add_alarm(
        &self,
        alarm_json: String,
        #[zbus(signal_context)] ctxt: SignalContext<'_>,
    ) -> fdo::Result<String> {
        let alarm = parse_alarm(&alarm_json)?;
        let id = self
            .with_engine(|engine| engine.add_alarm(alarm, &Local::now()))
            .map_err(fdo::Error::InvalidArgs)?;
        Self::alarms_changed(&ctxt).await?;
        Ok(id)
    }

    /// Simple form of `AddAlarm` for scripts and Ultima Assistant. Returns the id.
    async fn set_alarm(
        &self,
        label: String,
        hour: u32,
        minute: u32,
        repeat_weekdays: Vec<u32>,
        #[zbus(signal_context)] ctxt: SignalContext<'_>,
    ) -> fdo::Result<String> {
        let alarm = AlarmEntry::new(label, hour, minute, repeat_weekdays);
        let id = self
            .with_engine(|engine| engine.add_alarm(alarm, &Local::now()))
            .map_err(fdo::Error::InvalidArgs)?;
        Self::alarms_changed(&ctxt).await?;
        Ok(id)
    }

    /// Replaces the alarm whose `id` matches. False when there is none.
    async fn update_alarm(
        &self,
        alarm_json: String,
        #[zbus(signal_context)] ctxt: SignalContext<'_>,
    ) -> fdo::Result<bool> {
        let alarm = parse_alarm(&alarm_json)?;
        let updated = self
            .with_engine(|engine| engine.update_alarm(alarm, &Local::now()))
            .map_err(fdo::Error::InvalidArgs)?;
        if updated {
            Self::alarms_changed(&ctxt).await?;
        }
        Ok(updated)
    }

    async fn remove_alarm(
        &self,
        id: String,
        #[zbus(signal_context)] ctxt: SignalContext<'_>,
    ) -> fdo::Result<bool> {
        let removed = self.with_engine(|engine| engine.remove_alarm(&id));
        if removed {
            Self::alarms_changed(&ctxt).await?;
        }
        Ok(removed)
    }

    async fn set_enabled(
        &self,
        id: String,
        enabled: bool,
        #[zbus(signal_context)] ctxt: SignalContext<'_>,
    ) -> fdo::Result<bool> {
        let found = self.with_engine(|engine| engine.set_enabled(&id, enabled, &Local::now()));
        if found {
            Self::alarms_changed(&ctxt).await?;
        }
        Ok(found)
    }

    /// Silences a ringing alarm; it rings again after its snooze time.
    async fn snooze(
        &self,
        id: String,
        #[zbus(signal_context)] ctxt: SignalContext<'_>,
    ) -> fdo::Result<bool> {
        let snoozed = self.with_engine(|engine| engine.snooze(&id, &Local::now()));
        if snoozed {
            Self::alarms_changed(&ctxt).await?;
        }
        Ok(snoozed)
    }

    /// Stops a ringing alarm or timer and cancels its pending snooze.
    async fn dismiss(
        &self,
        id: String,
        #[zbus(signal_context)] ctxt: SignalContext<'_>,
    ) -> fdo::Result<bool> {
        let dismissed = self.with_engine(|engine| engine.dismiss(&id));
        if dismissed {
            Self::alarms_changed(&ctxt).await?;
        }
        Ok(dismissed)
    }

    /// JSON array of what is ringing now.
    fn list_ringing(&self) -> String {
        self.read(|engine| to_json(&engine.ringing()))
    }

    /// JSON object `{id, label, at, in_seconds}` for the next alarm, or `null`.
    fn next_alarm(&self) -> String {
        self.read(|engine| to_json(&engine.next_alarm(&Local::now())))
    }

    /// Starts a countdown of `seconds` and returns its id.
    async fn start_timer(
        &self,
        label: String,
        seconds: u32,
        #[zbus(signal_context)] ctxt: SignalContext<'_>,
    ) -> fdo::Result<String> {
        let id = self
            .with_engine(|engine| engine.start_timer(&label, u64::from(seconds), &Local::now()))
            .map_err(fdo::Error::InvalidArgs)?;
        Self::timers_changed(&ctxt).await?;
        Ok(id)
    }

    async fn cancel_timer(
        &self,
        id: String,
        #[zbus(signal_context)] ctxt: SignalContext<'_>,
    ) -> fdo::Result<bool> {
        let cancelled = self.with_engine(|engine| engine.cancel_timer(&id));
        if cancelled {
            Self::timers_changed(&ctxt).await?;
        }
        Ok(cancelled)
    }

    /// JSON array of running timers.
    fn list_timers(&self) -> String {
        self.read(|engine| to_json(&engine.timers()))
    }

    /// True when alarms can wake the PC from suspend (`CAP_WAKE_ALARM` available).
    #[zbus(property)]
    fn wake_supported(&self) -> bool {
        self.wake_supported
    }

    #[zbus(property)]
    fn version(&self) -> String {
        env!("CARGO_PKG_VERSION").to_owned()
    }

    #[zbus(signal)]
    async fn alarms_changed(ctxt: &SignalContext<'_>) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn timers_changed(ctxt: &SignalContext<'_>) -> zbus::Result<()>;

    /// Emitted with the `ListRinging` JSON whenever the set of ringing items changes.
    #[zbus(signal)]
    async fn ringing_changed(ctxt: &SignalContext<'_>, ringing_json: &str) -> zbus::Result<()>;
}

/// Emits `AlarmsChanged` from outside a method call (alarms that rang and turned off).
pub async fn emit_alarms_changed(ctxt: &SignalContext<'_>) -> zbus::Result<()> {
    AlarmsService::alarms_changed(ctxt).await
}

pub async fn emit_timers_changed(ctxt: &SignalContext<'_>) -> zbus::Result<()> {
    AlarmsService::timers_changed(ctxt).await
}

pub async fn emit_ringing_changed(ctxt: &SignalContext<'_>, ringing_json: &str) -> zbus::Result<()> {
    AlarmsService::ringing_changed(ctxt, ringing_json).await
}
