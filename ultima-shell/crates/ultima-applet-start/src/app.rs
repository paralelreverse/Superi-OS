//! Corner Start Menu `libcosmic` panel applet supporting:
//! - Real FreeDesktop `.desktop` app scanning + Steam `.acf` auto-import into `Games`
//! - Persisted `Ultima` vs `Clear Wall` mode & custom categories (`~/.config/ultima/settings.json`)
//! - Inline `org.ultima.Search` result cards with timestamp jump (`Play from 0:28`) & `Show in Files`
//! - Circular coral-red Power button (`button::destructive`) + Lock strictly inside the footer

use crate::search_view::{render_inline_search, SearchViewMessage};
use cosmic::app::{Core, Task};
use cosmic::iced::window::Id;
use cosmic::iced::{Alignment, Length, Limits};
use cosmic::surface::action::{app_popup, destroy_popup};
use cosmic::widget::{
    button, container, icon, mouse_area, scrollable, text, text_input, toggler, Column,
    Row,
};
use cosmic::Element;
use std::path::Path;
use std::process::Command;
use ultima_shell_common::config::{StartMenuConfig, StartMenuMode};
use ultima_shell_common::dbus::{
    is_conversational_query, FooterPowerAction, SearchCategory, SearchResponse,
    UltimaAssistantProxy,
};
use ultima_shell_common::desktop_entries::{
    launch_desktop_exec, scan_desktop_entries, search_apps, two_line_label, DesktopAppEntry,
};
use ultima_shell_common::steam::{discover_steam_games, SteamGame};
use ultima_shell_common::theme::{START_MENU_HEIGHT_PX, START_MENU_WIDTH_PX};
use ultima_shell_common::user_settings::UltimaUserSettings;

pub const APP_ID: &str = "org.ultima.Shell.StartMenu";
/// Characters that fit in one line under an icon.
const LABEL_CHARS: usize = 14;

#[derive(Debug, Clone)]
pub struct AppTile {
    pub app_id: String,
    pub label: String,
    pub icon_name: String,
    pub exec_cmd: String,
    pub is_windows: bool,
    pub is_system: bool,
}

#[derive(Debug, Clone)]
pub enum Message {
    TogglePopup,
    /// Esc closes the window, like every menu.
    Escape,
    PopupClosed(Id),
    SearchChanged(String),
    ClearSearch,
    SearchSubmit,
    SearchResultReady(SearchResponse),
    SearchView(SearchViewMessage),
    FocusSearch,
    LaunchApp(String),
    OpenAppContext(AppTile),
    CloseAppContext,
    TogglePinApp(String),
    OpenAppSettings(String),
    RequestUninstall,
    CancelUninstall,
    ToggleKeepData(bool),
    ConfirmUninstall,
    UninstallFinished { ok: bool, message: String },
    TogglePowerMenu,
    ExecutePower(FooterPowerAction),
}

pub struct StartMenuApplet {
    core: Core,
    popup: Option<Id>,
    config: StartMenuConfig,
    desktop_apps: Vec<DesktopAppEntry>,
    search_id: cosmic::widget::Id,
    search_query: String,
    search_response: SearchResponse,
    steam_games: Vec<SteamGame>,
    power_menu_open: bool,
    pinned_apps: Vec<String>,
    context_target: Option<AppTile>,
    confirm_uninstall: bool,
    keep_data_on_uninstall: bool,
    uninstall_status: Option<String>,
}

impl StartMenuApplet {
    fn reload_user_settings(&mut self) {
        let user = UltimaUserSettings::load();
        self.config.mode = user.start_menu_mode();
        if !user.start_menu_categories.is_empty() {
            self.config.categories = user.start_menu_categories;
        }
        self.pinned_apps = user.pinned_apps;
    }

    fn persist_user_settings(&self) {
        let mut user = UltimaUserSettings::load();
        user.clear_wall_start_menu = self.config.mode == StartMenuMode::ClearWall;
        user.start_menu_categories = self.config.categories.clone();
        user.pinned_apps = self.pinned_apps.clone();
        let _ = user.save();
    }

