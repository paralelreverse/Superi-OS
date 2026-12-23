//! The corner panel: connected devices, music, brightness, volume and the everyday switches, opened from
//! the network, volume and battery symbols in the panel.
//!
//! The symbols follow the real state every few seconds. Opening never waits for a service: the panel
//! appears at once with what is known, and fills in as answers arrive.

use crate::backends::{
    control_media, read_backlight, read_battery, read_media, read_volume, set_backlight, set_volume, toggle_mute, Battery, Media,
};
use crate::widgets::{tiles, Tile};
use cosmic::app::{Core, Task};
use cosmic::iced::window::Id;
use cosmic::iced::{Alignment, Length, Limits, Subscription};
use cosmic::surface::action::{app_popup, destroy_popup};
use cosmic::widget::{button, container, icon, scrollable, slider, text, Column, Row};
use cosmic::Element;
use std::collections::HashMap;
use std::path::Path;
use std::time::Duration;
use ultima_devices::noise::{self, NoiseMode, NoiseSupport};
use ultima_devices::run::start;
use ultima_devices::system::{self, battery_icon, volume_icon, NetworkState};
use ultima_devices::{bluez, connected_devices, ConnectedDevice};
use ultima_shell_common::theme::{CONTROL_DASHBOARD_HEIGHT_PX, CONTROL_DASHBOARD_WIDTH_PX};

pub const APP_ID: &str = "org.ultima.Shell.ControlDashboard";
/// The device list scrolls when it gets longer than this.
const DEVICES_MAX_HEIGHT: f32 = 270.0;

#[zbus::proxy(interface = "org.ultima.Freezer", default_service = "org.ultima.Freezer", default_path = "/org/ultima/Freezer")]
trait UltimaFreezerClient {
    fn get_frozen_count(&self) -> zbus::Result<u32>;
    fn thaw_all(&self) -> zbus::Result<u32>;
}

#[zbus::proxy(interface = "org.ultima.Hub", default_service = "org.ultima.Hub", default_path = "/org/ultima/Hub")]
trait UltimaHubDndClient {
    fn get_dnd(&self) -> zbus::Result<bool>;
    fn set_dnd(&self, enabled: bool) -> zbus::Result<bool>;
}

/// What the symbols in the panel need.
#[derive(Debug, Clone, Default)]
pub struct Symbols {
    network: Option<NetworkState>,
    volume: Option<(f32, bool)>,
    battery: Option<Battery>,
}

/// What only the open panel needs.
#[derive(Debug, Clone, Default)]
pub struct Details {
    devices: Vec<ConnectedDevice>,
    media: Option<Media>,
    bluetooth_on: Option<bool>,
    do_not_disturb: bool,
    paused_apps: u32,
}

