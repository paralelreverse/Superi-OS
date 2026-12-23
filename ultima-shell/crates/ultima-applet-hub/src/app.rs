//! `org.ultima.Shell.Hub`: the bell at the far right of the panel and THE HUB
//! drawer (mockup 361):
//! - Header: `THE HUB` + search toggle + DND toggle
//! - Filter pills `All · N`, `Future · N`, `Messages · N`, `Alerts · N`, `System · N`
//!   (the active pill uses the theme accent, Ultima's gold)
//! - `▲ FUTURE` timeline from Evolution Data Server
//! - `● NOW · TODAY` urgency-ranked cards: app icon, age, score label, inline
//!   `↩ Reply`, `✦ Confirm (Add 20:00 to Future)` and the app's own actions
//! - `● EARLIER` decayed / completed items with `Clear`
//!
//! It also shows banners for new notifications, since The Hub replaces
//! cosmic-notifications: a small popup under the bell that does not take
//! keyboard focus and closes by itself. DND lets only critical ones through.

use cosmic::app::{Core, Task};
use cosmic::iced::window::Id;
use cosmic::iced::{Alignment, Color, Length, Limits, Subscription};
use cosmic::surface::action::{app_popup, destroy_popup};
use cosmic::widget::{button, container, divider, icon, mouse_area, scrollable, text, text_input, Column, Row};
use cosmic::Element;
use std::time::{Duration, Instant};
use ultima_hubd::ranker::{age_label, HubCategory, HubNotification, NotificationClass};
use ultima_hubd::service::HubSnapshot;

pub const APP_ID: &str = "org.ultima.Shell.Hub";
const HUB_WIDTH_PX: f32 = 380.0;
const HUB_HEIGHT_PX: f32 = 680.0;
const TOAST_MAX_HEIGHT_PX: f32 = 240.0;

/// Without these a popup is never wider than 360 pixels.
fn popup_limits(height: f32) -> Limits {
    Limits::NONE.min_width(HUB_WIDTH_PX).max_width(HUB_WIDTH_PX).min_height(1.0).max_height(height)
}
const TOAST_SECS: u64 = 7;
const CRITICAL_TOAST_SECS: u64 = 20;
const FALLBACK_ICON: &str = "preferences-system-notifications-symbolic";
const EARLIER_RED: Color = Color::from_rgb(0.90, 0.36, 0.33);

#[zbus::proxy(
    interface = "org.ultima.Hub",
    default_service = "org.ultima.Hub",
    default_path = "/org/ultima/Hub"
)]
trait UltimaHubClient {
    fn get_snapshot(&self) -> zbus::Result<String>;
    fn get_revision(&self) -> zbus::Result<u64>;
    fn reply_notification(&self, id: u32, reply_text: &str) -> zbus::Result<bool>;
    fn invoke_action(&self, id: u32, action_key: &str) -> zbus::Result<bool>;
    fn confirm_calendar_event(&self, id: u32) -> zbus::Result<bool>;
    fn dismiss_notification(&self, id: u32) -> zbus::Result<bool>;
    fn clear_earlier(&self) -> zbus::Result<u32>;
    fn set_dnd(&self, enabled: bool) -> zbus::Result<bool>;
}

/// One write call to the daemon; the snapshot is re-read afterwards.
#[derive(Debug, Clone)]
pub enum HubCall {
    Reply(u32, String),
    Invoke(u32, String),
    Confirm(u32),
    Dismiss(u32),
    ClearEarlier,
    SetDnd(bool),
}

