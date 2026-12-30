//! Which app is the person looking at? The window manager says it through `zcosmic_toplevel_info_v1`.
//!
//! An app counts only if one of its windows can be told apart for sure. All others are never paused.
//!
//! A paused program does not read what the window manager sends it. A few hundred movements of the mouse
//! over its window fill the line, and the window manager throws it out. So it matters whether a window
//! can be seen at all, and one that can be seen is never paused.

use cosmic_protocols::toplevel_info::v1::client::{
    zcosmic_toplevel_handle_v1::{self, ZcosmicToplevelHandleV1},
    zcosmic_toplevel_info_v1::{self, ZcosmicToplevelInfoV1},
};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use ultima_security_core::validate::{is_valid_android_package, is_valid_flatpak_app_id};
use wayland_client::backend::ObjectId;
use wayland_client::globals::{registry_queue_init, GlobalListContents};
use wayland_client::protocol::wl_output::{self, WlOutput};
use wayland_client::protocol::wl_registry::{self, WlRegistry};
use wayland_client::{event_created_child, Connection, Dispatch, Proxy, QueueHandle};

/// The app in Settings that a window belongs to, by the name the window gives itself.
pub fn policy_id(window: &str, data_home: &Path, flatpaks: &[PathBuf]) -> Option<String> {
    if let Some(package) = window.strip_prefix("ultima-android-") {
        return is_valid_android_package(package).then(|| format!("android:{package}"));
    }
    if is_valid_flatpak_app_id(window) && flatpaks.iter().any(|f| f.join("app").join(window).is_dir()) {
        return Some(window.to_string());
    }
    // Windows programs, and Flatpaks whose window has another name, say it in their menu entry.
    let menus = std::iter::once(data_home.join("applications")).chain(flatpaks.iter().map(|f| f.join("exports/share/applications")));
    for file in menus.filter_map(|m| std::fs::read_dir(m).ok()).flatten().flatten() {
        let name = file.file_name().to_string_lossy().into_owned();
        if !name.ends_with(".desktop") {
            continue;
        }
        let text = std::fs::read_to_string(file.path()).unwrap_or_default();
        let line = |key: &str| text.lines().find_map(|l| l.strip_prefix(key)).map(str::trim);
        if line("StartupWMClass=").is_some_and(|c| c.eq_ignore_ascii_case(window)) {
            return line("X-Ultima-AppId=").or_else(|| line("X-Flatpak=")).map(String::from);
        }
    }
    None
}

/// What is known about the windows of an app.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Look {
    /// One of them has the keyboard.
    pub in_use: bool,
    /// One of them may be on the screen.
    pub visible: bool,
}

#[derive(Default)]
struct Window {
    name: String,
    states: Vec<u32>,
    screens: HashSet<ObjectId>,
}

const MAXIMIZED: u32 = 0;
const MINIMIZED: u32 = 1;
const ACTIVATED: u32 = 2;
const FULLSCREEN: u32 = 3;

impl Window {
    fn is(&self, state: u32) -> bool {
        self.states.contains(&state)
    }

    /// Nothing of this window can be seen, because `front` fills the screen.
    fn is_behind(&self, front: &Window) -> bool {
        (front.is(MAXIMIZED) || front.is(FULLSCREEN)) && !front.is(MINIMIZED) && !self.screens.is_empty() && self.screens.is_subset(&front.screens)
    }
}

#[derive(Default)]
struct Seen {
    windows: HashMap<ObjectId, Window>,
    /// The window that had the keyboard last.
    front: Option<ObjectId>,
    changed: bool,
    over: bool,
}

impl Seen {
    fn look(&self, id: &ObjectId, w: &Window) -> Look {
        let in_use = w.is(ACTIVATED);
        let front = self.front.as_ref().filter(|f| *f != id).and_then(|f| self.windows.get(f));
        Look { in_use, visible: in_use || !(w.is(MINIMIZED) || front.is_some_and(|f| w.is_behind(f))) }
    }
}

