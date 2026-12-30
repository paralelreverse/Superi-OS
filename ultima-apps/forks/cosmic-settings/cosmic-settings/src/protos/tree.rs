//! The 12 sections and what is in them. Every page has exactly one place.

use super::{pages as own, sidebar::Colour};
use crate::pages::{accessibility, applications, bluetooth, desktop, display, input, networking, power, sound, system, time};
use cosmic_settings_page::{self as page, AutoBind, Binder, Entity};
use std::path::Path;

pub struct Section {
    pub id: &'static str,
    pub title: &'static str,
    pub icon: &'static str,
    pub colour: Colour,
    /// Sections with the same number stand together in the sidebar.
    pub block: u8,
}

const fn section(id: &'static str, title: &'static str, icon: &'static str, colour: Colour, block: u8) -> Section {
    Section { id, title, icon, colour, block }
}

pub static SECTIONS: [Section; 12] = [
    section("connections", "Connections", "network-wireless-symbolic", Colour::Blue, 0),
    section("devices", "Devices", "input-mouse-symbolic", Colour::Teal, 0),
    section("display-section", "Display", "video-display-symbolic", Colour::Orange, 1),
    section("sound-section", "Sound", "audio-volume-high-symbolic", Colour::Pink, 1),
    section("notifications", "Notifications", "preferences-system-notifications-symbolic", Colour::Red, 1),
    section("personalisation", "Personalisation", "preferences-desktop-wallpaper-symbolic", Colour::Purple, 1),
    section("apps", "Apps", "view-app-grid-symbolic", Colour::Green, 2),
    section("security", "Security and privacy", "security-high-symbolic", Colour::Slate, 2),
    section("accounts", "Accounts", "system-users-symbolic", Colour::Blue, 2),
    section("ai", "AI and search", "system-search-symbolic", Colour::Gold, 2),
    section("accessibility-section", "Accessibility", "preferences-desktop-accessibility-symbolic", Colour::Teal, 3),
    section("system-section", "System", "emblem-system-symbolic", Colour::Slate, 3),
];