#[derive(Debug, Clone)]
pub enum Message {
    Tick,
    Nothing,
    TogglePopup,
    /// Esc closes the window, like every menu.
    Escape,
    PopupClosed(Id),
    Symbols(Symbols),
    Details(Details),
    OpenSettings(&'static str),
    OpenDevice(String),
    Noise(NoiseSupport, NoiseMode),
    NoiseDone { address: String, before: Option<NoiseMode>, result: Result<(), String> },
    Media(&'static str),
    Brightness(f32),
    Volume(f32),
    Mute,
    Press(Tile),
    Refresh,
}

pub struct ControlDashboardApplet {
    core: Core,
    popup: Option<Id>,
    symbols: Symbols,
    details: Details,
    /// False until the first answers arrived, so that nothing wrong is claimed before.
    details_known: bool,
    brightness: Option<f32>,
    hotspot_on: bool,
    noise: HashMap<String, NoiseMode>,
    notice: Option<String>,
    ticks: u32,
}

async fn load_symbols() -> Symbols {
    let limit = ultima_devices::PATIENCE;
    let (network, volume) = tokio::join!(tokio::time::timeout(limit, system::network()), read_volume());
    Symbols { network: network.ok().flatten(), volume, battery: read_battery(Path::new("/sys/class/power_supply")) }
}

async fn load_details() -> Details {
    let limit = ultima_devices::PATIENCE;
    let session = async {
        let bus = zbus::Connection::session().await.ok()?;
        let paused = UltimaFreezerClientProxy::new(&bus).await.ok()?.get_frozen_count().await.unwrap_or(0);
        let quiet = UltimaHubDndClientProxy::new(&bus).await.ok()?.get_dnd().await.unwrap_or(false);
        Some((paused, quiet))
    };
    let (devices, media, bluetooth, session) = tokio::join!(
        connected_devices(),
        read_media(),
        tokio::time::timeout(limit, bluez::adapter()),
        tokio::time::timeout(limit, session),
    );
    let (paused_apps, do_not_disturb) = session.ok().flatten().unwrap_or_default();
    Details { devices, media, bluetooth_on: bluetooth.ok().flatten(), do_not_disturb, paused_apps }
}

fn app(m: Message) -> cosmic::Action<Message> {
    cosmic::Action::App(m)
}

impl ControlDashboardApplet {
    fn refresh_symbols() -> Task<Message> {
        Task::perform(load_symbols(), |s| app(Message::Symbols(s)))
    }

    fn refresh_details() -> Task<Message> {
        Task::perform(load_details(), |d| app(Message::Details(d)))
    }

    /// Asks again after a switch had time to take effect.
    fn refresh_soon() -> Task<Message> {
        Task::perform(tokio::time::sleep(Duration::from_millis(700)), |()| app(Message::Refresh))
    }

    fn device_card(&self, d: &ConnectedDevice) -> Element<'_, Message> {
        let names = Column::new()
            .spacing(1)
            .width(Length::Fill)
            .push(text::body(d.name.clone()))
            .push(text::caption(d.subtitle()));
        let mut line = Row::new()
            .spacing(12)
            .align_y(Alignment::Center)
            .push(icon::from_name(d.kind.picture()).size(48).icon().size(44))
            .push(names);
        if d.through.is_none() && d.kind == ultima_devices::kind::DeviceKind::Phone {
            line = line.push(button::icon(icon::from_name("go-next-symbolic")).on_press(Message::OpenDevice(d.id.clone())));
        }
        let mut card = Column::new().spacing(8).push(line);
        if let Some(support) = &d.noise {
            let chosen = self.noise.get(&support.address);
            let mut modes = Row::new().spacing(6);
            for mode in support.modes() {
                let press = Message::Noise(support.clone(), *mode);
                modes = modes.push(if chosen == Some(mode) {
                    button::suggested(mode.label()).on_press(press)
                } else {
                    button::standard(mode.label()).on_press(press)
                });
            }
            card = card.push(scrollable::horizontal(modes));
        }
        container(card).padding(10).width(Length::Fill).class(cosmic::theme::Container::Card).into()
    }

    fn devices(&self) -> Element<'_, Message> {
        let mut list = Column::new().spacing(8).width(Length::Fill);
        for d in &self.details.devices {
            list = list.push(self.device_card(d));
        }
        if self.details.devices.is_empty() {
            let words = if self.details_known { "Nothing connected" } else { "Looking…" };
            list = list.push(text::caption(words));
        }
        container(scrollable(container(list).padding([0, 10, 0, 0]))).max_height(DEVICES_MAX_HEIGHT).into()
    }

