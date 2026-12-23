//! `org.ultima.Shell.Clock` — Standalone bottom-right clock pill (`00:43`) opening
//! a real interactive Calendar Popover with month grid + live EDS `.ics` events.

use chrono::{Datelike, Local, NaiveDate};
use cosmic::app::{Core, Task};
use cosmic::iced::window::Id;
use cosmic::iced::{Alignment, Length, Limits, Subscription};
use cosmic::surface::action::{app_popup, destroy_popup};
use cosmic::widget::{button, container, divider, scrollable, text, Column, Row};
use cosmic::Element;
use std::fs;
use std::path::PathBuf;
use std::time::Duration;

pub const APP_ID: &str = "org.ultima.Shell.Clock";

#[derive(Debug, Clone)]
pub struct EdsEventSummary {
    pub time_label: String,
    pub title: String,
}

/// The gold mark behind today's date.
fn today_mark(theme: &cosmic::Theme) -> container::Style {
    let cosmic = theme.cosmic();
    container::Style {
        text_color: Some(cosmic.on_accent_color().into()),
        background: Some(cosmic::iced::Background::Color(cosmic.accent_color().into())),
        border: cosmic::iced::Border { radius: cosmic.corner_radii.radius_s.into(), ..Default::default() },
        ..Default::default()
    }
}

pub fn build_month_matrix(year: i32, month: u32) -> Vec<Vec<Option<u32>>> {
    let Some(first) = NaiveDate::from_ymd_opt(year, month, 1) else {
        return Vec::new();
    };
    let next_month_first = if month == 12 {
        NaiveDate::from_ymd_opt(year + 1, 1, 1)
    } else {
        NaiveDate::from_ymd_opt(year, month + 1, 1)
    };
    let days_in_month = next_month_first
        .map(|n| (n - first).num_days() as u32)
        .unwrap_or(30);

    let start_offset = first.weekday().num_days_from_monday() as usize;
    let mut weeks = Vec::new();
    let mut week = vec![None; 7];
    let mut col = start_offset;

    for day in 1..=days_in_month {
        week[col] = Some(day);
        col += 1;
        if col == 7 {
            weeks.push(week);
            week = vec![None; 7];
            col = 0;
        }
    }
    if col > 0 {
        weeks.push(week);
    }
    weeks
}

fn load_eds_events() -> Vec<EdsEventSummary> {
    let path = dirs::data_local_dir()
        .unwrap_or_else(|| PathBuf::from("/tmp"))
        .join("ultima/calendar/ultima-eds.ics");
    let Ok(raw) = fs::read_to_string(path) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut in_ev = false;
    let mut title = String::new();
    let mut time_label = String::new();
    for line in raw.lines().map(str::trim) {
        if line == "BEGIN:VEVENT" {
            in_ev = true;
            title.clear();
            time_label.clear();
        } else if line == "END:VEVENT" && in_ev {
            in_ev = false;
            if !title.is_empty() {
                out.push(EdsEventSummary {
                    time_label: if time_label.is_empty() { "Upcoming".into() } else { time_label.clone() },
                    title: title.clone(),
                });
            }
        } else if in_ev {
            if let Some(v) = line.strip_prefix("SUMMARY:") {
                title = v.to_string();
            } else if let Some(v) = line.strip_prefix("X-ULTIMA-TIME:") {
                time_label = v.to_string();
            }
        }
    }
    out
}

#[derive(Debug, Clone)]
pub enum Message {
    /// Draws the panel again, so the time stays right.
    Tick,
    TogglePopup,
    /// Esc closes the window, like every menu.
    Escape,
    PopupClosed(Id),
    PrevMonth,
    NextMonth,
    OpenCalendarApp,
}

struct ClockApplet {
    core: Core,
    popup: Option<Id>,
    view_year: i32,
    view_month: u32,
    events: Vec<EdsEventSummary>,
    twelve_hours: bool,
}

/// Settings, Time: the switch "24-hour time".
fn twelve_hours() -> bool {
    dirs::config_dir()
        .and_then(|d| fs::read_to_string(d.join("cosmic/com.system76.CosmicAppletTime/v1/military_time")).ok())
        .is_some_and(|s| s.trim() == "false")
}

impl cosmic::Application for ClockApplet {
    type Executor = cosmic::SingleThreadExecutor;
    type Flags = ();
    type Message = Message;
    const APP_ID: &'static str = APP_ID;

    fn core(&self) -> &Core {
        &self.core
    }

    fn core_mut(&mut self) -> &mut Core {
        &mut self.core
    }

    fn init(core: Core, _flags: Self::Flags) -> (Self, Task<Self::Message>) {
        let now = Local::now();
        (
            Self {
                core,
                popup: None,
                view_year: now.year(),
                view_month: now.month(),
                events: load_eds_events(),
                twelve_hours: twelve_hours(),
            },
            Task::none(),
        )
    }

    fn on_close_requested(&self, id: Id) -> Option<Message> {
        Some(Message::PopupClosed(id))
    }

    fn subscription(&self) -> Subscription<Self::Message> {
        Subscription::batch([
            cosmic::iced::time::every(Duration::from_secs(1)).map(|_| Message::Tick),
            cosmic::iced::event::listen_with(|event, _, _| match event {
                cosmic::iced::Event::Keyboard(cosmic::iced::keyboard::Event::KeyPressed {
                    key: cosmic::iced::keyboard::Key::Named(cosmic::iced::keyboard::key::Named::Escape),
                    ..
                }) => Some(Message::Escape),
                _ => None,
            }),
        ])
    }

