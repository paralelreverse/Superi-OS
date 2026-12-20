//! `Apps` category page in Unified Settings (W3):
//! Lists installed Flatpak & Windows (`bottle:*`) apps and exposes the full GrapheneOS-benchmark
//! permission matrix backed by `org.ultima.Secpak`, plus safe Uninstall with `"Keep app data"`.

use cosmic::app::Task;
use cosmic::iced::{Alignment, Length};
use cosmic::widget::{button, container, divider, scrollable, text, text_input, toggler, Column, Row};
use cosmic::Element;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::process::Command;

/// Wire-compatible mirror of `ultima-security-core::policy::AppRuntimeKind`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AppRuntimeKind {
    Flatpak,
    BottlesWine,
    UmuGame,
}

/// Wire-compatible mirror of `ultima-security-core::policy::StoragePreset`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum StoragePreset {
    NoFiles,
    MusicRo,
    MusicRw,
    MediaRo,
    CustomFolder(String),
    FullHome,
}

/// Wire-compatible mirror of `ultima-security-core::policy::MicCamState`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MicCamState {
    Deny,
    WhileOpen,
    FocusedOnly,
}

/// Wire-compatible mirror of `ultima-security-core::policy::AppPermissionPolicy`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppPermissionPolicy {
    pub app_id: String,
    pub runtime: AppRuntimeKind,
    pub network_enabled: bool,
    pub storage_preset: StoragePreset,
    pub persist_compat_reset: bool,
    pub mic_policy: MicCamState,
    pub camera_policy: MicCamState,
    pub background_access: bool,
    pub cgroup_scope_hint: Option<String>,
    #[serde(default)]
    pub usb_devices_enabled: bool,
    #[serde(default)]
    pub network_never: bool,
    #[serde(default)]
    pub prefer_wayland_driver: bool,
    #[serde(default)]
    pub display_name: Option<String>,
    #[serde(default)]
    pub bottle_name: Option<String>,
    #[serde(default)]
    pub executable: Option<String>,
}

impl AppPermissionPolicy {
    pub fn default_for_id(app_id: &str) -> Self {
        let runtime = if app_id.starts_with("bottle:") {
            AppRuntimeKind::BottlesWine
        } else if app_id.starts_with("umu:") {
            AppRuntimeKind::UmuGame
        } else {
            AppRuntimeKind::Flatpak
        };
        let storage_preset = if runtime == AppRuntimeKind::UmuGame {
            StoragePreset::CustomFolder("~/Games".into())
        } else {
            StoragePreset::NoFiles
        };
        Self {
            app_id: app_id.to_string(),
            runtime,
            network_enabled: runtime != AppRuntimeKind::BottlesWine,
            storage_preset,
            persist_compat_reset: false,
            mic_policy: MicCamState::FocusedOnly,
            camera_policy: MicCamState::Deny,
            background_access: false,
            cgroup_scope_hint: None,
            usb_devices_enabled: false,
            network_never: false,
            prefer_wayland_driver: runtime == AppRuntimeKind::BottlesWine,
            display_name: None,
            bottle_name: None,
            executable: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppListEntry {
    pub app_id: String,
    pub display_name: String,
    pub runtime: AppRuntimeKind,
    pub is_system: bool,
}

#[zbus::proxy(
    interface = "org.ultima.Secpak",
    default_service = "org.ultima.Secpak",
    default_path = "/org/ultima/Secpak"
)]
trait Secpak {
    fn list_policies(&self) -> zbus::Result<String>;
    fn apply_policy_json(&self, metadata_ini: &str, policy_json: &str) -> zbus::Result<bool>;
    fn uninstall(&self, app_id: &str, keep_data: bool) -> zbus::Result<String>;
}

#[derive(Debug, Clone)]
pub enum AppsMessage {
    Loaded {
        apps: Vec<AppListEntry>,
        policies: BTreeMap<String, AppPermissionPolicy>,
    },
    Refresh,
    SelectApp(String),
    ToggleNetwork(bool),
    ToggleNetworkNever(bool),
    SetStoragePreset(StoragePreset),
    CustomFolderChanged(String),
    ApplyCustomFolder,
    TogglePersistCompat(bool),
    SetMicPolicy(MicCamState),
    SetCameraPolicy(MicCamState),
    ToggleUsb(bool),
    ToggleBackgroundAccess(bool),
    RequestUninstall,
    CancelUninstall,
    ToggleKeepData(bool),
    ConfirmUninstall,
    ActionResult(String),
    UninstallDone { ok: bool, message: String },
}

pub struct AppsPageState {
    pub apps: Vec<AppListEntry>,
    pub policies: BTreeMap<String, AppPermissionPolicy>,
    pub selected_app_id: Option<String>,
    pub custom_folder_input: String,
    pub keep_data_on_uninstall: bool,
    pub confirm_uninstall_open: bool,
    pub status: String,
}

impl Default for AppsPageState {
    fn default() -> Self {
        Self {
            apps: Vec::new(),
            policies: BTreeMap::new(),
            selected_app_id: None,
            custom_folder_input: String::new(),
            keep_data_on_uninstall: true,
            confirm_uninstall_open: false,
            status: String::new(),
        }
    }
}

/// True for system RPM / immutable OS apps whose Uninstall button must be hidden.
pub fn is_system_app_id(app_id: &str) -> bool {
    !(app_id.starts_with("bottle:") || app_id.starts_with("umu:") || app_id.contains('.'))
}

/// Parse `flatpak list --app --columns=application,name` tab-separated lines.
pub fn parse_flatpak_list_output(output: &str) -> Vec<AppListEntry> {
    output
        .lines()
        .filter_map(|line| {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                return None;
            }
            let (id, name) = trimmed
                .split_once('\t')
                .unwrap_or((trimmed, trimmed));
            let id = id.trim();
            if id.is_empty() {
                return None;
            }
            Some(AppListEntry {
                app_id: id.to_string(),
                display_name: name.trim().to_string(),
                runtime: AppRuntimeKind::Flatpak,
                is_system: false,
            })
        })
        .collect()
}

