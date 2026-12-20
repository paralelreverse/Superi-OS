//! Alarm, snooze and timer bookkeeping, free of I/O except the JSON store, so the
//! scheduling rules can be unit-tested with fixed clocks.

use crate::model::{
    AlarmEntry, AlarmView, NextAlarm, RingKind, RingingItem, Snooze, TimerEntry,
    MAX_TIMER_SECONDS,
};
use chrono::{DateTime, Duration, TimeZone, Utc};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Alarms missed by at most this much (daemon restarted, PC resumed late) still ring.
pub const CATCH_UP_MINUTES: i64 = 15;
/// An alarm nobody answers stops ringing after this long.
pub const RING_TIMEOUT_MINUTES: i64 = 10;
const STORE_VERSION: u32 = 2;

#[derive(Debug, Default, Serialize, Deserialize)]
struct State {
    #[serde(default)]
    version: u32,
    #[serde(default)]
    next_id: u64,
    #[serde(default)]
    alarms: Vec<AlarmEntry>,
    #[serde(default)]
    timers: Vec<TimerEntry>,
    #[serde(default)]
    snoozes: Vec<Snooze>,
    #[serde(default)]
    last_evaluated: Option<DateTime<Utc>>,
}

pub struct Engine {
    path: Option<PathBuf>,
    state: State,
    ringing: Vec<RingingItem>,
}

impl Engine {
    /// An engine that never touches the disk (tests).
    #[must_use]
    pub fn in_memory() -> Self {
        Self {
            path: None,
            state: State {
                version: STORE_VERSION,
                ..State::default()
            },
            ringing: Vec::new(),
        }
    }

    /// Loads the store at `path`. Accepts the first format (a bare JSON array of alarms).
    #[must_use]
    pub fn load(path: PathBuf) -> Self {
        let state = std::fs::read_to_string(&path)
            .ok()
            .and_then(|text| parse_store(&text))
            .unwrap_or_default();
        let mut engine = Self {
            path: Some(path),
            state,
            ringing: Vec::new(),
        };
        engine.state.version = STORE_VERSION;
        engine.repair_ids();
        engine
    }

    fn repair_ids(&mut self) {
        let mut seen = std::collections::HashSet::new();
        for index in 0..self.state.alarms.len() {
            let id = self.state.alarms[index].id.clone();
            if id.is_empty() || !seen.insert(id) {
                let fresh = self.alloc_id("alarm");
                seen.insert(fresh.clone());
                self.state.alarms[index].id = fresh;
            }
        }
    }

    fn save(&self) {
        let Some(path) = &self.path else {
            return;
        };
        if let Err(error) = write_atomically(path, &self.state) {
            tracing::warn!(%error, path = %path.display(), "failed to save alarms");
        }
    }

    fn alloc_id(&mut self, prefix: &str) -> String {
        loop {
            self.state.next_id += 1;
            let id = format!("{prefix}-{}", self.state.next_id);
            let taken = self.state.alarms.iter().any(|alarm| alarm.id == id)
                || self.state.timers.iter().any(|timer| timer.id == id);
            if !taken {
                return id;
            }
        }
    }

    #[must_use]
    pub fn alarms(&self) -> &[AlarmEntry] {
        &self.state.alarms
    }

    #[must_use]
    pub fn alarm(&self, id: &str) -> Option<&AlarmEntry> {
        self.state.alarms.iter().find(|alarm| alarm.id == id)
    }

    #[must_use]
    pub fn timers(&self) -> &[TimerEntry] {
        &self.state.timers
    }

    #[must_use]
    pub fn ringing(&self) -> &[RingingItem] {
        &self.ringing
    }

    fn snooze_for(&self, id: &str) -> Option<DateTime<Utc>> {
        self.state
            .snoozes
            .iter()
            .filter(|snooze| snooze.alarm_id == id)
            .map(|snooze| snooze.until)
            .min()
    }

