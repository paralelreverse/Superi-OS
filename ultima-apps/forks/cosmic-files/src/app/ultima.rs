// SPDX-License-Identifier: GPL-3.0-only
//! Ultima Files: the sectioned sidebar (Places, Devices, Network, Tags), the Metadata &
//! `xattr` Inspector in the right-hand drawer, and `org.ultima.AppAutomation` requests.
//! A child module of `app` so it can reach `App`'s private state; upstream `app.rs`
//! only calls into it from a few hooks marked "Ultima".

use std::any::TypeId;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::SystemTime;

use cosmic::iced::futures::SinkExt;
use cosmic::iced::{Alignment, Length, Subscription, stream};
use cosmic::widget::segmented_button::{self, Entity};
use cosmic::widget::{self, icon};
use cosmic::app::Task;
use cosmic::{Application, Element, theme};

use super::{App, ContextPage, FavoriteIndex, Message, MounterData, Mode, PreviewKind};
use crate::config::Favorite;
use crate::fl;
use crate::item::{Item, folder_icon_symbolic};
use crate::localize::LANGUAGE_SORTER;
use crate::location::Location;
use crate::mounter::MOUNTERS;
use crate::tab::{self, Tab};
use crate::trash::{Trash, TrashExt};
use crate::ultima::automation::{self, ActiveAppContext, AutomationRequest};
use crate::ultima::xattrs::{
    self, Hemisphere, Season, TagRegistry, XATTR_LOCATION, XATTR_SEASON, XATTR_SUMMARY,
    XATTR_TAGS, XattrInspectorPane,
};

/// Sidebar section label (shown disabled, never selected).
#[derive(Clone, Debug)]
pub struct UltimaNavHeader;

/// Sidebar tag entry: opens a `tag:<name>` search in the home folder.
#[derive(Clone, Debug)]
pub struct UltimaNavTag(pub String);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SeasonSource {
    /// From `user.ultima.season`.
    Stored,
    /// Worked out from the file's creation (or modification) date.
    FileDate,
}

#[derive(Clone, Debug)]
pub struct InspectData {
    pub pane: XattrInspectorPane,
    pub season: Option<(Season, SeasonSource)>,
    /// Why xattrs could not be read (unsupported filesystem, permissions).
    pub error: Option<String>,
}

#[derive(Clone, Debug)]
pub enum HashState {
    Pending,
    Done(String),
    NotAFile,
    Failed(String),
}

#[derive(Clone, Debug)]
pub struct Inspected {
    pub path: PathBuf,
    pub data: Option<InspectData>,
    pub hash: HashState,
}

#[derive(Clone, Debug)]
pub enum UltimaMessage {
    Inspected(PathBuf, InspectData),
    Hashed(PathBuf, HashState),
    TagInput(String),
    AddTag(PathBuf),
    RemoveTag(PathBuf, String),
    OpenDefault(PathBuf),
    OpenWith(Entity),
    SendToChat(PathBuf),
    SentToChat(Result<(), String>),
    Automation(AutomationRequest),
}

pub struct UltimaState {
    pub registry: TagRegistry,
    pub registry_path: PathBuf,
    pub inspected: Option<Inspected>,
    pub tag_input: String,
}

impl UltimaState {
    pub fn new() -> Self {
        let registry_path = crate::ultima::tag_registry_path();
        Self {
            registry: TagRegistry::load(&registry_path),
            registry_path,
            inspected: None,
            tag_input: String::new(),
        }
    }
}

impl Default for UltimaState {
    fn default() -> Self {
        Self::new()
    }
}

struct CancelOnDrop(Arc<AtomicBool>);

impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

fn inspect(path: &Path, hemisphere: Hemisphere) -> InspectData {
    let (pane, error) = match xattrs::inspect_ultima_xattrs(path) {
        Ok(pane) => (pane, None),
        Err(err) => (
            XattrInspectorPane {
                path: path.to_string_lossy().into_owned(),
                ..Default::default()
            },
            Some(err.to_string()),
        ),
    };
    let season = pane
        .get(XATTR_SEASON)
        .and_then(Season::parse)
        .map(|s| (s, SeasonSource::Stored))
        .or_else(|| {
            let hemisphere = pane
                .geo()
                .map(|(lat, _)| Hemisphere::from_latitude(lat))
                .unwrap_or(hemisphere);
            let metadata = std::fs::metadata(path).ok()?;
            let time: SystemTime = metadata.created().or_else(|_| metadata.modified()).ok()?;
            crate::ultima::season_of(time, hemisphere).map(|s| (s, SeasonSource::FileDate))
        });
    InspectData {
        pane,
        season,
        error,
    }
}

