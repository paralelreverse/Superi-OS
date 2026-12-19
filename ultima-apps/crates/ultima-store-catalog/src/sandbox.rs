//! "Secpak Sandboxed" / "Scoped" permission pills.
//!
//! The pills describe what an app can get on Ultima, not what its Flatpak manifest asks for.
//! `ultima-secpakd` installs every new app with no access to `~/` (see
//! `ultima_security_core::policy::AppPermissionPolicy::default_hardened`) and strips `home`,
//! `host` and dotfile grants. The user can then allow one storage scope preset. So:
//!
//! - an app that asks for no user folders is "Secpak Sandboxed";
//! - an app that asks for specific folders is "Scoped" to them: the most it can ever be given;
//! - an app that asks for the whole home folder or host is still "Secpak Sandboxed", with a
//!   "Home folder blocked" note, because secpakd removes that grant;
//! - development tools that ask for the host get "Developer Sandbox";
//! - games are scoped to `~/Games` only, like Proton / umu games.

use serde::{Deserialize, Serialize};
use ultima_security_core::policy::{AppPermissionPolicy, AppRuntimeKind, StoragePreset};

/// The parts of a Flatpak's `metadata` file (`flatpak info --show-metadata`, or the
/// `xa.metadata` of a remote ref) that the pills are derived from.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FlatpakPermissions {
    pub filesystems: Vec<String>,
    pub sockets: Vec<String>,
    pub devices: Vec<String>,
    pub shared: Vec<String>,
    pub features: Vec<String>,
    /// Session bus names the app may talk to.
    pub session_talk: Vec<String>,
}

impl FlatpakPermissions {
    /// Parse Flatpak metadata INI text. Unknown groups and keys are ignored.
    pub fn parse_metadata(metadata_ini: &str) -> Self {
        let mut perms = Self::default();
        let mut group = "";
        for raw in metadata_ini.lines() {
            let line = raw.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if line.starts_with('[') && line.ends_with(']') {
                group = &line[1..line.len() - 1];
                continue;
            }
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let (key, value) = (key.trim(), value.trim());
            match group {
                "Context" => {
                    let list = match key {
                        "filesystems" => &mut perms.filesystems,
                        "sockets" => &mut perms.sockets,
                        "devices" => &mut perms.devices,
                        "shared" => &mut perms.shared,
                        "features" => &mut perms.features,
                        _ => continue,
                    };
                    list.extend(
                        value
                            .split(';')
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(str::to_string),
                    );
                }
                "Session Bus Policy" if value == "talk" || value == "own" => {
                    perms.session_talk.push(key.to_string());
                }
                _ => {}
            }
        }
        perms
    }

    fn has(list: &[String], item: &str) -> bool {
        list.iter().any(|x| x == item)
    }
}

/// A user folder an app asks for.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum FolderScope {
    Documents,
    Downloads,
    Music,
    Pictures,
    Videos,
    Desktop,
    Games,
    /// USB drives and other external disks (`/media`, `/run/media`, `/mnt`).
    ExternalDrives,
    /// Another folder in `~/`, as `~/Name`.
    Other(String),
}

impl FolderScope {
    pub fn label(&self) -> String {
        match self {
            Self::Documents => "~/Documents".into(),
            Self::Downloads => "~/Downloads".into(),
            Self::Music => "~/Music".into(),
            Self::Pictures => "~/Pictures".into(),
            Self::Videos => "~/Videos".into(),
            Self::Desktop => "~/Desktop".into(),
            Self::Games => "~/Games".into(),
            Self::ExternalDrives => "External drives".into(),
            Self::Other(path) => path.clone(),
        }
    }

    /// Path for a `StoragePreset::CustomFolder`, when the scope is one folder in `~/`.
    fn custom_folder(&self) -> Option<String> {
        match self {
            Self::ExternalDrives => None,
            other => Some(other.label()),
        }
    }
}

/// What one `filesystems=` entry gives access to.
#[derive(Debug, Clone, PartialEq, Eq)]
enum FsGrant {
    /// `home`, `host`, `host-os`, `host-etc`, `~`: secpakd removes these.
    Broad,
    /// Dotfiles and other apps' config/data (`~/.ssh`, `xdg-config/foo`): secpakd removes these.
    Dotfiles,
    Folder(FolderScope, bool),
    /// Runtime sockets, theme config, system paths: not user files.
    NotUserFiles,
}

