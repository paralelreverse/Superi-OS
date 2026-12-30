//! The pages COSMIC Settings does not have.

pub mod ai;
pub mod apps;
pub mod connections;
pub mod desktop;
pub mod devices;
pub mod security;
pub mod system;

use super::{Acting, Def, Loading, Value};

macro_rules! page {
    ($id:literal, $icon:literal, $title:literal, $detail:literal, $words:literal, $live:literal, $load:path, $act:path) => {
        Def {
            id: $id,
            icon: $icon,
            title: $title,
            detail: $detail,
            words: $words,
            live: $live,
            load: |arg: String| -> Loading { Box::pin($load(arg)) },
            act: |arg: String, id: String, value: Value| -> Acting { Box::pin($act(arg, id, value)) },
        }
    };
}

#[rustfmt::skip]
static PAGES: &[Def] = &[
    // Connections
    page!("hotspot", "network-wireless-hotspot-symbolic", "Hotspot", "Share this PC's internet by Wi-Fi", "tethering share password", false, connections::hotspot, connections::hotspot_act),
    page!("phone", "phone-symbolic", "Phone", "Messages, calls, files and backup with Proto-link", "proto-link android mobile sms", true, connections::phone, connections::phone_act),
    page!("proxy", "network-server-symbolic", "Proxy and private DNS", "For networks that need a proxy, and for hiding the addresses you look up", "dns over tls server", false, connections::proxy, connections::proxy_act),
    page!("airplane", "airplane-mode-symbolic", "Airplane mode", "Turns off all wireless connections", "flight radio off", false, connections::airplane, connections::airplane_act),
    // Devices
    page!("printers", "printer-symbolic", "Printers and scanners", "Printers are found by themselves", "print scan paper ink", false, devices::printers, devices::printers_act),
    page!("controllers", "input-gaming-symbolic", "Game controllers", "Connected controllers", "gamepad joystick xbox playstation", true, devices::controllers, devices::nothing),
    page!("brightness", "display-brightness-symbolic", "Brightness", "How bright the screen is", "dim light backlight", false, devices::brightness, devices::brightness_act),
    page!("system-sounds", "audio-speakers-symbolic", "Start-up sounds", "The sounds when the PC starts and after login", "chime boot login", false, devices::system_sounds, devices::system_sounds_act),
    // Extensions
    page!("ext-earbuds", "audio-headphones-symbolic", "Earbuds", "Noise control and sound quality", "airpods galaxy buds sony anc transparency codec ldac", true, devices::earbuds, devices::earbuds_act),
    page!("ext-keyboards", "input-keyboard-symbolic", "Custom keyboards", "Keyboards with QMK or VIA", "keymap layers macro", false, devices::keyboards, devices::keyboards_act),
    page!("ext-mice", "input-mouse-symbolic", "Gaming mice", "Speed and report rate", "dpi logitech razer polling", false, devices::mice, devices::mice_act),
    page!("ext-vr", "video-display-symbolic", "VR headsets", "Which program drives the headset", "openxr quest wivrn monado", false, devices::vr, devices::vr_act),
    // Notifications
    page!("hub", "preferences-system-notifications-symbolic", "Notifications", "Do not disturb, and The Hub", "quiet silence alerts dnd", false, desktop::hub, desktop::hub_act),
    // Personalisation
    page!("start-menu", "view-app-grid-symbolic", "Start menu", "What it shows, and pinned apps", "launcher pin search", false, desktop::start_menu, desktop::start_menu_act),
    page!("theme-packs", "preferences-desktop-theme-symbolic", "Theme packs", "Change the whole look at once", "aero luna aqua skin", false, desktop::theme_packs, desktop::theme_packs_act),
    // Apps
    page!("all-apps", "view-app-grid-symbolic", "All apps", "Permissions, and uninstalling", "remove delete uninstall programs", false, apps::all, apps::act),
    page!("background", "media-playback-pause-symbolic", "Run in the background", "Which apps go on working when you don't look at them", "freeze pause battery", false, apps::background, apps::background_act),
    page!("windows-apps", "application-x-executable-symbolic", "Windows apps", "Programs made for Windows", "exe msi bottles wine", false, apps::windows, apps::windows_act),
    page!("android-apps", "phone-symbolic", "Android apps", "Apps made for phones", "apk f-droid tinydroid", false, apps::android, apps::android_act),
    // Security
    page!("app-permissions", "security-high-symbolic", "App permissions", "Who may use the camera, microphone, internet and your files", "privacy camera microphone internet files", false, apps::permissions, apps::permissions_act),
    page!("firewall", "network-server-symbolic", "Firewall", "Who can reach this PC over the network", "ports public home", false, security::firewall, security::firewall_act),
    page!("protection", "security-medium-symbolic", "Protection check", "Secure Boot, encryption and updates at a glance", "tpm luks encrypted", false, security::protection, devices::nothing),
    // Accounts
    page!("parental", "system-users-symbolic", "Parental controls", "Limits for children's accounts", "family kids child limits", false, apps::parental, apps::parental_act),
    page!("cloud", "folder-remote-symbolic", "Cloud storage", "Google Drive, OneDrive and Dropbox in Files", "sync online google microsoft", false, system::cloud, system::cloud_act),
    // AI and search
    page!("assistant", "user-available-symbolic", "Assistant", "Switch the AI on or off, and what it may do", "ai artificial intelligence memory chat confirm model", false, ai::assistant, ai::assistant_act),
    page!("ai-internet", "network-workgroup-symbolic", "Internet use", "Whether the assistant may look things up", "web search key provider", false, ai::internet, ai::internet_act),
    page!("reading-aloud", "audio-speakers-symbolic", "Reading aloud", "Texts and answers read to you, in 31 languages", "speech voice tts speak listen", false, ai::reading, ai::reading_act),
    page!("file-search", "system-search-symbolic", "File search", "How well files can be found", "index pictures faces people content", false, ai::file_search, ai::file_search_act),
    // System
    page!("storage", "drive-harddisk-system-symbolic", "Storage", "What takes up space", "disk full free clean trash", true, system::storage, system::storage_act),
    page!("update", "software-update-available-symbolic", "Software update", "New versions of ProtOS", "upgrade version", false, system::update, system::update_act),
    page!("backup", "document-save-symbolic", "Backup", "Copies of your files", "restore recovery copy", false, system::backup, system::backup_act),
    page!("earlier", "edit-undo-symbolic", "Go back to an earlier version", "If an update caused trouble", "rollback undo previous", false, system::earlier, system::earlier_act),
    page!("windows-on-pc", "drive-harddisk-system-symbolic", "Windows on this PC", "Restart into Windows, or use what is in it", "dual boot migrate move files programs delete", false, system::windows, system::windows_act),
    page!("remote-help", "preferences-desktop-remote-desktop-symbolic", "Remote help", "Let someone in your network see and control this PC", "support vnc share screen", false, system::remote_help, system::remote_help_act),
    page!("reset", "view-refresh-symbolic", "Reset", "Back to how ProtOS looked at first", "default factory restore", false, system::reset, system::reset_act),
];

pub fn find(id: &str) -> Option<&'static Def> {
    PAGES.iter().find(|d| d.id == id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_page_has_its_own_id_and_words_for_the_search() {
        for (n, p) in PAGES.iter().enumerate() {
            assert!(!PAGES[..n].iter().any(|o| o.id == p.id || o.title == p.title), "{} twice", p.id);
            assert!(!p.words.is_empty() && !p.detail.is_empty());
        }
        assert!(super::super::extensions::ALL.iter().all(|e| find(e).is_some()));
    }

    /// The owner's rule: nothing on a page names a command or a program behind it.
    #[test]
    fn no_page_names_a_command() {
        for p in PAGES {
            let shown = format!("{} {}", p.title, p.detail).to_lowercase();
            for word in ["nmcli", "bootc", "cups", "pipewire", "rclone", "flatpak", "daemon", "d-bus", "cosmic", "ultima"] {
                assert!(!shown.contains(word), "{}: {word}", p.id);
            }
        }
    }
}
