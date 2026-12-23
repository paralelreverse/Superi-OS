//! Bottom-up ergonomic Control Dashboard `libcosmic` panel applet backed by real
//! Linux hardware/D-Bus probes (sysfs battery/backlight, PipeWire `wpctl`, `nmcli`,
//! `bluetoothctl`, MPRIS2 `playerctl`, `org.ultima.Hub`, `org.ultima.Freezer`).

use crate::backends::{
    control_mpris, execute_quick_toggle, probe_bluetooth_devices, probe_mpris_media,
    probe_wifi_enabled, read_backlight_pct, read_real_battery, read_volume_pct,
    run_bluetooth_action, set_backlight_pct, set_volume_pct, HardwareSnapshot, NO_BATTERY,
};
use crate::widgets::{
    default_quick_toggles, BluetoothDeviceCard, MediaPlayerState, QuickToggleId, QuickToggleTile,
};
use cosmic::app::{Core, Task};
use cosmic::iced::window::Id;
use cosmic::iced::{Alignment, Length, Limits};
use cosmic::surface::action::{app_popup, destroy_popup};
use cosmic::widget::{button, container, divider, icon, scrollable, slider, text, Column, Row};
use cosmic::Element;
use std::path::Path;
use ultima_shell_common::theme::{CONTROL_DASHBOARD_HEIGHT_PX, CONTROL_DASHBOARD_WIDTH_PX};

pub const APP_ID: &str = "org.ultima.Shell.ControlDashboard";

#[zbus::proxy(
    interface = "org.ultima.Freezer",
    default_service = "org.ultima.Freezer",
    default_path = "/org/ultima/Freezer"
)]
trait UltimaFreezerClient {
    fn get_frozen_count(&self) -> zbus::Result<u32>;
    fn thaw_all(&self) -> zbus::Result<u32>;
}

#[zbus::proxy(
    interface = "org.ultima.Hub",
    default_service = "org.ultima.Hub",
    default_path = "/org/ultima/Hub"
)]
trait UltimaHubDndClient {
    fn get_dnd(&self) -> zbus::Result<bool>;
    fn set_dnd(&self, enabled: bool) -> zbus::Result<bool>;
}

#[derive(Debug, Clone)]
pub enum Message {
    TogglePopup,
    PopupClosed(Id),
    RefreshHardware,
    HardwareLoaded(HardwareSnapshot),
    FreezerCountLoaded(u32),
    OpenSettings,
    BluetoothAction { address: String, action_id: String },
    MediaPrev,
    MediaPlayPause,
    MediaNext,
    MediaSeek(f32),
    BrightnessChanged(f32),
    VolumeChanged(f32),
    ToggleQuickTile(QuickToggleId),
}

pub struct ControlDashboardApplet {
    core: Core,
    popup: Option<Id>,
    bluetooth_devices: Vec<BluetoothDeviceCard>,
    media: MediaPlayerState,
    brightness: f32,
    volume: f32,
    quick_toggles: Vec<QuickToggleTile>,
    battery_pct: u8,
    battery_status: String,
    frozen_apps: u32,
}

impl ControlDashboardApplet {
    fn render_top_scrollable(&self) -> Element<'_, Message> {
        let mut top = Column::new().spacing(10).width(Length::Fill);

        top = top.push(text("BLUETOOTH DEVICES").size(11));
        if self.bluetooth_devices.is_empty() {
            top = top.push(
                container(text("No Bluetooth devices connected").size(12))
                    .padding(10)
                    .width(Length::Fill)
                    .class(cosmic::theme::Container::Card),
            );
        } else {
            for dev in &self.bluetooth_devices {
                let status = if dev.connected { "Connected" } else { "Disconnected" };
                let mut pills = Row::new().spacing(6);
                for act in &dev.actions {
                    let msg = Message::BluetoothAction {
                        address: dev.address.clone(),
                        action_id: act.id.clone(),
                    };
                    if act.active {
                        pills = pills.push(button::suggested(&act.label).on_press(msg));
                    } else {
                        pills = pills.push(button::standard(&act.label).on_press(msg));
                    }
                }
                let card = container(
                    Column::new()
                        .spacing(6)
                        .push(text(format!("{} · {}", dev.name, status)).size(13))
                        .push(pills),
                )
                .padding(8)
                .width(Length::Fill)
                .class(cosmic::theme::Container::Card);
                top = top.push(card);
            }
        }