#[derive(Debug, Clone)]
pub enum Message {
    Connected(Option<zbus::Connection>),
    Tick,
    Revision(Option<u64>),
    TogglePopup,
    /// Esc closes the window, like every menu.
    Escape,
    PopupClosed(Id),
    RefreshSnapshot,
    SnapshotLoaded(Option<HubSnapshot>),
    SelectFilter(HubCategory),
    ToggleSearch,
    SearchChanged(String),
    ToggleDnd,
    StartReply(u32),
    ReplyDraftChanged(String),
    SendReply(u32),
    OpenNotification(u32),
    Call(HubCall),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PopupKind {
    Hub,
    Toast,
}

pub struct HubApplet {
    core: Core,
    conn: Option<zbus::Connection>,
    popup: Option<(Id, PopupKind)>,
    snapshot: HubSnapshot,
    loaded: bool,
    fetching: bool,
    active_filter: HubCategory,
    search_open: bool,
    search_query: String,
    replying_id: Option<u32>,
    reply_draft: String,
    /// Highest id already seen; anything above it is new and may get a banner.
    max_seen_id: u32,
    toast: Option<(u32, Instant)>,
}

fn class_tag(n: &HubNotification) -> String {
    let score = n.effective_score.round() as u32;
    match n.class {
        NotificationClass::Live => format!("Live · {score}"),
        NotificationClass::Action => format!("Action · {score}"),
        NotificationClass::System => "System".into(),
        NotificationClass::Passive => format!("Passive · {score}"),
    }
}

fn app_icon<'a>(n: &HubNotification) -> Element<'a, Message> {
    let name = if n.app_icon.is_empty() { FALLBACK_ICON } else { n.app_icon.as_str() };
    if let Some(path) = name.strip_prefix("file://").or_else(|| name.starts_with('/').then_some(name)) {
        cosmic::widget::icon(icon::from_path(std::path::PathBuf::from(path))).size(28).into()
    } else {
        icon::from_name(name.to_string()).size(28).icon().into()
    }
}

impl HubApplet {
    fn all_notifications(&self) -> impl Iterator<Item = &HubNotification> {
        self.snapshot.now_today.iter().chain(self.snapshot.earlier.iter())
    }

    fn find(&self, id: u32) -> Option<&HubNotification> {
        self.all_notifications().find(|n| n.id == id)
    }

    fn matches_filter(&self, n: &HubNotification) -> bool {
        let cat_ok = match self.active_filter {
            HubCategory::All => true,
            HubCategory::Future => false,
            other => n.class.category() == other,
        };
        if !cat_ok {
            return false;
        }
        let q = self.search_query.trim().to_lowercase();
        q.is_empty()
            || n.summary.to_lowercase().contains(&q)
            || n.body.to_lowercase().contains(&q)
            || n.app_name.to_lowercase().contains(&q)
    }

    fn call(&self, call: HubCall) -> Task<Message> {
        let Some(conn) = self.conn.clone() else {
            return self.connect();
        };
        Task::perform(
            async move {
                let Ok(proxy) = UltimaHubClientProxy::new(&conn).await else { return };
                let _ = match call {
                    HubCall::Reply(id, text) => proxy.reply_notification(id, &text).await.map(|_| ()),
                    HubCall::Invoke(id, key) => proxy.invoke_action(id, &key).await.map(|_| ()),
                    HubCall::Confirm(id) => proxy.confirm_calendar_event(id).await.map(|_| ()),
                    HubCall::Dismiss(id) => proxy.dismiss_notification(id).await.map(|_| ()),
                    HubCall::ClearEarlier => proxy.clear_earlier().await.map(|_| ()),
                    HubCall::SetDnd(on) => proxy.set_dnd(on).await.map(|_| ()),
                };
            },
            |_| cosmic::Action::App(Message::RefreshSnapshot),
        )
    }

    fn connect(&self) -> Task<Message> {
        Task::perform(
            async { zbus::Connection::session().await.ok() },
            |c| cosmic::Action::App(Message::Connected(c)),
        )
    }

    fn open_popup(&mut self, kind: PopupKind) -> Task<Message> {
        let (min_h, max_h) = match kind {
            PopupKind::Hub => (HUB_HEIGHT_PX, HUB_HEIGHT_PX),
            PopupKind::Toast => (1.0, TOAST_MAX_HEIGHT_PX),
        };
        cosmic::task::message(cosmic::Action::Surface(app_popup::<Self>(
            |_| Default::default(),
            move |state: &mut Self| {
                let new_id = Id::unique();
                state.popup = Some((new_id, kind));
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
                    .min_height(min_h)
                    .max_height(max_h);
                if kind == PopupKind::Toast {
                    // A banner must not steal keyboard focus from the user's window.
                    settings.grab = false;
                }
                settings
            },
            None,
        )))
    }

    fn close_popup(&mut self) -> Task<Message> {
        match self.popup.take() {
            Some((id, _)) => cosmic::task::message(cosmic::Action::Surface(destroy_popup(id))),
            None => Task::none(),
        }
    }

    /// Pick a banner for notifications that arrived since the last snapshot.
    fn new_toast(&mut self) -> Option<u32> {
        let previous = self.max_seen_id;
        let max_now = self.all_notifications().map(|n| n.id).max().unwrap_or(0);
        self.max_seen_id = self.max_seen_id.max(max_now);
        if !self.loaded {
            return None; // first load: history, not news
        }
        let dnd = self.snapshot.dnd_enabled;
        self.snapshot
            .now_today
            .iter()
            .filter(|n| n.id > previous && (!dnd || n.urgency >= 2))
            .max_by(|a, b| a.effective_score.total_cmp(&b.effective_score))
            .map(|n| n.id)
    }

