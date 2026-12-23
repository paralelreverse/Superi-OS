#!/usr/bin/python3
"""Changes COSMIC's panel before it is built: panel-focus.py <source folder>.

When a small window of the panel (Start menu, Hub, calendar) opens, the desktop gives it the keyboard, but
the panel answers "nobody": what is typed is lost and Esc does not close it, until somebody clicks into it.
"""
import sys

path = f"{sys.argv[1]}/cosmic-panel-bin/src/space_container/wrapper_space.rs"
code = open(path, encoding="utf-8").read()
start = """        surface: c_wl_surface::WlSurface,
    ) -> Option<wl_surface::WlSurface> {
"""
assert code.count(start) == 1, "the panel has changed, look at keyboard_enter again"
code = code.replace(start, start + """        // ProtOS: the keyboard belongs to the small window it was given to.
        let popup = self
            .space_list
            .iter()
            .flat_map(|s| s.popups.iter())
            .find(|p| p.popup.c_popup.wl_surface() == &surface)
            .map(|p| p.s_surface.wl_surface().clone());
        if popup.is_some() {
            return popup;
        }
""")
open(path, "w", encoding="utf-8").write(code)
