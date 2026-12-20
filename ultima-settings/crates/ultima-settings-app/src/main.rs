//! `org.ultima.Settings` — Unified Settings `libcosmic` application:
//! - Persistent non-jumping `210px` left sidebar mounted once (never resets scroll position)
//! - All 15 desktop categories with live Linux/D-Bus status & controls + horizontal switchboards
//! - Persisted `~/.config/ultima/settings.json` (`Clear Wall` Start Menu & Tier 2 search)
//! - Live `org.ultima.SettingsExtension.TierA` discovery & D-Bus action dispatch under `EXTENSIONS`.

mod apps_page;
mod categories;

use apps_page::{load_apps_task, AppsMessage, AppsPageState};
use categories::{switchboard_tabs, SettingsCategory, ALL_15_CATEGORIES};
use cosmic::app::{Core, Task};
use cosmic::iced::{Alignment, Length};
use cosmic::widget::{button, container, divider, scrollable, slider, text, toggler, Column, Row};
use cosmic::Element;
use std::fs;
use std::path::PathBuf;
use std::process::Command;
use ultima_settings_ext_protocol::{DeclarativeWidget, ExtensionPageSchema, SettingsExtensionProxy};

pub const APP_ID: &str = "org.ultima.Settings";
pub const SIDEBAR_WIDTH_PX: f32 = 210.0;

const TIER_A_PATHS: &[&str] = &[
    "/org/ultima/SettingsExtension/Printers",
    "/org/ultima/SettingsExtension/QmkVia",
    "/org/ultima/SettingsExtension/BluetoothAudio",
    "/org/ultima/SettingsExtension/VrPeripherals",
    "/org/ultima/SettingsExtension/CloudSync",
    "/org/ultima/SettingsExtension/PhoneLink",
    "/org/ultima/SettingsExtension/ParentalControls",
    "/org/ultima/SettingsExtension/RemoteHelp",
    "/org/ultima/SettingsExtension/AccessibilityVoice",
];

const PHASE6_PATHS: &[&str] = &[
    "/org/ultima/SettingsExtension/StructuralThemes",
    "/org/ultima/SettingsExtension/WindowsDualBoot",
    "/org/ultima/SettingsExtension/AndroidAtl",
    "/org/ultima/SettingsExtension/ComputerUse",
];

fn extension_bus_name(obj_path: &str) -> &'static str {
    if PHASE6_PATHS.contains(&obj_path) {
        "org.ultima.SettingsExtension.Phase6"
    } else {
        "org.ultima.SettingsExtension.TierA"
    }
}

fn settings_json_path() -> PathBuf {
    std::env::var("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|_| {
            PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| "/tmp".into())).join(".config")
        })
        .join("ultima/settings.json")
}

fn load_persisted_flags() -> (bool, bool) {
    let Ok(raw) = fs::read_to_string(settings_json_path()) else {
        return (false, false);
    };
    let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw) else {
        return (false, false);
    };
    let clear_wall = val
        .get("clear_wall_start_menu")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let tier2 = val
        .get("tier2_multimodal_search")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    (clear_wall, tier2)
}

fn save_persisted_flags(clear_wall: bool, tier2: bool) {
    let path = settings_json_path();
    let mut val = fs::read_to_string(&path)
        .ok()
        .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
        .unwrap_or_else(|| serde_json::json!({}));
    if let Some(obj) = val.as_object_mut() {
        obj.insert("clear_wall_start_menu".into(), serde_json::json!(clear_wall));
        obj.insert("tier2_multimodal_search".into(), serde_json::json!(tier2));
    }
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let _ = fs::write(path, serde_json::to_string_pretty(&val).unwrap_or_default());
}

fn run_status_cmd(cmd: &str, args: &[&str]) -> String {
    Command::new(cmd)
        .args(args)
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| format!("{cmd} unavailable in current session"))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ActiveNav {
    Category(SettingsCategory),
    Extension(String),
}