    fn media(&self, m: &Media) -> Element<'_, Message> {
        let mut names = Column::new().spacing(1).width(Length::Fill).push(text::body(m.title.clone()));
        if !m.artist.is_empty() {
            names = names.push(text::caption(m.artist.clone()));
        }
        let play = if m.playing { "media-playback-pause-symbolic" } else { "media-playback-start-symbolic" };
        container(
            Row::new()
                .spacing(4)
                .align_y(Alignment::Center)
                .push(names)
                .push(button::icon(icon::from_name("media-skip-backward-symbolic")).on_press(Message::Media("previous")))
                .push(button::icon(icon::from_name(play)).on_press(Message::Media("play-pause")))
                .push(button::icon(icon::from_name("media-skip-forward-symbolic")).on_press(Message::Media("next"))),
        )
        .padding(10)
        .width(Length::Fill)
        .class(cosmic::theme::Container::Card)
        .into()
    }

    fn sliders(&self) -> Element<'_, Message> {
        let mut box_ = Column::new().spacing(8);
        if let Some(b) = self.brightness {
            box_ = box_.push(
                Row::new()
                    .spacing(12)
                    .align_y(Alignment::Center)
                    .push(icon::from_name("display-brightness-symbolic").size(18))
                    .push(slider(1.0..=100.0, b, Message::Brightness)),
            );
        }
        let (level, muted) = self.symbols.volume.unwrap_or((0.0, true));
        box_ = box_.push(
            Row::new()
                .spacing(6)
                .align_y(Alignment::Center)
                .push(button::icon(icon::from_name(volume_icon(level, muted))).on_press(Message::Mute))
                .push(slider(0.0..=100.0, level, Message::Volume)),
        );
        container(box_).padding(10).width(Length::Fill).class(cosmic::theme::Container::Card).into()
    }

    fn is_on(&self, tile: Tile) -> bool {
        match tile {
            Tile::Wifi => self.symbols.network.as_ref().and_then(|n| n.wifi_on).unwrap_or(false),
            Tile::Bluetooth => self.details.bluetooth_on.unwrap_or(false),
            Tile::DoNotDisturb => self.details.do_not_disturb,
            Tile::Hotspot => self.hotspot_on,
            _ => false,
        }
    }

    fn switches(&self) -> Element<'_, Message> {
        let wifi = self.symbols.network.as_ref().and_then(|n| n.wifi_on);
        let all = tiles(wifi, self.details.bluetooth_on, self.details.paused_apps);
        let mut grid = Column::new().spacing(8).width(Length::Fill);
        for pair in all.chunks(2) {
            let mut row = Row::new().spacing(8).width(Length::Fill);
            for tile in pair {
                let label = match tile {
                    Tile::BackgroundApps => format!("{} {}", self.details.paused_apps, "apps paused"),
                    t => t.label().to_string(),
                };
                row = row.push(
                    button::custom(
                        Row::new()
                            .spacing(10)
                            .align_y(Alignment::Center)
                            .push(icon::from_name(tile.icon()).size(18))
                            .push(text::body(label)),
                    )
                    .padding([10, 12])
                    .width(Length::FillPortion(1))
                    .class(if self.is_on(*tile) { cosmic::theme::Button::Suggested } else { cosmic::theme::Button::Standard })
                    .on_press(Message::Press(*tile)),
                );
            }
            if pair.len() == 1 {
                row = row.push(cosmic::widget::Space::new().width(Length::FillPortion(1)));
            }
            grid = grid.push(row);
        }
        grid.into()
    }

    fn press(&mut self, tile: Tile) -> Task<Message> {
        let on = !self.is_on(tile);
        match tile {
            Tile::Wifi => {
                if let Some(n) = &mut self.symbols.network {
                    n.wifi_on = Some(on);
                }
                Task::perform(system::set_wifi(on), |_| app(Message::Refresh))
            }
            Tile::Bluetooth => {
                self.details.bluetooth_on = Some(on);
                Task::perform(bluez::set_powered(on), |_| app(Message::Refresh))
            }
            Tile::DoNotDisturb => {
                self.details.do_not_disturb = on;
                Task::perform(
                    async move {
                        if let Ok(bus) = zbus::Connection::session().await {
                            if let Ok(hub) = UltimaHubDndClientProxy::new(&bus).await {
                                let _ = hub.set_dnd(on).await;
                            }
                        }
                    },
                    |()| app(Message::Refresh),
                )
            }
            Tile::Hotspot => {
                self.hotspot_on = on;
                if on {
                    start("nmcli", &["device", "wifi", "hotspot"]);
                } else {
                    start("nmcli", &["connection", "down", "Hotspot"]);
                }
                Self::refresh_soon()
            }
            Tile::BackgroundApps => {
                self.details.paused_apps = 0;
                Task::perform(
                    async {
                        if let Ok(bus) = zbus::Connection::session().await {
                            if let Ok(freezer) = UltimaFreezerClientProxy::new(&bus).await {
                                let _ = freezer.thaw_all().await;
                            }
                        }
                    },
                    |()| app(Message::Refresh),
                )
            }
            Tile::SoundOutput => self.leave_to("ultima-settings-app", &["sound"]),
            Tile::ScreenLock => self.leave_to("loginctl", &["lock-session"]),
            Tile::Screenshot => self.leave_to("cosmic-screenshot", &[]),
        }
    }

    /// Starts something else and closes the panel.
    fn leave_to(&mut self, program: &str, args: &[&str]) -> Task<Message> {
        start(program, args);
        self.close()
    }

    fn close(&mut self) -> Task<Message> {
        match self.popup.take() {
            Some(p) => cosmic::task::message(cosmic::Action::Surface(destroy_popup(p))),
            None => Task::none(),
        }
    }
}