type NavBuilder = segmented_button::BuilderEntity<segmented_button::SingleSelect>;

fn header(text: String) -> impl FnOnce(NavBuilder) -> NavBuilder {
    move |b| b.text(text).data(UltimaNavHeader)
}

fn season_label(season: Season) -> String {
    match season {
        Season::Spring => fl!("ultima-season-spring"),
        Season::Summer => fl!("ultima-season-summer"),
        Season::Autumn => fl!("ultima-season-autumn"),
        Season::Winter => fl!("ultima-season-winter"),
    }
}

impl App {
    // ---------------------------------------------------------------- sidebar

    /// Ultima replacement for upstream's `update_nav_model` (kept as
    /// `update_nav_model_upstream`): the same entries, grouped under Places,
    /// Devices, Network and Tags like mockup 369.
    pub(super) fn update_nav_model(&mut self) {
        let mut nav_model = segmented_button::ModelBuilder::default();

        // Places
        nav_model = nav_model.insert(header(fl!("ultima-places")));
        if self.config.show_recents {
            nav_model = nav_model.insert(|b| {
                b.text(fl!("recents"))
                    .icon(icon::from_name("document-open-recent-symbolic"))
                    .data(Location::Recents)
            });
        }
        let mut network_favorites = Vec::new();
        for (favorite_i, favorite) in self.config.favorites.iter().enumerate() {
            let Some(path) = favorite.path_opt() else {
                continue;
            };
            if matches!(favorite, Favorite::Network { .. }) {
                network_favorites.push((favorite_i, favorite, path));
                continue;
            }
            let name = favorite.display_name().unwrap_or_else(|| fl!("filesystem"));
            nav_model = nav_model.insert(move |b| {
                b.text(name.clone())
                    .icon(
                        icon::icon(if path.is_dir() {
                            folder_icon_symbolic(&path, 16)
                        } else {
                            icon::from_name("text-x-generic-symbolic").size(16).handle()
                        })
                        .size(16),
                    )
                    .data(Location::Path(path.clone()))
                    .data(FavoriteIndex(favorite_i))
            });
        }
        nav_model = nav_model.insert(|b| {
            b.text(fl!("trash"))
                .icon(icon::icon(Trash::icon_symbolic(16)))
                .data(Location::Trash)
        });

        // Devices and Network share the mounter items: local drives vs remote mounts.
        let mut mounter_items = Vec::new();
        for (key, items) in &self.mounter_items {
            mounter_items.extend(items.iter().map(|item| (*key, item)));
        }
        mounter_items.sort_by(|a, b| LANGUAGE_SORTER.compare(&a.1.name(), &b.1.name()));
        let (remote_items, local_items): (Vec<_>, Vec<_>) =
            mounter_items.into_iter().partition(|(_, item)| item.is_remote());

        nav_model = nav_model.insert(header(fl!("ultima-devices")));
        nav_model = nav_model.insert(|b| {
            b.text(fl!("ultima-os-drive"))
                .icon(icon::icon(
                    icon::from_name("drive-harddisk-system-symbolic")
                        .size(16)
                        .handle(),
                ))
                .data(Location::Path(PathBuf::from("/")))
        });
        for (key, item) in local_items {
            let mounted_path = item.path().filter(|_| item.is_mounted());
            let name = match crate::ultima::windows_drive(&item.name(), mounted_path.as_deref()) {
                Some(drive) if drive.read_only => fl!("ultima-windows-drive-ro"),
                Some(_) => fl!("ultima-windows-drive"),
                None => item.name(),
            };
            nav_model = nav_model.insert(|mut b| {
                b = b.text(name.clone()).data(MounterData(key, item.clone()));
                let uri = item.uri();
                if let Some(path) = item.path() {
                    b = b.data(Location::Path(path));
                } else if !uri.is_empty() {
                    b = b.data(Location::Network(uri, item.name(), None));
                }
                if let Some(icon) = item.icon(true) {
                    b = b.icon(icon::icon(icon).size(16));
                }
                if item.is_mounted() {
                    b = b.closable();
                }
                b
            });
        }

        // Network
        if !MOUNTERS.is_empty() || !network_favorites.is_empty() || !remote_items.is_empty() {
            nav_model = nav_model.insert(header(fl!("ultima-network")));
        }
        if !MOUNTERS.is_empty() {
            nav_model = nav_model.insert(|b| {
                b.text(fl!("ultima-local-network"))
                    .icon(icon::icon(
                        icon::from_name("network-workgroup-symbolic")
                            .size(16)
                            .handle(),
                    ))
                    .data(Location::Network(
                        "network:///".to_string(),
                        fl!("networks"),
                        None,
                    ))
            });
        }
        for (favorite_i, favorite, path) in network_favorites {
            let name = favorite.display_name().unwrap_or_else(|| fl!("filesystem"));
            let location = match favorite {
                Favorite::Network { uri, name, path } => {
                    Location::Network(uri.clone(), name.clone(), Some(path.to_owned()))
                }
                _ => Location::Path(path.clone()),
            };
            nav_model = nav_model.insert(move |b| {
                b.text(name.clone())
                    .icon(icon::icon(folder_icon_symbolic(&path, 16)).size(16))
                    .data(location.clone())
                    .data(FavoriteIndex(favorite_i))
            });
        }
        for (key, item) in remote_items {
            nav_model = nav_model.insert(|mut b| {
                b = b.text(item.name()).data(MounterData(key, item.clone()));
                let uri = item.uri();
                if let Some(path) = item.path() {
                    b = b.data(Location::Network(uri, item.name(), Some(path)));
                } else if !uri.is_empty() {
                    b = b.data(Location::Network(uri, item.name(), None));
                }
                if let Some(icon) = item.icon(true) {
                    b = b.icon(icon::icon(icon).size(16));
                }
                if item.is_mounted() {
                    b = b.closable();
                }
                b
            });
        }

        // Tags
        if !self.ultima.registry.tags.is_empty() {
            nav_model = nav_model.insert(header(fl!("ultima-tags")));
            for tag in &self.ultima.registry.tags {
                let name = tag.name.clone();
                let dot = crate::ultima::dot_icon(&tag.color);
                nav_model = nav_model.insert(move |b| {
                    b.text(name.clone())
                        .icon(icon::icon(dot.clone()).size(16))
                        .data(UltimaNavTag(name.clone()))
                });
            }
        }

        self.nav_model = nav_model.build();
        let headers: Vec<Entity> = self
            .nav_model
            .iter()
            .filter(|id| self.nav_model.data::<UltimaNavHeader>(*id).is_some())
            .collect();
        for id in headers {
            self.nav_model.enable(id, false);
        }

        let tab_entity = self.tab_model.active();
        if let Some(tab) = self.tab_model.data::<Tab>(tab_entity) {
            self.activate_nav_model_location(&tab.location.clone());
        }
    }