/// The page behind a section: only a list of the pages in it.
pub struct List(&'static Section);

impl page::Page<crate::pages::Message> for List {
    fn info(&self) -> page::Info {
        page::Info::new(self.0.id, self.0.icon).title(self.0.title)
    }
}

type Pages = Binder<crate::pages::Message>;

fn exists(path: &str) -> bool {
    Path::new(path).exists()
}

fn any_in(dir: &str, test: impl Fn(&Path) -> bool) -> bool {
    std::fs::read_dir(dir).into_iter().flatten().flatten().any(|e| test(&e.path()))
}

/// What this PC has. Pages for missing hardware are not shown. Reads only a few small files.
pub struct Hardware {
    pub wifi: bool,
    pub ethernet: bool,
    pub bluetooth: bool,
    pub backlight: bool,
    pub windows: bool,
}

impl Hardware {
    pub fn probe() -> Self {
        let ethernet = |p: &Path| {
            p.join("device").exists()
                && !p.join("wireless").exists()
                && std::fs::read_to_string(p.join("type")).is_ok_and(|t| t.trim() == "1")
        };
        Self {
            wifi: any_in("/sys/class/net", |p| p.join("wireless").exists()),
            ethernet: any_in("/sys/class/net", ethernet),
            bluetooth: any_in("/sys/class/bluetooth", |_| true),
            backlight: any_in("/sys/class/backlight", |_| true),
            windows: exists("/run/ultima/windows") || exists("/boot/efi/EFI/Microsoft") || exists("/efi/EFI/Microsoft"),
        }
    }
}

/// Moves a page, with everything below it, into a section.
fn put(pages: &mut Pages, section: Entity, page: Entity) {
    pages.info[page].parent = Some(section);
    match pages.sub_pages.entry(section) {
        Some(e) => {
            e.and_modify(|v| v.push(page)).or_insert_with(|| vec![page]);
        }
        None => tracing::error!("section is missing"),
    }
}

fn add<P: AutoBind<crate::pages::Message>>(pages: &mut Pages, section: Entity, title: &str) {
    let id = pages.register::<P>().id();
    pages.info[id].title = title.to_string();
    put(pages, section, id);
}

/// A page that COSMIC registered below another one gets its place in a section.
fn take<P: AutoBind<crate::pages::Message>>(pages: &mut Pages, section: Entity, title: &str) {
    if let Some(id) = pages.page_id::<P>() {
        pages.info[id].title = title.to_string();
        put(pages, section, id);
    }
}

fn tell<P: AutoBind<crate::pages::Message>>(pages: &mut Pages, description: &str) {
    if let Some(id) = pages.page_id::<P>() {
        pages.info[id].description = description.to_string();
    }
}

pub struct Tree {
    pub sections: Vec<Entity>,
}

impl Tree {
    /// Registers every page and puts it in its section.
    pub fn plant(pages: &mut Pages) -> Self {
        let has = Hardware::probe();
        let ids: Vec<Entity> = SECTIONS.iter().map(|s| pages.register_page(List(s))).collect();
        let at = |id: &str| ids[SECTIONS.iter().position(|s| s.id == id).unwrap_or(0)];
        let own = |pages: &mut Pages, section: Entity, id: &str| {
            if let Some(def) = own::find(id) {
                let page = pages.register_page(super::Page::new(def));
                put(pages, section, page);
            }
        };

        let s = at("connections");
        // COSMIC's own overview is registered for the pages in it, but it is not shown.
        let _ = pages.register::<networking::Page>();
        if has.wifi {
            take::<networking::wifi::Page>(pages, s, "Wi-Fi");
        }
        if has.bluetooth {
            add::<bluetooth::Page>(pages, s, "Bluetooth");
        }
        if has.ethernet {
            take::<networking::wired::Page>(pages, s, "Ethernet");
        }
        if has.wifi {
            own(pages, s, "hotspot");
        }
        take::<networking::vpn::Page>(pages, s, "VPN");
        own(pages, s, "phone");
        own(pages, s, "proxy");
        if has.wifi || has.bluetooth {
            own(pages, s, "airplane");
        }

        let s = at("devices");
        let _ = pages.register::<input::Page>();
        take::<input::mouse::Page>(pages, s, "Mouse");
        take::<input::touchpad::Page>(pages, s, "Touchpad");
        take::<input::keyboard::Page>(pages, s, "Keyboard");
        own(pages, s, "printers");
        own(pages, s, "controllers");
        take::<input::drawing_tablet::Page>(pages, s, "Drawing tablets");

        let s = at("display-section");
        if has.backlight {
            own(pages, s, "brightness");
        }
        add::<display::Page>(pages, s, "Screens");

        let s = at("sound-section");
        add::<sound::Page>(pages, s, "Volume, output and input");
        take::<sound::applications::Page>(pages, s, "Volume per app");
        tell::<sound::applications::Page>(pages, "Louder or quieter for one app only");
        take::<sound::device_profiles::Page>(pages, s, "Sound card profiles");
        tell::<sound::device_profiles::Page>(pages, "How a sound card uses its sockets, for example stereo or surround");
        own(pages, s, "system-sounds");

        own(pages, at("notifications"), "hub");

        let s = at("personalisation");
        let _ = pages.register::<desktop::Page>();
        take::<desktop::wallpaper::Page>(pages, s, "Wallpaper");
        take::<desktop::appearance::Page>(pages, s, "Colours, glass and fonts");
        own(pages, s, "start-menu");
        take::<desktop::panel::Page>(pages, s, "Panel");
        take::<desktop::window_management::Page>(pages, s, "Windows");
        take::<desktop::workspaces::Page>(pages, s, "Workspaces");
        own(pages, s, "theme-packs");

        let s = at("apps");
        let _ = pages.register::<applications::Page>();
        own(pages, s, "all-apps");
        take::<applications::default_apps::Page>(pages, s, "Default apps");
        take::<applications::startup_apps::Page>(pages, s, "Start with the PC");
        own(pages, s, "background");
        own(pages, s, "windows-apps");
        own(pages, s, "android-apps");
        take::<applications::legacy_applications::Page>(pages, s, "Older apps");

        let s = at("security");
        own(pages, s, "app-permissions");
        own(pages, s, "firewall");
        own(pages, s, "protection");

        let s = at("accounts");
        let _ = pages.register::<system::Page>();
        take::<system::users::Page>(pages, s, "You and other people");
        own(pages, s, "parental");
        own(pages, s, "cloud");

        let s = at("ai");
        own(pages, s, "assistant");
        own(pages, s, "ai-internet");
        own(pages, s, "file-search");

        let s = at("accessibility-section");
        add::<accessibility::Page>(pages, s, "Seeing and moving");
        take::<accessibility::magnifier::Page>(pages, s, "Magnifier");
        take::<accessibility::osk::Page>(pages, s, "Screen keyboard");

        own(pages, s, "reading-aloud");

        let s = at("system-section");
        add::<power::Page>(pages, s, "Power and sleep");
        own(pages, s, "storage");
        let _ = pages.register::<time::Page>();
        take::<time::region::Page>(pages, s, "Language and region");
        take::<time::date::Page>(pages, s, "Date and time");
        own(pages, s, "update");
        own(pages, s, "backup");
        own(pages, s, "earlier");
        if has.windows {
            own(pages, s, "windows-on-pc");
        }
        own(pages, s, "remote-help");
        own(pages, s, "reset");
        take::<system::about::Page>(pages, s, "About this PC");

        for id in super::extensions::ALL {
            if let Some(def) = own::find(id) {
                pages.register_page(super::Page::new(def));
            }
        }
        Self { sections: ids }
    }
}

/// The section a page belongs to, and the pages on the way to it.
pub fn way_to(pages: &Pages, mut page: Entity) -> Vec<Entity> {
    let mut way = Vec::new();
    while let Some(parent) = pages.info.get(page).and_then(|i| i.parent) {
        way.insert(0, parent);
        page = parent;
    }
    way
}

/// Where the commands for COSMIC's own overview pages lead now.
pub fn section_for(command: &str) -> Option<&'static str> {
    Some(match command {
        "network-and-wireless" => "connections",
        "input-devices" => "devices",
        "desktop" => "personalisation",
        "applications" => "apps",
        "system" | "time" => "system-section",
        _ => return None,
    })
}
