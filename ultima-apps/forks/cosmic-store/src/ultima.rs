// SPDX-License-Identifier: GPL-3.0-only
//! Ultima Store additions to the cosmic-store fork. The logic lives in the
//! `ultima-store-catalog` crate; this module only connects it to the UI, so upstream files
//! carry small hooks and `git subtree pull` stays easy.

use std::{
    collections::HashMap,
    fmt,
    sync::{
        Arc, Mutex, RwLock,
        atomic::{AtomicBool, Ordering},
    },
};

use appstream::xmltree;
use cosmic::{
    Application, Element, action,
    app::Task,
    iced::{Alignment, Border, Color, Length},
    theme, widget,
};
use ultima_store_catalog::{
    SandboxPill, SandboxProfile,
    automation::{self, AppSummary, StoreCommand, StorePage, StoreRequest, StoreSnapshot},
    badge::{BadgeColour, VERIFIED_BADGE_COLOUR, Verification, verification_from_custom},
};

use crate::app_info::{AppInfo, AppProvide};
use crate::nav::NavPage;
use crate::{App, AppId, Message, fl};

// ---------------------------------------------------------------------------------------------
// Verified Official

/// Flathub verification from an AppStream `<component>` element (`<custom>`, or the older
/// `<metadata>`): `Some(verified website or account)` when verified.
pub fn flathub_verification(component: &xmltree::Element) -> Option<String> {
    let mut pairs: Vec<(String, String)> = Vec::new();
    for tag in ["custom", "metadata"] {
        let Some(list) = component.get_child(tag) else {
            continue;
        };
        for child in list.children.iter() {
            if let xmltree::XMLNode::Element(value) = child
                && let Some(key) = value.attributes.get("key")
            {
                let text = value.get_text().map(|t| t.to_string()).unwrap_or_default();
                pairs.push((key.to_string(), text));
            }
        }
    }
    match verification_from_custom(pairs.iter().map(|(k, v)| (k.as_str(), v.as_str()))) {
        Verification::VerifiedOfficial { by } => Some(by),
        Verification::Unverified => None,
    }
}

// ---------------------------------------------------------------------------------------------
// Sandbox profiles

/// Profiles by Flatpak app ID. Global so the upstream card views, which only see an
/// `AppInfo`, can show pills without threading state through every view function.
static PROFILES: RwLock<Option<Arc<HashMap<String, SandboxProfile>>>> = RwLock::new(None);
static LOADING: AtomicBool = AtomicBool::new(false);

/// Flatpak app ID of an app (`app/<ID>/<arch>/<branch>`).
fn flatpak_app_id(info: &AppInfo) -> Option<&str> {
    info.flatpak_refs.first().and_then(|r| r.split('/').nth(1))
}

fn with_profile<T>(info: &AppInfo, f: impl FnOnce(&SandboxProfile) -> T) -> Option<T> {
    let id = flatpak_app_id(info)?;
    let guard = PROFILES.read().ok()?;
    guard.as_ref()?.get(id).map(f)
}

#[derive(Clone)]
pub enum UltimaMessage {
    SandboxProfiles(Arc<HashMap<String, SandboxProfile>>),
    Automation(AutomationCall),
    /// Add or remove an extension of Settings.
    SettingsExtension(&'static str, bool),
    OpenSettings(&'static str),
}

impl fmt::Debug for UltimaMessage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::SandboxProfiles(p) => write!(f, "SandboxProfiles({})", p.len()),
            Self::Automation(call) => write!(f, "Automation({:?})", call.method),
            Self::SettingsExtension(id, add) => write!(f, "SettingsExtension({id}, {add})"),
            Self::OpenSettings(id) => write!(f, "OpenSettings({id})"),
        }
    }
}

#[derive(Clone, Debug)]
pub enum AutomationMethod {
    Execute { action_id: String, params_json: String },
    ActiveContext,
}

/// One `org.ultima.AppAutomation` call, answered on the UI thread.
#[derive(Clone)]
pub struct AutomationCall {
    method: AutomationMethod,
    reply: Arc<Mutex<Option<futures::channel::oneshot::Sender<String>>>>,
}