    /// Handles section headers and tag entries; `None` lets upstream handle the entity.
    pub(super) fn ultima_on_nav_select(&mut self, entity: Entity) -> Option<Task<Message>> {
        if self.nav_model.data::<UltimaNavHeader>(entity).is_some() {
            let tab_entity = self.tab_model.active();
            if let Some(location) = self
                .tab_model
                .data::<Tab>(tab_entity)
                .map(|tab| tab.location.clone())
            {
                self.activate_nav_model_location(&location);
            }
            return Some(Task::none());
        }
        let tag = self.nav_model.data::<UltimaNavTag>(entity)?.0.clone();
        let task = self.ultima_search(
            crate::ultima::tag_query(&tag),
            Some(crate::home_dir()),
        );
        self.nav_model.activate(entity);
        Some(task)
    }

    fn ultima_search(&mut self, query: String, path: Option<PathBuf>) -> Task<Message> {
        let mut tasks = Vec::new();
        if let Some(path) = path {
            tasks.push(self.update(Message::TabMessage(
                None,
                tab::Message::Location(Location::Path(path)),
            )));
        }
        tasks.push(self.search_set_active(Some(query)));
        Task::batch(tasks)
    }

    // ---------------------------------------------------------------- inspector

    /// The item the inspector describes: the single selected item, or the open folder
    /// when nothing is selected. Returns the item and whether it is selected.
    fn ultima_target(&self, entity: Entity) -> Option<(&Item, bool)> {
        let tab = self.tab_model.data::<Tab>(entity)?;
        let items = tab.items_opt()?;
        let mut selected = items.iter().filter(|item| item.state.selected);
        match (selected.next(), selected.next()) {
            (Some(item), None) => Some((item, true)),
            (None, _) => tab.parent_item_opt.as_deref().map(|item| (item, false)),
            _ => None,
        }
    }

