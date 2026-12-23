#!/usr/bin/python3
"""Keyboard shortcuts people know from Windows, on top of COSMIC's own: keys.py [file]."""
import re, sys

path = (sys.argv[1:] or ["/usr/share/cosmic/com.system76.CosmicSettings.Shortcuts/v1/defaults"])[0]
KEYS = {
    ("Super", "e"): "System(HomeFolder)",
    ("Super", "l"): "System(LockScreen)",
    ("Super", "i"): 'Spawn("cosmic-settings")',
    ("Super, Shift", "s"): "System(Screenshot)",
    ("Ctrl, Shift", "Escape"): 'Spawn("cosmic-monitor")',
    # A window to the left or right half, large, or away
    ("Super", "Left"): "Move(Left)",
    ("Super", "Right"): "Move(Right)",
    ("Super", "Up"): "Maximize",
    ("Super", "Down"): "Minimize",
}
text = open(path, encoding="utf-8").read()
for (mods, key), action in KEYS.items():
    line = f'    (modifiers: [{mods}], key: "{key}"): {action},\n'
    old = re.compile(rf'^ *\(modifiers: \[{mods}\], key: "{key}"\): .*\n', re.M)
    text = old.sub("", text)
    end = text.rindex("}")
    text = text[:end] + line + text[end:]
open(path, "w", encoding="utf-8").write(text)
