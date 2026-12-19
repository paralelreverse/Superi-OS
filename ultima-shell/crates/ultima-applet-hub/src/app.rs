//! `org.ultima.Shell.Hub` — Right-side semantic notification panel matching Screenshot 2:
//! - Header: `THE HUB` + live search toggle + DND bell toggle
//! - Filter pills: `All · N`, `Future · N`, `Messages · N`, `Alerts · N`, `System · N`
//! - `▲ FUTURE` timeline synced with Evolution Data Server (EDS)
//! - `● NOW · TODAY` urgency-ranked cards with inline `Reply` & 1-click `Confirm`
//! - `● EARLIER` time-decayed / completed alerts with `Clear` button

use cosmic::app::{Core, Task};
use cosmic::iced::window::Id;
use cosmic::iced::{Alignment, Length, Limits};
use cosmic::surface::action::{app_popup, destroy_popup};
use cosmic::widget::{button, container, divider, icon, scrollable, text, text_input, Column, Row};
use cosmic::Element;
use ultima_hubd::ranker::{HubCategory, HubNotification, NotificationClass};
use ultima_hubd::service::HubSnapshot;

pub const APP_ID: &str = "org.ultima.Shell.Hub";
const HUB_WIDTH_PX: f32 = 380.0;
const HUB_HEIGHT_PX: f32 = 680.0;

#[zbus::proxy(
    interface = "org.ultima.Hub",
    default_service = "org.ultima.Hub",
    default_path = "/org/ultima/Hub"
)]
trait UltimaHubClient {
    fn get_snapshot(&self) -> zbus::Result<String>;
    fn reply_notification(&self, id: u32, reply_text: &str) -> zbus::Result<bool>;
    fn confirm_calendar_event(&self, id: u32) -> zbus::Result<bool>;
    fn dismiss_notification(&self, id: u32) -> zbus::Result<bool>;
    fn clear_earlier(&self) -> zbus::Result<u32>;
    fn set_dnd(&self, enabled: bool) -> zbus::Result<bool>;
}

#[derive(Debug, Clone)]
pub enum Message {
    TogglePopup,
    PopupClosed(Id),
    RefreshSnapshot,
    SnapshotLoaded(HubSnapshot),
    SelectFilter(HubCategory),
    ToggleSearch,
    SearchChanged(String),
    ToggleDnd,
    ClearEarlier,
    StartReply(u32),
    ReplyDraftChanged(String),
    SendReply(u32),
    ConfirmProposal(u32),
    Dismiss(u32),
}

pub struct HubApplet {
    core: Core,
    popup: Option<Id>,
    snapshot: HubSnapshot,
    active_filter: HubCategory,
    search_open: bool,
    search_query: String,
    replying_id: Option<u32>,
    reply_draft: String,
}

impl HubApplet {
    fn matches_filter(&self, n: &HubNotification) -> bool {
        let cat_ok = match self.active_filter {
            HubCategory::All => true,
            HubCategory::Future => false,
            HubCategory::Messages => n.class == NotificationClass::Action,
            HubCategory::Alerts => matches!(n.class, NotificationClass::Live | NotificationClass::Passive),
            HubCategory::System => n.class == NotificationClass::System,
        };
        if !cat_ok {
            return false;
        }
        let q = self.search_query.trim().to_lowercase();
        if q.is_empty() {
            return true;
        }
        n.summary.to_lowercase().contains(&q)
            || n.body.to_lowercase().contains(&q)
            || n.app_name.to_lowercase().contains(&q)
    }

    fn render_notification_card<'a>(&'a self, n: &'a HubNotification) -> Element<'a, Message> {
        let class_tag = match n.class {
            NotificationClass::Live => format!("Live · {}", n.effective_score.round() as u32),
            NotificationClass::Action => format!("Action · {}", n.effective_score.round() as u32),
            NotificationClass::System => "System".into(),
            NotificationClass::Passive => format!("Passive · {}", n.effective_score.round() as u32),
        };

        let mut card = Column::new()
            .spacing(4)
            .width(Length::Fill)
            .push(
                Row::new()
                    .align_y(Alignment::Center)
                    .width(Length::Fill)
                    .push(text(&n.summary).size(13).width(Length::Fill))
                    .push(text(class_tag).size(11)),
            )
            .push(text(&n.body).size(12));

        let mut actions = Row::new().spacing(6);
        if n.inline_reply_supported && !n.replied {
            actions = actions.push(button::text("↩ Reply").on_press(Message::StartReply(n.id)));
        }
        if let Some(prop) = &n.proposed_event {
            if !n.confirmed {
                actions = actions.push(
                    button::text(format!("✦ {}", prop.button_label))
                        .on_press(Message::ConfirmProposal(n.id)),
                );
            }
        }
        actions = actions.push(button::text("×").on_press(Message::Dismiss(n.id)));
        card = card.push(actions);

        if self.replying_id == Some(n.id) {
            card = card.push(
                Row::new()
                    .spacing(6)
                    .push(
                        text_input("Write reply...", &self.reply_draft)
                            .on_input(Message::ReplyDraftChanged)
                            .on_submit(move |_| Message::SendReply(n.id))
                            .width(Length::Fill),
                    )
                    .push(button::text("Send").on_press(Message::SendReply(n.id))),
            );
        }

        container(card).padding(8).width(Length::Fill).into()
    }
}