    fn ultima_inspector_entity(&self) -> Option<Entity> {
        if !matches!(self.mode, Mode::App) || !self.core.show_context() {
            return None;
        }
        match &self.context_page {
            ContextPage::Preview(entity_opt, PreviewKind::Selected) => {
                Some(entity_opt.unwrap_or_else(|| self.tab_model.active()))
            }
            _ => None,
        }
    }

    /// Reads xattrs and hashes the inspected file whenever the selection changes.
    pub(super) fn ultima_subscription(&self) -> Subscription<Message> {
        struct InspectSubscription;

        let mut subscriptions = vec![
            automation::subscription()
                .map(|request| Message::Ultima(UltimaMessage::Automation(request))),
        ];

        let target = self
            .ultima_inspector_entity()
            .and_then(|entity| self.ultima_target(entity))
            .and_then(|(item, _)| item.path_opt().cloned());
        if let Some(path) = target {
            let modified = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
            subscriptions.push(Subscription::run_with(
                (TypeId::of::<InspectSubscription>(), path, modified),
                |(_, path, _)| {
                    let path = path.clone();
                    stream::channel(
                        4,
                        move |mut output: cosmic::iced::futures::channel::mpsc::Sender<
                            Message,
                        >| async move {
                            let cancel = Arc::new(AtomicBool::new(false));
                            let _guard = CancelOnDrop(cancel.clone());

                            let data = {
                                let path = path.clone();
                                tokio::task::spawn_blocking(move || {
                                    inspect(&path, crate::ultima::local_hemisphere())
                                })
                                .await
                            };
                            if let Ok(data) = data {
                                let _ = output
                                    .send(Message::Ultima(UltimaMessage::Inspected(
                                        path.clone(),
                                        data,
                                    )))
                                    .await;
                            }

                            let hash = if path.is_file() {
                                let path = path.clone();
                                let cancel = cancel.clone();
                                match tokio::task::spawn_blocking(move || {
                                    xattrs::blake3_file_cancellable(&path, &cancel)
                                })
                                .await
                                {
                                    Ok(Ok(Some(hash))) => Some(HashState::Done(hash)),
                                    Ok(Ok(None)) => None,
                                    Ok(Err(err)) => Some(HashState::Failed(err.to_string())),
                                    Err(err) => Some(HashState::Failed(err.to_string())),
                                }
                            } else {
                                Some(HashState::NotAFile)
                            };
                            if let Some(hash) = hash {
                                let _ = output
                                    .send(Message::Ultima(UltimaMessage::Hashed(path, hash)))
                                    .await;
                            }
                            std::future::pending::<()>().await;
                        },
                    )
                },
            ));
        }
        Subscription::batch(subscriptions)
    }

    fn ultima_inspected_mut(&mut self, path: &Path) -> &mut Inspected {
        if self.ultima.inspected.as_ref().is_none_or(|i| i.path != path) {
            self.ultima.inspected = Some(Inspected {
                path: path.to_path_buf(),
                data: None,
                hash: HashState::Pending,
            });
        }
        self.ultima.inspected.as_mut().unwrap()
    }