fn classify_fs_entry(entry: &str) -> FsGrant {
    let (path, mode) = match entry.rsplit_once(':') {
        Some((path, mode @ ("ro" | "rw" | "create"))) => (path, mode),
        _ => (entry, "rw"),
    };
    let writable = mode != "ro";
    let path = path.trim_end_matches('/');

    match path {
        "home" | "host" | "host-os" | "host-etc" | "~" => return FsGrant::Broad,
        _ => {}
    }

    let folder = |scope| FsGrant::Folder(scope, writable);
    let xdg = |name: &str| match name {
        "xdg-documents" => Some(FolderScope::Documents),
        "xdg-download" => Some(FolderScope::Downloads),
        "xdg-music" => Some(FolderScope::Music),
        "xdg-pictures" => Some(FolderScope::Pictures),
        "xdg-videos" => Some(FolderScope::Videos),
        "xdg-desktop" => Some(FolderScope::Desktop),
        "xdg-public-share" => Some(FolderScope::Other("~/Public".into())),
        "xdg-templates" => Some(FolderScope::Other("~/Templates".into())),
        _ => None,
    };

    let first = path.split('/').next().unwrap_or(path);
    if let Some(scope) = xdg(first) {
        return folder(scope);
    }
    if first == "xdg-config" {
        let rest = path.strip_prefix("xdg-config").unwrap_or("").trim_start_matches('/');
        // secpakd keeps GTK theme config read-only for every app.
        if rest.starts_with("gtk-3.0") || rest.starts_with("gtk-4.0") {
            return FsGrant::NotUserFiles;
        }
        return FsGrant::Dotfiles;
    }
    if matches!(first, "xdg-data" | "xdg-cache" | "xdg-state") {
        return FsGrant::Dotfiles;
    }
    if first == "xdg-run" {
        return FsGrant::NotUserFiles;
    }

    if let Some(rest) = path.strip_prefix("~/") {
        let top = rest.split('/').next().unwrap_or(rest);
        if top.starts_with('.') {
            return FsGrant::Dotfiles;
        }
        return folder(match top {
            "Documents" => FolderScope::Documents,
            "Downloads" => FolderScope::Downloads,
            "Music" => FolderScope::Music,
            "Pictures" => FolderScope::Pictures,
            "Videos" => FolderScope::Videos,
            "Desktop" => FolderScope::Desktop,
            "Games" => FolderScope::Games,
            other => FolderScope::Other(format!("~/{other}")),
        });
    }

    if ["/media", "/run/media", "/mnt"]
        .iter()
        .any(|p| path == *p || path.starts_with(&format!("{p}/")))
    {
        return folder(FolderScope::ExternalDrives);
    }

    FsGrant::NotUserFiles
}

/// One permission pill.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum SandboxPill {
    /// No access to your files.
    SecpakSandboxed,
    /// At most these folders.
    Scoped(Vec<FolderScope>),
    /// A development tool, still sandboxed: secpakd removes its host access.
    DeveloperSandbox,
    /// The app asks for your whole home folder or the host, and secpakd removes that.
    HomeFolderBlocked,
}

impl SandboxPill {
    pub fn label(&self) -> String {
        match self {
            Self::SecpakSandboxed => "Secpak Sandboxed".into(),
            Self::DeveloperSandbox => "Developer Sandbox".into(),
            Self::HomeFolderBlocked => "Home folder blocked".into(),
            Self::Scoped(folders) => match folders.as_slice() {
                [] => "Secpak Sandboxed".into(),
                [one] => format!("Scoped: {} only", one.label()),
                [a, b] => format!("Scoped: {}, {}", a.label(), b.label()),
                [a, rest @ ..] => format!("Scoped: {} +{}", a.label(), rest.len()),
            },
        }
    }