fn scan_winapp_desktop_entries() -> Vec<AppListEntry> {
    let mut found = Vec::new();
    let xdg_data = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| {
            PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| "/tmp".into()))
                .join(".local/share")
        });
    let apps_dir = xdg_data.join("applications");
    let Ok(entries) = fs::read_dir(apps_dir) else {
        return found;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(fname) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if !fname.starts_with("ultima-winapp-") || !fname.ends_with(".desktop") {
            continue;
        }
        let Ok(raw) = fs::read_to_string(&path) else {
            continue;
        };
        let mut name = None;
        let mut app_id = None;
        for line in raw.lines() {
            if let Some(v) = line.strip_prefix("Name=") {
                if name.is_none() {
                    name = Some(v.trim().to_string());
                }
            } else if let Some(v) = line.strip_prefix("X-Ultima-AppId=") {
                app_id = Some(v.trim().to_string());
            }
        }
        if let Some(id) = app_id {
            found.push(AppListEntry {
                display_name: name.unwrap_or_else(|| id.clone()),
                runtime: if id.starts_with("umu:") {
                    AppRuntimeKind::UmuGame
                } else {
                    AppRuntimeKind::BottlesWine
                },
                app_id: id,
                is_system: false,
            });
        }
    }
    found
}

fn merge_discovered_apps(
    flatpaks: Vec<AppListEntry>,
    winapps: Vec<AppListEntry>,
    policies: &BTreeMap<String, AppPermissionPolicy>,
) -> Vec<AppListEntry> {
    let mut map: BTreeMap<String, AppListEntry> = BTreeMap::new();
    for a in flatpaks.into_iter().chain(winapps) {
        map.insert(a.app_id.clone(), a);
    }
    for (id, pol) in policies {
        map.entry(id.clone()).or_insert_with(|| AppListEntry {
            app_id: id.clone(),
            display_name: pol
                .display_name
                .clone()
                .unwrap_or_else(|| id.clone()),
            runtime: pol.runtime,
            is_system: is_system_app_id(id),
        });
    }
    let mut list: Vec<AppListEntry> = map.into_values().collect();
    list.sort_by(|a, b| a.display_name.to_lowercase().cmp(&b.display_name.to_lowercase()));
    list
}

fn load_policies_from_disk() -> BTreeMap<String, AppPermissionPolicy> {
    let xdg_data = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| {
            PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| "/tmp".into()))
                .join(".local/share")
        });
    let path = xdg_data.join("ultima/security/policies.json");
    fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