    #[must_use]
    pub fn alarm_views<Tz: TimeZone>(&self, now: &DateTime<Tz>) -> Vec<AlarmView> {
        self.state
            .alarms
            .iter()
            .map(|alarm| {
                let snoozed_until = self.snooze_for(&alarm.id);
                let next = alarm
                    .enabled
                    .then(|| alarm.next_occurrence(now))
                    .flatten()
                    .map(|time| time.with_timezone(&Utc));
                let next_fire = match (next, snoozed_until) {
                    (Some(a), Some(b)) => Some(a.min(b)),
                    (a, b) => a.or(b),
                };
                AlarmView {
                    alarm: alarm.clone(),
                    next_fire: next_fire.map(|time| time.timestamp()),
                    snoozed_until: snoozed_until.map(|time| time.timestamp()),
                }
            })
            .collect()
    }

    #[must_use]
    pub fn next_alarm<Tz: TimeZone>(&self, now: &DateTime<Tz>) -> Option<NextAlarm> {
        let now_utc = now.with_timezone(&Utc);
        self.alarm_views(now)
            .into_iter()
            .filter_map(|view| view.next_fire.map(|at| (view.alarm, at)))
            .min_by_key(|(_, at)| *at)
            .map(|(alarm, at)| NextAlarm {
                id: alarm.id,
                label: alarm.label,
                at,
                in_seconds: at - now_utc.timestamp(),
            })
    }

    /// Settles anything already due so a change made "now" never rings for a time that
    /// has just passed.
    fn settle<Tz: TimeZone>(&mut self, now: &DateTime<Tz>) {
        let _ = self.evaluate(now);
    }

    pub fn add_alarm<Tz: TimeZone>(
        &mut self,
        alarm: AlarmEntry,
        now: &DateTime<Tz>,
    ) -> Result<String, String> {
        let mut alarm = alarm.validated()?;
        self.settle(now);
        alarm.id = self.alloc_id("alarm");
        let id = alarm.id.clone();
        self.state.alarms.push(alarm);
        self.save();
        Ok(id)
    }

    /// Replaces the alarm with the same id. Returns `Ok(false)` when there is none.
    pub fn update_alarm<Tz: TimeZone>(
        &mut self,
        alarm: AlarmEntry,
        now: &DateTime<Tz>,
    ) -> Result<bool, String> {
        let alarm = alarm.validated()?;
        self.settle(now);
        let Some(slot) = self.state.alarms.iter_mut().find(|a| a.id == alarm.id) else {
            return Ok(false);
        };
        let id = alarm.id.clone();
        *slot = alarm;
        self.state.snoozes.retain(|snooze| snooze.alarm_id != id);
        self.ringing
            .retain(|item| !(item.kind == RingKind::Alarm && item.id == id));
        self.save();
        Ok(true)
    }

    pub fn remove_alarm(&mut self, id: &str) -> bool {
        let before = self.state.alarms.len();
        self.state.alarms.retain(|alarm| alarm.id != id);
        if self.state.alarms.len() == before {
            return false;
        }
        self.state.snoozes.retain(|snooze| snooze.alarm_id != id);
        self.ringing
            .retain(|item| !(item.kind == RingKind::Alarm && item.id == id));
        self.save();
        true
    }

    pub fn set_enabled<Tz: TimeZone>(&mut self, id: &str, enabled: bool, now: &DateTime<Tz>) -> bool {
        self.settle(now);
        let Some(alarm) = self.state.alarms.iter_mut().find(|alarm| alarm.id == id) else {
            return false;
        };
        alarm.enabled = enabled;
        if !enabled {
            self.state.snoozes.retain(|snooze| snooze.alarm_id != id);
            self.ringing
                .retain(|item| !(item.kind == RingKind::Alarm && item.id == id));
        }
        self.save();
        true
    }