fn states(raw: &[u8]) -> Vec<u32> {
    raw.as_chunks::<4>().0.iter().map(|c| u32::from_ne_bytes(*c)).collect()
}

impl Dispatch<WlRegistry, GlobalListContents> for Seen {
    fn event(_: &mut Self, registry: &WlRegistry, e: wl_registry::Event, _: &GlobalListContents, _: &Connection, qh: &QueueHandle<Self>) {
        match e {
            wl_registry::Event::Global { name, interface, .. } if interface == WlOutput::interface().name => {
                registry.bind::<WlOutput, _, _>(name, 1, qh, ());
            }
            _ => {}
        }
    }
}

/// Screens are only asked for so that the window manager says which one a window is on.
impl Dispatch<WlOutput, ()> for Seen {
    fn event(_: &mut Self, _: &WlOutput, _: wl_output::Event, (): &(), _: &Connection, _: &QueueHandle<Self>) {}
}

impl Dispatch<ZcosmicToplevelInfoV1, ()> for Seen {
    fn event(s: &mut Self, _: &ZcosmicToplevelInfoV1, e: zcosmic_toplevel_info_v1::Event, (): &(), _: &Connection, _: &QueueHandle<Self>) {
        match e {
            zcosmic_toplevel_info_v1::Event::Toplevel { toplevel } => {
                s.windows.entry(toplevel.id()).or_default();
            }
            zcosmic_toplevel_info_v1::Event::Finished => s.over = true,
            _ => {}
        }
    }

    event_created_child!(Seen, ZcosmicToplevelInfoV1, [
        zcosmic_toplevel_info_v1::EVT_TOPLEVEL_OPCODE => (ZcosmicToplevelHandleV1, ()),
    ]);
}

impl Dispatch<ZcosmicToplevelHandleV1, ()> for Seen {
    fn event(s: &mut Self, handle: &ZcosmicToplevelHandleV1, e: zcosmic_toplevel_handle_v1::Event, (): &(), _: &Connection, _: &QueueHandle<Self>) {
        let w = s.windows.entry(handle.id()).or_default();
        match e {
            zcosmic_toplevel_handle_v1::Event::AppId { app_id } => w.name = app_id,
            zcosmic_toplevel_handle_v1::Event::State { state } => {
                w.states = states(&state);
                if w.is(ACTIVATED) {
                    s.front = Some(handle.id());
                }
            }
            zcosmic_toplevel_handle_v1::Event::OutputEnter { output } => drop(w.screens.insert(output.id())),
            zcosmic_toplevel_handle_v1::Event::OutputLeave { output } => drop(w.screens.remove(&output.id())),
            zcosmic_toplevel_handle_v1::Event::Closed => {
                s.windows.remove(&handle.id());
                handle.destroy();
            }
            _ => return,
        }
        s.changed = true;
    }
}