impl AutomationCall {
    fn reply(&self, text: String) {
        if let Some(tx) = self.reply.lock().ok().and_then(|mut r| r.take()) {
            let _ = tx.send(text);
        }
    }
}

pub fn is_system_extension(id: &AppId, info: &AppInfo) -> bool {
    ultima_store_catalog::is_system_extension(
        id.normalized(),
        info.provides.iter().filter_map(|p| match p {
            AppProvide::Id(id) => Some(id.as_str()),
            _ => None,
        }),
    )
}

fn store_page(nav_page: NavPage) -> Option<StorePage> {
    Some(match nav_page {
        NavPage::Explore => StorePage::Explore,
        NavPage::Installed => StorePage::Installed,
        NavPage::Updates => StorePage::Updates,
        NavPage::Work => StorePage::Productivity,
        NavPage::Create => StorePage::CreativeAndDesign,
        NavPage::Develop => StorePage::Development,
        NavPage::Game => StorePage::Games,
        NavPage::Utilities => StorePage::SecurityAndUtilities,
        NavPage::Applets => StorePage::SystemExtensions,
        _ => return None,
    })
}

fn nav_page(store_page: StorePage) -> NavPage {
    match store_page {
        StorePage::Explore => NavPage::Explore,
        StorePage::Installed => NavPage::Installed,
        StorePage::Updates => NavPage::Updates,
        StorePage::Productivity => NavPage::Work,
        StorePage::CreativeAndDesign => NavPage::Create,
        StorePage::Development => NavPage::Develop,
        StorePage::Games => NavPage::Game,
        StorePage::SecurityAndUtilities => NavPage::Utilities,
        StorePage::SystemExtensions => NavPage::Applets,
    }
}

/// "Extensions for Settings" on top of the System Extensions page: what is there (Remove) and what can
/// be added (Get).
pub fn settings_extensions<'a>() -> Element<'a, Message> {
    let mine = ultima_store_catalog::installed_settings_extensions();
    let mut list = widget::settings::section().title("Extensions for Settings");
    for ext in &ultima_store_catalog::SETTINGS_EXTENSIONS {
        let have = mine.iter().any(|i| i == ext.id);
        let mut buttons = widget::row::with_capacity(2).spacing(8).align_y(Alignment::Center);
        if have {
            buttons = buttons
                .push(widget::button::standard("Open").on_press(Message::Ultima(UltimaMessage::OpenSettings(ext.id))))
                .push(widget::button::destructive("Remove").on_press(Message::Ultima(UltimaMessage::SettingsExtension(ext.id, false))));
        } else {
            buttons = buttons
                .push(widget::button::suggested("Get").on_press(Message::Ultima(UltimaMessage::SettingsExtension(ext.id, true))));
        }
        list = list.add(
            widget::settings::item::builder(ext.name)
                .description(ext.about)
                .icon(widget::icon::from_name(ext.icon).size(40))
                .control(buttons),
        );
    }
    list.into()
}

impl App {
    /// `cosmic-store updates` and `cosmic-store settings-extensions` open a page; anything else is a search.
    pub fn ultima_open(&mut self, what: &str) -> Option<Task<Message>> {
        let page = match what {
            "updates" => NavPage::Updates,
            "settings-extensions" => NavPage::Applets,
            _ => return None,
        };
        let id = self.nav_model.iter().find(|id| self.nav_model.data::<NavPage>(*id) == Some(&page))?;
        Some(self.on_nav_select(id))
    }

    /// Load sandbox profiles for every app the backends know, in the background.
    pub fn ultima_load_sandbox_profiles(&self) -> Task<Message> {
        if LOADING.swap(true, Ordering::SeqCst) {
            return Task::none();
        }
        let backends = self.backends.clone();
        let apps = self.apps.clone();
        Task::perform(
            async move {
                tokio::task::spawn_blocking(move || {
                    let mut profiles = HashMap::new();
                    for backend in backends.values() {
                        let list = match backend.ultima_sandbox_metadata() {
                            Ok(list) => list,
                            Err(err) => {
                                log::warn!("failed to read Flatpak permissions: {err}");
                                continue;
                            }
                        };
                        for (id, metadata) in list {
                            let is_game = apps
                                .get(&AppId::new(&id))
                                .and_then(|entries| entries.first())
                                .is_some_and(|e| e.info.categories.iter().any(|c| c == "Game"));
                            profiles.entry(id).or_insert_with(|| {
                                SandboxProfile::from_flatpak_metadata(&metadata, is_game)
                            });
                        }
                    }
                    log::info!("loaded sandbox profiles for {} apps", profiles.len());
                    profiles
                })
                .await
                .unwrap_or_default()
            },
            |profiles| {
                action::app(Message::Ultima(UltimaMessage::SandboxProfiles(Arc::new(
                    profiles,
                ))))
            },
        )
    }