#[derive(Debug, Clone)]
pub enum Message {
    SelectNav(ActiveNav),
    SelectSwitchboardTab(usize),
    ToggleClearWallMode(bool),
    ToggleTier2Search(bool),
    ExtensionsLoaded(Vec<(String, ExtensionPageSchema)>),
    RunSystemAction(&'static str),
    StatusOutput(String),
    ExtensionToggle { path: String, widget_id: String, val: bool },
    ExtensionSlider { path: String, widget_id: String, val: f32 },
    ExtensionAction { path: String, action_id: String },
    Apps(AppsMessage),
}

pub struct UltimaSettingsApp {
    core: Core,
    active_nav: ActiveNav,
    active_switchboard_tab: usize,
    clear_wall_start_menu: bool,
    tier2_multimodal_search: bool,
    status_output: String,
    extensions: Vec<(String, ExtensionPageSchema)>,
    apps_page: AppsPageState,
}

impl UltimaSettingsApp {
    fn render_sidebar(&self) -> Element<'_, Message> {
        let mut items = Column::new().spacing(4).width(Length::Fill);

        for (cat, label) in ALL_15_CATEGORIES {
            let selected = self.active_nav == ActiveNav::Category(*cat);
            if selected {
                items = items.push(
                    button::suggested(*label)
                        .width(Length::Fill)
                        .on_press(Message::SelectNav(ActiveNav::Category(*cat))),
                );
            } else {
                items = items.push(
                    button::text(*label)
                        .width(Length::Fill)
                        .on_press(Message::SelectNav(ActiveNav::Category(*cat))),
                );
            }
        }

        items = items
            .push(divider::horizontal::default())
            .push(text("EXTENSIONS").size(11));

        for (_, ext) in &self.extensions {
            let selected = self.active_nav == ActiveNav::Extension(ext.meta.id.clone());
            if selected {
                items = items.push(
                    button::suggested(&ext.meta.title)
                        .width(Length::Fill)
                        .on_press(Message::SelectNav(ActiveNav::Extension(ext.meta.id.clone()))),
                );
            } else {
                items = items.push(
                    button::text(&ext.meta.title)
                        .width(Length::Fill)
                        .on_press(Message::SelectNav(ActiveNav::Extension(ext.meta.id.clone()))),
                );
            }
        }

        container(scrollable(items).height(Length::Fill))
            .padding(10)
            .width(Length::Fixed(SIDEBAR_WIDTH_PX))
            .height(Length::Fill)
            .into()
    }

    fn render_category_page(&self, cat: SettingsCategory) -> Element<'_, Message> {
        let title = ALL_15_CATEGORIES
            .iter()
            .find(|(c, _)| *c == cat)
            .map(|(_, l)| *l)
            .unwrap_or("Settings");

        let mut page = Column::new().spacing(12).padding(18).width(Length::Fill);
        page = page.push(text(title).size(18));

        let tabs = switchboard_tabs(cat);
        if !tabs.is_empty() {
            let mut sb = Row::new().spacing(8).align_y(Alignment::Center);
            for (idx, tab) in tabs.iter().enumerate() {
                if idx == self.active_switchboard_tab {
                    sb = sb.push(button::suggested(*tab).on_press(Message::SelectSwitchboardTab(idx)));
                } else {
                    sb = sb.push(button::standard(*tab).on_press(Message::SelectSwitchboardTab(idx)));
                }
            }
            page = page.push(sb).push(divider::horizontal::default());
        }

        if cat == SettingsCategory::Apps {
            page = page.push(
                container(self.apps_page.view().map(Message::Apps))
                    .height(Length::Fill)
                    .width(Length::Fill),
            );
            return page.height(Length::Fill).into();
        }