    /// One plain-language sentence for the app page.
    pub fn explanation(&self) -> String {
        match self {
            Self::SecpakSandboxed => {
                "Runs with no access to your files. You pick files to open with the file chooser.".into()
            }
            Self::DeveloperSandbox => "A development tool. It runs in a sandbox without access to \
                the rest of the system; Ultima removes its host access."
                .into(),
            Self::HomeFolderBlocked => "It asks for your whole home folder. Ultima blocks that; \
                you can allow single folders in Settings › Apps & Permissions."
                .into(),
            Self::Scoped(folders) => {
                let list = folders.iter().map(FolderScope::label).collect::<Vec<_>>().join(", ");
                format!(
                    "Starts with no access to your files. It can be given access to {list} \
                     only, in Settings › Apps & Permissions."
                )
            }
        }
    }
}

/// What Ultima will let an app reach, derived from its Flatpak permissions (or, for apps that
/// are not Flatpaks, from its Ultima permission policy).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SandboxProfile {
    pub runtime: AppRuntimeKind,
    /// User folders the app asks for, sorted, without duplicates.
    pub folders: Vec<FolderScope>,
    /// Asks for write access to at least one of `folders`.
    pub writes_folders: bool,
    pub asks_home_or_host: bool,
    pub asks_dotfiles: bool,
    pub developer_tool: bool,
    pub network: bool,
    pub all_devices: bool,
}

impl SandboxProfile {
    /// `is_game`: the app is in the AppStream `Game` category. Games are held to `~/Games`.
    pub fn from_flatpak(perms: &FlatpakPermissions, is_game: bool) -> Self {
        let mut folders = Vec::new();
        let mut writes_folders = false;
        let mut asks_home_or_host = false;
        let mut asks_dotfiles = false;
        for entry in &perms.filesystems {
            // Negations (`!home`) only take access away.
            if entry.starts_with('!') {
                continue;
            }
            match classify_fs_entry(entry) {
                FsGrant::Broad => asks_home_or_host = true,
                FsGrant::Dotfiles => asks_dotfiles = true,
                FsGrant::Folder(scope, writable) => {
                    writes_folders |= writable;
                    folders.push(scope);
                }
                FsGrant::NotUserFiles => {}
            }
        }

        let host_fs = perms
            .filesystems
            .iter()
            .any(|f| matches!(f.split(':').next(), Some("host" | "host-os")));
        let developer_tool = FlatpakPermissions::has(&perms.features, "devel")
            || perms.session_talk.iter().any(|n| n == "org.freedesktop.Flatpak")
            || (host_fs && !is_game);

        if is_game && (asks_home_or_host || !folders.is_empty()) {
            // Games are scoped to ~/Games only, whatever else they ask for.
            folders = vec![FolderScope::Games];
            writes_folders = true;
        }
        folders.sort();
        folders.dedup();

        Self {
            runtime: AppRuntimeKind::Flatpak,
            folders,
            writes_folders,
            asks_home_or_host,
            asks_dotfiles,
            developer_tool,
            network: FlatpakPermissions::has(&perms.shared, "network"),
            all_devices: FlatpakPermissions::has(&perms.devices, "all"),
        }
    }

    pub fn from_flatpak_metadata(metadata_ini: &str, is_game: bool) -> Self {
        Self::from_flatpak(&FlatpakPermissions::parse_metadata(metadata_ini), is_game)
    }

    /// For apps Ultima sandboxes from a policy instead of a Flatpak manifest (Bottles and umu
    /// apps, Phase 3).
    pub fn from_policy(policy: &AppPermissionPolicy) -> Self {
        let (folders, writes_folders, asks_home_or_host) = match &policy.storage_preset {
            StoragePreset::NoFiles => (vec![], false, false),
            StoragePreset::MusicRo => (vec![FolderScope::Music], false, false),
            StoragePreset::MusicRw => (vec![FolderScope::Music], true, false),
            StoragePreset::MediaRo => (vec![FolderScope::Pictures, FolderScope::Videos], false, false),
            StoragePreset::CustomFolder(path) => {
                let scope = match classify_fs_entry(path) {
                    FsGrant::Folder(scope, _) => scope,
                    _ => FolderScope::Other(path.clone()),
                };
                (vec![scope], true, false)
            }
            StoragePreset::FullHome => (vec![], true, true),
        };
        Self {
            runtime: policy.runtime,
            folders,
            writes_folders,
            asks_home_or_host,
            asks_dotfiles: false,
            developer_tool: false,
            network: policy.network_enabled,
            all_devices: false,
        }
    }