impl cosmic::Application for HubApplet {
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
        (
            Self {
                core,
                popup: None,
                snapshot: HubSnapshot::default(),
                active_filter: HubCategory::All,
                search_open: false,
                search_query: String::new(),
                replying_id: None,
                reply_draft: String::new(),
            },
            Task::none(),
        )
    }

    fn on_close_requested(&self, id: Id) -> Option<Message> {
        Some(Message::PopupClosed(id))
    }

    fn view(&self) -> Element<'_, Self::Message> {
        let bell_icon = if self.snapshot.dnd_enabled {
            "notifications-disabled-symbolic"
        } else {
            "preferences-system-notifications-symbolic"
        };
        self.core
            .applet
            .icon_button(bell_icon)
            .on_press(Message::TogglePopup)
            .into()
    }

    fn view_window(&self, _id: Id) -> Element<'_, Self::Message> {
        let c = &self.snapshot.counts;
        let dnd_icon = if self.snapshot.dnd_enabled {
            "notifications-disabled-symbolic"
        } else {
            "preferences-system-notifications-symbolic"
        };

        let header = Row::new()
            .spacing(8)
            .align_y(Alignment::Center)
            .width(Length::Fill)
            .push(text("THE HUB").size(13).width(Length::Fill))
            .push(
                button::icon(icon::from_name("system-search-symbolic"))
                    .on_press(Message::ToggleSearch),
            )
            .push(button::icon(icon::from_name(dnd_icon)).on_press(Message::ToggleDnd));

        let pills = Column::new()
            .spacing(6)
            .push(
                Row::new()
                    .spacing(6)
                    .push(button::text(format!("All · {}", c.all)).on_press(Message::SelectFilter(HubCategory::All)))
                    .push(button::text(format!("Future · {}", c.future)).on_press(Message::SelectFilter(HubCategory::Future)))
                    .push(button::text(format!("Messages · {}", c.messages)).on_press(Message::SelectFilter(HubCategory::Messages)))
                    .push(button::text(format!("Alerts · {}", c.alerts)).on_press(Message::SelectFilter(HubCategory::Alerts))),
            )
            .push(
                Row::new()
                    .spacing(6)
                    .push(button::text(format!("System · {}", c.system)).on_press(Message::SelectFilter(HubCategory::System))),
            );

        let mut feed = Column::new().spacing(10).width(Length::Fill);

        if matches!(self.active_filter, HubCategory::All | HubCategory::Future) {
            feed = feed.push(text("▲ FUTURE").size(11));
            let q = self.search_query.trim().to_lowercase();
            let matching_future: Vec<_> = self
                .snapshot
                .future
                .iter()
                .filter(|ev| q.is_empty() || ev.title.to_lowercase().contains(&q))
                .collect();
            if matching_future.is_empty() {
                feed = feed.push(text("No upcoming EDS calendar events").size(12));
            } else {
                for ev in matching_future {
                    feed = feed.push(
                        container(
                            text(format!("{} · {} · {}", ev.day_label, ev.time_label, ev.title)).size(12),
                        )
                        .padding(6)
                        .width(Length::Fill),
                    );
                }
            }
            feed = feed.push(text("↑ Scroll up for further down the line").size(10));
        }

        if self.active_filter != HubCategory::Future {
            feed = feed.push(divider::horizontal::default()).push(text("● NOW · TODAY").size(11));
            for n in self.snapshot.now_today.iter().filter(|n| self.matches_filter(n)) {
                feed = feed.push(self.render_notification_card(n));
            }

            let earlier_header = Row::new()
                .align_y(Alignment::Center)
                .width(Length::Fill)
                .push(text("● EARLIER").size(11).width(Length::Fill))
                .push(button::text("Clear").on_press(Message::ClearEarlier));

            feed = feed.push(divider::horizontal::default()).push(earlier_header);
            for n in self.snapshot.earlier.iter().filter(|n| self.matches_filter(n)) {
                feed = feed.push(self.render_notification_card(n));
            }
        }

        let mut body = Column::new()
            .spacing(10)
            .padding(14)
            .width(Length::Fixed(HUB_WIDTH_PX))
            .height(Length::Fixed(HUB_HEIGHT_PX))
            .push(header);

        if self.search_open {
            body = body.push(
                text_input("Filter Hub notifications...", &self.search_query)
                    .on_input(Message::SearchChanged)
                    .width(Length::Fill),
            );
        }

        body = body.push(pills).push(scrollable(feed).height(Length::Fill));

        self.core.applet.popup_container(body).into()
    }

    fn style(&self) -> Option<cosmic::iced::theme::Style> {
        Some(cosmic::applet::style())
    }

    fn update(&mut self, message: Self::Message) -> Task<Self::Message> {
        match message {
            Message::TogglePopup => {
                if let Some(p) = self.popup.take() {
                    return cosmic::task::message(cosmic::Action::Surface(destroy_popup(p)));
                }
                let open_task = cosmic::task::message(cosmic::Action::Surface(app_popup::<Self>(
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
                            .min_width(HUB_WIDTH_PX)
                            .max_width(HUB_WIDTH_PX)
                            .min_height(HUB_HEIGHT_PX)
                            .max_height(HUB_HEIGHT_PX);
                        settings
                    },
                    None,
                )));
                Task::batch([open_task, self.update(Message::RefreshSnapshot)])
            }
            Message::PopupClosed(id) => {
                if self.popup == Some(id) {
                    self.popup = None;
                }
                Task::none()
            }
            Message::RefreshSnapshot => Task::perform(
                async move {
                    let Ok(conn) = zbus::Connection::session().await else {
                        return HubSnapshot::default();
                    };
                    let Ok(proxy) = UltimaHubClientProxy::new(&conn).await else {
                        return HubSnapshot::default();
                    };
                    proxy
                        .get_snapshot()
                        .await
                        .ok()
                        .and_then(|j| serde_json::from_str(&j).ok())
                        .unwrap_or_default()
                },
                |snap| cosmic::Action::App(Message::SnapshotLoaded(snap)),
            ),
            Message::SnapshotLoaded(snap) => {
                self.snapshot = snap;
                Task::none()
            }
            Message::SelectFilter(cat) => {
                self.active_filter = cat;
                Task::none()
            }
            Message::ToggleSearch => {
                self.search_open = !self.search_open;
                if !self.search_open {
                    self.search_query.clear();
                }
                Task::none()
            }
            Message::SearchChanged(v) => {
                self.search_query = v;
                Task::none()
            }
            Message::ToggleDnd => {
                let next = !self.snapshot.dnd_enabled;
                Task::perform(
                    async move {
                        if let Ok(conn) = zbus::Connection::session().await {
                            if let Ok(proxy) = UltimaHubClientProxy::new(&conn).await {
                                let _ = proxy.set_dnd(next).await;
                            }
                        }
                    },
                    |_| cosmic::Action::App(Message::RefreshSnapshot),
                )
            }
            Message::ClearEarlier => Task::perform(
                async move {
                    if let Ok(conn) = zbus::Connection::session().await {
                        if let Ok(proxy) = UltimaHubClientProxy::new(&conn).await {
                            let _ = proxy.clear_earlier().await;
                        }
                    }
                },
                |_| cosmic::Action::App(Message::RefreshSnapshot),
            ),
            Message::StartReply(id) => {
                self.replying_id = Some(id);
                self.reply_draft.clear();
                Task::none()
            }
            Message::ReplyDraftChanged(v) => {
                self.reply_draft = v;
                Task::none()
            }
            Message::SendReply(id) => {
                let text = std::mem::take(&mut self.reply_draft);
                self.replying_id = None;
                Task::perform(
                    async move {
                        if let Ok(conn) = zbus::Connection::session().await {
                            if let Ok(proxy) = UltimaHubClientProxy::new(&conn).await {
                                let _ = proxy.reply_notification(id, &text).await;
                            }
                        }
                    },
                    |_| cosmic::Action::App(Message::RefreshSnapshot),
                )
            }
            Message::ConfirmProposal(id) => Task::perform(
                async move {
                    if let Ok(conn) = zbus::Connection::session().await {
                        if let Ok(proxy) = UltimaHubClientProxy::new(&conn).await {
                            let _ = proxy.confirm_calendar_event(id).await;
                        }
                    }
                },
                |_| cosmic::Action::App(Message::RefreshSnapshot),
            ),
            Message::Dismiss(id) => Task::perform(
                async move {
                    if let Ok(conn) = zbus::Connection::session().await {
                        if let Ok(proxy) = UltimaHubClientProxy::new(&conn).await {
                            let _ = proxy.dismiss_notification(id).await;
                        }
                    }
                },
                |_| cosmic::Action::App(Message::RefreshSnapshot),
            ),
        }
    }
}