    fn tile(&self, a: &DesktopAppEntry) -> AppTile {
        AppTile {
            app_id: a.policy_app_id().to_string(),
            label: a.name.clone(),
            icon_name: a.icon_name.clone(),
            exec_cmd: a.exec_cmd.clone(),
            is_windows: a.is_windows_app(),
            is_system: a.is_system_app,
        }
    }

    /// Every app, pinned ones first, then the games Steam knows.
    fn all_tiles(&self) -> Vec<AppTile> {
        let mut tiles: Vec<AppTile> = self.desktop_apps.iter().map(|a| self.tile(a)).collect();
        tiles.sort_by_key(|t| !self.pinned_apps.iter().any(|p| p == &t.app_id));
        for g in &self.steam_games {
            if !tiles.iter().any(|t| t.exec_cmd.contains(&g.launch_uri)) {
                tiles.push(AppTile {
                    app_id: format!("steam:{}", g.app_id),
                    label: g.name.clone(),
                    icon_name: format!("steam_icon_{}", g.app_id),
                    exec_cmd: g.launch_uri.clone(),
                    is_windows: false,
                    is_system: false,
                });
            }
        }
        tiles
    }

    fn render_context_bar(&self) -> Option<Element<'_, Message>> {
        let target = self.context_target.as_ref()?;
        let is_pinned = self.pinned_apps.iter().any(|p| p == &target.app_id);
        let pin_label = if is_pinned { "Unpin" } else { "Pin" };

        let mut bar = Column::new().spacing(6).width(Length::Fill);
        let mut actions = Row::new()
            .spacing(6)
            .align_y(Alignment::Center)
            .width(Length::Fill)
            .push(text(target.label.clone()).size(12).width(Length::Fill))
            .push(
                button::standard(pin_label)
                    .on_press(Message::TogglePinApp(target.app_id.clone())),
            )
            .push(
                button::standard("App settings")
                    .on_press(Message::OpenAppSettings(target.app_id.clone())),
            );
        if !target.is_system {
            actions = actions.push(
                button::destructive("Uninstall").on_press(Message::RequestUninstall),
            );
        }
        actions = actions.push(button::text("×").on_press(Message::CloseAppContext));
        bar = bar.push(actions);

        if self.confirm_uninstall && !target.is_system {
            bar = bar.push(
                Row::new()
                    .spacing(8)
                    .align_y(Alignment::Center)
                    .push(text("Keep app data").size(12).width(Length::Fill))
                    .push(
                        toggler(self.keep_data_on_uninstall)
                            .on_toggle(Message::ToggleKeepData),
                    )
                    .push(
                        button::destructive("Confirm").on_press(Message::ConfirmUninstall),
                    )
                    .push(button::standard("Cancel").on_press(Message::CancelUninstall)),
            );
        }