        match cat {
            SettingsCategory::Network => {
                page = page
                    .push(button::standard("Refresh Network Devices (nmcli)").on_press(Message::RunSystemAction("nmcli")))
                    .push(text(&self.status_output).size(12));
            }
            SettingsCategory::Bluetooth => {
                page = page
                    .push(button::standard("List Connected Bluetooth Devices").on_press(Message::RunSystemAction("bt")))
                    .push(text(&self.status_output).size(12));
            }
            SettingsCategory::Displays => {
                page = page
                    .push(button::standard("Query Displays (cosmic-randr)").on_press(Message::RunSystemAction("randr")))
                    .push(text(&self.status_output).size(12));
            }
            SettingsCategory::Sound => {
                page = page
                    .push(button::standard("Inspect PipeWire Sinks & Sources (wpctl)").on_press(Message::RunSystemAction("wpctl")))
                    .push(text(&self.status_output).size(12));
            }
            SettingsCategory::Appearance => {
                page = page
                    .push(text("Active Theme: Ultima Default Dark Frosted Glass (#D4A853 gold accent, 0px active window border).").size(13))
                    .push(text("Wallpaper: /usr/share/backgrounds/ultima/ultima-amber-canopy.svg").size(12));
            }
            SettingsCategory::DesktopPanel => {
                page = page.push(
                    Row::new()
                        .spacing(12)
                        .align_y(Alignment::Center)
                        .push(text("Start Menu Clear Wall Mode (Apps + Power/Lock footer only)").width(Length::Fill))
                        .push(toggler(self.clear_wall_start_menu).on_toggle(Message::ToggleClearWallMode)),
                );
            }
            SettingsCategory::NotificationsHub => {
                page = page
                    .push(button::standard("Clear Earlier Hub Notifications").on_press(Message::RunSystemAction("hub_clear")))
                    .push(text(&self.status_output).size(12));
            }
            SettingsCategory::Apps => unreachable!(),
            SettingsCategory::SecurityPrivacy => {
                page = page
                    .push(button::suggested("Re-Audit All Flatpaks (ultima-secpakd)").on_press(Message::RunSystemAction("secpak_audit")))
                    .push(button::standard("Thaw All Frozen Background Apps").on_press(Message::RunSystemAction("freezer_thaw")))
                    .push(text(&self.status_output).size(12));
            }
            SettingsCategory::LocalAiSearch => {
                page = page
                    .push(text("Local AI Engine: LFM3-VL 2B (sandboxed llama-server, --reasoning off default)").size(13))
                    .push(
                        Row::new()
                            .spacing(12)
                            .align_y(Alignment::Center)
                            .push(text("Tier 2 Multimodal Search (EmbeddingGemma 2 + rare doc summaries on AC power)").width(Length::Fill))
                            .push(toggler(self.tier2_multimodal_search).on_toggle(Message::ToggleTier2Search)),
                    )
                    .push(
                        Row::new()
                            .spacing(8)
                            .push(button::standard("Probe AI Hardware Backend").on_press(Message::RunSystemAction("ai_probe")))
                            .push(button::standard("Toggle Master AI Switch").on_press(Message::RunSystemAction("ai_master_toggle"))),
                    )
                    .push(text(&self.status_output).size(12));
            }
            SettingsCategory::PowerBattery => {
                page = page
                    .push(button::standard("Inspect Power Profiles & Battery").on_press(Message::RunSystemAction("power")))
                    .push(text(&self.status_output).size(12));
            }
            SettingsCategory::Storage => {
                page = page
                    .push(button::standard("Inspect Disk Usage (df -h)").on_press(Message::RunSystemAction("df")))
                    .push(text(&self.status_output).size(12));
            }
            SettingsCategory::InputDevices => {
                page = page
                    .push(button::standard("Probe QMK/VIA HID Devices (ultima-hid-helper)").on_press(Message::RunSystemAction("via")))
                    .push(text(&self.status_output).size(12));
            }
            SettingsCategory::UsersAccounts => {
                page = page
                    .push(button::standard("Inspect Active User Session (loginctl)").on_press(Message::RunSystemAction("users")))
                    .push(text(&self.status_output).size(12));
            }
            SettingsCategory::SystemUpdates => {
                page = page
                    .push(button::suggested("Check Atomic Image Status (bootc status)").on_press(Message::RunSystemAction("bootc")))
                    .push(text(&self.status_output).size(12));
            }
        }