    fn view(&self) -> Element<'_, Self::Message> {
        let applet = &self.core.applet;
        let format = if self.twelve_hours { "%-I:%M %p" } else { "%H:%M" };
        let now = applet.text(Local::now().format(format).to_string());
        applet.autosize_window(applet.text_button(now, Message::TogglePopup)).into()
    }

    fn view_window(&self, _id: Id) -> Element<'_, Self::Message> {
        let now = Local::now();
        let month_title = NaiveDate::from_ymd_opt(self.view_year, self.view_month, 1)
            .map(|d| d.format("%B %Y").to_string())
            .unwrap_or_else(|| format!("{}-{:02}", self.view_year, self.view_month));

        let nav = Row::new()
            .spacing(6)
            .align_y(Alignment::Center)
            .width(Length::Fill)
            .push(button::standard("‹").on_press(Message::PrevMonth))
            .push(text(month_title).size(14).width(Length::Fill))
            .push(button::standard("›").on_press(Message::NextMonth));

        let mut weekday_hdr = Row::new().spacing(4).width(Length::Fill);
        for d in ["Mo", "Tu", "We", "Th", "Fr", "Sa", "Su"] {
            weekday_hdr = weekday_hdr.push(container(text(d).size(11)).center_x(Length::Fill));
        }

        let mut grid = Column::new().spacing(4).width(Length::Fill).push(weekday_hdr);
        for week in build_month_matrix(self.view_year, self.view_month) {
            let mut r = Row::new().spacing(4).width(Length::Fill);
            for cell in week {
                match cell {
                    Some(day) => {
                        let is_today = self.view_year == now.year()
                            && self.view_month == now.month()
                            && day == now.day();
                        // All days take the same space, so that the numbers stay in line.
                        let cell = container(text(format!("{day}")).size(12)).center_x(Length::Fill).center_y(Length::Fixed(26.0));
                        r = r.push(if is_today { cell.class(cosmic::theme::Container::custom(today_mark)) } else { cell });
                    }
                    None => {
                        r = r.push(container(text("")).width(Length::Fill).height(Length::Fixed(26.0)));
                    }
                }
            }
            grid = grid.push(r);
        }

        let mut ev_list = Column::new().spacing(4).width(Length::Fill);
        if self.events.is_empty() {
            ev_list = ev_list.push(text("No upcoming calendar events").size(11));
        } else {
            for ev in &self.events {
                ev_list = ev_list.push(
                    container(text(format!("{} · {}", ev.time_label, ev.title)).size(12))
                        .padding(6)
                        .width(Length::Fill)
                        .class(cosmic::theme::Container::Card),
                );
            }
        }

        let body = container(
            Column::new()
                .spacing(10)
                .padding(14)
                .width(Length::Fixed(320.0))
                .height(Length::Fixed(400.0))
                .push(nav)
                .push(grid)
                .push(divider::horizontal::default())
                .push(text("UPCOMING").size(11))
                .push(scrollable(ev_list).height(Length::Fill))
                .push(button::standard("Open Calendar").on_press(Message::OpenCalendarApp)),
        );
        // The window is as wide as its content, or a second frame shows around it.
        let size = Limits::NONE.min_width(320.0).max_width(320.0).min_height(1.0).max_height(400.0);
        self.core.applet.popup_container(body).limits(size).into()
    }

    fn style(&self) -> Option<cosmic::iced::theme::Style> {
        Some(cosmic::applet::style())
    }

    fn update(&mut self, message: Self::Message) -> Task<Self::Message> {
        match message {
            Message::Tick => {
                self.twelve_hours = twelve_hours();
                Task::none()
            }
            Message::Escape if self.popup.is_some() => self.update(Message::TogglePopup),
            Message::Escape => Task::none(),
            Message::TogglePopup => {
                if let Some(p) = self.popup.take() {
                    return cosmic::task::message(cosmic::Action::Surface(destroy_popup(p)));
                }
                self.events = load_eds_events();
                cosmic::task::message(cosmic::Action::Surface(app_popup::<Self>(
                    |_| Default::default(),
                    move |state: &mut Self| {
                        let new_id = Id::unique();
                        state.popup = Some(new_id);
                        let mut settings = state.core.applet.get_popup_settings(
                            state.core.main_window_id().unwrap(),
                            new_id,
                            None,
                            None,
                            None,
                        );
                        settings.positioner.size_limits = Limits::NONE
                            .min_width(320.0)
                            .max_width(320.0)
                            .min_height(400.0)
                            .max_height(400.0);
                        settings
                    },
                    None,
                )))
            }
            Message::PopupClosed(id) => {
                if self.popup == Some(id) {
                    self.popup = None;
                }
                Task::none()
            }
            Message::PrevMonth => {
                if self.view_month == 1 {
                    self.view_month = 12;
                    self.view_year -= 1;
                } else {
                    self.view_month -= 1;
                }
                Task::none()
            }
            Message::NextMonth => {
                if self.view_month == 12 {
                    self.view_month = 1;
                    self.view_year += 1;
                } else {
                    self.view_month += 1;
                }
                Task::none()
            }
            Message::OpenCalendarApp => {
                let _ = std::process::Command::new("ultima-calendar").spawn();
                Task::none()
            }
        }
    }
}

fn main() -> cosmic::iced::Result {
    cosmic::applet::run::<ClockApplet>(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_valid_month_calendar_matrix() {
        let matrix = build_month_matrix(2026, 12);
        assert!(matrix.len() >= 5);
        let total_days: usize = matrix.iter().flatten().filter(|c| c.is_some()).count();
        assert_eq!(total_days, 31);
    }
}