        Some(
            container(bar)
                .padding(8)
                .width(Length::Fill)
                .class(cosmic::theme::Container::Card)
                .into(),
        )
    }

    fn tile_button<'a>(&self, tile: AppTile) -> Element<'a, Message> {
        let pinned = self.pinned_apps.iter().any(|p| p == &tile.app_id);
        let mut label = two_line_label(&tile.label, LABEL_CHARS);
        if pinned {
            label = format!("• {label}");
        }
        if tile.is_windows {
            label.push_str(" [Win]");
        }
        let launch = Message::LaunchApp(tile.exec_cmd.clone());
        let button = button::custom(
            Column::new()
                .spacing(6)
                .align_x(Alignment::Center)
                .width(Length::Fill)
                .push(icon::from_name(tile.icon_name.clone()).size(40))
                .push(
                    // Always two lines high, so that the rows line up.
                    container(text(label).size(12).width(Length::Fill).align_x(Alignment::Center)).height(Length::Fixed(34.0)),
                ),
        )
        .padding([8, 4])
        .width(Length::Fill)
        .class(cosmic::theme::Button::Text)
        .on_press(launch);
        mouse_area(button).on_right_press(Message::OpenAppContext(tile)).into()
    }

    fn grid<'a>(&self, tiles: Vec<AppTile>) -> Element<'a, Message> {
        let columns = self.config.grid_columns.max(1);
        let mut grid = Column::new().spacing(6).width(Length::Fill);
        for chunk in tiles.chunks(columns) {
            let mut row = Row::new().spacing(6).width(Length::Fill);
            for tile in chunk {
                row = row.push(container(self.tile_button(tile.clone())).width(Length::FillPortion(1)));
            }
            for _ in chunk.len()..columns {
                row = row.push(container(text("")).width(Length::FillPortion(1)));
            }
            grid = grid.push(row);
        }
        grid.into()
    }

    fn render_app_grid(&self) -> Element<'_, Message> {
        let mut content = Column::new().spacing(8).width(Length::Fill);
        if let Some(status) = &self.uninstall_status {
            content = content.push(text(status.clone()).size(12));
        }
        if let Some(bar) = self.render_context_bar() {
            content = content.push(bar);
        }
        content = content.push(self.grid(self.all_tiles()));
        // Room for the scroll bar next to the last column.
        scrollable(container(content).padding([0, 14, 0, 0])).height(Length::Fill).into()
    }

    /// Apps that fit first, then files.
    fn look_for(query: String, wait: std::time::Duration) -> Task<Message> {
        Task::perform(
            async move {
                tokio::time::sleep(wait).await;
                crate::search_view::fetch_search_results(query, SearchCategory::All).await
            },
            |resp| cosmic::Action::App(Message::SearchResultReady(resp)),
        )
    }

    fn render_search(&self) -> Element<'_, Message> {
        let apps: Vec<AppTile> = search_apps(&self.desktop_apps, &self.search_query)
            .into_iter()
            .take(self.config.grid_columns.max(1))
            .map(|a| self.tile(a))
            .collect();
        let mut content = Column::new().spacing(8).width(Length::Fill).height(Length::Fill);
        if !apps.is_empty() {
            content = content.push(self.grid(apps));
        }
        content
            .push(
                container(render_inline_search(&self.search_response).map(Message::SearchView))
                    .height(Length::Fill),
            )
            .into()
    }

    /// Search, power and lock in one row at the bottom, where the hand already is.
    fn render_footer(&self) -> Element<'_, Message> {
        let mut row = Row::new().spacing(8).align_y(Alignment::Center).width(Length::Fill);
        if self.config.mode == StartMenuMode::Ultima {
            row = row.push(
                text_input("Search apps and files, or ask…", &self.search_query)
                    .id(self.search_id.clone())
                    .on_input(Message::SearchChanged)
                    .on_submit(|_| Message::SearchSubmit)
                    .width(Length::Fill),
            );
            if !self.search_query.is_empty() {
                row = row.push(button::icon(icon::from_name("edit-clear-symbolic")).on_press(Message::ClearSearch));
            }
        } else {
            row = row.push(container(text("")).width(Length::Fill));
        }
        row = row
            .push(button::icon(icon::from_name("system-lock-screen-symbolic")).on_press(Message::ExecutePower(FooterPowerAction::Lock)))
            .push(button::icon(icon::from_name("system-shutdown-symbolic")).on_press(Message::TogglePowerMenu));
        if !self.power_menu_open {
            return row.into();
        }
        let mut menu = Row::new().spacing(8).push(container(text("")).width(Length::Fill));
        // Written at every start by ultima-start-menu, only on a PC with Windows.
        if std::path::Path::new("/run/ultima/windows").exists() {
            menu = menu.push(button::standard("Restart into Windows").on_press(Message::ExecutePower(FooterPowerAction::Windows)));
        }
        let menu = menu
            .push(button::standard("Suspend").on_press(Message::ExecutePower(FooterPowerAction::Suspend)))
            .push(button::standard("Restart").on_press(Message::ExecutePower(FooterPowerAction::Reboot)))
            .push(button::destructive("Shut Down").on_press(Message::ExecutePower(FooterPowerAction::PowerOff)));
        Column::new().spacing(8).push(menu).push(row).into()
    }

    fn close(&mut self) -> Task<Message> {
        self.power_menu_open = false;
        self.context_target = None;
        self.search_query.clear();
        self.search_response = SearchResponse::default();
        match self.popup.take() {
            Some(p) => cosmic::task::message(cosmic::Action::Surface(destroy_popup(p))),
            None => Task::none(),
        }
    }
}