impl cosmic::Application for ControlDashboardApplet {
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
        let applet = Self {
            core,
            popup: None,
            symbols: Symbols { battery: read_battery(Path::new("/sys/class/power_supply")), ..Symbols::default() },
            details: Details::default(),
            details_known: false,
            brightness: None,
            hotspot_on: false,
            noise: HashMap::new(),
            notice: None,
            ticks: 0,
        };
        (applet, Self::refresh_symbols())
    }

    fn on_close_requested(&self, id: Id) -> Option<Message> {
        Some(Message::PopupClosed(id))
    }

    fn subscription(&self) -> Subscription<Self::Message> {
        Subscription::batch([
            cosmic::iced::time::every(Duration::from_secs(3)).map(|_| Message::Tick),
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
        let (_, size) = applet.suggested_size(true);
        let (side, top) = applet.suggested_padding(true);
        let network = self.symbols.network.as_ref().map(|n| n.network).unwrap_or_default();
        let (level, muted) = self.symbols.volume.unwrap_or((0.0, true));
        let mut icons = Row::new()
            .spacing(8)
            .align_y(Alignment::Center)
            .push(icon::from_name(network.icon()).size(size))
            .push(icon::from_name(volume_icon(level, muted)).size(size));
        if let Some(b) = &self.symbols.battery {
            icons = icons.push(icon::from_name(battery_icon(b.percent, b.charging)).size(size));
        }
        // As tall as the other panel buttons, so the icons line up with them.
        let button = button::custom(container(icons).center_y(Length::Fixed(f32::from(size + 2 * top))))
            .padding([0, side])
            .class(cosmic::theme::Button::AppletIcon)
            .on_press(Message::TogglePopup);
        applet.autosize_window(button).into()
    }

    fn view_window(&self, _id: Id) -> Element<'_, Self::Message> {
        let network = self.symbols.network.as_ref().map(|n| n.network).unwrap_or_default();
        let header = Row::new()
            .align_y(Alignment::Center)
            .spacing(8)
            .push(icon::from_name(network.icon()).size(16))
            .push(text::caption(network.label()).width(Length::Fill))
            .push(button::icon(icon::from_name("emblem-system-symbolic")).on_press(Message::OpenSettings("")));

        let mut body = Column::new()
            .spacing(10)
            .padding(14)
            .width(Length::Fixed(CONTROL_DASHBOARD_WIDTH_PX))
            .push(header)
            .push(text::caption_heading("Connected devices"))
            .push(self.devices());
        if let Some(m) = &self.details.media {
            body = body.push(self.media(m));
        }
        if let Some(n) = &self.notice {
            body = body.push(text::caption(n.clone()));
        }
        body = body.push(self.sliders()).push(self.switches());
        if let Some(b) = &self.symbols.battery {
            let line = if b.text.is_empty() { format!("Battery {} %", b.percent) } else { format!("Battery {} % · {}", b.percent, b.text) };
            body = body.push(text::caption(line));
        }

        self.core
            .applet
            .popup_container(body)
            .limits(
                Limits::NONE
                    .min_width(CONTROL_DASHBOARD_WIDTH_PX)
                    .max_width(CONTROL_DASHBOARD_WIDTH_PX)
                    .min_height(1.0)
                    .max_height(CONTROL_DASHBOARD_HEIGHT_PX),
            )
            .into()
    }

    fn style(&self) -> Option<cosmic::iced::theme::Style> {
        Some(cosmic::applet::style())
    }

    fn update(&mut self, message: Self::Message) -> Task<Self::Message> {
        match message {
            Message::Tick => {
                self.ticks = self.ticks.wrapping_add(1);
                // About once a minute, and not right after login.
                if self.ticks % 20 == 10 {
                    let offer = Task::perform(ultima_devices::offer::offer_extensions(), |()| app(Message::Nothing));
                    return Task::batch([Self::refresh_symbols(), offer]);
                }
                if self.popup.is_some() && self.ticks % 2 == 0 {
                    Task::batch([Self::refresh_symbols(), Self::refresh_details()])
                } else {
                    Self::refresh_symbols()
                }
            }
            Message::Nothing => Task::none(),
            Message::Refresh => Task::batch([Self::refresh_symbols(), Self::refresh_details()]),
            Message::Escape if self.popup.is_some() => self.update(Message::TogglePopup),
            Message::Escape => Task::none(),
            Message::TogglePopup => {
                if self.popup.is_some() {
                    return self.close();
                }
                self.notice = None;
                self.brightness = read_backlight(Path::new("/sys/class/backlight"));
                let open = cosmic::task::message(cosmic::Action::Surface(app_popup::<Self>(
                    |_| Default::default(),
                    move |state: &mut Self| {
                        let id = Id::unique();
                        state.popup = Some(id);
                        let mut settings =
                            state.core.applet.get_popup_settings(state.core.main_window_id().unwrap(), id, None, None, None);
                        settings.positioner.size_limits = Limits::NONE
                            .min_width(CONTROL_DASHBOARD_WIDTH_PX)
                            .max_width(CONTROL_DASHBOARD_WIDTH_PX)
                            .min_height(200.0)
                            .max_height(CONTROL_DASHBOARD_HEIGHT_PX);
                        settings
                    },
                    None,
                )));
                Task::batch([open, Self::refresh_symbols(), Self::refresh_details()])
            }
            Message::PopupClosed(id) => {
                if self.popup == Some(id) {
                    self.popup = None;
                }
                Task::none()
            }
            Message::Symbols(s) => {
                self.symbols = s;
                Task::none()
            }
            Message::Details(d) => {
                self.details = d;
                self.details_known = true;
                Task::none()
            }
            Message::OpenSettings(page) => {
                let args: &[&str] = if page.is_empty() { &[] } else { &[page] };
                self.leave_to("ultima-settings-app", args)
            }
            Message::OpenDevice(_) => self.leave_to("gapplication", &["launch", ultima_devices::phone::SERVICE]),
            Message::Noise(support, mode) => {
                self.notice = None;
                let address = support.address.clone();
                let before = self.noise.insert(address.clone(), mode);
                Task::perform(async move { noise::set(&support, mode).await }, move |result| {
                    app(Message::NoiseDone { address: address.clone(), before, result })
                })
            }
            Message::NoiseDone { address, before, result } => {
                if let Err(e) = result {
                    tracing::warn!("noise control: {e}");
                    self.notice = Some(e);
                    match before {
                        Some(mode) => self.noise.insert(address, mode),
                        None => self.noise.remove(&address),
                    };
                }
                Task::none()
            }
            Message::Media(command) => {
                control_media(command);
                if let (Some(m), "play-pause") = (&mut self.details.media, command) {
                    m.playing = !m.playing;
                }
                Self::refresh_soon()
            }
            Message::Brightness(v) => {
                self.brightness = Some(v);
                set_backlight(v);
                Task::none()
            }
            Message::Volume(v) => {
                self.symbols.volume = Some((v, false));
                set_volume(v);
                Task::none()
            }
            Message::Mute => {
                if let Some((_, muted)) = &mut self.symbols.volume {
                    *muted = !*muted;
                }
                toggle_mute();
                Task::none()
            }
            Message::Press(tile) => self.press(tile),
        }
    }
}