pub fn load_apps_task() -> Task<super::Message> {
    Task::perform(
        async move {
            let mut policies: BTreeMap<String, AppPermissionPolicy> = BTreeMap::new();
            if let Ok(conn) = zbus::Connection::session().await {
                if let Ok(proxy) = SecpakProxy::new(&conn).await {
                    if let Ok(json) = proxy.list_policies().await {
                        if let Ok(vec) = serde_json::from_str::<Vec<AppPermissionPolicy>>(&json) {
                            for p in vec {
                                policies.insert(p.app_id.clone(), p);
                            }
                        }
                    }
                }
            }
            if policies.is_empty() {
                policies = load_policies_from_disk();
            }

            let flatpaks = Command::new("flatpak")
                .args(["list", "--app", "--columns=application,name"])
                .output()
                .ok()
                .filter(|o| o.status.success())
                .map(|o| parse_flatpak_list_output(&String::from_utf8_lossy(&o.stdout)))
                .unwrap_or_default();

            let winapps = scan_winapp_desktop_entries();
            let apps = merge_discovered_apps(flatpaks, winapps, &policies);
            (apps, policies)
        },
        |(apps, policies)| cosmic::Action::App(super::Message::Apps(AppsMessage::Loaded { apps, policies })),
    )
}

fn push_policy_task(pol: AppPermissionPolicy) -> Task<super::Message> {
    Task::perform(
        async move {
            let json = match serde_json::to_string(&pol) {
                Ok(j) => j,
                Err(e) => return format!("Failed to encode policy: {e}"),
            };
            let Ok(conn) = zbus::Connection::session().await else {
                return "Session D-Bus unavailable".into();
            };
            let Ok(proxy) = SecpakProxy::new(&conn).await else {
                return "org.ultima.Secpak is offline".into();
            };
            match proxy.apply_policy_json("", &json).await {
                Ok(true) => format!("Saved policy for {}", pol.app_id),
                Ok(false) => format!("Secpak rejected policy for {}", pol.app_id),
                Err(e) => format!("Secpak error: {e}"),
            }
        },
        |msg| cosmic::Action::App(super::Message::Apps(AppsMessage::ActionResult(msg))),
    )
}

fn uninstall_task(app_id: String, keep_data: bool) -> Task<super::Message> {
    Task::perform(
        async move {
            let Ok(conn) = zbus::Connection::session().await else {
                return (false, "Session D-Bus unavailable".into());
            };
            let Ok(proxy) = SecpakProxy::new(&conn).await else {
                return (false, "org.ultima.Secpak is offline".into());
            };
            match proxy.uninstall(&app_id, keep_data).await {
                Ok(json) => {
                    if let Ok(val) = serde_json::from_str::<serde_json::Value>(&json) {
                        let ok = val.get("ok").and_then(|v| v.as_bool()).unwrap_or(false);
                        let msg = val
                            .get("message")
                            .and_then(|v| v.as_str())
                            .unwrap_or("Uninstall finished.")
                            .to_string();
                        (ok, msg)
                    } else {
                        (false, json)
                    }
                }
                Err(e) => (false, format!("Uninstall failed: {e}")),
            }
        },
        |(ok, message)| {
            cosmic::Action::App(super::Message::Apps(AppsMessage::UninstallDone { ok, message }))
        },
    )
}

impl AppsPageState {
    pub fn current_policy(&self) -> Option<AppPermissionPolicy> {
        let id = self.selected_app_id.as_deref()?;
        Some(
            self.policies
                .get(id)
                .cloned()
                .unwrap_or_else(|| AppPermissionPolicy::default_for_id(id)),
        )
    }