    /// Show the number of updates next to "Updates" in the sidebar, as in mockup 371.
    pub fn ultima_update_nav_counts(&mut self) {
        let count = self
            .updates
            .as_ref()
            .map_or(0, |updates| updates.len());
        let ids: Vec<_> = self.nav_model.iter().collect();
        for id in ids {
            if self.nav_model.data::<NavPage>(id) == Some(&NavPage::Updates) {
                let text = if count > 0 {
                    fl!("ultima-updates-count", count = count)
                } else {
                    NavPage::Updates.title()
                };
                self.nav_model.text_set(id, text);
            }
        }
    }

    pub fn ultima_update(&mut self, message: UltimaMessage) -> Task<Message> {
        match message {
            UltimaMessage::SandboxProfiles(profiles) => {
                if let Ok(mut guard) = PROFILES.write() {
                    *guard = Some(profiles);
                }
                LOADING.store(false, Ordering::SeqCst);
                Task::none()
            }
            UltimaMessage::SettingsExtension(id, add) => {
                if let Err(err) = ultima_store_catalog::set_settings_extension(id, add) {
                    log::error!("settings extension {id}: {err}");
                }
                Task::none()
            }
            UltimaMessage::OpenSettings(id) => {
                if let Ok(mut child) = std::process::Command::new("cosmic-settings").args(["open", id]).spawn() {
                    std::thread::spawn(move || child.wait());
                }
                Task::none()
            }
            UltimaMessage::Automation(call) => {
                let (reply, task) = match &call.method {
                    AutomationMethod::ActiveContext => (
                        automation::active_context_json(&self.ultima_snapshot(false)),
                        Task::none(),
                    ),
                    AutomationMethod::Execute {
                        action_id,
                        params_json,
                    } => match automation::parse_request(action_id, params_json) {
                        Err(err) => (
                            automation::result_json(&automation::result(false, err, None)),
                            Task::none(),
                        ),
                        Ok(StoreRequest::Query(query)) => (
                            automation::result_json(&automation::answer_query(
                                query,
                                &self.ultima_snapshot(true),
                            )),
                            Task::none(),
                        ),
                        Ok(StoreRequest::Command(command)) => {
                            let done = format!("{command:?}");
                            match self.ultima_command(command) {
                                Ok(task) => (
                                    automation::result_json(&automation::result(true, done, None)),
                                    task,
                                ),
                                Err(err) => (
                                    automation::result_json(&automation::result(false, err, None)),
                                    Task::none(),
                                ),
                            }
                        }
                    },
                };
                call.reply(reply);
                task
            }
        }
    }

    fn ultima_command(&mut self, command: StoreCommand) -> Result<Task<Message>, String> {
        Ok(match command {
            StoreCommand::OpenPage(page) => {
                let wanted = nav_page(page);
                let id = self
                    .nav_model
                    .iter()
                    .find(|&id| self.nav_model.data::<NavPage>(id) == Some(&wanted))
                    .ok_or_else(|| format!("page {} is not in the sidebar", page.id()))?;
                self.on_nav_select(id)
            }
            StoreCommand::Search(query) => {
                self.selected_opt = None;
                self.search_active = true;
                self.search_input = query;
                self.search()
            }
            StoreCommand::ShowApp(app_id) => {
                let id = AppId::new(&app_id);
                let (backend_name, info) = self
                    .apps
                    .get(&id)
                    .and_then(|entries| entries.first())
                    .map(|entry| (entry.backend_name, entry.info.clone()))
                    .ok_or_else(|| format!("app {app_id} is not in the Store"))?;
                self.select(backend_name, id, None, info)
            }
            StoreCommand::CheckUpdates => self.handle_update(Message::CheckUpdates),
            StoreCommand::UpdateAll => self.handle_update(Message::UpdateAll),
        })
    }