    fn render_card<'a>(&'a self, n: &'a HubNotification, compact: bool) -> Element<'a, Message> {
        let now = self.snapshot.generated_at_unix.max(n.created_at_unix);
        let title_row = Row::new()
            .spacing(6)
            .align_y(Alignment::Center)
            .width(Length::Fill)
            .push(text::body(n.summary.as_str()).width(Length::Fill))
            .push(text::caption(age_label(n.created_at_unix, now)))
            .push(text::caption(class_tag(n)));

        let mut details = Column::new()
            .spacing(4)
            .width(Length::Fill)
            .push(text::caption(n.app_name.as_str()))
            .push(title_row);
        if !n.body.is_empty() {
            let body: String = if compact && n.body.chars().count() > 140 {
                n.body.chars().take(140).chain("…".chars()).collect()
            } else {
                n.body.clone()
            };
            details = details.push(text::body(body));
        }

        let mut actions = Row::new().spacing(6);
        if n.inline_reply_supported && !n.replied {
            actions = actions.push(button::standard("↩ Reply").on_press(Message::StartReply(n.id)));
        }
        if let Some(prop) = &n.proposed_event {
            if !n.confirmed {
                actions = actions.push(
                    button::suggested(format!("✦ {}", prop.button_label))
                        .on_press(Message::Call(HubCall::Confirm(n.id))),
                );
                }
        }
        if !n.actioned {
            for a in n.actions.iter().take(if compact { 1 } else { 2 }) {
                actions = actions.push(
                    button::standard(a.label.as_str()).on_press(Message::Call(HubCall::Invoke(n.id, a.key.clone()))),
                );
                }
        }
        actions = actions.push(button::text("×").on_press(Message::Call(HubCall::Dismiss(n.id))));
        details = details.push(actions);

        if self.replying_id == Some(n.id) {
            let placeholder = n.reply_placeholder.clone().unwrap_or_else(|| "Write a reply…".into());
            details = details.push(
                Row::new()
                    .spacing(6)
                    .push(
                        text_input(placeholder, &self.reply_draft)
                            .on_input(Message::ReplyDraftChanged)
                            .on_submit(move |_| Message::SendReply(n.id))
                            .width(Length::Fill),
                    )
                    .push(button::suggested("Send").on_press(Message::SendReply(n.id))),
            );
        }

        let card = Row::new()
            .spacing(10)
            .align_y(Alignment::Start)
            .push(app_icon(n))
            .push(details);
        let card = container(card).padding(10).width(Length::Fill).class(cosmic::theme::Container::Card);
        if n.has_default_action && !n.actioned {
            mouse_area(card).on_press(Message::OpenNotification(n.id)).into()
        } else {
            card.into()
        }
    }

    fn pill<'a>(&self, label: String, cat: HubCategory) -> Element<'a, Message> {
        let b = if self.active_filter == cat { button::suggested(label) } else { button::standard(label) };
        b.on_press(Message::SelectFilter(cat)).into()
    }