    pub(super) fn ultima_update(&mut self, message: UltimaMessage) -> Task<Message> {
        match message {
            UltimaMessage::Inspected(path, data) => {
                // Learn tags set by other tools so the sidebar lists them.
                if self.ultima.registry.add_all(&data.pane.tags()) {
                    self.ultima_save_registry();
                    self.update_nav_model();
                }
                self.ultima_inspected_mut(&path).data = Some(data);
            }
            UltimaMessage::Hashed(path, hash) => {
                self.ultima_inspected_mut(&path).hash = hash;
            }
            UltimaMessage::TagInput(input) => {
                self.ultima.tag_input = input;
            }
            UltimaMessage::AddTag(path) => {
                let Some(tag) = xattrs::tags::normalize_tag(&self.ultima.tag_input) else {
                    return Task::none();
                };
                let mut tags = xattrs::read_tags(&path).unwrap_or_default();
                tags.push(tag);
                self.ultima.tag_input.clear();
                return self.ultima_write_tags(path, tags);
            }
            UltimaMessage::RemoveTag(path, tag) => {
                let mut tags = xattrs::read_tags(&path).unwrap_or_default();
                tags.retain(|t| !t.eq_ignore_ascii_case(&tag));
                return self.ultima_write_tags(path, tags);
            }
            UltimaMessage::OpenDefault(path) => {
                return self.open_file(&[path]);
            }
            UltimaMessage::OpenWith(entity) => {
                return self.update(Message::OpenWithDialog(Some(entity)));
            }
            UltimaMessage::SendToChat(path) => {
                let (tags, summary) = self
                    .ultima
                    .inspected
                    .as_ref()
                    .filter(|i| i.path == path)
                    .and_then(|i| i.data.as_ref())
                    .map(|d| (d.pane.tags(), d.pane.get(XATTR_SUMMARY).map(str::to_owned)))
                    .unwrap_or_default();
                let prompt = format_send_to_chat_prompt(&path, &tags, summary.as_deref());
                return Task::future(async move {
                    let res = send_prompt_to_assistant(&prompt).await;
                    cosmic::Action::App(Message::Ultima(UltimaMessage::SentToChat(res)))
                });
            }
            UltimaMessage::SentToChat(Ok(())) => {}
            UltimaMessage::SentToChat(Err(error)) => {
                log::warn!("failed to open Ultima Assistant: {error}");
                return self
                    .toasts
                    .push(widget::toaster::Toast::new(fl!(
                        "ultima-send-to-chat-failed",
                        error = error
                    )))
                    .map(cosmic::Action::App);
            }
            UltimaMessage::Automation(request) => return self.ultima_automation(request),
        }
        Task::none()
    }

    fn ultima_write_tags(&mut self, path: PathBuf, tags: Vec<String>) -> Task<Message> {
        match xattrs::write_tags(&path, &tags) {
            Ok(()) => {
                self.ultima_tags_changed(&path, xattrs::parse_tags(&tags.join(",")));
                Task::none()
            }
            Err(err) => {
                log::warn!("failed to write tags on {}: {err}", path.display());
                self.toasts
                    .push(widget::toaster::Toast::new(fl!(
                        "ultima-tags-save-failed",
                        error = err.to_string()
                    )))
                    .map(cosmic::Action::App)
            }
        }
    }

    fn ultima_tags_changed(&mut self, path: &Path, tags: Vec<String>) {
        if let Some(inspected) = self.ultima.inspected.as_mut()
            && inspected.path == path
            && let Some(data) = inspected.data.as_mut()
        {
            if tags.is_empty() {
                data.pane.attributes.remove(XATTR_TAGS);
            } else {
                data.pane
                    .attributes
                    .insert(XATTR_TAGS.to_string(), xattrs::format_tags(&tags));
            }
        }
        if self.ultima.registry.add_all(&tags) {
            self.ultima_save_registry();
            self.update_nav_model();
        }
    }

    fn ultima_save_registry(&self) {
        if let Err(err) = self.ultima.registry.save(&self.ultima.registry_path) {
            log::warn!(
                "failed to save tag list to {}: {err}",
                self.ultima.registry_path.display()
            );
        }
    }

    fn ultima_automation(&mut self, request: AutomationRequest) -> Task<Message> {
        match request {
            AutomationRequest::OpenPath(path) => {
                if path.is_dir() {
                    self.open_tab(Location::Path(path), true, None)
                } else if let Some(parent) = path.parent() {
                    self.open_tab(Location::Path(parent.to_path_buf()), true, Some(vec![path]))
                } else {
                    Task::none()
                }
            }
            AutomationRequest::Search { query, path } => self.ultima_search(query, path),
            AutomationRequest::TagsChanged(path, tags) => {
                self.ultima_tags_changed(&path, tags);
                Task::none()
            }
            AutomationRequest::Context(slot) => {
                let entity = self.tab_model.active();
                let active_uri = self.tab_model.data::<Tab>(entity).and_then(|tab| {
                    match &tab.location {
                        Location::Network(uri, ..) => Some(uri.clone()),
                        location => location
                            .path_opt()
                            .and_then(|p| url::Url::from_file_path(p).ok())
                            .map(|u| u.to_string()),
                    }
                });
                slot.reply(ActiveAppContext {
                    app_id: <App as cosmic::Application>::APP_ID.to_string(),
                    active_uri,
                    selection: self
                        .selected_paths(None)
                        .map(|p| p.to_string_lossy().into_owned())
                        .collect(),
                });
                Task::none()
            }
        }
    }