impl cosmic::Application for StartMenuApplet {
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
        let user = UltimaUserSettings::load();
        let mut config = StartMenuConfig::default();
        config.mode = user.start_menu_mode();
        if !user.start_menu_categories.is_empty() {
            config.categories = user.start_menu_categories;
        }
        let desktop_apps = scan_desktop_entries();
        let steam_games = if config.steam_auto_import {
            discover_steam_games()
        } else {
            Vec::new()
        };

        (
            Self {
                core,
                popup: None,
                config,
                desktop_apps,
                search_id: cosmic::widget::Id::unique(),
                search_query: String::new(),
                search_response: SearchResponse::default(),
                steam_games,
                power_menu_open: false,
                pinned_apps: user.pinned_apps,
                context_target: None,
                confirm_uninstall: false,
                keep_data_on_uninstall: true,
                uninstall_status: None,
            },
            Task::none(),
        )
    }

    fn on_close_requested(&self, id: Id) -> Option<Message> {
        Some(Message::PopupClosed(id))
    }

    fn subscription(&self) -> cosmic::iced::Subscription<Self::Message> {
        cosmic::iced::Subscription::batch([
            crate::key::subscription(),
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
        self.core
            .applet
            .icon_button("ultima-start-symbolic")
            .on_press(Message::TogglePopup)
            .into()
    }

    fn view_window(&self, _id: Id) -> Element<'_, Self::Message> {
        let searching = self.config.mode == StartMenuMode::Ultima && !self.search_query.trim().is_empty();
        let content = Column::new()
            .spacing(10)
            .padding(14)
            .width(Length::Fixed(START_MENU_WIDTH_PX))
            .height(Length::Fixed(START_MENU_HEIGHT_PX))
            .push(if searching { self.render_search() } else { self.render_app_grid() })
            .push(self.render_footer());

        // Without its own limits a popup is never wider than 360 pixels, which cut off every name.
        self.core
            .applet
            .popup_container(content)
            .limits(
                Limits::NONE
                    .min_width(START_MENU_WIDTH_PX)
                    .max_width(START_MENU_WIDTH_PX)
                    .min_height(1.0)
                    .max_height(START_MENU_HEIGHT_PX),
            )
            .into()
    }

    fn style(&self) -> Option<cosmic::iced::theme::Style> {
        Some(cosmic::applet::style())
    }

    fn update(&mut self, message: Self::Message) -> Task<Self::Message> {
        match message {
            Message::Escape if self.popup.is_some() => self.update(Message::TogglePopup),
            Message::Escape => Task::none(),
            Message::TogglePopup => {
                if self.popup.is_some() {
                    return self.close();
                }
                self.reload_user_settings();
                self.desktop_apps = scan_desktop_entries();
                if self.config.steam_auto_import {
                    self.steam_games = discover_steam_games();
                }
                let open = cosmic::task::message(cosmic::Action::Surface(app_popup::<Self>(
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
                            .min_width(START_MENU_WIDTH_PX)
                            .max_width(START_MENU_WIDTH_PX)
                            .min_height(300.0)
                            .max_height(START_MENU_HEIGHT_PX);
                        popup_settings
                    },
                    None,
                )));
                // The menu has to exist before its search field can be chosen.
                let focus = Task::perform(tokio::time::sleep(std::time::Duration::from_millis(200)), |()| {
                    cosmic::Action::App(Message::FocusSearch)
                });
                Task::batch([open, focus])
            }
            Message::FocusSearch => text_input::focus(self.search_id.clone()),
            Message::PopupClosed(id) => {
                if self.popup == Some(id) {
                    self.popup = None;
                    self.power_menu_open = false;
                }
                Task::none()
            }
            Message::SearchChanged(q) => {
                self.search_query = q.clone();
                if q.trim().is_empty() {
                    self.search_response = SearchResponse::default();
                    return Task::none();
                }
                Self::look_for(q, std::time::Duration::ZERO)
            }
            Message::ClearSearch => {
                self.search_query.clear();
                self.search_response = SearchResponse::default();
                Task::none()
            }
            Message::SearchSubmit => {
                let q = self.search_query.trim().to_string();
                if let Some(app) = search_apps(&self.desktop_apps, &q).first() {
                    launch_desktop_exec(&app.exec_cmd);
                    return self.close();
                }
                let found = self.search_response.query.trim() == q && !self.search_response.hits.is_empty();
                if is_conversational_query(&q) || !found {
                    return Task::perform(
                        async move {
                            if let Ok(conn) = zbus::Connection::session().await {
                                if let Ok(proxy) = UltimaAssistantProxy::new(&conn).await {
                                    if proxy.open_with_prompt(&q).await.is_ok() {
                                        return;
                                    }
                                }
                            }
                            let _ = Command::new("ultima-assistant").arg(&q).spawn();
                        },
                        |_| cosmic::Action::App(Message::ClearSearch),
                    );
                }
                // Enter opens the first file.
                let hit = &self.search_response.hits[0];
                let Some(action) = hit.actions.first() else {
                    return Task::none();
                };
                let first = SearchViewMessage::TriggerAction {
                    path: hit.path.clone(),
                    action_id: action.id.clone(),
                    start_sec: action.start_sec,
                };
                self.update(Message::SearchView(first))
            }
            Message::SearchResultReady(resp) => {
                // An answer to what was typed before can arrive later than the one to the whole word.
                if resp.query != self.search_query {
                    return Task::none();
                }
                let again = resp.more_coming.then(|| resp.query.clone());
                self.search_response = resp;
                match again {
                    Some(q) => Self::look_for(q, std::time::Duration::from_millis(1500)),
                    None => Task::none(),
                }
            }
            Message::SearchView(SearchViewMessage::TriggerAction { path, action_id, start_sec }) => {
                match action_id.as_str() {
                    "reveal" => {
                        let parent = Path::new(&path)
                            .parent()
                            .unwrap_or_else(|| Path::new("/"))
                            .to_string_lossy()
                            .to_string();
                        if Command::new("cosmic-files").arg(&parent).spawn().is_err() {
                            let _ = Command::new("xdg-open").arg(&parent).spawn();
                        }
                    }
                    "open_freecad" => {
                        if Command::new("freecad").arg(&path).spawn().is_err() {
                            if Command::new("FreeCAD").arg(&path).spawn().is_err() {
                                let _ = Command::new("xdg-open").arg(&path).spawn();
                            }
                        }
                    }
                    "play_music" | "view_lyrics" => {
                        if Command::new("ultima-music").arg(&path).spawn().is_err() {
                            let _ = Command::new("xdg-open").arg(&path).spawn();
                        }
                    }
                    "view_photo" => {
                        if Command::new("ultima-photos").arg(&path).spawn().is_err() {
                            let _ = Command::new("xdg-open").arg(&path).spawn();
                        }
                    }
                    "play_video" => {
                        if let Some(sec) = start_sec {
                            if Command::new("cosmic-player")
                                .args(["--start-sec", &sec.to_string(), &path])
                                .spawn()
                                .is_err()
                            {
                                if Command::new("mpv")
                                    .args([format!("--start={sec}"), path.clone()])
                                    .spawn()
                                    .is_err()
                                {
                                    let _ = Command::new("xdg-open").arg(&path).spawn();
                                }
                            }
                        } else if Command::new("cosmic-player").arg(&path).spawn().is_err() {
                            let _ = Command::new("xdg-open").arg(&path).spawn();
                        }
                    }
                    "open_video" => {
                        if Command::new("cosmic-player").arg(&path).spawn().is_err() {
                            let _ = Command::new("xdg-open").arg(&path).spawn();
                        }
                    }
                    _ => {
                        let _ = Command::new("xdg-open").arg(&path).spawn();
                    }
                }
                Task::none()
            }
            Message::LaunchApp(exec_cmd) => {
                launch_desktop_exec(&exec_cmd);
                self.close()
            }
            Message::OpenAppContext(tile) => {
                self.context_target = Some(tile);
                self.confirm_uninstall = false;
                self.uninstall_status = None;
                Task::none()
            }
            Message::CloseAppContext => {
                self.context_target = None;
                self.confirm_uninstall = false;
                Task::none()
            }
            Message::TogglePinApp(app_id) => {
                if let Some(pos) = self.pinned_apps.iter().position(|p| p == &app_id) {
                    self.pinned_apps.remove(pos);
                } else {
                    self.pinned_apps.push(app_id);
                }
                self.persist_user_settings();
                Task::none()
            }
            Message::OpenAppSettings(app_id) => {
                let _ = Command::new("ultima-settings-app")
                    .args(["open", "all-apps", &app_id, &app_id])
                    .spawn();
                self.context_target = None;
                self.confirm_uninstall = false;
                Task::none()
            }
            Message::RequestUninstall => {
                self.confirm_uninstall = true;
                Task::none()
            }
            Message::CancelUninstall => {
                self.confirm_uninstall = false;
                Task::none()
            }
            Message::ToggleKeepData(v) => {
                self.keep_data_on_uninstall = v;
                Task::none()
            }
            Message::ConfirmUninstall => {
                let Some(target) = self.context_target.clone() else {
                    return Task::none();
                };
                if target.is_system {
                    return Task::none();
                }
                let keep_data = self.keep_data_on_uninstall;
                self.confirm_uninstall = false;
                self.context_target = None;
                Task::perform(
                    async move {
                        let Ok(conn) = zbus::Connection::session().await else {
                            return (false, "Session D-Bus unavailable".to_string());
                        };
                        let res = conn
                            .call_method(
                                Some("org.ultima.Secpak"),
                                "/org/ultima/Secpak",
                                Some("org.ultima.Secpak"),
                                "Uninstall",
                                &(target.app_id.as_str(), keep_data),
                            )
                            .await;
                        match res {
                            Ok(reply) => match reply.body().deserialize::<String>() {
                                Ok(json) => {
                                    let val: serde_json::Value =
                                        serde_json::from_str(&json).unwrap_or_default();
                                    let ok = val
                                        .get("ok")
                                        .and_then(|v| v.as_bool())
                                        .unwrap_or(false);
                                    let msg = val
                                        .get("message")
                                        .and_then(|v| v.as_str())
                                        .unwrap_or("Uninstall complete.")
                                        .to_string();
                                    (ok, msg)
                                }
                                Err(e) => (false, format!("Invalid uninstall reply: {e}")),
                            },
                            Err(e) => (false, format!("Secpak uninstall error: {e}")),
                        }
                    },
                    |(ok, message)| {
                        cosmic::Action::App(Message::UninstallFinished { ok, message })
                    },
                )
            }
            Message::UninstallFinished { ok, message } => {
                self.uninstall_status = Some(message);
                if ok {
                    self.desktop_apps = scan_desktop_entries();
                }
                Task::none()
            }
            Message::TogglePowerMenu => {
                self.power_menu_open = !self.power_menu_open;
                Task::none()
            }
            Message::ExecutePower(action) => {
                self.power_menu_open = false;
                let args: &[&str] = match action {
                    FooterPowerAction::Lock => &["loginctl", "lock-session"],
                    FooterPowerAction::Suspend => &["systemctl", "suspend"],
                    FooterPowerAction::Reboot => &["systemctl", "reboot"],
                    FooterPowerAction::PowerOff => &["systemctl", "poweroff"],
                    FooterPowerAction::Windows => &["sh", "-c", "pkexec /usr/libexec/ultima/ultima-start-menu windows-next && systemctl reboot"],
                };
                if let Some((cmd, rest)) = args.split_first() {
                    let _ = Command::new(cmd).args(rest).spawn();
                }
                Task::none()
            }
        }
    }
}