    fn ultima_snapshot(&self, with_lists: bool) -> StoreSnapshot {
        let summaries = |list: &Option<Vec<(crate::backend::BackendName, crate::backend::Package)>>| {
            list.iter()
                .flatten()
                .filter(|(_, package)| !package.id.is_system())
                .map(|(_, package)| AppSummary {
                    app_id: package.id.normalized().to_string(),
                    name: package.info.name.clone(),
                    verified: package.info.ultima_verified.is_some(),
                    sandbox: with_profile(&package.info, |p| p.primary_pill().label()),
                })
                .collect::<Vec<_>>()
        };
        StoreSnapshot {
            installed: if with_lists { summaries(&self.installed) } else { Vec::new() },
            updates: if with_lists { summaries(&self.updates) } else { Vec::new() },
            page: self
                .nav_model
                .active_data::<NavPage>()
                .and_then(|page| store_page(*page)),
            search: self.search_active.then(|| self.search_input.clone()),
            selected_app: self
                .selected_opt
                .as_ref()
                .map(|selected| selected.id.normalized().to_string()),
        }
    }
}

// ---------------------------------------------------------------------------------------------
// org.ultima.AppAutomation D-Bus service

#[cfg(feature = "dbus")]
struct AutomationService {
    tx: futures::channel::mpsc::Sender<Message>,
}

#[cfg(feature = "dbus")]
impl AutomationService {
    async fn call(&self, method: AutomationMethod) -> String {
        use futures::SinkExt;
        let (tx, rx) = futures::channel::oneshot::channel();
        let message = Message::Ultima(UltimaMessage::Automation(AutomationCall {
            method,
            reply: Arc::new(Mutex::new(Some(tx))),
        }));
        if self.tx.clone().send(message).await.is_err() {
            return automation::result_json(&automation::result(false, "Store is closing", None));
        }
        rx.await.unwrap_or_else(|_| {
            automation::result_json(&automation::result(false, "no reply from the Store", None))
        })
    }
}

#[cfg(feature = "dbus")]
#[zbus::interface(name = "org.ultima.AppAutomation")]
impl AutomationService {
    async fn get_capabilities(&self) -> String {
        automation::capabilities_json()
    }

    async fn execute_action(&self, action_id: String, params_json: String) -> String {
        self.call(AutomationMethod::Execute {
            action_id,
            params_json,
        })
        .await
    }

    async fn get_active_context(&self) -> String {
        self.call(AutomationMethod::ActiveContext).await
    }
}

/// Serve `org.ultima.AppAutomation` while the Store runs.
#[cfg(feature = "dbus")]
pub fn automation_subscription() -> cosmic::iced::Subscription<Message> {
    struct AutomationSubscription;
    cosmic::iced::Subscription::run_with(
        std::any::TypeId::of::<AutomationSubscription>(),
        |_| {
            cosmic::iced::stream::channel(
                16,
                move |tx: futures::channel::mpsc::Sender<Message>| async move {
                    let service = AutomationService { tx };
                    let conn = zbus::connection::Builder::session()
                        .name(automation::AUTOMATION_BUS_NAME)
                        .serve_at(automation::AUTOMATION_OBJECT_PATH, service)
                        .build()
                        .await;
                    match conn {
                        Ok(conn) => {
                            log::info!("serving {}", automation::AUTOMATION_BUS_NAME);
                            let _conn = conn;
                            std::future::pending::<()>().await;
                        }
                        Err(err) => {
                            log::warn!("failed to serve org.ultima.AppAutomation: {err}");
                            std::future::pending::<()>().await;
                        }
                    }
                },
            )
        },
    )
}

// ---------------------------------------------------------------------------------------------
// Views

fn badge_colour(theme: &cosmic::Theme, colour: BadgeColour) -> Color {
    match colour {
        BadgeColour::ThemeAccent => Color::from(theme.cosmic().accent_color()),
        BadgeColour::Rgb(r, g, b) => Color::from_rgb8(r, g, b),
    }
}