    /// Silences a ringing alarm and rings it again after its snooze time.
    pub fn snooze<Tz: TimeZone>(&mut self, id: &str, now: &DateTime<Tz>) -> bool {
        let Some(position) = self
            .ringing
            .iter()
            .position(|item| item.kind == RingKind::Alarm && item.id == id)
        else {
            return false;
        };
        let Some(minutes) = self.ringing[position].snooze_minutes else {
            return false;
        };
        self.ringing.remove(position);
        self.state.snoozes.retain(|snooze| snooze.alarm_id != id);
        self.state.snoozes.push(Snooze {
            alarm_id: id.to_owned(),
            until: now.with_timezone(&Utc) + Duration::minutes(i64::from(minutes)),
        });
        self.save();
        true
    }

    /// Stops a ringing alarm or timer and drops any pending snooze for it.
    pub fn dismiss(&mut self, id: &str) -> bool {
        let before = self.ringing.len() + self.state.snoozes.len();
        self.ringing.retain(|item| item.id != id);
        self.state.snoozes.retain(|snooze| snooze.alarm_id != id);
        let changed = self.ringing.len() + self.state.snoozes.len() != before;
        if changed {
            self.save();
        }
        changed
    }

    pub fn dismiss_all(&mut self) -> bool {
        let changed = !self.ringing.is_empty();
        self.ringing.clear();
        changed
    }

    pub fn start_timer<Tz: TimeZone>(
        &mut self,
        label: &str,
        seconds: u64,
        now: &DateTime<Tz>,
    ) -> Result<String, String> {
        if seconds == 0 || seconds > MAX_TIMER_SECONDS {
            return Err(format!("timer length must be 1..={MAX_TIMER_SECONDS} seconds"));
        }
        self.settle(now);
        let id = self.alloc_id("timer");
        let seconds_i64 = i64::try_from(seconds).unwrap_or(i64::MAX);
        self.state.timers.push(TimerEntry {
            id: id.clone(),
            label: label.trim().to_owned(),
            duration_secs: seconds,
            ends_at: now.with_timezone(&Utc) + Duration::seconds(seconds_i64),
        });
        self.save();
        Ok(id)
    }

    pub fn cancel_timer(&mut self, id: &str) -> bool {
        let before = self.state.timers.len();
        self.state.timers.retain(|timer| timer.id != id);
        let removed = self.state.timers.len() != before;
        let was_ringing = self.ringing.len();
        self.ringing
            .retain(|item| !(item.kind == RingKind::Timer && item.id == id));
        if removed {
            self.save();
        }
        removed || was_ringing != self.ringing.len()
    }

    /// The window `(from, now]` in which due items ring, as UTC.
    fn window<Tz: TimeZone>(&self, now: &DateTime<Tz>) -> (DateTime<Utc>, DateTime<Utc>) {
        let now_utc = now.with_timezone(&Utc);
        let floor = now_utc - Duration::minutes(CATCH_UP_MINUTES);
        let from = self
            .state
            .last_evaluated
            .unwrap_or(now_utc)
            .min(now_utc)
            .max(floor);
        (from, now_utc)
    }

