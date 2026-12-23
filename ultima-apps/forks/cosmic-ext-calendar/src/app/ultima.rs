// SPDX-License-Identifier: GPL-3.0-only

//! Ultima: the parts of `AppModel` for the schedule panel, the Agenda view, EDS
//! reloads and automation commands.

use std::sync::Arc;

use cosmic::iced::{Length, Subscription};
use cosmic::prelude::*;
use cosmic::theme::spacing;
use cosmic::widget;
use time::Duration;

use super::{AppModel, Message, Tab};
use crate::features::calendar::{schedule_items, CalendarMessage};
use crate::ultima::automation::{self, Command};
use crate::ultima::{schedule, UltimaMessage, EDS_RELOAD_INTERVAL};

/// Days the Agenda view lists, starting at the selected date.
const AGENDA_DAYS: i64 = 14;
/// Below this window width (logical pixels) the schedule panel is hidden.
const PANEL_MIN_WINDOW: f32 = 900.0;

pub(super) fn subscription() -> Subscription<Message> {
    Subscription::batch([
        cosmic::iced::time::every(EDS_RELOAD_INTERVAL)
            .map(|_| Message::Ultima(UltimaMessage::EdsTick)),
        automation::subscription(),
    ])
}

impl AppModel {
    pub(super) fn update_ultima(&mut self, message: UltimaMessage) -> Task<cosmic::Action<Message>> {
        match message {
            UltimaMessage::EdsTick => {
                if self.ultima_eds_reloading {
                    return Task::none();
                }
                let Some((backend, known, generation)) =
                    self.storage.lock().unwrap().eds_reload_request()
                else {
                    return Task::none();
                };
                self.ultima_eds_reloading = true;
                return Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || backend.load(known))
                            .await
                            .map_err(|err| err.to_string())
                            .and_then(|result| result)
                            .map(Arc::new)
                    },
                    move |result| {
                        cosmic::action::app(Message::Ultima(UltimaMessage::EdsLoaded(
                            generation, result,
                        )))
                    },
                );
            }
            UltimaMessage::EdsLoaded(generation, result) => {
                self.ultima_eds_reloading = false;
                match result {
                    Ok(load) => {
                        let load = Arc::unwrap_or_clone(load);
                        let changed = self.storage.lock().unwrap().apply_eds_load(load, generation);
                        if changed {
                            self.refresh_calendar_nav();
                        }
                    }
                    Err(err) => tracing::warn!("reloading from Evolution Data Server: {err}"),
                }
            }
            UltimaMessage::Automation(command) => match command {
                Command::ShowDate(date) => {
                    let selected = self.calendar.selected_date.replace_date(date);
                    return self.update_calendar(CalendarMessage::SelectDate(selected));
                }
                Command::SetView(view) => {
                    let wanted = |tab: &Tab| match view.as_str() {
                        "month" => matches!(tab, Tab::Month),
                        "week" => matches!(tab, Tab::Week),
                        "day" => matches!(tab, Tab::Day),
                        "agenda" => matches!(tab, Tab::Agenda),
                        _ => false,
                    };
                    let entity = self
                        .tabs
                        .iter()
                        .find(|entity| self.tabs.data::<Tab>(*entity).is_some_and(wanted));
                    if let Some(entity) = entity {
                        return self.update_calendar(CalendarMessage::TabSelected(entity));
                    }
                }
                Command::Reload => return self.update_ultima(UltimaMessage::EdsTick),
                Command::NewEvent => {
                    let message = self.new_event_message();
                    return <Self as cosmic::Application>::update(self, message);
                }
            },
        }
        Task::none()
    }

    /// The Agenda tab.
    pub(super) fn ultima_agenda_view<'a>(&'a self) -> Element<'a, Message> {
        let first = self.calendar.selected_date.date();
        let last = first.saturating_add(Duration::days(AGENDA_DAYS - 1));
        let storage = self.storage.lock().unwrap();
        let items = schedule_items(&storage, self, first, last, self.calendar.display_timezone);
        let mut days = Vec::new();
        let mut day = first;
        while day <= last {
            let on_day = items
                .iter()
                .filter(|item| item.first <= day && item.last >= day)
                .cloned()
                .collect();
            days.push((day, on_day));
            match day.next_day() {
                Some(next) => day = next,
                None => break,
            }
        }
        schedule::agenda(days)
    }

    /// Put the schedule panel to the right of `content` when the window is wide enough,
    /// and publish what is shown for `GetActiveContext`.
    pub(super) fn ultima_with_schedule_panel<'a>(
        &'a self,
        content: Element<'a, Message>,
    ) -> Element<'a, Message> {
        self.ultima_publish_context();
        let width = self.window_width / self.core.scale_factor();
        if !self.search_query.is_empty() || (self.window_width > 0.0 && width < PANEL_MIN_WINDOW) {
            return content;
        }
        let today = self.calendar.current_date.date();
        let tomorrow = today.next_day().unwrap_or(today);
        let upcoming_end = today.saturating_add(Duration::days(7));
        let storage = self.storage.lock().unwrap();
        let zone = self.calendar.display_timezone;
        let items = schedule_items(&storage, self, today, upcoming_end, zone);
        let on = |day| {
            items
                .iter()
                .filter(|item| item.first <= day && item.last >= day)
                .cloned()
                .collect::<Vec<_>>()
        };
        let upcoming = items
            .iter()
            .filter(|item| item.first > tomorrow)
            .take(5)
            .cloned()
            .collect();
        let panel = schedule::panel(
            today,
            on(today),
            on(tomorrow),
            upcoming,
            storage.uses_eds(),
            self.new_event_message(),
            self.calendar.selected_date,
        );
        widget::row(vec![
            widget::container(content).width(Length::Fill).into(),
            panel,
        ])
        .spacing(spacing().space_s)
        .into()
    }

    fn ultima_publish_context(&self) {
        let view = match self.tabs.active_data::<Tab>() {
            Some(Tab::Month) => "month",
            Some(Tab::Week) => "week",
            Some(Tab::Day) => "day",
            Some(Tab::Agenda) => "agenda",
            None => "month",
        };
        let uri = format!(
            "calendar:///{}?view={view}",
            self.calendar.selected_date.date()
        );
        let selection = self
            .calendar
            .selected_event
            .map(|(id, start)| vec![format!("{}@{}", id.0, start.unix_timestamp())])
            .unwrap_or_default();
        automation::set_context(uri, selection);
    }
}