    /// The main pill, shown on app cards.
    pub fn primary_pill(&self) -> SandboxPill {
        if self.developer_tool {
            SandboxPill::DeveloperSandbox
        } else if self.folders.is_empty() {
            SandboxPill::SecpakSandboxed
        } else {
            SandboxPill::Scoped(self.folders.clone())
        }
    }

    /// All pills, for the app page.
    pub fn pills(&self) -> Vec<SandboxPill> {
        let mut pills = vec![self.primary_pill()];
        if self.asks_home_or_host && !self.developer_tool {
            pills.push(SandboxPill::HomeFolderBlocked);
        }
        pills
    }

    /// The storage scope preset that matches what the app asks for, i.e. the most the user
    /// can allow. secpakd still installs the app with `NoFiles`.
    pub fn suggested_preset(&self) -> StoragePreset {
        let has = |s: &FolderScope| self.folders.contains(s);
        match self.folders.as_slice() {
            [] => StoragePreset::NoFiles,
            [FolderScope::Music] if self.writes_folders => StoragePreset::MusicRw,
            [FolderScope::Music] => StoragePreset::MusicRo,
            _ if !self.writes_folders
                && self
                    .folders
                    .iter()
                    .all(|s| matches!(s, FolderScope::Pictures | FolderScope::Videos))
                && (has(&FolderScope::Pictures) || has(&FolderScope::Videos)) =>
            {
                StoragePreset::MediaRo
            }
            [first, ..] => match first.custom_folder() {
                Some(path) => StoragePreset::CustomFolder(path),
                None => StoragePreset::NoFiles,
            },
        }
    }

