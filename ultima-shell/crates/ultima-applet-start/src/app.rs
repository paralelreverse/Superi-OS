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
    button, container, divider, icon, mouse_area, scrollable, text, text_input, toggler, Column,
    Row,
};
use cosmic::Element;
use std::path::Path;
use std::process::Command;
use ultima_shell_common::config::{StartMenuConfig, StartMenuMode};
use ultima_shell_common::dbus::{
    is_conversational_query, FooterPowerAction, SearchCategory, SearchResponse,
    UltimaAssistantProxy, UltimaSearchProxy,
};
use ultima_shell_common::desktop_entries::{
    launch_desktop_exec, matches_ultima_tab, scan_desktop_entries, DesktopAppEntry,
};
use ultima_shell_common::steam::{discover_steam_games, SteamGame};
use ultima_shell_common::theme::{START_MENU_HEIGHT_PX, START_MENU_WIDTH_PX};
use ultima_shell_common::user_settings::UltimaUserSettings;

pub const APP_ID: &str = "org.ultima.Shell.StartMenu";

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
    PopupClosed(Id),
    SearchChanged(String),
    ClearSearch,
    SearchSubmit,
    SearchResultReady(SearchResponse),
    SearchView(SearchViewMessage),
    SelectTab(String),
    AddCustomCategory,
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
    active_tab_id: String,
    search_query: String,
    active_search_category: SearchCategory,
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

    fn tiles_for_active_tab(&self) -> Vec<AppTile> {
        let mut tiles: Vec<AppTile> = self
            .desktop_apps
            .iter()
            .filter(|a| matches_ultima_tab(a, &self.active_tab_id))
            .map(|a| AppTile {
                app_id: a.policy_app_id().to_string(),
                label: a.name.clone(),
                icon_name: a.icon_name.clone(),
                exec_cmd: a.exec_cmd.clone(),
                is_windows: a.is_windows_app(),
                is_system: a.is_system_app,
            })
            .collect();

        // Keep pinned apps first, preserving relative alphabetical order.
        tiles.sort_by_key(|t| !self.pinned_apps.iter().any(|p| p == &t.app_id));
        tiles.truncate(30);

        if self.active_tab_id == "games" {
            for g in &self.steam_games {
                tiles.push(AppTile {
                    app_id: format!("steam:{}", g.app_id),
                    label: g.name.clone(),
                    icon_name: "applications-games-symbolic".into(),
                    exec_cmd: g.launch_uri.clone(),
                    is_windows: false,
                    is_system: true,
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

    fn render_app_grid(&self) -> Element<'_, Message> {
        let tiles = self.tiles_for_active_tab();
        let cols = self.config.grid_columns.max(1);
        let mut grid = Column::new().spacing(12).width(Length::Fill);

        if let Some(status) = &self.uninstall_status {
            grid = grid.push(text(status.clone()).size(11));
        }
        if let Some(bar) = self.render_context_bar() {
            grid = grid.push(bar);
        }

        if tiles.is_empty() {
            grid = grid.push(
                container(text("No applications installed in this category yet.").size(12))
                    .padding(16)
                    .width(Length::Fill),
            );
        } else {
            for chunk in tiles.chunks(cols) {
                let mut r = Row::new().spacing(10).width(Length::Fill);
                for tile in chunk {
                    let is_pinned = self.pinned_apps.iter().any(|p| p == &tile.app_id);
                    let display_label = match (is_pinned, tile.is_windows) {
                        (true, true) => format!("• {} [Win]", tile.label),
                        (true, false) => format!("• {}", tile.label),
                        (false, true) => format!("{} [Win]", tile.label),
                        (false, false) => tile.label.clone(),
                    };
                    let tile_btn = button::custom(
                        Column::new()
                            .spacing(6)
                            .align_x(Alignment::Center)
                            .width(Length::Fill)
                            .push(icon::from_name(tile.icon_name.clone()).size(40))
                            .push(text(display_label).size(12)),
                    )
                    .padding(8)
                    .width(Length::Fill)
                    .class(cosmic::theme::Button::Text)
                    .on_press(Message::LaunchApp(tile.exec_cmd.clone()));
                    let wrapped =
                        mouse_area(tile_btn).on_right_press(Message::OpenAppContext(tile.clone()));
                    r = r.push(wrapped);
                }
                grid = grid.push(r);
            }
        }

        scrollable(grid).height(Length::Fill).into()
    }

    fn render_footer(&self) -> Element<'_, Message> {
        let mut footer = Row::new()
            .spacing(8)
            .align_y(Alignment::Center)
            .width(Length::Fill);

        if self.config.mode == StartMenuMode::Ultima {
            let mut tabs = Row::new().spacing(6).align_y(Alignment::Center);
            for cat in &self.config.categories {
                let is_active = cat.id == self.active_tab_id;
                if is_active {
                    tabs = tabs.push(
                        button::suggested(format!("{} •", cat.label))
                            .on_press(Message::SelectTab(cat.id.clone())),
                    );
                } else {
                    tabs = tabs.push(
                        button::text(&cat.label)
                            .on_press(Message::SelectTab(cat.id.clone())),
                    );
                }
            }
            tabs = tabs.push(button::standard("+").on_press(Message::AddCustomCategory));
            footer = footer.push(scrollable(tabs).width(Length::Fill));
            footer = footer.push(divider::vertical::default());
        } else {
            footer = footer.push(container(text("")).width(Length::Fill));
        }

        // Power & Lock buttons live strictly inside the Start Menu footer (never the taskbar).
        let power_btn = button::destructive("⏻").on_press(Message::TogglePowerMenu);
        let lock_btn = button::icon(icon::from_name("system-lock-screen-symbolic"))
            .on_press(Message::ExecutePower(FooterPowerAction::Lock));

        footer = footer.push(power_btn).push(lock_btn);

        if self.power_menu_open {
            let menu = container(
                Row::new()
                    .spacing(6)
                    .push(button::standard("Suspend").on_press(Message::ExecutePower(FooterPowerAction::Suspend)))
                    .push(button::standard("Restart").on_press(Message::ExecutePower(FooterPowerAction::Reboot)))
                    .push(button::destructive("Shut Down").on_press(Message::ExecutePower(FooterPowerAction::PowerOff))),
            )
            .padding(6)
            .class(cosmic::theme::Container::Card);
            Column::new().spacing(6).push(menu).push(footer).into()
        } else {
            footer.into()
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
                active_tab_id: "home".into(),
                search_query: String::new(),
                active_search_category: SearchCategory::All,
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

    fn view(&self) -> Element<'_, Self::Message> {
        self.core
            .applet
            .icon_button("ultima-start-symbolic")
            .on_press(Message::TogglePopup)
            .into()
    }

    fn view_window(&self, _id: Id) -> Element<'_, Self::Message> {
        let mut content = Column::new()
            .spacing(12)
            .padding(14)
            .width(Length::Fixed(START_MENU_WIDTH_PX))
            .height(Length::Fixed(START_MENU_HEIGHT_PX));

        if self.config.mode == StartMenuMode::Ultima {
            let mut search_bar = Row::new().spacing(6).align_y(Alignment::Center).width(Length::Fill);
            search_bar = search_bar.push(
                text_input("Type to search apps or ask...", &self.search_query)
                    .on_input(Message::SearchChanged)
                    .on_submit(|_| Message::SearchSubmit)
                    .width(Length::Fill),
            );
            if !self.search_query.is_empty() {
                search_bar = search_bar.push(button::standard("×").on_press(Message::ClearSearch));
            }
            content = content.push(search_bar);
        }

        if self.config.mode == StartMenuMode::Ultima && !self.search_query.trim().is_empty() {
            content = content.push(
                render_inline_search(&self.search_response, self.active_search_category)
                    .map(Message::SearchView),
            );
        } else {
            content = content.push(self.render_app_grid());
        }

        content = content
            .push(divider::horizontal::default())
            .push(self.render_footer());

        self.core.applet.popup_container(content).into()
    }

    fn style(&self) -> Option<cosmic::iced::theme::Style> {
        Some(cosmic::applet::style())
    }

    fn update(&mut self, message: Self::Message) -> Task<Self::Message> {
        match message {
            Message::TogglePopup => {
                if let Some(p) = self.popup.take() {
                    self.power_menu_open = false;
                    return cosmic::task::message(cosmic::Action::Surface(destroy_popup(p)));
                }
                self.reload_user_settings();
                self.desktop_apps = scan_desktop_entries();
                if self.config.steam_auto_import {
                    self.steam_games = discover_steam_games();
                }
                cosmic::task::message(cosmic::Action::Surface(app_popup::<Self>(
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
                            .min_height(START_MENU_HEIGHT_PX)
                            .max_height(START_MENU_HEIGHT_PX);
                        popup_settings
                    },
                    None,
                )))
            }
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
                let cat = self.active_search_category;
                Task::perform(
                    crate::search_view::fetch_search_results(q, cat),
                    |resp| cosmic::Action::App(Message::SearchResultReady(resp)),
                )
            }
            Message::ClearSearch => {
                self.search_query.clear();
                self.search_response = SearchResponse::default();
                Task::none()
            }
            Message::SearchSubmit => {
                let q = self.search_query.trim().to_string();
                if is_conversational_query(&q) || self.search_response.hits.is_empty() {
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
                Task::none()
            }
            Message::SearchResultReady(resp) => {
                self.search_response = resp;
                Task::none()
            }
            Message::SearchView(SearchViewMessage::SelectCategory(cat)) => {
                self.active_search_category = cat;
                let q = self.search_query.clone();
                if q.trim().is_empty() {
                    return Task::none();
                }
                Task::perform(
                    crate::search_view::fetch_search_results(q, cat),
                    |resp| cosmic::Action::App(Message::SearchResultReady(resp)),
                )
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
            Message::SelectTab(id) => {
                self.active_tab_id = id;
                Task::none()
            }
            Message::AddCustomCategory => {
                let next_idx = self.config.categories.len() + 1;
                let cat = self.config.add_custom_category(format!("Folder {next_idx}"));
                self.active_tab_id = cat.id.clone();
                self.persist_user_settings();
                Task::none()
            }
            Message::LaunchApp(exec_cmd) => {
                launch_desktop_exec(&exec_cmd);
                Task::none()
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
                    .args(["--app", &app_id])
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
                };
                if let Some((cmd, rest)) = args.split_first() {
                    let _ = Command::new(cmd).args(rest).spawn();
                }
                Task::none()
            }
        }
    }
}