    /// Metadata & `xattr` Inspector, shown under upstream's preview in the right drawer.
    pub(super) fn ultima_inspector(&self, entity: Entity) -> Option<Element<'_, Message>> {
        let (item, selected) = self.ultima_target(entity)?;
        let path = item.path_opt()?.clone();
        let cosmic::cosmic_theme::Spacing {
            space_xxs,
            space_xs,
            space_s,
            space_m,
            ..
        } = theme::spacing();

        let inspected = self
            .ultima
            .inspected
            .as_ref()
            .filter(|i| i.path == path);
        let data = inspected.and_then(|i| i.data.as_ref());
        let pane = data.map(|d| &d.pane);

        // Metadata
        let hash = match inspected.map(|i| &i.hash) {
            Some(HashState::Done(hash)) => format!("blake3: {hash}"),
            Some(HashState::NotAFile) => fl!("ultima-hash-folder"),
            Some(HashState::Failed(err)) => fl!("ultima-hash-failed", error = err.clone()),
            Some(HashState::Pending) | None => fl!("ultima-hashing"),
        };
        let location = pane
            .and_then(|p| {
                p.get(XATTR_LOCATION).map(str::to_owned).or_else(|| {
                    p.geo().map(|(lat, lon)| format!("{lat:.4}, {lon:.4}"))
                })
            })
            .unwrap_or_else(|| fl!("ultima-not-indexed"));
        let season = match data.and_then(|d| d.season) {
            Some((season, SeasonSource::Stored)) => season_label(season),
            Some((season, SeasonSource::FileDate)) => {
                fl!("ultima-season-from-date", season = season_label(season))
            }
            None => fl!("ultima-not-indexed"),
        };
        let metadata = widget::settings::section()
            .title(fl!("ultima-metadata"))
            .add(
                widget::settings::item::builder(fl!("ultima-hash"))
                    .description(hash)
                    .control(widget::space::horizontal().width(Length::Shrink)),
            )
            .add(
                widget::settings::item::builder(fl!("ultima-location"))
                    .control(widget::text::body(location)),
            )
            .add(
                widget::settings::item::builder(fl!("ultima-season"))
                    .control(widget::text::body(season)),
            );

