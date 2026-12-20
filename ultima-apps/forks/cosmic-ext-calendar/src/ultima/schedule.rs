// SPDX-License-Identifier: GPL-3.0-only

//! The right-side "Schedule · Today & Tomorrow" panel and the Agenda view
//! (mockup 373).

use cosmic::{
    iced::{widget::container, Alignment, Border, Length},
    theme::{spacing, Container},
    widget, Element,
};
use time::{Date, Duration, Month, OffsetDateTime};

use crate::app::Message;
use crate::features::calendar::month::{agenda_date, month_name, weekday_name};
use crate::features::calendar::{item_color, CalendarMessage, ScheduleItem};
use crate::fl;

pub const PANEL_WIDTH: f32 = 300.0;

/// One event card with the calendar's color as a bar on the left.
fn card<'a>(item: ScheduleItem) -> Element<'a, Message> {
    let color = item.color;
    let bar = widget::container(widget::space::horizontal())
        .width(4)
        .height(Length::Fixed(34.0))
        .class(Container::custom(move |theme| container::Style {
            background: Some(item_color(theme, color).into()),
            border: Border {
                radius: 2.0.into(),
                ..Border::default()
            },
            ..Default::default()
        }));
    let mut meta = item.time.clone().unwrap_or_else(|| fl!("all-day"));
    if let Some(location) = &item.location {
        meta.push_str(" · ");
        meta.push_str(location);
    }
    if let Some(calendar) = &item.calendar {
        meta.push_str(" · ");
        meta.push_str(calendar);
    }
    let text = widget::column(vec![
        widget::text::body(item.title.clone()).into(),
        widget::text::caption(meta).into(),
    ])
    .spacing(2)
    .width(Length::Fill);
    let row = widget::row(vec![bar.into(), text.into()])
        .spacing(spacing().space_xs)
        .align_y(Alignment::Center);
    widget::button::custom(
        widget::container(row)
            .padding(spacing().space_xs)
            .width(Length::Fill)
            .class(Container::Card),
    )
    .padding(0)
    .width(Length::Fill)
    .class(cosmic::style::Button::Text)
    .name(item.title)
    .on_press(Message::Calendar(CalendarMessage::SelectSearchResult(
        item.key.0, item.key.1,
    )))
    .into()
}

fn section<'a>(title: String, items: Vec<ScheduleItem>) -> Element<'a, Message> {
    let mut column = widget::column(vec![widget::text::heading(title).into()])
        .spacing(spacing().space_xxs);
    if items.is_empty() {
        column = column.push(widget::text::caption(fl!("ultima-nothing-scheduled")));
    }
    for item in items {
        column = column.push(card(item));
    }
    column.into()
}

/// A small calendar of the month after `selected`.
fn mini_month<'a>(selected: OffsetDateTime) -> Element<'a, Message> {
    let date = selected.date();
    let (year, month) = match date.month() {
        Month::December => (date.year() + 1, Month::January),
        month => (date.year(), month.next()),
    };
    let Ok(first) = Date::from_calendar_date(year, month, 1) else {
        return widget::space::horizontal().into();
    };
    let start = first - Duration::days(i64::from(first.weekday().number_days_from_monday()));
    let mut grid = widget::column(vec![widget::text::heading(format!(
        "{} {year}",
        month_name(month)
    ))
    .into()])
    .spacing(2);
    let header = (0..7)
        .map(|offset| {
            let day = start + Duration::days(offset);
            let name: String = weekday_name(day.weekday()).chars().take(2).collect();
            widget::container(widget::text::caption(name))
                .width(Length::Fill)
                .align_x(Alignment::Center)
                .into()
        })
        .collect::<Vec<_>>();
    grid = grid.push(widget::row(header));
    for week in 0..6 {
        let cells = (0..7)
            .map(|weekday| {
                let day = start + Duration::days(week * 7 + weekday);
                if day.month() != month {
                    return widget::space::horizontal().width(Length::Fill).into();
                }
                widget::button::custom(
                    widget::container(widget::text::caption(day.day().to_string()))
                        .width(Length::Fill)
                        .align_x(Alignment::Center),
                )
                .padding([2, 0])
                .width(Length::Fill)
                .class(cosmic::style::Button::Text)
                .on_press(Message::Calendar(CalendarMessage::SelectDate(
                    selected.replace_date(day),
                )))
                .into()
            })
            .collect::<Vec<_>>();
        grid = grid.push(widget::row(cells));
    }
    widget::container(grid)
        .padding(spacing().space_xs)
        .class(Container::Card)
        .into()
}

/// The schedule panel: today, tomorrow, the next few events, and next month.
pub fn panel<'a>(
    today: Date,
    today_items: Vec<ScheduleItem>,
    tomorrow_items: Vec<ScheduleItem>,
    upcoming: Vec<ScheduleItem>,
    eds_connected: bool,
    new_event: Message,
    selected: OffsetDateTime,
) -> Element<'a, Message> {
    let header = widget::row(vec![
        widget::text::title4(fl!("ultima-schedule"))
            .width(Length::Fill)
            .into(),
        widget::button::suggested(fl!("ultima-new-event"))
            .on_press(new_event)
            .into(),
    ])
    .spacing(spacing().space_xs)
    .align_y(Alignment::Center);
    let status = widget::text::caption(if eds_connected {
        fl!("ultima-eds-connected")
    } else {
        fl!("ultima-eds-offline")
    });
    let tomorrow = today.next_day().unwrap_or(today);
    let mut content = widget::column(vec![
        header.into(),
        status.into(),
        section(
            format!("{} · {}", fl!("ultima-today"), agenda_date(today)),
            today_items,
        ),
        section(
            format!("{} · {}", fl!("ultima-tomorrow"), agenda_date(tomorrow)),
            tomorrow_items,
        ),
    ])
    .spacing(spacing().space_s);
    if !upcoming.is_empty() {
        content = content.push(section(fl!("ultima-upcoming"), upcoming));
    }
    content = content.push(mini_month(selected));
    widget::container(widget::scrollable(content.padding(spacing().space_xs)))
        .width(Length::Fixed(PANEL_WIDTH))
        .height(Length::Fill)
        .into()
}

/// The Agenda tab: the events of the coming days, grouped by day.
pub fn agenda<'a>(days: Vec<(Date, Vec<ScheduleItem>)>) -> Element<'a, Message> {
    let mut list = widget::column(Vec::new())
        .spacing(spacing().space_s)
        .width(Length::Fill);
    let mut any = false;
    for (day, items) in days {
        if items.is_empty() {
            continue;
        }
        any = true;
        list = list.push(section(agenda_date(day), items));
    }
    if !any {
        return widget::text::body(fl!("ultima-agenda-empty"))
            .apply(widget::container)
            .width(Length::Fill)
            .height(Length::Fill)
            .align_x(Alignment::Center)
            .align_y(Alignment::Center)
            .into();
    }
    widget::scrollable(list.padding(spacing().space_xs))
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}

use cosmic::Apply as _;
