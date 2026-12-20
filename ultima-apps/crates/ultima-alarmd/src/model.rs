//! Wire and storage types shared by the daemon and its D-Bus clients.
//!
//! Every type here is exchanged as JSON over `org.ultima.Alarms` (see `README.md`), so
//! fields are only ever added with a `serde(default)`.

use chrono::{DateTime, Datelike, Days, Duration, TimeZone, Utc};
use serde::{Deserialize, Serialize};

pub const DEFAULT_SNOOZE_MINUTES: u32 = 5;
pub const MAX_SNOOZE_MINUTES: u32 = 60;
/// A timer can run for at most a week.
pub const MAX_TIMER_SECONDS: u64 = 7 * 24 * 60 * 60;

const fn default_true() -> bool {
    true
}

const fn default_snooze_minutes() -> u32 {
    DEFAULT_SNOOZE_MINUTES
}

/// One alarm, as stored on disk and returned by `ListAlarms`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AlarmEntry {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub label: String,
    /// Local wall-clock hour, `0..24`.
    pub hour: u32,
    /// Local wall-clock minute, `0..60`.
    pub minute: u32,
    /// ISO weekday numbers `1..=7` (Mon..=Sun). Empty means a one-shot alarm, which
    /// turns itself off after it rings.
    #[serde(default)]
    pub repeat_weekdays: Vec<u32>,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default = "default_true")]
    pub snooze_enabled: bool,
    #[serde(default = "default_snooze_minutes")]
    pub snooze_minutes: u32,
    /// Path of a sound file to play. Empty means the built-in alarm sound.
    #[serde(default)]
    pub ringtone: String,
    /// Wake the PC from suspend for this alarm (when the daemon has `CAP_WAKE_ALARM`).
    #[serde(default = "default_true")]
    pub wake_system: bool,
}

impl AlarmEntry {
    #[must_use]
    pub fn new(label: impl Into<String>, hour: u32, minute: u32, repeat_weekdays: Vec<u32>) -> Self {
        Self {
            id: String::new(),
            label: label.into(),
            hour,
            minute,
            repeat_weekdays,
            enabled: true,
            snooze_enabled: true,
            snooze_minutes: DEFAULT_SNOOZE_MINUTES,
            ringtone: String::new(),
            wake_system: true,
        }
    }

    /// Checks the fields and returns the alarm with sorted, de-duplicated weekdays.
    pub fn validated(mut self) -> Result<Self, String> {
        if self.hour >= 24 {
            return Err(format!("hour {} is out of range 0..24", self.hour));
        }
        if self.minute >= 60 {
            return Err(format!("minute {} is out of range 0..60", self.minute));
        }
        if let Some(day) = self.repeat_weekdays.iter().find(|day| !(1..=7).contains(*day)) {
            return Err(format!("weekday {day} is out of range 1..=7"));
        }
        self.repeat_weekdays.sort_unstable();
        self.repeat_weekdays.dedup();
        self.snooze_minutes = self.snooze_minutes.clamp(1, MAX_SNOOZE_MINUTES);
        self.label = self.label.trim().to_owned();
        Ok(self)
    }

    #[must_use]
    pub fn is_repeating(&self) -> bool {
        !self.repeat_weekdays.is_empty()
    }

    #[must_use]
    pub fn repeats_on(&self, iso_weekday: u32) -> bool {
        self.repeat_weekdays.is_empty() || self.repeat_weekdays.contains(&iso_weekday)
    }

    /// `HH:MM` in 24-hour form, used in notifications.
    #[must_use]
    pub fn time_text(&self) -> String {
        format!("{:02}:{:02}", self.hour, self.minute)
    }

    /// The first time strictly after `after` at which this alarm rings, ignoring
    /// `enabled`. A time that falls in a DST gap rings an hour later; a time that
    /// occurs twice rings at the first one.
    #[must_use]
    pub fn next_occurrence<Tz: TimeZone>(&self, after: &DateTime<Tz>) -> Option<DateTime<Tz>> {
        let tz = after.timezone();
        let start = after.naive_local().date();
        for offset in 0..=7 {
            let date = start.checked_add_days(Days::new(offset))?;
            if !self.repeats_on(date.weekday().number_from_monday()) {
                continue;
            }
            let naive = date.and_hms_opt(self.hour, self.minute, 0)?;
            let local = tz
                .from_local_datetime(&naive)
                .earliest()
                .or_else(|| tz.from_local_datetime(&(naive + Duration::hours(1))).earliest());
            if let Some(time) = local {
                if time > *after {
                    return Some(time);
                }
            }
        }
        None
    }
}