        scrollable(page).height(Length::Fill).into()
    }

    fn render_extension_page(&self, ext_id: &str) -> Element<'_, Message> {
        let Some((dbus_path, ext)) = self.extensions.iter().find(|(_, e)| e.meta.id == ext_id) else {
            return container(text("Extension offline — ensure ultima-ext-tier-a.service is running")).padding(18).into();
        };

        let mut page = Column::new()
            .spacing(12)
            .padding(18)
            .width(Length::Fill)
            .push(text(&ext.meta.title).size(18))
            .push(text(&ext.meta.subtitle).size(12));

        for sec in &ext.sections {
            page = page.push(divider::horizontal::default()).push(text(&sec.title).size(14));
            for widget in &sec.widgets {
                match widget {
                    DeclarativeWidget::Toggle { id, label, value, .. } => {
                        let wid = id.clone();
                        let p = dbus_path.clone();
                        page = page.push(
                            Row::new()
                                .spacing(10)
                                .align_y(Alignment::Center)
                                .push(text(label).width(Length::Fill))
                                .push(toggler(*value).on_toggle(move |v| Message::ExtensionToggle {
                                    path: p.clone(),
                                    widget_id: wid.clone(),
                                    val: v,
                                })),
                        );
                    }
                    DeclarativeWidget::Slider { id, label, min, max, value } => {
                        let wid = id.clone();
                        let p = dbus_path.clone();
                        page = page.push(text(label).size(12)).push(slider(
                            *min..=*max,
                            *value,
                            move |v| Message::ExtensionSlider {
                                path: p.clone(),
                                widget_id: wid.clone(),
                                val: v,
                            },
                        ));
                    }
                    DeclarativeWidget::Dropdown { id, label, options, selected } => {
                        let mut opts_row = Row::new().spacing(6).align_y(Alignment::Center);
                        for opt in options {
                            let msg = Message::ExtensionAction {
                                path: dbus_path.clone(),
                                action_id: format!("__set_widget__:{id}:{opt}"),
                            };
                            if opt == selected {
                                opts_row = opts_row.push(button::suggested(opt).on_press(msg));
                            } else {
                                opts_row = opts_row.push(button::standard(opt).on_press(msg));
                            }
                        }
                        page = page.push(text(label).size(12)).push(opts_row);
                    }
                    DeclarativeWidget::ActionButton { id, label } => {
                        page = page.push(button::suggested(label).on_press(Message::ExtensionAction {
                            path: dbus_path.clone(),
                            action_id: id.clone(),
                        }));
                    }
                    DeclarativeWidget::StatusBanner { title, detail } => {
                        page = page.push(
                            container(
                                Column::new()
                                    .spacing(2)
                                    .push(text(title).size(13))
                                    .push(text(detail).size(11)),
                            )
                            .padding(8)
                            .class(cosmic::theme::Container::Card),
                        );
                    }
                    DeclarativeWidget::KeymapPreview { layer, summary, .. } => {
                        page = page.push(text(format!("Layer {layer}: {summary}")).size(12));
                    }
                }
            }
        }

        if !self.status_output.is_empty() {
            page = page.push(divider::horizontal::default()).push(text(&self.status_output).size(12));
        }

        scrollable(page).height(Length::Fill).into()
    }
}

impl cosmic::Application for UltimaSettingsApp {
    type Executor = cosmic::SingleThreadExecutor;
    type Flags = Option<String>;
    type Message = Message;
    const APP_ID: &'static str = APP_ID;

    fn core(&self) -> &Core {
        &self.core
    }

    fn core_mut(&mut self) -> &mut Core {
        &mut self.core
    }

    fn init(core: Core, initial_app: Self::Flags) -> (Self, Task<Self::Message>) {
        let (clear_wall_start_menu, tier2_multimodal_search) = load_persisted_flags();
        let discover = Task::perform(
            async move {
                let mut loaded = Vec::new();
                if let Ok(conn) = zbus::Connection::session().await {
                    let sources = [
                        ("org.ultima.SettingsExtension.TierA", TIER_A_PATHS),
                        ("org.ultima.SettingsExtension.Phase6", PHASE6_PATHS),
                    ];
                    for (bus_name, paths) in sources {
                        for &obj_path in paths {
                            if let Ok(proxy) = SettingsExtensionProxy::builder(&conn)
                                .destination(bus_name)
                                .and_then(|b| b.path(obj_path))
                                .unwrap()
                                .build()
                                .await
                            {
                                if let Ok(json) = proxy.get_page_schema().await {
                                    if let Ok(schema) = serde_json::from_str::<ExtensionPageSchema>(&json) {
                                        loaded.push((obj_path.to_string(), schema));
                                    }
                                }
                            }
                        }
                    }
                }
                loaded
            },
            |exts| cosmic::Action::App(Message::ExtensionsLoaded(exts)),
        );

        let mut apps_page = AppsPageState::default();
        let active_nav = if let Some(app_id) = initial_app {
            apps_page.selected_app_id = Some(app_id);
            ActiveNav::Category(SettingsCategory::Apps)
        } else {
            ActiveNav::Category(SettingsCategory::Network)
        };
        let apps_task = load_apps_task();

        (
            Self {
                core,
                active_nav,
                active_switchboard_tab: 0,
                clear_wall_start_menu,
                tier2_multimodal_search,
                status_output: String::new(),
                extensions: Vec::new(),
                apps_page,
            },
            Task::batch(vec![discover, apps_task]),
        )
    }