    /// The policy secpakd applies on install: always the hardened default.
    pub fn install_policy(&self, app_id: &str) -> AppPermissionPolicy {
        AppPermissionPolicy::default_hardened(app_id, self.runtime)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIREFOX: &str = "[Application]\nname=org.mozilla.firefox\n\n[Context]\n\
        shared=network;ipc;\nsockets=x11;wayland;pulseaudio;fallback-x11;pcsc;cups;\n\
        devices=all;\nfilesystems=xdg-config/gtk-3.0:ro;xdg-download;/run/.heim_org.h5l.kcm-socket;\
        /run/udev:ro;xdg-run/speech-dispatcher:ro;\n\n[Session Bus Policy]\norg.a11y.Bus=talk\n";

    #[test]
    fn parses_flatpak_metadata() {
        let perms = FlatpakPermissions::parse_metadata(FIREFOX);
        assert_eq!(perms.shared, vec!["network", "ipc"]);
        assert_eq!(perms.devices, vec!["all"]);
        assert_eq!(perms.filesystems.len(), 5);
        assert_eq!(perms.session_talk, vec!["org.a11y.Bus"]);
    }

    #[test]
    fn firefox_is_scoped_to_downloads() {
        let profile = SandboxProfile::from_flatpak_metadata(FIREFOX, false);
        assert_eq!(profile.folders, vec![FolderScope::Downloads]);
        assert!(profile.network);
        assert!(profile.all_devices);
        assert_eq!(profile.primary_pill().label(), "Scoped: ~/Downloads only");
        assert_eq!(profile.pills().len(), 1);
        assert_eq!(profile.suggested_preset(), StoragePreset::CustomFolder("~/Downloads".into()));
    }

    #[test]
    fn no_user_folders_is_secpak_sandboxed() {
        let profile = SandboxProfile::from_flatpak_metadata(
            "[Context]\nsockets=wayland;\nfilesystems=xdg-config/gtk-4.0:ro;xdg-run/pipewire-0;\n",
            false,
        );
        assert_eq!(profile.primary_pill(), SandboxPill::SecpakSandboxed);
        assert_eq!(profile.primary_pill().label(), "Secpak Sandboxed");
        assert_eq!(profile.suggested_preset(), StoragePreset::NoFiles);
    }

    #[test]
    fn home_access_is_blocked_not_scoped() {
        let profile = SandboxProfile::from_flatpak_metadata(
            "[Context]\nfilesystems=home;~/.ssh:ro;xdg-config/chromium;\n",
            false,
        );
        assert!(profile.asks_home_or_host);
        assert!(profile.asks_dotfiles);
        assert_eq!(
            profile.pills(),
            vec![SandboxPill::SecpakSandboxed, SandboxPill::HomeFolderBlocked]
        );
        // Negated grants give nothing.
        let negated = SandboxProfile::from_flatpak_metadata("[Context]\nfilesystems=!home;\n", false);
        assert!(!negated.asks_home_or_host);
    }

    #[test]
    fn music_and_media_map_to_secpakd_presets() {
        let music = SandboxProfile::from_flatpak_metadata("[Context]\nfilesystems=xdg-music:ro;\n", false);
        assert_eq!(music.suggested_preset(), StoragePreset::MusicRo);
        assert_eq!(music.primary_pill().label(), "Scoped: ~/Music only");

        let music_rw = SandboxProfile::from_flatpak_metadata("[Context]\nfilesystems=xdg-music;\n", false);
        assert_eq!(music_rw.suggested_preset(), StoragePreset::MusicRw);

        let media = SandboxProfile::from_flatpak_metadata(
            "[Context]\nfilesystems=xdg-pictures:ro;xdg-videos:ro;\n",
            false,
        );
        assert_eq!(media.suggested_preset(), StoragePreset::MediaRo);
        assert_eq!(media.primary_pill().label(), "Scoped: ~/Pictures, ~/Videos");

        let many = SandboxProfile::from_flatpak_metadata(
            "[Context]\nfilesystems=xdg-documents;xdg-pictures;xdg-download;/run/media;\n",
            false,
        );
        assert_eq!(many.primary_pill().label(), "Scoped: ~/Documents +3");
        assert_eq!(many.suggested_preset(), StoragePreset::CustomFolder("~/Documents".into()));
    }

    #[test]
    fn games_are_scoped_to_games_only() {
        let game = SandboxProfile::from_flatpak_metadata(
            "[Context]\nfilesystems=home;xdg-music:ro;\nshared=network;\n",
            true,
        );
        assert_eq!(game.folders, vec![FolderScope::Games]);
        assert_eq!(game.primary_pill().label(), "Scoped: ~/Games only");
        assert_eq!(game.suggested_preset(), StoragePreset::CustomFolder("~/Games".into()));

        let quiet_game = SandboxProfile::from_flatpak_metadata("[Context]\nshared=network;\n", true);
        assert_eq!(quiet_game.primary_pill(), SandboxPill::SecpakSandboxed);
    }

    #[test]
    fn development_tools_get_developer_sandbox() {
        let ide = SandboxProfile::from_flatpak_metadata(
            "[Context]\nfilesystems=host;\nfeatures=devel;\n\n[Session Bus Policy]\norg.freedesktop.Flatpak=talk\n",
            false,
        );
        assert!(ide.developer_tool);
        assert_eq!(ide.pills(), vec![SandboxPill::DeveloperSandbox]);
        assert_eq!(ide.primary_pill().label(), "Developer Sandbox");
    }

    #[test]
    fn install_policy_is_secpakd_hardened_default() {
        let profile = SandboxProfile::from_flatpak_metadata(FIREFOX, false);
        let policy = profile.install_policy("org.mozilla.firefox");
        assert_eq!(policy.storage_preset, StoragePreset::NoFiles);
        assert_eq!(policy.runtime, AppRuntimeKind::Flatpak);
    }

    #[test]
    fn profiles_from_policies_for_non_flatpak_apps() {
        let game = AppPermissionPolicy::default_hardened("umu:game", AppRuntimeKind::UmuGame);
        let profile = SandboxProfile::from_policy(&game);
        assert_eq!(profile.runtime, AppRuntimeKind::UmuGame);
        assert_eq!(profile.primary_pill().label(), "Scoped: ~/Games only");

        let bottle = AppPermissionPolicy::default_hardened("bottle:cad", AppRuntimeKind::BottlesWine);
        assert_eq!(SandboxProfile::from_policy(&bottle).primary_pill(), SandboxPill::SecpakSandboxed);
    }
}
