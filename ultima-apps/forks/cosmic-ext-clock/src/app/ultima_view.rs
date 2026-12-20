// SPDX-License-Identifier: GPL-3.0-only

//! Ultima Clock additions to `ClockApp`: top pill tabs, the `ultima-alarmd` mirror and
//! the alarm card details from the Ultima mockup ("Daemon Active · ultima-alarmd",
//! "Fires via background daemon in …", next alarm, world-clock chips).

use super::{
    ClockApp, Message, Page, alarm_entry_summary, local_time_text, reference_time,
    repeat_summary, world_clock_time_text,
};
use crate::{
    alarms::{Alarm, weekday_order_for_locale},
    alerts::{AlertAction, AlertSubscriptionEvent},
    fl,
    ultima::{
        alarmd::{AlarmsProxy, Client, DaemonAlarm, DaemonEvent, RingKind, RingingItem},
        automation::{self, Command, PageName},
    },
};
use chrono::{DateTime, Local, Utc};
use cosmic::{
    Application, Element,
    iced::{
        Alignment, Length,
        widget::{column, row},
    },
    theme, widget,
};
use std::future::Future;

type Task = cosmic::app::Task<Message>;

const fn page_name(page: Page) -> PageName {
    match page {
        Page::Alarms => PageName::Alarms,
        Page::WorldClocks => PageName::WorldClock,
        Page::Timers => PageName::Timer,
        Page::Stopwatch => PageName::Stopwatch,
    }
}

const fn page_for(name: PageName) -> Page {
    match name {
        PageName::Alarms => Page::Alarms,
        PageName::WorldClock => Page::WorldClocks,
        PageName::Timer => Page::Timers,
        PageName::Stopwatch => Page::Stopwatch,
    }
}