    fn view(&self) -> Element<'_, Self::Message> {
        let content = match &self.active_nav {
            ActiveNav::Category(cat) => self.render_category_page(*cat),
            ActiveNav::Extension(id) => self.render_extension_page(id),
        };

        Row::new()
            .width(Length::Fill)
            .height(Length::Fill)
            .push(self.render_sidebar())
            .push(divider::vertical::default())
            .push(content)
            .into()
    }

    fn update(&mut self, message: Self::Message) -> Task<Self::Message> {
        match message {
            Message::SelectNav(nav) => {
                let refresh_apps = nav == ActiveNav::Category(SettingsCategory::Apps);
                self.active_nav = nav;
                self.active_switchboard_tab = 0;
                self.status_output.clear();
                if refresh_apps {
                    load_apps_task()
                } else {
                    Task::none()
                }
            }
            Message::SelectSwitchboardTab(idx) => {
                self.active_switchboard_tab = idx;
                Task::none()
            }
            Message::ToggleClearWallMode(v) => {
                self.clear_wall_start_menu = v;
                save_persisted_flags(self.clear_wall_start_menu, self.tier2_multimodal_search);
                Task::none()
            }
            Message::ToggleTier2Search(v) => {
                self.tier2_multimodal_search = v;
                save_persisted_flags(self.clear_wall_start_menu, self.tier2_multimodal_search);
                Task::none()
            }
            Message::ExtensionsLoaded(exts) => {
                self.extensions = exts;
                Task::none()
            }
            Message::RunSystemAction(act) => Task::perform(
                async move {
                    match act {
                        "nmcli" => run_status_cmd("nmcli", &["device", "status"]),
                        "bt" => run_status_cmd("bluetoothctl", &["devices", "Connected"]),
                        "randr" => run_status_cmd("cosmic-randr", &["list"]),
                        "wpctl" => run_status_cmd("wpctl", &["status"]),
                        "flatpak_list" => run_status_cmd("flatpak", &["list", "--app", "--columns=application,name"]),
                        "power" => run_status_cmd("powerprofilesctl", &["list"]),
                        "df" => run_status_cmd("df", &["-h", "/"]),
                        "users" => run_status_cmd("loginctl", &["list-sessions"]),
                        "bootc" => run_status_cmd("bootc", &["status"]),
                        "hub_clear" => run_status_cmd("busctl", &["--user", "call", "org.ultima.Hub", "/org/ultima/Hub", "org.ultima.Hub", "ClearEarlier"]),
                        "secpak_audit" => run_status_cmd("busctl", &["--user", "call", "org.ultima.Secpak", "/org/ultima/Secpak", "org.ultima.Secpak", "AuditAllInstalled"]),
                        "freezer_thaw" => run_status_cmd("busctl", &["--user", "call", "org.ultima.Freezer", "/org/ultima/Freezer", "org.ultima.Freezer", "ThawAll"]),
                        "via" => run_status_cmd("busctl", &["call", "org.ultima.HidHelper", "/org/ultima/HidHelper", "org.ultima.HidHelper", "ListViaHidrawDevices"]),
                        "ai_probe" => run_status_cmd("ultima-ai-dispatch", &["--probe"]),
                        "ai_master_toggle" => {
                            let path = settings_json_path();
                            let mut val = fs::read_to_string(&path)
                                .ok()
                                .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
                                .unwrap_or_else(|| serde_json::json!({}));
                            let cur = val.get("ai_master_enabled").and_then(|v| v.as_bool()).unwrap_or(true);
                            let next = !cur;
                            if let Some(obj) = val.as_object_mut() {
                                obj.insert("ai_master_enabled".into(), serde_json::json!(next));
                            }
                            if let Some(parent) = path.parent() {
                                let _ = fs::create_dir_all(parent);
                            }
                            let _ = fs::write(path, serde_json::to_string_pretty(&val).unwrap_or_default());
                            format!("Master AI switch is now {}", if next { "ON" } else { "OFF" })
                        }
                        _ => String::new(),
                    }
                },
                |out| cosmic::Action::App(Message::StatusOutput(out)),
            ),
            Message::StatusOutput(out) => {
                self.status_output = out;
                Task::none()
            }
            Message::ExtensionToggle { path, widget_id, val } => {
                if let Some((_, ext)) = self.extensions.iter_mut().find(|(p, _)| *p == path) {
                    for sec in &mut ext.sections {
                        for w in &mut sec.widgets {
                            if let DeclarativeWidget::Toggle { id, value, .. } = w {
                                if *id == widget_id {
                                    *value = val;
                                }
                            }
                        }
                    }
                }
                Task::perform(
                    async move {
                        if let Ok(conn) = zbus::Connection::session().await {
                            if let Ok(proxy) = SettingsExtensionProxy::builder(&conn)
                                .destination(extension_bus_name(&path))
                                .and_then(|b| b.path(path.clone()))
                                .unwrap()
                                .build()
                                .await
                            {
                                let _ = proxy.set_widget_value(&widget_id, &val.to_string()).await;
                            }
                        }
                        format!("Updated {widget_id} = {val}")
                    },
                    |out| cosmic::Action::App(Message::StatusOutput(out)),
                )
            }
            Message::ExtensionSlider { path, widget_id, val } => {
                if let Some((_, ext)) = self.extensions.iter_mut().find(|(p, _)| *p == path) {
                    for sec in &mut ext.sections {
                        for w in &mut sec.widgets {
                            if let DeclarativeWidget::Slider { id, value, .. } = w {
                                if *id == widget_id {
                                    *value = val;
                                }
                            }
                        }
                    }
                }
                Task::perform(
                    async move {
                        if let Ok(conn) = zbus::Connection::session().await {
                            if let Ok(proxy) = SettingsExtensionProxy::builder(&conn)
                                .destination(extension_bus_name(&path))
                                .and_then(|b| b.path(path.clone()))
                                .unwrap()
                                .build()
                                .await
                            {
                                let _ = proxy.set_widget_value(&widget_id, &val.to_string()).await;
                            }
                        }
                        format!("Updated {widget_id} = {val:.1}")
                    },
                    |out| cosmic::Action::App(Message::StatusOutput(out)),
                )
            }
            Message::ExtensionAction { path, action_id } => {
                if let Some(rest) = action_id.strip_prefix("__set_widget__:") {
                    if let Some((wid, chosen)) = rest.split_once(':') {
                        if let Some((_, ext)) = self.extensions.iter_mut().find(|(p, _)| *p == path) {
                            for sec in &mut ext.sections {
                                for w in &mut sec.widgets {
                                    if let DeclarativeWidget::Dropdown { id, selected, .. } = w {
                                        if *id == wid {
                                            *selected = chosen.to_string();
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
                Task::perform(
                    async move {
                        if let Ok(conn) = zbus::Connection::session().await {
                            if let Ok(proxy) = SettingsExtensionProxy::builder(&conn)
                                .destination(extension_bus_name(&path))
                                .and_then(|b| b.path(path.clone()))
                                .unwrap()
                                .build()
                                .await
                            {
                                if let Ok(res) = proxy.trigger_action(&action_id).await {
                                    return res;
                                }
                            }
                        }
                        format!("Triggered {action_id}")
                    },
                    |out| cosmic::Action::App(Message::StatusOutput(out)),
                )
            }
            Message::Apps(msg) => self.apps_page.update(msg),
        }
    }
}

fn parse_initial_app_arg(args: &[String]) -> Option<String> {
    args.windows(2)
        .find(|w| w[0] == "--app")
        .map(|w| w[1].clone())
        .or_else(|| {
            args.iter()
                .find_map(|a| a.strip_prefix("--app=").map(str::to_string))
        })
}

fn main() -> cosmic::iced::Result {
    tracing_subscriber::fmt()
        .with_env_filter("ultima_settings_app=info")
        .init();
    let cli_args: Vec<String> = std::env::args().skip(1).collect();
    let initial_app = parse_initial_app_arg(&cli_args);
    cosmic::app::run::<UltimaSettingsApp>(cosmic::app::Settings::default(), initial_app)
}