/// Tells about every change until the window manager is gone. Only apps with a window are in the map.
pub fn watch(tell: impl Fn(BTreeMap<String, Look>)) -> Result<(), String> {
    let conn = Connection::connect_to_env().map_err(|e| e.to_string())?;
    let (globals, mut queue) = registry_queue_init::<Seen>(&conn).map_err(|e| e.to_string())?;
    let _info: ZcosmicToplevelInfoV1 = globals.bind(&queue.handle(), 1..=1, ()).map_err(|e| e.to_string())?;
    for screen in globals.contents().clone_list().iter().filter(|g| g.interface == WlOutput::interface().name) {
        globals.registry().bind::<WlOutput, _, _>(screen.name, 1, &queue.handle(), ());
    }
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    let data = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).filter(|p| p.is_absolute()).unwrap_or_else(|| home.join(".local/share"));
    // Not /usr/lib/protos/flatpak: Proto-link belongs to ProtOS and has to go on in the background.
    let flatpaks = [data.join("flatpak"), PathBuf::from("/var/lib/flatpak")];
    let mut known: HashMap<String, Option<String>> = HashMap::new();
    let mut seen = Seen::default();
    queue.roundtrip(&mut seen).map_err(|e| e.to_string())?;
    let mut told = None;
    while !seen.over {
        if std::mem::take(&mut seen.changed) {
            let mut now: BTreeMap<String, Look> = BTreeMap::new();
            for (window, w) in seen.windows.iter().filter(|(_, w)| !w.name.is_empty()) {
                if !known.contains_key(&w.name) {
                    let id = policy_id(&w.name, &data, &flatpaks);
                    known.insert(w.name.clone(), id);
                }
                if let Some(Some(id)) = known.get(&w.name) {
                    let (look, all) = (seen.look(window, w), now.entry(id.clone()).or_default());
                    all.in_use |= look.in_use;
                    all.visible |= look.visible;
                }
            }
            if told.as_ref() != Some(&now) {
                tell(now.clone());
                told = Some(now);
            }
        }
        queue.blocking_dispatch(&mut seen).map_err(|e| e.to_string())?;
    }
    Err("the window manager says nothing any more".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_app_of_a_window() {
        let root = std::env::temp_dir().join(format!("ultima_focus_{}", std::process::id()));
        let (data, flatpak) = (root.join("data"), root.join("flatpak"));
        let menu = flatpak.join("exports/share/applications");
        for d in [&menu, &data.join("applications"), &flatpak.join("app/org.mozilla.Thunderbird")] {
            std::fs::create_dir_all(d).unwrap();
        }
        std::fs::write(menu.join("org.x.Editor.desktop"), "[Desktop Entry]\nStartupWMClass=editor\nX-Flatpak=org.x.Editor\n").unwrap();
        std::fs::write(data.join("applications/ultima-winapp-npp.desktop"), "[Desktop Entry]\nStartupWMClass=notepad++.exe\nX-Ultima-AppId=bottle:npp\n").unwrap();
        let of = |w: &str| policy_id(w, &data, &[flatpak.clone()]);
        assert_eq!(of("org.mozilla.Thunderbird").as_deref(), Some("org.mozilla.Thunderbird"));
        assert_eq!(of("Editor").as_deref(), Some("org.x.Editor"));
        assert_eq!(of("notepad++.exe").as_deref(), Some("bottle:npp"));
        assert_eq!(of("ultima-android-org.videolan.vlc").as_deref(), Some("android:org.videolan.vlc"));
        assert_eq!(of("ultima-android-../x"), None);
        assert_eq!(of("com.system76.CosmicFiles"), None);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn knows_what_cannot_be_seen() {
        let (one, two) = (ObjectId::null(), ObjectId::null());
        let window = |states: &[u32], screens: &[&ObjectId]| Window { name: "x".into(), states: states.to_vec(), screens: screens.iter().map(|s| (*s).clone()).collect() };
        let front = window(&[MAXIMIZED, ACTIVATED], &[&one]);
        assert!(window(&[], &[&two]).is_behind(&front));
        assert!(!window(&[], &[]).is_behind(&front)); // It is not known where it is
        assert!(!window(&[], &[&one]).is_behind(&window(&[ACTIVATED], &[&one])));
        assert!(!window(&[], &[&one]).is_behind(&window(&[MAXIMIZED], &[])));
        let s = Seen::default();
        assert_eq!(s.look(&one, &window(&[MINIMIZED], &[&one])), Look { in_use: false, visible: false });
        assert_eq!(s.look(&one, &window(&[], &[&one])), Look { in_use: false, visible: true });
    }

    #[test]
    fn reads_the_states() {
        let raw: Vec<u8> = [0u32, 2].iter().flat_map(|n| n.to_ne_bytes()).collect();
        assert_eq!(states(&raw), [MAXIMIZED, ACTIVATED]);
        assert!(states(&[]).is_empty());
    }
}