    pub fn update(&mut self, msg: AppsMessage) -> Task<super::Message> {
        match msg {
            AppsMessage::Loaded { apps, policies } => {
                self.apps = apps;
                self.policies = policies;
                if let Some(ref sel) = self.selected_app_id {
                    if let Some(pol) = self.policies.get(sel) {
                        if let StoragePreset::CustomFolder(ref dir) = pol.storage_preset {
                            self.custom_folder_input = dir.clone();
                        }
                    }
                } else if let Some(first) = self.apps.first() {
                    self.selected_app_id = Some(first.app_id.clone());
                }
                Task::none()
            }
            AppsMessage::Refresh => load_apps_task(),
            AppsMessage::SelectApp(id) => {
                self.confirm_uninstall_open = false;
                self.custom_folder_input = self
                    .policies
                    .get(&id)
                    .and_then(|p| match &p.storage_preset {
                        StoragePreset::CustomFolder(dir) => Some(dir.clone()),
                        _ => None,
                    })
                    .unwrap_or_default();
                self.selected_app_id = Some(id);
                self.status.clear();
                Task::none()
            }
            AppsMessage::ToggleNetwork(v) => self.mutate_selected(|p| p.network_enabled = v),
            AppsMessage::ToggleNetworkNever(v) => self.mutate_selected(|p| {
                p.network_never = v;
                if v {
                    p.network_enabled = false;
                }
            }),
            AppsMessage::SetStoragePreset(preset) => {
                self.mutate_selected(|p| p.storage_preset = preset)
            }
            AppsMessage::CustomFolderChanged(s) => {
                self.custom_folder_input = s;
                Task::none()
            }
            AppsMessage::ApplyCustomFolder => {
                let folder = self.custom_folder_input.trim().to_string();
                if folder.is_empty() {
                    self.status = "Enter a path like ~/Games or ~/Projects:ro".into();
                    return Task::none();
                }
                self.mutate_selected(|p| p.storage_preset = StoragePreset::CustomFolder(folder))
            }
            AppsMessage::TogglePersistCompat(v) => {
                self.mutate_selected(|p| p.persist_compat_reset = v)
            }
            AppsMessage::SetMicPolicy(m) => self.mutate_selected(|p| p.mic_policy = m),
            AppsMessage::SetCameraPolicy(m) => self.mutate_selected(|p| p.camera_policy = m),
            AppsMessage::ToggleUsb(v) => self.mutate_selected(|p| p.usb_devices_enabled = v),
            AppsMessage::ToggleBackgroundAccess(v) => {
                self.mutate_selected(|p| p.background_access = v)
            }
            AppsMessage::RequestUninstall => {
                self.confirm_uninstall_open = true;
                Task::none()
            }
            AppsMessage::CancelUninstall => {
                self.confirm_uninstall_open = false;
                Task::none()
            }
            AppsMessage::ToggleKeepData(v) => {
                self.keep_data_on_uninstall = v;
                Task::none()
            }
            AppsMessage::ConfirmUninstall => {
                let Some(id) = self.selected_app_id.clone() else {
                    return Task::none();
                };
                self.confirm_uninstall_open = false;
                self.status = format!("Uninstalling {id}...");
                uninstall_task(id, self.keep_data_on_uninstall)
            }
            AppsMessage::ActionResult(msg) => {
                self.status = msg;
                Task::none()
            }
            AppsMessage::UninstallDone { ok, message } => {
                self.status = message;
                if ok {
                    self.selected_app_id = None;
                    return load_apps_task();
                }
                Task::none()
            }
        }
    }

    fn mutate_selected<F: FnOnce(&mut AppPermissionPolicy)>(&mut self, f: F) -> Task<super::Message> {
        let Some(id) = self.selected_app_id.clone() else {
            return Task::none();
        };
        let mut pol = self
            .policies
            .get(&id)
            .cloned()
            .unwrap_or_else(|| AppPermissionPolicy::default_for_id(&id));
        f(&mut pol);
        self.policies.insert(id, pol.clone());
        push_policy_task(pol)
    }

    pub fn view(&self) -> Element<'_, AppsMessage> {
        let mut list_col = Column::new().spacing(4).width(Length::Fixed(220.0));
        list_col = list_col.push(
            Row::new()
                .spacing(6)
                .align_y(Alignment::Center)
                .push(text("INSTALLED APPS").size(11).width(Length::Fill))
                .push(button::standard("Refresh").on_press(AppsMessage::Refresh)),
        );

        if self.apps.is_empty() {
            list_col = list_col.push(text("No Flatpak or Windows apps found.").size(12));
        } else {
            for entry in &self.apps {
                let badge = match entry.runtime {
                    AppRuntimeKind::BottlesWine => " [Win]",
                    AppRuntimeKind::UmuGame => " [Game]",
                    AppRuntimeKind::Flatpak => "",
                };
                let label = format!("{}{badge}", entry.display_name);
                let selected = self.selected_app_id.as_deref() == Some(entry.app_id.as_str());
                let btn = if selected {
                    button::suggested(label)
                        .width(Length::Fill)
                        .on_press(AppsMessage::SelectApp(entry.app_id.clone()))
                } else {
                    button::text(label)
                        .width(Length::Fill)
                        .on_press(AppsMessage::SelectApp(entry.app_id.clone()))
                };
                list_col = list_col.push(btn);
            }
        }