        top = top.push(text("MUSIC PLAYER").size(11));
        let play_icon = if self.media.playing {
            "media-playback-pause-symbolic"
        } else {
            "media-playback-start-symbolic"
        };
        let media_card = container(
            Column::new()
                .spacing(6)
                .push(
                    Row::new()
                        .spacing(8)
                        .align_y(Alignment::Center)
                        .push(
                            Column::new()
                                .width(Length::Fill)
                                .push(text(&self.media.title).size(13))
                                .push(text(&self.media.artist).size(11)),
                        )
                        .push(button::icon(icon::from_name("media-skip-backward-symbolic")).on_press(Message::MediaPrev))
                        .push(button::icon(icon::from_name(play_icon)).on_press(Message::MediaPlayPause))
                        .push(button::icon(icon::from_name("media-skip-forward-symbolic")).on_press(Message::MediaNext)),
                )
                .push(slider(0.0..=1.0, self.media.progress_ratio, Message::MediaSeek)),
        )
        .padding(8)
        .width(Length::Fill)
        .class(cosmic::theme::Container::Card);

        top = top.push(media_card);

        scrollable(top).height(Length::Fill).into()
    }

    fn render_bottom_ergonomic_dock(&self) -> Element<'_, Message> {
        let sliders_box = container(
            Column::new()
                .spacing(6)
                .push(text("SLIDERS").size(11))
                .push(text("BRIGHTNESS").size(10))
                .push(slider(1.0..=100.0, self.brightness, Message::BrightnessChanged))
                .push(text("VOLUME").size(10))
                .push(slider(0.0..=100.0, self.volume, Message::VolumeChanged)),
        )
        .padding(8)
        .width(Length::Fill)
        .class(cosmic::theme::Container::Card);

        let mut grid = Column::new().spacing(6).width(Length::Fill);
        for chunk in self.quick_toggles.chunks(3) {
            let mut r = Row::new().spacing(6).width(Length::Fill);
            for tile in chunk {
                let mut label_col = Column::new().spacing(2).push(text(&tile.label).size(11));
                if let Some(sub) = &tile.subtitle {
                    label_col = label_col.push(text(sub).size(10));
                }
                let btn_class = if tile.active {
                    cosmic::theme::Button::Suggested
                } else {
                    cosmic::theme::Button::Standard
                };
                let btn = button::custom(
                    Row::new()
                        .spacing(6)
                        .align_y(Alignment::Center)
                        .push(icon::from_name(tile.icon_name.as_str()).size(16))
                        .push(label_col),
                )
                .padding(8)
                .width(Length::Fill)
                .class(btn_class)
                .on_press(Message::ToggleQuickTile(tile.id));
                r = r.push(btn);
            }
            grid = grid.push(r);
        }

        let footer = Column::new()
            .spacing(2)
            .push(text(format!("Battery: {}% · {}", self.battery_pct, self.battery_status)).size(11))
            .push(text(format!("0% CPU · {} background apps frozen", self.frozen_apps)).size(11));

        Column::new()
            .spacing(8)
            .width(Length::Fill)
            .push(sliders_box)
            .push(grid)
            .push(divider::horizontal::default())
            .push(footer)
            .into()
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
        let (battery_pct, battery_status) = read_real_battery(Path::new("/sys/class/power_supply"));
        let brightness = read_backlight_pct(Path::new("/sys/class/backlight"));
        let volume = read_volume_pct();

        let mut app = Self {
            core,
            popup: None,
            bluetooth_devices: Vec::new(),
            media: MediaPlayerState::default(),
            brightness,
            volume,
            quick_toggles: default_quick_toggles(0),
            battery_pct,
            battery_status,
            frozen_apps: 0,
        };
        let init_task = app.update(Message::RefreshHardware);
        (app, init_task)
    }

    fn on_close_requested(&self, id: Id) -> Option<Message> {
        Some(Message::PopupClosed(id))
    }

    fn view(&self) -> Element<'_, Self::Message> {
        let applet = &self.core.applet;
        let (_, icon_size) = applet.suggested_size(true);
        let (side, top) = applet.suggested_padding(true);
        let mut icons = Row::new()
            .spacing(8)
            .align_y(Alignment::Center)
            .push(icon::from_name("network-wireless-symbolic").size(icon_size))
            .push(icon::from_name("audio-volume-medium-symbolic").size(icon_size));
        if self.battery_status != NO_BATTERY {
            icons = icons.push(icon::from_name("battery-good-symbolic").size(icon_size));
        }

        // As tall as the other panel buttons, so the icons line up with them.
        let button = button::custom(
            container(icons).center_y(Length::Fixed(f32::from(icon_size + 2 * top))),
        )
        .padding([0, side])
        .class(cosmic::theme::Button::AppletIcon)
        .on_press(Message::TogglePopup);
        applet.autosize_window(button).into()
    }

    fn view_window(&self, _id: Id) -> Element<'_, Self::Message> {
        let header = Row::new()
            .align_y(Alignment::Center)
            .width(Length::Fill)
            .push(text("CONTROL DASHBOARD").size(13).width(Length::Fill))
            .push(
                button::icon(icon::from_name("emblem-system-symbolic"))
                    .on_press(Message::OpenSettings),
            );

        let body = Column::new()
            .spacing(10)
            .padding(14)
            .width(Length::Fixed(CONTROL_DASHBOARD_WIDTH_PX))
            .height(Length::Fixed(CONTROL_DASHBOARD_HEIGHT_PX))
            .push(header)
            .push(self.render_top_scrollable())
            .push(self.render_bottom_ergonomic_dock());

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
                        let mut popup_settings = state.core.applet.get_popup_settings(
                            state.core.main_window_id().unwrap(),
                            new_id,
                            None,
                            None,
                            None,
                        );
                        popup_settings.positioner.size_limits = Limits::NONE
                            .min_width(CONTROL_DASHBOARD_WIDTH_PX)
                            .max_width(CONTROL_DASHBOARD_WIDTH_PX)
                            .min_height(CONTROL_DASHBOARD_HEIGHT_PX)
                            .max_height(CONTROL_DASHBOARD_HEIGHT_PX);
                        popup_settings
                    },
                    None,
                )));
                Task::batch([open_task, self.update(Message::RefreshHardware)])
            }
            Message::PopupClosed(id) => {
                if self.popup == Some(id) {
                    self.popup = None;
                }
                Task::none()
            }
            Message::RefreshHardware => Task::perform(
                async move {
                    let (battery_pct, battery_status) = read_real_battery(Path::new("/sys/class/power_supply"));
                    let brightness = read_backlight_pct(Path::new("/sys/class/backlight"));
                    let volume = read_volume_pct();
                    let wifi_on = probe_wifi_enabled();
                    let bluetooth_devices = probe_bluetooth_devices();
                    let bt_on = !bluetooth_devices.is_empty();
                    let media = probe_mpris_media();

                    let mut frozen_apps = 0u32;
                    let mut dnd_on = false;
                    if let Ok(conn) = zbus::Connection::session().await {
                        if let Ok(fp) = UltimaFreezerClientProxy::new(&conn).await {
                            frozen_apps = fp.get_frozen_count().await.unwrap_or(0);
                        }
                        if let Ok(hp) = UltimaHubDndClientProxy::new(&conn).await {
                            dnd_on = hp.get_dnd().await.unwrap_or(false);
                        }
                    }

                    HardwareSnapshot {
                        battery_pct,
                        battery_status,
                        brightness,
                        volume,
                        wifi_on,
                        bt_on,
                        dnd_on,
                        frozen_apps,
                        bluetooth_devices,
                        media,
                    }
                },
                |snap| cosmic::Action::App(Message::HardwareLoaded(snap)),
            ),
            Message::HardwareLoaded(snap) => {
                self.battery_pct = snap.battery_pct;
                self.battery_status = snap.battery_status;
                self.brightness = snap.brightness;
                self.volume = snap.volume;
                self.bluetooth_devices = snap.bluetooth_devices;
                self.media = snap.media;
                self.frozen_apps = snap.frozen_apps;
                for tile in &mut self.quick_toggles {
                    match tile.id {
                        QuickToggleId::Wifi => tile.active = snap.wifi_on,
                        QuickToggleId::Bluetooth => tile.active = snap.bt_on,
                        QuickToggleId::DoNotDisturb => tile.active = snap.dnd_on,
                        QuickToggleId::AiFreezer => {
                            tile.subtitle = Some(format!("{} apps frozen", snap.frozen_apps));
                        }
                        _ => {}
                    }
                }
                Task::none()
            }
            Message::FreezerCountLoaded(count) => {
                self.frozen_apps = count;
                if let Some(tile) = self.quick_toggles.iter_mut().find(|t| t.id == QuickToggleId::AiFreezer) {
                    tile.subtitle = Some(format!("{count} apps frozen"));
                }
                Task::none()
            }
            Message::OpenSettings => {
                let _ = std::process::Command::new("ultima-settings-app").spawn();
                Task::none()
            }
            Message::BluetoothAction { address, action_id } => {
                run_bluetooth_action(&address, &action_id);
                if let Some(dev) = self.bluetooth_devices.iter_mut().find(|d| d.address == address) {
                    for act in &mut dev.actions {
                        if act.id == action_id {
                            act.active = !act.active;
                        }
                    }
                }
                Task::none()
            }
            Message::MediaPrev => {
                control_mpris("previous");
                self.update(Message::RefreshHardware)
            }
            Message::MediaPlayPause => {
                control_mpris("play-pause");
                self.media.playing = !self.media.playing;
                Task::none()
            }
            Message::MediaNext => {
                control_mpris("next");
                self.update(Message::RefreshHardware)
            }
            Message::MediaSeek(v) => {
                self.media.progress_ratio = v;
                Task::none()
            }
            Message::BrightnessChanged(v) => {
                self.brightness = v;
                set_backlight_pct(v);
                Task::none()
            }
            Message::VolumeChanged(v) => {
                self.volume = v;
                set_volume_pct(v);
                Task::none()
            }
            Message::ToggleQuickTile(id) => {
                let mut next_active = false;
                if let Some(tile) = self.quick_toggles.iter_mut().find(|t| t.id == id) {
                    tile.active = !tile.active;
                    next_active = tile.active;
                }
                execute_quick_toggle(id, next_active);

                if id == QuickToggleId::DoNotDisturb {
                    return Task::perform(
                        async move {
                            if let Ok(conn) = zbus::Connection::session().await {
                                if let Ok(hp) = UltimaHubDndClientProxy::new(&conn).await {
                                    let _ = hp.set_dnd(next_active).await;
                                }
                            }
                        },
                        |_| cosmic::Action::App(Message::RefreshHardware),
                    );
                }
                if id == QuickToggleId::AiFreezer && !next_active {
                    return Task::perform(
                        async move {
                            if let Ok(conn) = zbus::Connection::session().await {
                                if let Ok(proxy) = UltimaFreezerClientProxy::new(&conn).await {
                                    let _ = proxy.thaw_all().await;
                                }
                            }
                            0u32
                        },
                        |count| cosmic::Action::App(Message::FreezerCountLoaded(count)),
                    );
                }
                Task::none()
            }
        }
    }
}