/// A small outlined pill. `accent`: drawn in the verified badge colour.
fn pill<'a>(label: String, accent: bool) -> Element<'a, Message> {
    widget::container(widget::text::caption(label))
        .padding([0, 6])
        .class(theme::Container::custom(move |theme| {
            let colour = if accent {
                badge_colour(theme, VERIFIED_BADGE_COLOUR)
            } else {
                let mut colour = Color::from(theme.cosmic().on_bg_color());
                colour.a = 0.8;
                colour
            };
            widget::container::Style {
                text_color: Some(colour),
                border: Border {
                    color: colour,
                    width: 1.0,
                    radius: 8.0.into(),
                },
                ..Default::default()
            }
        }))
        .into()
}

/// "Verified" and the main sandbox pill, for app cards.
pub fn card_pills<'a>(info: &AppInfo) -> Vec<Element<'a, Message>> {
    let mut pills = Vec::with_capacity(2);
    if info.source_id == crate::backend::bottle::SOURCE_ID {
        pills.push(pill("Windows app · Sandboxed".into(), false));
        return pills;
    }
    if info.ultima_verified.is_some() {
        pills.push(pill("Verified".into(), true));
    }
    if let Some(label) = with_profile(info, |p| p.primary_pill().label()) {
        pills.push(pill(label, false));
    }
    pills
}

/// "Verified Official" and all sandbox pills, for the app page header.
pub fn header_pills<'a>(info: &AppInfo) -> Element<'a, Message> {
    let mut pills = Vec::new();
    if info.source_id == crate::backend::bottle::SOURCE_ID {
        pills.push(pill("Windows app · Sandboxed".into(), false));
    }
    if let Some(by) = &info.ultima_verified {
        let label = if by.is_empty() {
            "Verified Official".to_string()
        } else {
            fl!("ultima-verified-by", by = by.as_str())
        };
        pills.push(pill(label, true));
    }
    if let Some(labels) = with_profile(info, |p| p.pills().iter().map(SandboxPill::label).collect::<Vec<_>>()) {
        pills.extend(labels.into_iter().map(|label| pill(label, false)));
    }
    widget::row::with_children(pills)
        .spacing(theme::spacing().space_xxs)
        .align_y(Alignment::Center)
        .into()
}

/// The "Permissions" section of the app page: each pill with a plain-language sentence.
pub fn permissions_section<'a>(info: &AppInfo) -> Option<Element<'a, Message>> {
    let (pills, network) = with_profile(info, |p| (p.pills(), p.network))?;
    let spacing = theme::spacing();
    let mut column = widget::column::with_capacity(pills.len() + 2)
        .spacing(spacing.space_xxs)
        .push(widget::text::title4(fl!("ultima-permissions")));
    for p in pills {
        column = column.push(
            widget::row::with_children([
                pill(p.label(), false),
                widget::text::body(p.explanation()).width(Length::Fill).into(),
            ])
            .spacing(spacing.space_xs)
            .align_y(Alignment::Center),
        );
    }
    if network {
        column = column.push(widget::text::body(fl!("ultima-network-access")));
    }
    Some(column.into())
}

/// "✓ Flathub Verified Repo", pinned under the sidebar as in mockup 371.
pub fn nav_footer<'a, M: 'static>() -> Element<'a, M> {
    let spacing = theme::spacing();
    widget::container(
        widget::row::with_children([
            widget::icon::from_name("emblem-ok-symbolic").size(16).into(),
            widget::text::caption(fl!("ultima-flathub-verified-repo")).into(),
        ])
        .spacing(spacing.space_xxs)
        .align_y(Alignment::Center),
    )
    .padding([spacing.space_xxs, spacing.space_s])
    .width(Length::Fill)
    .class(theme::Container::custom(|theme| {
        let mut style = widget::nav_bar::nav_bar_style(theme);
        let accent = badge_colour(theme, VERIFIED_BADGE_COLOUR);
        style.text_color = Some(accent);
        style.icon_color = Some(accent);
        style
    }))
    .into()
}