    /// Rings everything due by `now`. Returns what started ringing; the alarm list
    /// changed when any one-shot alarm rang (it turns itself off) or a timer finished.
    pub fn evaluate<Tz: TimeZone>(&mut self, now: &DateTime<Tz>) -> Vec<RingingItem> {
        let tz = now.timezone();
        let (from_utc, now_utc) = self.window(now);
        let from = from_utc.with_timezone(&tz);
        let mut fired = Vec::new();
        let mut changed = false;

        for alarm in &mut self.state.alarms {
            if !alarm.enabled {
                continue;
            }
            let due = alarm
                .next_occurrence(&from)
                .is_some_and(|time| time.with_timezone(&Utc) <= now_utc);
            if due {
                fired.push(ring_alarm(alarm, now_utc));
                if !alarm.is_repeating() {
                    alarm.enabled = false;
                }
                changed = true;
            }
        }

        let mut kept = Vec::new();
        for snooze in std::mem::take(&mut self.state.snoozes) {
            if snooze.until > now_utc {
                kept.push(snooze);
                continue;
            }
            changed = true;
            let late = now_utc - snooze.until > Duration::minutes(CATCH_UP_MINUTES);
            if let (false, Some(alarm)) = (late, self.state.alarms.iter().find(|a| a.id == snooze.alarm_id)) {
                if !fired.iter().any(|item: &RingingItem| item.id == alarm.id) {
                    fired.push(ring_alarm(alarm, now_utc));
                }
            }
        }
        self.state.snoozes = kept;

        let mut running = Vec::new();
        for timer in std::mem::take(&mut self.state.timers) {
            if timer.ends_at > now_utc {
                running.push(timer);
                continue;
            }
            changed = true;
            if now_utc - timer.ends_at <= Duration::minutes(CATCH_UP_MINUTES) {
                fired.push(RingingItem {
                    kind: RingKind::Timer,
                    id: timer.id,
                    label: timer.label,
                    time: String::new(),
                    since: now_utc,
                    snooze_minutes: None,
                    ringtone: String::new(),
                });
            }
        }
        self.state.timers = running;

        let timeout = Duration::minutes(RING_TIMEOUT_MINUTES);
        self.ringing.retain(|item| now_utc - item.since < timeout);
        for item in &fired {
            self.ringing.retain(|old| old.id != item.id);
            self.ringing.push(item.clone());
        }

        self.state.last_evaluated = Some(now_utc);
        if changed {
            self.save();
        }
        fired
    }

    /// When the daemon next has to act: an alarm, snooze or timer comes due, or a
    /// ringing item times out. A time in the past means "now".
    #[must_use]
    pub fn next_due<Tz: TimeZone>(&self, now: &DateTime<Tz>) -> Option<DateTime<Utc>> {
        let (waking, quiet) = self.next_due_split(now);
        match (waking, quiet) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }

    /// `next_due` split into items that should wake the PC from suspend (alarms with
    /// `wake_system`, their snoozes, timers) and those that should not.
    #[must_use]
    pub fn next_due_split<Tz: TimeZone>(
        &self,
        now: &DateTime<Tz>,
    ) -> (Option<DateTime<Utc>>, Option<DateTime<Utc>>) {
        let tz = now.timezone();
        let (from_utc, _) = self.window(now);
        let from = from_utc.with_timezone(&tz);
        let mut waking: Option<DateTime<Utc>> = None;
        let mut quiet: Option<DateTime<Utc>> = None;
        let mut push = |time: DateTime<Utc>, wakes: bool| {
            let slot = if wakes { &mut waking } else { &mut quiet };
            *slot = Some(slot.map_or(time, |old| old.min(time)));
        };
        for alarm in self.state.alarms.iter().filter(|alarm| alarm.enabled) {
            if let Some(time) = alarm.next_occurrence(&from) {
                push(time.with_timezone(&Utc), alarm.wake_system);
            }
        }
        for snooze in &self.state.snoozes {
            let wakes = self.alarm(&snooze.alarm_id).map_or(true, |alarm| alarm.wake_system);
            push(snooze.until, wakes);
        }
        for timer in &self.state.timers {
            push(timer.ends_at, true);
        }
        let timeout = Duration::minutes(RING_TIMEOUT_MINUTES);
        for item in &self.ringing {
            push(item.since + timeout, false);
        }
        (waking, quiet)
    }
}

fn ring_alarm(alarm: &AlarmEntry, now: DateTime<Utc>) -> RingingItem {
    RingingItem {
        kind: RingKind::Alarm,
        id: alarm.id.clone(),
        label: alarm.label.clone(),
        time: alarm.time_text(),
        since: now,
        snooze_minutes: alarm.snooze_enabled.then_some(alarm.snooze_minutes.max(1)),
        ringtone: alarm.ringtone.clone(),
    }
}