fn daemon_call<F, Fut>(client: &Client, call: F) -> Task
where
    F: FnOnce(AlarmsProxy<'static>) -> Fut,
    Fut: Future<Output = zbus::Result<()>> + Send + 'static,
{
    let future = call(client.0.clone());
    cosmic::task::future(async move {
        cosmic::Action::App(Message::DaemonCallDone(
            future.await.map_err(|error| error.to_string()),
        ))
    })
}

/// `(hours, minutes)` until `unix_seconds`, rounding minutes up.
fn time_until(unix_seconds: i64, now: DateTime<Utc>) -> (i64, i64) {
    let seconds = (unix_seconds - now.timestamp()).max(0);
    let minutes = (seconds + 59) / 60;
    (minutes / 60, minutes % 60)
}

fn countdown_text(hours: i64, with_hours: String, minutes_only: String) -> String {
    if hours > 0 { with_hours } else { minutes_only }
}

fn chip<'a>(text: String) -> Element<'a, Message> {
    widget::container(widget::text::caption(text))
        .padding([6, 12])
        .class(theme::Container::Card)
        .into()
}

impl ClockApp {
    // ---- Tabs ------------------------------------------------------------------

    /// The page with the Ultima pill tabs above it.
    pub(super) fn ultima_frame<'a>(&'a self, content: Element<'a, Message>) -> Element<'a, Message> {
        let tabs = widget::container(
            widget::segmented_control::horizontal(&self.nav_model)
                .on_activate(Message::SelectTab),
        )
        .max_width(560)
        .padding([12, 24]);
        column![
            widget::container(tabs).width(Length::Fill).center_x(Length::Fill),
            content
        ]
        .into()
    }

    pub(super) fn show_page(&mut self, page: Page) {
        let entity = self
            .nav_model
            .iter()
            .find(|entity| self.nav_model.data::<Page>(*entity) == Some(&page));
        if let Some(entity) = entity {
            let _ = self.on_nav_select(entity);
        }
        automation::set_active_page(page_name(page));
    }

    // ---- Update hooks ----------------------------------------------------------

    /// Runs before upstream's `update`. `Some` handles the message completely.
    pub(super) fn ultima_before_update(&mut self, message: &Message) -> Option<Task> {
        match message {
            Message::Daemon(event) => Some(self.on_daemon_event(event.clone())),
            Message::DaemonCallDone(result) => {
                if let Err(error) = result {
                    tracing::warn!(%error, "ultima-alarmd call failed");
                }
                Some(Task::none())
            }
            Message::SelectTab(entity) => {
                let task = self.on_nav_select(*entity);
                automation::set_active_page(page_name(self.page()));
                Some(task)
            }
            Message::Automation(command) => Some(self.on_automation(command.clone())),
            Message::RemoveAlarm(index) if self.daemon.online() => {
                self.daemon.pending_remove = self
                    .daemon
                    .alarms
                    .get(*index)
                    .map(|alarm| alarm.id.clone())
                    .filter(|id| !id.is_empty());
                None
            }
            Message::SnoozeAlarm
            | Message::AlertSubscription(AlertSubscriptionEvent::Action(AlertAction::SnoozeAlarm))
                if self.daemon.online() =>
            {
                Some(self.answer_ringing(true))
            }
            Message::DismissAlarm
            | Message::AlertSubscription(AlertSubscriptionEvent::Action(AlertAction::DismissAlarm))
                if self.daemon.online() =>
            {
                Some(self.answer_ringing(false))
            }
            _ => None,
        }
    }

    /// Runs after upstream's `update`: sends alarm edits made in the window to the daemon.
    pub(super) fn ultima_after_update(&mut self) -> Task {
        let Some(client) = self.daemon.client.clone() else {
            return Task::none();
        };
        let mut calls = Vec::new();
        if let Some(id) = self.daemon.pending_remove.take() {
            self.daemon.alarms.retain(|alarm| alarm.id != id);
            calls.push(daemon_call(&client, move |proxy| async move {
                proxy.remove_alarm(&id).await.map(drop)
            }));
        }
        for index in 0..self.alarms.len() {
            let wire = DaemonAlarm::from_alarm(&self.alarms[index], self.daemon.alarms.get(index));
            match self.daemon.alarms.get(index) {
                Some(base) if base.same_settings(&wire) => {}
                // Added a moment ago; its id arrives with the next AlarmsChanged.
                Some(base) if base.id.is_empty() => {}
                Some(base) => {
                    let mut only_enabled = base.clone();
                    only_enabled.enabled = wire.enabled;
                    let id = wire.id.clone();
                    let enabled = wire.enabled;
                    if only_enabled.same_settings(&wire) {
                        calls.push(daemon_call(&client, move |proxy| async move {
                            proxy.set_enabled(&id, enabled).await.map(drop)
                        }));
                    } else {
                        let json = wire.to_json();
                        calls.push(daemon_call(&client, move |proxy| async move {
                            proxy.update_alarm(&json).await.map(drop)
                        }));
                    }
                    self.daemon.alarms[index] = wire;
                }
                None => {
                    let json = wire.to_json();
                    calls.push(daemon_call(&client, move |proxy| async move {
                        proxy.add_alarm(&json).await.map(drop)
                    }));
                    self.daemon.alarms.push(wire);
                }
            }
        }
        if calls.is_empty() {
            Task::none()
        } else {
            Task::batch(calls)
        }
    }

    fn answer_ringing(&mut self, snooze: bool) -> Task {
        let Some(client) = self.daemon.client.clone() else {
            return Task::none();
        };
        let ringing = self
            .daemon
            .ringing
            .iter()
            .find(|item| item.kind == RingKind::Alarm)
            .map(|item| item.id.clone());
        // "Dismiss" on a snoozed alarm cancels the snooze.
        let snoozed = self
            .snoozed_alarm
            .and_then(|(index, _)| self.daemon.alarms.get(index))
            .map(|alarm| alarm.id.clone());
        let Some(id) = ringing.or(if snooze { None } else { snoozed }) else {
            return Task::none();
        };
        self.ringing_alarm = None;
        daemon_call(&client, move |proxy| async move {
            if snooze {
                proxy.snooze(&id).await.map(drop)
            } else {
                proxy.dismiss(&id).await.map(drop)
            }
        })
    }

    fn on_daemon_event(&mut self, event: DaemonEvent) -> Task {
        match event {
            DaemonEvent::Online {
                client,
                alarms,
                ringing,
                wake_supported,
            } => {
                tracing::info!(wake_supported, "connected to ultima-alarmd");
                self.daemon.client = Some(client);
                self.daemon.wake_supported = wake_supported;
                if alarms.is_empty() && !self.alarms.is_empty() {
                    // First run with the daemon: hand it the alarms kept by the window.
                    self.daemon.alarms.clear();
                    self.apply_ringing(ringing);
                    return self.ultima_after_update();
                }
                self.apply_alarms(alarms);
                self.apply_ringing(ringing);
            }
            DaemonEvent::Alarms(alarms) => self.apply_alarms(alarms),
            DaemonEvent::Ringing(ringing) => self.apply_ringing(ringing),
            DaemonEvent::Offline => {
                if self.daemon.online() {
                    tracing::warn!("ultima-alarmd left the bus; the window rings alarms itself");
                }
                self.daemon.client = None;
                self.daemon.alarms.clear();
                self.daemon.ringing.clear();
                self.ringing_alarm = None;
                self.previous_local = Local::now();
            }
        }
        Task::none()
    }

    fn apply_alarms(&mut self, alarms: Vec<DaemonAlarm>) {
        let (wire, local): (Vec<DaemonAlarm>, Vec<Alarm>) = alarms
            .into_iter()
            .filter_map(|wire| wire.to_alarm().map(|alarm| (wire, alarm)))
            .unzip();
        if self.editing_alarm.is_some_and(|index| index >= local.len()) {
            self.alarm_form_open = false;
            self.editing_alarm = None;
        }
        self.snoozed_alarm = wire.iter().enumerate().find_map(|(index, alarm)| {
            let until = DateTime::<Utc>::from_timestamp(alarm.snoozed_until?, 0)?;
            Some((index, until.with_timezone(&Local)))
        });
        self.alarms = local;
        self.daemon.alarms = wire;
        self.save();
        let ringing = std::mem::take(&mut self.daemon.ringing);
        self.apply_ringing(ringing);
    }

    fn apply_ringing(&mut self, ringing: Vec<RingingItem>) {
        self.ringing_alarm = ringing
            .iter()
            .find(|item| item.kind == RingKind::Alarm)
            .and_then(|item| self.daemon.alarms.iter().position(|alarm| alarm.id == item.id));
        self.daemon.ringing = ringing;
    }

    fn on_automation(&mut self, command: Command) -> Task {
        match command {
            Command::ShowPage(name) => {
                self.show_page(page_for(name));
                Task::none()
            }
            Command::StartTimer { label, seconds } => {
                self.show_page(Page::Timers);
                self.editing_timer = None;
                self.timer_label = label;
                self.timer_minutes = (seconds / 60).to_string();
                self.timer_seconds = (seconds % 60).to_string();
                let count = self.timers.len();
                let add = self.update(Message::AddTimer);
                if self.timers.len() > count {
                    let start = self.update(Message::ToggleTimer(self.timers.len() - 1));
                    Task::batch([add, start])
                } else {
                    add
                }
            }
            Command::StopwatchStartPause => {
                self.show_page(Page::Stopwatch);
                self.update(Message::ToggleStopwatch)
            }
            Command::StopwatchLap => self.update(Message::AddLap),
            Command::StopwatchReset => self.update(Message::ResetStopwatch),
        }
    }

    // ---- Alarm page ------------------------------------------------------------

    /// "Alarms" heading with the daemon status line under it.
    pub(super) fn ultima_alarms_heading(&self) -> Element<'_, Message> {
        let status = if self.daemon.online() {
            let mut text = fl!("daemon-active");
            if self.daemon.wake_supported {
                text = format!("{text} · {}", fl!("daemon-wakes"));
            }
            text
        } else {
            fl!("daemon-offline")
        };
        column![
            widget::text::heading(fl!("alarms")),
            widget::text::caption(status),
        ]
        .spacing(2)
        .width(Length::Fill)
        .into()
    }

    /// Big time, "label · days · tone" and the daemon countdown for one alarm card.
    pub(super) fn ultima_alarm_details(&self, index: usize, alarm: &Alarm) -> Element<'_, Message> {
        let wire = self.daemon.alarms.get(index);
        let label = if alarm.label.is_empty() {
            fl!("alarm-default-label")
        } else {
            alarm.label.clone()
        };
        let days = repeat_summary(alarm.repeat_days(), &weekday_order_for_locale(&self.locale));
        let tone = match wire.map(|wire| wire.ringtone.as_str()) {
            Some(path) if !path.is_empty() => std::path::Path::new(path)
                .file_stem()
                .map_or_else(|| path.to_owned(), |stem| stem.to_string_lossy().into_owned()),
            _ => fl!("alarm-ringtone-default"),
        };
        let mut details = column![
            widget::text(alarm_entry_summary(alarm, &self.locale, self.military_time)).size(36),
            widget::text(format!("{label} · {days} · ♪ {tone}")),
        ]
        .spacing(2)
        .width(Length::Fill);
        if let Some(wire) = wire.filter(|wire| alarm.enabled || wire.snoozed_until.is_some()) {
            if let Some(until) = wire.snoozed_until {
                let time = DateTime::<Utc>::from_timestamp(until, 0)
                    .map(|time| time.with_timezone(&Local).format("%H:%M").to_string())
                    .unwrap_or_default();
                details = details.push(widget::text::caption(fl!("alarm-snoozed-until", time = time)));
            } else if let Some(next) = wire.next_fire {
                let (hours, minutes) = time_until(next, self.now_utc);
                details = details.push(widget::text::caption(countdown_text(
                    hours,
                    fl!("alarm-fires-in", hours = hours, minutes = minutes),
                    fl!("alarm-fires-in-minutes", minutes = minutes),
                )));
            }
        }
        details.into()
    }

    /// "Next upcoming…" and the local / world-clock chips under the alarm list.
    pub(super) fn ultima_alarms_footer(&self) -> Element<'_, Message> {
        let mut footer = column![].spacing(12);
        let next = self
            .daemon
            .alarms
            .iter()
            .filter_map(|alarm| alarm.next_fire.map(|at| (alarm, at)))
            .min_by_key(|(_, at)| *at);
        if let Some((alarm, at)) = next {
            let label = if alarm.label.is_empty() {
                fl!("alarm-default-label")
            } else {
                alarm.label.clone()
            };
            let (hours, minutes) = time_until(at, self.now_utc);
            footer = footer.push(widget::text(countdown_text(
                hours,
                fl!("alarm-next-upcoming", label = label.clone(), hours = hours, minutes = minutes),
                fl!("alarm-next-upcoming-minutes", label = label, minutes = minutes),
            )));
        }

        let local_now = reference_time(self.now_utc, self.preview);
        let mut chips = row![chip(format!(
            "{} {}",
            fl!("local-time"),
            local_time_text(&local_now, &self.locale, self.military_time)
        ))]
        .spacing(8)
        .align_y(Alignment::Center);
        for clock in self.world_clocks.iter().take(3) {
            chips = chips.push(chip(format!(
                "{} {}",
                clock.name,
                world_clock_time_text(clock, self.now_utc, &self.locale, self.military_time)
            )));
        }
        footer.push(chips).into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn countdown_rounds_minutes_up() {
        let now = DateTime::<Utc>::from_timestamp(1_000_000, 0).unwrap();
        assert_eq!(time_until(1_000_000 + 6 * 3600 + 17 * 60, now), (6, 17));
        assert_eq!(time_until(1_000_000 + 61, now), (0, 2));
        assert_eq!(time_until(999_000, now), (0, 0));
    }

    #[test]
    fn pages_map_to_automation_names_and_back() {
        for page in [Page::Alarms, Page::WorldClocks, Page::Timers, Page::Stopwatch] {
            assert_eq!(page_for(page_name(page)), page);
        }
    }
}