/// A countdown timer held by the daemon (used by Ultima Assistant's `alarm_timer` tool).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TimerEntry {
    pub id: String,
    #[serde(default)]
    pub label: String,
    pub duration_secs: u64,
    pub ends_at: DateTime<Utc>,
}

/// A pending snooze: the alarm rings again at `until`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Snooze {
    pub alarm_id: String,
    pub until: DateTime<Utc>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RingKind {
    Alarm,
    Timer,
}

/// Something that is ringing right now (`ListRinging`, `RingingChanged`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RingingItem {
    pub kind: RingKind,
    pub id: String,
    pub label: String,
    /// `HH:MM` for alarms, empty for timers.
    #[serde(default)]
    pub time: String,
    pub since: DateTime<Utc>,
    /// Minutes a snooze lasts; `None` when the alarm cannot be snoozed (and for timers).
    #[serde(default)]
    pub snooze_minutes: Option<u32>,
    #[serde(default)]
    pub ringtone: String,
}

/// `ListAlarms` entry: the stored alarm plus when it will next ring.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AlarmView {
    #[serde(flatten)]
    pub alarm: AlarmEntry,
    /// Unix time (seconds) of the next ring, counting snoozes. `None` when disabled.
    #[serde(default)]
    pub next_fire: Option<i64>,
    /// Unix time (seconds) a pending snooze ends.
    #[serde(default)]
    pub snoozed_until: Option<i64>,
}

/// `NextAlarm` answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NextAlarm {
    pub id: String,
    pub label: String,
    pub at: i64,
    pub in_seconds: i64,
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::FixedOffset;

    fn at(day: u32, hour: u32, minute: u32) -> DateTime<FixedOffset> {
        // 2026-12-14 is a Monday.
        FixedOffset::east_opt(3600)
            .unwrap()
            .with_ymd_and_hms(2026, 12, day, hour, minute, 0)
            .unwrap()
    }

    #[test]
    fn one_shot_alarm_rings_today_or_tomorrow() {
        let alarm = AlarmEntry::new("Tea", 7, 30, vec![]);
        assert_eq!(alarm.next_occurrence(&at(14, 6, 0)), Some(at(14, 7, 30)));
        assert_eq!(alarm.next_occurrence(&at(14, 7, 30)), Some(at(15, 7, 30)));
        assert_eq!(alarm.next_occurrence(&at(14, 8, 0)), Some(at(15, 7, 30)));
    }

    #[test]
    fn weekday_alarm_skips_the_weekend() {
        let alarm = AlarmEntry::new("Work", 7, 0, vec![1, 2, 3, 4, 5]);
        // Friday 2026-12-18 after 07:00 -> Monday 2026-12-21.
        assert_eq!(alarm.next_occurrence(&at(18, 9, 0)), Some(at(21, 7, 0)));
        // Saturday -> Monday.
        assert_eq!(alarm.next_occurrence(&at(19, 6, 0)), Some(at(21, 7, 0)));
    }

    #[test]
    fn validation_rejects_bad_fields_and_tidies_weekdays() {
        assert!(AlarmEntry::new("", 24, 0, vec![]).validated().is_err());
        assert!(AlarmEntry::new("", 0, 60, vec![]).validated().is_err());
        assert!(AlarmEntry::new("", 0, 0, vec![8]).validated().is_err());
        let mut alarm = AlarmEntry::new(" Gym ", 6, 15, vec![5, 1, 5]);
        alarm.snooze_minutes = 500;
        let alarm = alarm.validated().unwrap();
        assert_eq!(alarm.repeat_weekdays, vec![1, 5]);
        assert_eq!(alarm.snooze_minutes, MAX_SNOOZE_MINUTES);
        assert_eq!(alarm.label, "Gym");
    }

    #[test]
    fn legacy_entries_without_new_fields_still_parse() {
        let json = r#"{"id":"alarm-1","label":"Wake up","hour":7,"minute":30,
                       "repeat_weekdays":[1,2],"enabled":true}"#;
        let alarm: AlarmEntry = serde_json::from_str(json).unwrap();
        assert!(alarm.snooze_enabled);
        assert!(alarm.wake_system);
        assert_eq!(alarm.snooze_minutes, DEFAULT_SNOOZE_MINUTES);
    }

    #[test]
    fn alarm_view_flattens_the_alarm() {
        let view = AlarmView {
            alarm: AlarmEntry::new("Tea", 7, 30, vec![]),
            next_fire: Some(42),
            snoozed_until: None,
        };
        let value: serde_json::Value = serde_json::to_value(&view).unwrap();
        assert_eq!(value["hour"], 7);
        assert_eq!(value["next_fire"], 42);
    }
}