fn parse_store(text: &str) -> Option<State> {
    if let Ok(state) = serde_json::from_str::<State>(text) {
        return Some(state);
    }
    // First format: a bare array of alarms.
    serde_json::from_str::<Vec<AlarmEntry>>(text)
        .ok()
        .map(|alarms| State {
            alarms,
            ..State::default()
        })
}

fn write_atomically(path: &Path, state: &State) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let json = serde_json::to_string_pretty(state).map_err(std::io::Error::other)?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, json)?;
    std::fs::rename(tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::FixedOffset;

    fn at(day: u32, hour: u32, minute: u32, second: u32) -> DateTime<FixedOffset> {
        FixedOffset::east_opt(0)
            .unwrap()
            .with_ymd_and_hms(2026, 12, day, hour, minute, second)
            .unwrap()
    }

    fn engine_at(now: &DateTime<FixedOffset>) -> Engine {
        let mut engine = Engine::in_memory();
        engine.evaluate(now);
        engine
    }

    #[test]
    fn one_shot_alarm_rings_once_then_turns_off() {
        let mut engine = engine_at(&at(14, 7, 0, 0));
        let id = engine
            .add_alarm(AlarmEntry::new("Tea", 7, 30, vec![]), &at(14, 7, 0, 0))
            .unwrap();
        assert_eq!(engine.next_due(&at(14, 7, 0, 0)), Some(at(14, 7, 30, 0).with_timezone(&Utc)));
        assert!(engine.evaluate(&at(14, 7, 29, 59)).is_empty());
        let fired = engine.evaluate(&at(14, 7, 30, 0));
        assert_eq!(fired.len(), 1);
        assert_eq!(fired[0].id, id);
        assert!(!engine.alarm(&id).unwrap().enabled);
        assert!(engine.evaluate(&at(14, 7, 31, 0)).is_empty());
    }

    #[test]
    fn adding_an_alarm_for_the_current_minute_waits_a_day() {
        let mut engine = engine_at(&at(14, 7, 29, 50));
        engine
            .add_alarm(AlarmEntry::new("", 7, 30, vec![]), &at(14, 7, 30, 20))
            .unwrap();
        assert!(engine.evaluate(&at(14, 7, 30, 30)).is_empty());
        assert_eq!(
            engine.next_due(&at(14, 7, 30, 30)),
            Some(at(15, 7, 30, 0).with_timezone(&Utc))
        );
    }

    #[test]
    fn snooze_rings_again_and_dismiss_clears_it() {
        let mut engine = engine_at(&at(14, 6, 0, 0));
        let id = engine
            .add_alarm(AlarmEntry::new("Up", 7, 0, vec![1, 2, 3, 4, 5]), &at(14, 6, 0, 0))
            .unwrap();
        assert_eq!(engine.evaluate(&at(14, 7, 0, 5)).len(), 1);
        assert!(engine.snooze(&id, &at(14, 7, 1, 0)));
        assert!(engine.ringing().is_empty());
        let views = engine.alarm_views(&at(14, 7, 2, 0));
        assert_eq!(views[0].snoozed_until, Some(at(14, 7, 6, 0).timestamp()));
        assert_eq!(engine.evaluate(&at(14, 7, 6, 0)).len(), 1);
        assert!(engine.dismiss(&id));
        assert!(engine.ringing().is_empty());
        // Repeating alarms stay on.
        assert!(engine.alarm(&id).unwrap().enabled);
    }

    #[test]
    fn missed_alarms_ring_only_within_the_catch_up_window() {
        let mut engine = engine_at(&at(14, 6, 0, 0));
        engine
            .add_alarm(AlarmEntry::new("Late", 7, 0, vec![]), &at(14, 6, 0, 0))
            .unwrap();
        // Resumed ten minutes late: still rings.
        assert_eq!(engine.evaluate(&at(14, 7, 10, 0)).len(), 1);

        let mut engine = engine_at(&at(14, 6, 0, 0));
        engine
            .add_alarm(AlarmEntry::new("Missed", 7, 0, vec![]), &at(14, 6, 0, 0))
            .unwrap();
        // Back two hours later: too late to ring.
        assert!(engine.evaluate(&at(14, 9, 0, 0)).is_empty());
    }

    #[test]
    fn unanswered_alarms_stop_ringing() {
        let mut engine = engine_at(&at(14, 6, 0, 0));
        engine
            .add_alarm(AlarmEntry::new("", 6, 30, vec![]), &at(14, 6, 0, 0))
            .unwrap();
        engine.evaluate(&at(14, 6, 30, 0));
        assert_eq!(engine.ringing().len(), 1);
        assert_eq!(
            engine.next_due(&at(14, 6, 31, 0)),
            Some(at(14, 6, 40, 0).with_timezone(&Utc))
        );
        engine.evaluate(&at(14, 6, 40, 0));
        assert!(engine.ringing().is_empty());
    }

    #[test]
    fn timers_finish_and_can_be_cancelled() {
        let mut engine = engine_at(&at(14, 12, 0, 0));
        let tea = engine.start_timer("Tea", 180, &at(14, 12, 0, 0)).unwrap();
        let eggs = engine.start_timer("Eggs", 600, &at(14, 12, 0, 0)).unwrap();
        assert!(engine.start_timer("", 0, &at(14, 12, 0, 0)).is_err());
        assert!(engine.cancel_timer(&eggs));
        let fired = engine.evaluate(&at(14, 12, 3, 0));
        assert_eq!(fired.len(), 1);
        assert_eq!(fired[0].id, tea);
        assert_eq!(fired[0].kind, RingKind::Timer);
        assert!(engine.timers().is_empty());
        assert!(engine.dismiss(&tea));
    }

    #[test]
    fn only_wake_enabled_items_wake_the_pc() {
        let mut engine = engine_at(&at(14, 6, 0, 0));
        let mut quiet = AlarmEntry::new("", 6, 30, vec![]);
        quiet.wake_system = false;
        engine.add_alarm(quiet, &at(14, 6, 0, 0)).unwrap();
        assert_eq!(
            engine.next_due_split(&at(14, 6, 0, 0)),
            (None, Some(at(14, 6, 30, 0).with_timezone(&Utc)))
        );
        engine
            .add_alarm(AlarmEntry::new("", 6, 45, vec![]), &at(14, 6, 0, 0))
            .unwrap();
        assert_eq!(
            engine.next_due_split(&at(14, 6, 0, 0)).0,
            Some(at(14, 6, 45, 0).with_timezone(&Utc))
        );
        assert_eq!(
            engine.next_due(&at(14, 6, 0, 0)),
            Some(at(14, 6, 30, 0).with_timezone(&Utc))
        );
    }

    #[test]
    fn legacy_array_store_loads_and_duplicate_ids_are_repaired() {
        let dir = std::env::temp_dir().join(format!("ultima-alarmd-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("alarms.json");
        std::fs::write(
            &path,
            r#"[{"id":"alarm-1","label":"A","hour":7,"minute":0,"repeat_weekdays":[],"enabled":true},
                {"id":"alarm-1","label":"B","hour":8,"minute":0,"repeat_weekdays":[],"enabled":true}]"#,
        )
        .unwrap();
        let mut engine = Engine::load(path.clone());
        assert_eq!(engine.alarms().len(), 2);
        assert_ne!(engine.alarms()[0].id, engine.alarms()[1].id);
        assert!(engine.remove_alarm("alarm-1"));
        let reloaded = Engine::load(path);
        assert_eq!(reloaded.alarms().len(), 1);
        assert_eq!(reloaded.alarms()[0].label, "B");
        let _ = std::fs::remove_dir_all(dir);
    }
}