        // Tags (xattr)
        let tags = pane.map(XattrInspectorPane::tags).unwrap_or_default();
        let mut chips: Vec<Element<'_, Message>> = Vec::with_capacity(tags.len());
        for tag in tags {
            let color = self
                .ultima
                .registry
                .color_of(&tag)
                .unwrap_or("#D4A853")
                .to_string();
            let remove = Message::Ultima(UltimaMessage::RemoveTag(path.clone(), tag.clone()));
            chips.push(
                widget::tooltip(
                    widget::button::custom(
                        widget::row::with_children([
                            icon::icon(crate::ultima::dot_icon(&color)).size(12).into(),
                            widget::text::body(tag.clone()).into(),
                            icon::from_name("window-close-symbolic").size(12).icon().into(),
                        ])
                        .spacing(space_xxs)
                        .align_y(Alignment::Center),
                    )
                    .class(theme::Button::Standard)
                    .padding([space_xxs, space_xs])
                    .on_press(remove),
                    widget::text::body(fl!("ultima-remove-tag", tag = tag.clone())),
                    widget::tooltip::Position::Top,
                )
                .into(),
            );
        }
        let chips: Element<'_, Message> = if chips.is_empty() {
            widget::text::caption(fl!("ultima-no-tags")).into()
        } else {
            widget::flex_row(chips)
                .row_spacing(space_xxs)
                .column_spacing(space_xxs)
                .into()
        };
        let add_path = path.clone();
        let add_row = widget::row::with_children([
            widget::text_input(fl!("ultima-add-tag"), &self.ultima.tag_input)
                .on_input(|s| Message::Ultima(UltimaMessage::TagInput(s)))
                .on_submit(move |_| Message::Ultima(UltimaMessage::AddTag(add_path.clone())))
                .width(Length::Fill)
                .into(),
            widget::button::icon(icon::from_name("list-add-symbolic"))
                .on_press(Message::Ultima(UltimaMessage::AddTag(path.clone())))
                .into(),
        ])
        .spacing(space_xxs)
        .align_y(Alignment::Center);
        let mut tags_col = widget::column::with_capacity(3)
            .spacing(space_xs)
            .push(widget::text::heading(fl!("ultima-tags-xattr")))
            .push(chips)
            .push(add_row);
        if let Some(err) = data.and_then(|d| d.error.as_ref()) {
            tags_col = tags_col.push(widget::text::caption(fl!(
                "ultima-xattr-unsupported",
                error = err.clone()
            )));
        }

        // Summary (AI): only shows what ultima-enrichd stored; generating it is Phase 4.
        let summary = pane
            .and_then(|p| p.get(XATTR_SUMMARY))
            .map(str::to_owned)
            .unwrap_or_else(|| fl!("ultima-no-summary"));
        let summary_col = widget::column::with_capacity(2)
            .spacing(space_xs)
            .push(widget::text::heading(fl!("ultima-summary-ai")))
            .push(widget::text::body(summary));

        let mut column = widget::column::with_capacity(5)
            .spacing(space_m)
            .push(metadata)
            .push(tags_col)
            .push(summary_col);

        // Actions for a selected file: default app, Open with…, Send to Chat.
        if selected {
            let mut buttons: Vec<Element<'_, Message>> = Vec::with_capacity(3);
            if !item.metadata.is_dir() {
                let default_app = self
                    .mime_app_cache
                    .get_apps_for_mime(&item.mime, false)
                    .into_iter()
                    .find(|(app, _)| app.is_default(&item.mime))
                    .map(|(app, _)| app.name.clone());
                if let Some(app) = default_app {
                    buttons.push(
                        widget::button::suggested(fl!("ultima-open-in", app = app))
                            .on_press(Message::Ultima(UltimaMessage::OpenDefault(path.clone())))
                            .into(),
                    );
                }
                buttons.push(
                    widget::button::standard(fl!("ultima-open-with"))
                        .on_press(Message::Ultima(UltimaMessage::OpenWith(entity)))
                        .into(),
                );
            }
            buttons.push(
                widget::tooltip(
                    widget::button::standard(fl!("ultima-send-to-chat"))
                        .on_press(Message::Ultima(UltimaMessage::SendToChat(path.clone()))),
                    widget::text::body(fl!("ultima-send-to-chat-tooltip")),
                    widget::tooltip::Position::Top,
                )
                .into(),
            );
            column = column.push(
                widget::flex_row(buttons)
                    .row_spacing(space_xs)
                    .column_spacing(space_xs),
            );
        }

        Some(
            widget::container(column)
                .padding([space_s, 0, 0, 0])
                .width(Length::Fill)
                .into(),
        )
    }
}

/// Build the initial prompt sent to `org.ultima.Assistant.OpenWithPrompt`.
pub(crate) fn format_send_to_chat_prompt(
    path: &Path,
    tags: &[String],
    summary: Option<&str>,
) -> String {
    let mut prompt = format!("Help me with `{}`", path.display());
    if !tags.is_empty() {
        prompt.push_str(&format!(" (tags: {})", tags.join(", ")));
    }
    if let Some(s) = summary.map(str::trim).filter(|s| !s.is_empty()) {
        prompt.push_str(&format!(" — {s}"));
    }
    prompt
}

async fn send_prompt_to_assistant(prompt: &str) -> Result<(), String> {
    if let Ok(conn) = zbus::Connection::session().await {
        if conn
            .call_method(
                Some("org.ultima.Assistant"),
                "/org/ultima/Assistant",
                Some("org.ultima.Assistant"),
                "OpenWithPrompt",
                &(prompt,),
            )
            .await
            .is_ok()
        {
            return Ok(());
        }
    }
    std::process::Command::new("ultima-assistant")
        .arg(prompt)
        .spawn()
        .map(|_| ())
        .map_err(|err| err.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_send_to_chat_prompt_with_optional_metadata() {
        let p = Path::new("/home/alex/Downloads/chassis.fcstd");
        assert_eq!(
            format_send_to_chat_prompt(p, &[], None),
            "Help me with `/home/alex/Downloads/chassis.fcstd`"
        );
        let rich = format_send_to_chat_prompt(
            p,
            &["engineering".into(), "cad".into()],
            Some("Bracket v2"),
        );
        assert!(rich.contains("/home/alex/Downloads/chassis.fcstd"));
        assert!(rich.contains("engineering, cad"));
        assert!(rich.contains("Bracket v2"));
    }
}