    fn section_header<'a>(label: &'a str, color: Option<Color>) -> Element<'a, Message> {
        let t = text::heading(label);
        match color {
            Some(c) => t.class(cosmic::theme::Text::Color(c)).into(),
            None => t.class(cosmic::theme::Text::Accent).into(),
        }
    }

    fn hub_view(&self) -> Element<'_, Message> {
        let c = &self.snapshot.counts;
        let dnd_icon = if self.snapshot.dnd_enabled { "notifications-disabled-symbolic" } else { FALLBACK_ICON };

        let header = Row::new()
            .spacing(8)
            .align_y(Alignment::Center)
            .width(Length::Fill)
            .push(text::title4("THE HUB").width(Length::Fill))
            .push(button::icon(icon::from_name("system-search-symbolic")).on_press(Message::ToggleSearch))
            .push(button::icon(icon::from_name(dnd_icon)).on_press(Message::ToggleDnd));

        let pills = Column::new()
            .spacing(6)
            .push(
                Row::new()
                    .spacing(6)
                    .push(self.pill(format!("All · {}", c.all), HubCategory::All))
                    .push(self.pill(format!("Future · {}", c.future), HubCategory::Future))
                    .push(self.pill(format!("Messages · {}", c.messages), HubCategory::Messages)),
            )
            .push(
                Row::new()
                    .spacing(6)
                    .push(self.pill(format!("Alerts · {}", c.alerts), HubCategory::Alerts))
                    .push(self.pill(format!("System · {}", c.system), HubCategory::System)),
            );

        let mut feed = Column::new().spacing(10).width(Length::Fill);

        if self.loaded && !self.snapshot.capture_active {
            feed = feed.push(text::caption(
                "Another notification service is running. The Hub takes over when it stops.",
            ));
        } else if !self.loaded {
            feed = feed.push(text::caption("The Hub service is not running."));
        }

        if matches!(self.active_filter, HubCategory::All | HubCategory::Future) {
            feed = feed
                .push(text::caption("↑ Scroll up for further down the line"))
                .push(Self::section_header("▲ FUTURE", None));
            let q = self.search_query.trim().to_lowercase();
            let mut any = false;
            for ev in self.snapshot.future.iter().filter(|ev| q.is_empty() || ev.title.to_lowercase().contains(&q)) {
                any = true;
                let row = Row::new()
                    .spacing(8)
                    .align_y(Alignment::Center)
                    .push(text::caption(ev.day_label.as_str()))
                    .push(text::body(ev.title.as_str()).width(Length::Fill))
                    .push(text::caption(ev.time_label.as_str()));
                feed = feed.push(container(row).padding(8).width(Length::Fill).class(cosmic::theme::Container::Card));
            }
            if !any {
                feed = feed.push(text::caption("Nothing coming up in your calendars"));
            }
            if self.loaded && !self.snapshot.eds_online {
                feed = feed.push(text::caption("Calendar service offline: confirmed events are kept locally"));
            }
        }

        if self.active_filter != HubCategory::Future {
            feed = feed.push(divider::horizontal::default()).push(Self::section_header("● NOW · TODAY", None));
            for n in self.snapshot.now_today.iter().filter(|n| self.matches_filter(n)) {
                feed = feed.push(self.render_card(n, false));
            }

            let earlier_header = Row::new()
                .align_y(Alignment::Center)
                .width(Length::Fill)
                .push(container(Self::section_header("● EARLIER", Some(EARLIER_RED))).width(Length::Fill))
                .push(button::text("Clear").on_press(Message::Call(HubCall::ClearEarlier)));
            feed = feed.push(divider::horizontal::default()).push(earlier_header);
            for n in self.snapshot.earlier.iter().filter(|n| self.matches_filter(n)) {
                feed = feed.push(self.render_card(n, false));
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
                text_input("Search The Hub…", &self.search_query)
                    .on_input(Message::SearchChanged)
                    .width(Length::Fill),
            );
        }
        body = body.push(pills).push(scrollable(feed).height(Length::Fill));
        self.core.applet.popup_container(body).limits(popup_limits(HUB_HEIGHT_PX)).into()
    }

    fn toast_view(&self) -> Element<'_, Message> {
        let content: Element<'_, Message> = match self.toast.and_then(|(id, _)| self.find(id)) {
            Some(n) => self.render_card(n, true),
            None => text::caption("").into(),
        };
        self.core
            .applet
            .popup_container(container(content).padding(8).width(Length::Fixed(HUB_WIDTH_PX)))
            .limits(popup_limits(TOAST_MAX_HEIGHT_PX))
            .into()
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
        let app = Self {
            core,
            conn: None,
            popup: None,
            snapshot: HubSnapshot::default(),
            loaded: false,
            fetching: false,
            active_filter: HubCategory::All,
            search_open: false,
            search_query: String::new(),
            replying_id: None,
            reply_draft: String::new(),
            max_seen_id: 0,
            toast: None,
        };
        let task = app.connect();
        (app, task)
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
        let bell = if self.snapshot.dnd_enabled { "notifications-disabled-symbolic" } else { FALLBACK_ICON };
        self.core.applet.icon_button(bell).on_press(Message::TogglePopup).into()
    }

    fn view_window(&self, id: Id) -> Element<'_, Self::Message> {
        match self.popup {
            Some((pid, PopupKind::Toast)) if pid == id => self.toast_view(),
            _ => self.hub_view(),
        }
    }

    fn style(&self) -> Option<cosmic::iced::theme::Style> {
        Some(cosmic::applet::style())
    }

    fn update(&mut self, message: Self::Message) -> Task<Self::Message> {
        match message {
            Message::Connected(conn) => {
                self.conn = conn;
                if self.conn.is_some() {
                    return self.update(Message::RefreshSnapshot);
                }
                Task::none()
            }
            Message::Tick => {
                let mut tasks = Vec::new();
                if let Some((_, deadline)) = self.toast {
                    if Instant::now() >= deadline {
                        self.toast = None;
                        if matches!(self.popup, Some((_, PopupKind::Toast))) {
                            tasks.push(self.close_popup());
                        }
                    }
                }
                match self.conn.clone() {
                    Some(conn) if !self.fetching => tasks.push(Task::perform(
                        async move {
                            let proxy = UltimaHubClientProxy::new(&conn).await.ok()?;
                            proxy.get_revision().await.ok()
                        },
                        |r| cosmic::Action::App(Message::Revision(r)),
                    )),
                    None => tasks.push(self.connect()),
                    _ => {}
                }
                Task::batch(tasks)
            }
            Message::Revision(rev) => match rev {
                Some(r) if !self.loaded || r != self.snapshot.revision => self.update(Message::RefreshSnapshot),
                Some(_) => Task::none(),
                None => {
                    // The daemon is not answering; show that, and keep polling.
                    self.loaded = false;
                    Task::none()
                }
            },
            Message::Escape if matches!(self.popup, Some((_, PopupKind::Hub))) => self.update(Message::TogglePopup),
            Message::Escape => Task::none(),
            Message::TogglePopup => match self.popup {
                Some((_, PopupKind::Hub)) => self.close_popup(),
                Some((_, PopupKind::Toast)) => {
                    self.toast = None;
                    let close = self.close_popup();
                    Task::batch([close, self.open_popup(PopupKind::Hub), self.update(Message::RefreshSnapshot)])
                }
                None => Task::batch([self.open_popup(PopupKind::Hub), self.update(Message::RefreshSnapshot)]),
            },
            Message::PopupClosed(id) => {
                if self.popup.is_some_and(|(pid, _)| pid == id) {
                    if matches!(self.popup, Some((_, PopupKind::Toast))) {
                        self.toast = None;
                    }
                    self.popup = None;
                }
                Task::none()
            }
            Message::RefreshSnapshot => {
                let Some(conn) = self.conn.clone() else { return self.connect() };
                self.fetching = true;
                Task::perform(
                    async move {
                        let proxy = UltimaHubClientProxy::new(&conn).await.ok()?;
                        let json = proxy.get_snapshot().await.ok()?;
                        serde_json::from_str::<HubSnapshot>(&json).ok()
                    },
                    |snap| cosmic::Action::App(Message::SnapshotLoaded(snap)),
                )
            }
            Message::SnapshotLoaded(snap) => {
                self.fetching = false;
                let Some(snap) = snap else {
                    self.loaded = false;
                    return Task::none();
                };
                self.snapshot = snap;
                let toast = self.new_toast();
                self.loaded = true;
                match (toast, self.popup) {
                    (Some(id), None) => {
                        let critical = self.find(id).is_some_and(|n| n.urgency >= 2);
                        let secs = if critical { CRITICAL_TOAST_SECS } else { TOAST_SECS };
                        self.toast = Some((id, Instant::now() + Duration::from_secs(secs)));
                        self.open_popup(PopupKind::Toast)
                    }
                    (Some(id), Some((_, PopupKind::Toast))) => {
                        self.toast = Some((id, Instant::now() + Duration::from_secs(TOAST_SECS)));
                        Task::none()
                    }
                    _ => Task::none(),
                }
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
            Message::ToggleDnd => self.call(HubCall::SetDnd(!self.snapshot.dnd_enabled)),
            Message::StartReply(id) => {
                self.replying_id = Some(id);
                self.reply_draft.clear();
                // Typing needs keyboard focus, which a banner does not have.
                if matches!(self.popup, Some((_, PopupKind::Toast))) {
                    self.toast = None;
                    let close = self.close_popup();
                    return Task::batch([close, self.open_popup(PopupKind::Hub)]);
                }
                Task::none()
            }
            Message::ReplyDraftChanged(v) => {
                self.reply_draft = v;
                Task::none()
            }
            Message::SendReply(id) => {
                let text = std::mem::take(&mut self.reply_draft);
                self.replying_id = None;
                if text.trim().is_empty() {
                    return Task::none();
                }
                self.call(HubCall::Reply(id, text))
            }
            Message::OpenNotification(id) => {
                let close = self.close_popup();
                self.toast = None;
                Task::batch([close, self.call(HubCall::Invoke(id, "default".into()))])
            }
            Message::Call(call) => {
                if let HubCall::Dismiss(id) = &call {
                    if self.toast.is_some_and(|(t, _)| t == *id) {
                        self.toast = None;
                        let close = self.close_popup();
                        return Task::batch([close, self.call(call)]);
                    }
                }
                self.call(call)
            }
        }
    }
}