        let detail = self.view_detail();

        Row::new()
            .spacing(14)
            .width(Length::Fill)
            .push(scrollable(list_col).height(Length::Fill))
            .push(divider::vertical::default())
            .push(scrollable(detail).height(Length::Fill))
            .into()
    }

    fn view_detail(&self) -> Element<'_, AppsMessage> {
        let Some(ref app_id) = self.selected_app_id else {
            return container(text("Select an app to configure permissions.").size(13))
                .padding(12)
                .into();
        };
        let pol = self
            .policies
            .get(app_id)
            .cloned()
            .unwrap_or_else(|| AppPermissionPolicy::default_for_id(app_id));
        let entry = self.apps.iter().find(|a| a.app_id == *app_id);
        let title = entry
            .map(|e| e.display_name.clone())
            .or_else(|| pol.display_name.clone())
            .unwrap_or_else(|| app_id.clone());
        let is_system = entry
            .map(|e| e.is_system)
            .unwrap_or_else(|| is_system_app_id(app_id));

        let runtime_label = match pol.runtime {
            AppRuntimeKind::Flatpak => "Flatpak Sandbox",
            AppRuntimeKind::BottlesWine => "Windows (ultima-winbox)",
            AppRuntimeKind::UmuGame => "Windows Game (Proton / UMU)",
        };

        let mut col = Column::new()
            .spacing(10)
            .padding(8)
            .width(Length::Fill)
            .push(text(title).size(17))
            .push(text(format!("{app_id} · {runtime_label}")).size(11))
            .push(divider::horizontal::default());

        // Network
        col = col.push(
            Row::new()
                .spacing(10)
                .align_y(Alignment::Center)
                .push(text("Network Access").width(Length::Fill))
                .push(toggler(pol.network_enabled).on_toggle(AppsMessage::ToggleNetwork)),
        );
        if pol.runtime == AppRuntimeKind::BottlesWine {
            col = col.push(
                Row::new()
                    .spacing(10)
                    .align_y(Alignment::Center)
                    .push(text("Hard Offline Lock (--unshare-net)").width(Length::Fill))
                    .push(toggler(pol.network_never).on_toggle(AppsMessage::ToggleNetworkNever)),
            );
        }

        // Storage Scopes
        col = col
            .push(divider::horizontal::default())
            .push(text("Storage Scope").size(13));
        let presets = [
            ("No Files", StoragePreset::NoFiles),
            ("Music RO", StoragePreset::MusicRo),
            ("Music RW", StoragePreset::MusicRw),
            ("Media RO", StoragePreset::MediaRo),
            ("Full Home", StoragePreset::FullHome),
        ];
        let mut preset_row = Row::new().spacing(6).align_y(Alignment::Center);
        for (lbl, preset) in presets {
            let active = pol.storage_preset == preset;
            let btn = if active {
                button::suggested(lbl).on_press(AppsMessage::SetStoragePreset(preset))
            } else {
                button::standard(lbl).on_press(AppsMessage::SetStoragePreset(preset))
            };
            preset_row = preset_row.push(btn);
        }
        col = col.push(preset_row);
        if pol.storage_preset == StoragePreset::FullHome {
            col = col.push(
                text("Warning: Full Home grants read/write access to your entire home folder.")
                    .size(11),
            );
        }
        col = col.push(
            Row::new()
                .spacing(6)
                .align_y(Alignment::Center)
                .push(
                    text_input("Custom folder (e.g. ~/Projects:ro)", &self.custom_folder_input)
                        .on_input(AppsMessage::CustomFolderChanged)
                        .width(Length::Fill),
                )
                .push(button::standard("Apply").on_press(AppsMessage::ApplyCustomFolder)),
        );

        // Compatibility Reset (--persist=.)
        col = col.push(
            Row::new()
                .spacing(10)
                .align_y(Alignment::Center)
                .push(text("Compatibility Reset (--persist=.)").width(Length::Fill))
                .push(toggler(pol.persist_compat_reset).on_toggle(AppsMessage::TogglePersistCompat)),
        );

        // Mic & Camera 3-state selectors
        col = col
            .push(divider::horizontal::default())
            .push(text("Microphone").size(13))
            .push(state_picker(pol.mic_policy, AppsMessage::SetMicPolicy))
            .push(text("Camera").size(13))
            .push(state_picker(pol.camera_policy, AppsMessage::SetCameraPolicy));

        // USB & Background Access
        col = col
            .push(divider::horizontal::default())
            .push(
                Row::new()
                    .spacing(10)
                    .align_y(Alignment::Center)
                    .push(text("USB & Controllers").width(Length::Fill))
                    .push(toggler(pol.usb_devices_enabled).on_toggle(AppsMessage::ToggleUsb)),
            )
            .push(
                Row::new()
                    .spacing(10)
                    .align_y(Alignment::Center)
                    .push(text("Allow Background Execution (exempt from Freezer)").width(Length::Fill))
                    .push(toggler(pol.background_access).on_toggle(AppsMessage::ToggleBackgroundAccess)),
            );

        // Uninstall (hidden for system RPM apps)
        if !is_system {
            col = col.push(divider::horizontal::default());
            if self.confirm_uninstall_open {
                col = col.push(
                    container(
                        Column::new()
                            .spacing(8)
                            .push(text(format!("Uninstall {app_id}?")).size(13))
                            .push(
                                Row::new()
                                    .spacing(10)
                                    .align_y(Alignment::Center)
                                    .push(text("Keep app data").width(Length::Fill))
                                    .push(
                                        toggler(self.keep_data_on_uninstall)
                                            .on_toggle(AppsMessage::ToggleKeepData),
                                    ),
                            )
                            .push(
                                Row::new()
                                    .spacing(8)
                                    .push(
                                        button::destructive("Confirm Uninstall")
                                            .on_press(AppsMessage::ConfirmUninstall),
                                    )
                                    .push(
                                        button::standard("Cancel")
                                            .on_press(AppsMessage::CancelUninstall),
                                    ),
                            ),
                    )
                    .padding(10)
                    .class(cosmic::theme::Container::Card),
                );
            } else {
                col = col.push(
                    button::destructive("Uninstall App").on_press(AppsMessage::RequestUninstall),
                );
            }
        }

        if !self.status.is_empty() {
            col = col.push(text(self.status.clone()).size(12));
        }

        col.into()
    }
}

