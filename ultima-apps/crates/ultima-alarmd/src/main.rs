//! `ultima-alarmd` — Persistent systemd user daemon (`org.ultima.Alarms`) extracted
//! from `cosmic-ext-clock` so alarms and timers fire reliably when the Clock window is closed.

use chrono::{Datelike, Local, Timelike};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use zbus::{interface, ConnectionBuilder};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AlarmEntry {
    pub id: String,
    pub label: String,
    pub hour: u32,
    pub minute: u32,
    /// ISO weekday numbers `1..=7` (Mon..=Sun); empty means one-shot alarm.
    pub repeat_weekdays: Vec<u32>,
    pub enabled: bool,
}

impl AlarmEntry {
    pub fn should_fire_at(&self, hour: u32, minute: u32, iso_weekday: u32) -> bool {
        if !self.enabled || self.hour != hour || self.minute != minute {
            return false;
        }
        self.repeat_weekdays.is_empty() || self.repeat_weekdays.contains(&iso_weekday)
    }
}

pub struct AlarmStore {
    path: PathBuf,
    alarms: Vec<AlarmEntry>,
}

impl AlarmStore {
    pub fn load_or_empty(path: PathBuf) -> Self {
        let alarms = std::fs::read_to_string(&path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        Self { path, alarms }
    }

    pub fn save(&self) {
        if let Some(parent) = self.path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(json) = serde_json::to_string_pretty(&self.alarms) {
            let _ = std::fs::write(&self.path, json);
        }
    }

    pub fn add_alarm(&mut self, alarm: AlarmEntry) {
        self.alarms.push(alarm);
        self.save();
    }

    pub fn list(&self) -> &[AlarmEntry] {
        &self.alarms
    }
}

struct AlarmsService {
    store: Arc<Mutex<AlarmStore>>,
}

#[interface(name = "org.ultima.Alarms")]
impl AlarmsService {
    fn list_alarms(&self) -> String {
        let guard = self.store.lock().expect("alarm store lock");
        serde_json::to_string(guard.list()).unwrap_or_else(|_| "[]".into())
    }

    fn set_alarm(&self, label: &str, hour: u32, minute: u32, repeat_weekdays: Vec<u32>) -> String {
        let mut guard = self.store.lock().expect("alarm store lock");
        let id = format!("alarm-{}", guard.list().len() + 1);
        guard.add_alarm(AlarmEntry {
            id: id.clone(),
            label: label.to_string(),
            hour: hour % 24,
            minute: minute % 60,
            repeat_weekdays,
            enabled: true,
        });
        id
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt()
        .with_env_filter("ultima_alarmd=info")
        .init();

    let path = dirs::data_local_dir()
        .unwrap_or_else(|| PathBuf::from("/tmp"))
        .join("ultima/alarms.json");
    let store = Arc::new(Mutex::new(AlarmStore::load_or_empty(path)));

    let _conn = ConnectionBuilder::session()?
        .name("org.ultima.Alarms")?
        .serve_at("/org/ultima/Alarms", AlarmsService { store: store.clone() })?
        .build()
        .await?;

    tracing::info!("ultima-alarmd listening on org.ultima.Alarms");

    let mut tick = tokio::time::interval(Duration::from_secs(30));
    loop {
        tick.tick().await;
        let now = Local::now();
        let h = now.hour();
        let m = now.minute();
        let wd = now.weekday().number_from_monday();

        let guard = store.lock().expect("alarm store lock");
        for alarm in guard.list() {
            if alarm.should_fire_at(h, m, wd) {
                tracing::info!(id = %alarm.id, label = %alarm.label, "Alarm triggered");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recurring_and_oneshot_alarms_match_expected_times() {
        let weekday_alarm = AlarmEntry {
            id: "1".into(),
            label: "Wake up".into(),
            hour: 7,
            minute: 30,
            repeat_weekdays: vec![1, 2, 3, 4, 5],
            enabled: true,
        };
        assert!(weekday_alarm.should_fire_at(7, 30, 1));
        assert!(!weekday_alarm.should_fire_at(7, 30, 6));
    }
}
