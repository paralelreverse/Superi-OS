#!/usr/bin/python3
"""Runs in the image build: makes our colours the ones every app reads.

COSMIC keeps a recipe (CosmicTheme.Dark.Builder) and the finished theme (CosmicTheme.Dark). Apps only
read the finished one, so changing the recipe alone leaves everything blue. `cosmic-settings
appearance import` makes both from one file; we take its own standard file, change our values, import
it into an empty folder and install the result as the system standard.
"""
import os, re, shutil, subprocess, sys, tempfile

OUT, SYSTEM = "/usr/share/ultima/themes", "/usr/share/cosmic"
ROUND = lambda *r: "(" + ", ".join(f"radius_{n}: ({v}, {v}, {v}, {v})" for n, v in zip(("0", "xs", "s", "m", "l", "xl"), r)) + ")"
PROTOS = ROUND(0.0, 6.0, 10.0, 16.0, 24.0, 160.0)
# name: (mode, accent, window background, tint of the greys, corners, blur or None, outline of the active window)
PACKS = {
    "ultima-default": ("dark", "#D4A853FF", "#1C1D18FF", "#2E2D25FF", PROTOS, "High", 0),
    "ultima-light": ("light", "#8A6420FF", "#EDEAE1FF", "#CFCBBEFF", PROTOS, "High", 0),
    "windows-aero": ("dark", "#4F9EE3FF", "#182537FF", "#293B52FF", ROUND(0.0, 4.0, 6.0, 8.0, 12.0, 160.0), "VeryHigh", 1),
    "windows-xp-luna": ("light", "#255DDAFF", "#ECE9D8FF", "#D9D5C6FF", ROUND(0.0, 2.0, 3.0, 4.0, 6.0, 8.0), None, 2),
    "fruitos-aqua": ("dark", "#007AFFFF", "#1E1F22FF", "#2E2F33FF", ROUND(0.0, 6.0, 10.0, 14.0, 20.0, 160.0), "High", 0),
}


def tool(home, *args):
    env = {**os.environ, "HOME": home, "XDG_CONFIG_HOME": f"{home}/.config", "XDG_STATE_HOME": f"{home}/.local/state"}
    for d in (env["XDG_CONFIG_HOME"], env["XDG_STATE_HOME"]):
        os.makedirs(d, exist_ok=True)
    subprocess.run(["cosmic-settings", "appearance", *args], env=env, check=True, timeout=120)


def standard(mode):
    """COSMIC's own theme file for this mode."""
    with tempfile.TemporaryDirectory() as home:
        place = f"{home}/.config/cosmic/com.system76.CosmicTheme.Mode/v1"
        os.makedirs(place)
        open(f"{place}/is_dark", "w").write("true" if mode == "dark" else "false")
        tool(home, "export", f"{home}/t.ron")
        return open(f"{home}/t.ron").read()


def change(text, field, value):
    """Replaces one top-level field, also when its value goes over several lines."""
    new, n = re.subn(rf"(?ms)^    {field}: (?:\(\n.*?^    \)|[^\n]*?),$", f"    {field}: {value},", text)
    if n != 1:
        sys.exit(f"the theme file has no field {field} any more ({n})")
    return new


stock = {mode: standard(mode) for mode in ("dark", "light")}
os.makedirs(OUT, exist_ok=True)
for name, (mode, accent, back, tint, corners, blur, outline) in PACKS.items():
    t = stock[mode]
    for field, value in (
        ("accent", f'Some("{accent}")'), ("bg_color", f'Some("{back}")'), ("neutral_tint", f'Some("{tint}")'),
        ("corner_radii", corners), ("gaps", "(0, 4)"), ("active_hint", outline),
        *((f"frosted_{part}", str(bool(blur)).lower()) for part in ("windows", "system_interface", "panel", "applets")),
        *([("frosted", blur)] if blur else []),
    ):
        t = change(t, field, value)
    open(f"{OUT}/{name}.ron", "w").write(t)
    # Every pack has to be readable, not only ours.
    with tempfile.TemporaryDirectory() as home:
        tool(home, "import", f"{OUT}/{name}.ron")
        made = f"{home}/.config/cosmic"
        if name.startswith("ultima-"):
            kind = "Dark" if mode == "dark" else "Light"
            for part in (f"com.system76.CosmicTheme.{kind}", f"com.system76.CosmicTheme.{kind}.Builder"):
                assert os.listdir(f"{made}/{part}/v2"), part
                shutil.copytree(f"{made}/{part}/v2", f"{SYSTEM}/{part}/v2", dirs_exist_ok=True)

finished = open(f"{SYSTEM}/com.system76.CosmicTheme.Dark/v2/accent").read()
print("accent of the finished dark theme:", " ".join(finished.split())[:200])
for f in sorted(os.listdir(f"{SYSTEM}/com.system76.CosmicTheme.Dark/v2")):
    if f.startswith("frosted") or f in ("active_hint", "gaps", "corner_radii"):
        print(f, "=", " ".join(open(f"{SYSTEM}/com.system76.CosmicTheme.Dark/v2/{f}").read().split())[:120])