fn state_picker(
    active: MicCamState,
    make_msg: fn(MicCamState) -> AppsMessage,
) -> Element<'static, AppsMessage> {
    let options = [
        ("Deny", MicCamState::Deny),
        ("While Open", MicCamState::WhileOpen),
        ("Focused Only", MicCamState::FocusedOnly),
    ];
    let mut row = Row::new().spacing(6).align_y(Alignment::Center);
    for (lbl, st) in options {
        let btn = if active == st {
            button::suggested(lbl).on_press(make_msg(st))
        } else {
            button::standard(lbl).on_press(make_msg(st))
        };
        row = row.push(btn);
    }
    row.into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_flatpak_list_and_distinguishes_system_ids() {
        let raw = "org.mozilla.firefox\tFirefox\ncom.valvesoftware.Steam\tSteam\n";
        let apps = parse_flatpak_list_output(raw);
        assert_eq!(apps.len(), 2);
        assert_eq!(apps[0].app_id, "org.mozilla.firefox");
        assert_eq!(apps[0].display_name, "Firefox");
        assert!(!is_system_app_id("org.mozilla.firefox"));
        assert!(!is_system_app_id("bottle:cad-tool"));
        assert!(is_system_app_id("cosmic-files"));
    }

    #[test]
    fn policy_mirror_matches_secpak_json_wire_format() {
        let pol = AppPermissionPolicy::default_for_id("bottle:cad-tool");
        let json = serde_json::to_string(&pol).unwrap();
        let decoded: AppPermissionPolicy = serde_json::from_str(&json).unwrap();
        assert_eq!(decoded.runtime, AppRuntimeKind::BottlesWine);
        assert_eq!(decoded.storage_preset, StoragePreset::NoFiles);
        assert!(decoded.prefer_wayland_driver);
    }
}
