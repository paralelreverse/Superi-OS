#!/usr/bin/env python3
"""Runs inside ProtOS (started by test-live-iso.py, modes apps-*): opens every app, Settings page and kind of file.

Usage: test-apps.py open|settings|files|use:<part, see test-use.py>. A picture is taken of everything. The mouse, the keyboard and the
pictures belong to the host: http://10.0.2.2:8000/do/... Writes to the serial port.
"""
import configparser, glob, json, os, pwd, re, shutil, subprocess, sys, time, urllib.parse, urllib.request

PART, _, SHARE = sys.argv[1].partition(":")      # settings:1/2 is the first half of the pages
WHO = pwd.getpwuid(1000)
HOME = os.path.realpath(WHO.pw_dir)
ENV = {"HOME": HOME, "USER": WHO.pw_name, "LANG": "en_US.UTF-8", "PATH": "/usr/bin:/usr/sbin", "XDG_RUNTIME_DIR": "/run/user/1000",
       "DBUS_SESSION_BUS_ADDRESS": "unix:path=/run/user/1000/bus", "WAYLAND_DISPLAY": "wayland-1", "XDG_SESSION_TYPE": "wayland", "XDG_CURRENT_DESKTOP": "COSMIC"}
units = 0


def say(*words):
    print(*words, flush=True)


def check(ok, what):
    say("@@ APPS", "ok  " if ok else "FAIL", what)


def user(*cmd, seconds=60):
    try:
        r = subprocess.run(["runuser", "-u", WHO.pw_name, "--", *cmd], env=ENV, capture_output=True, text=True, timeout=seconds, cwd=HOME)
        return r.returncode, r.stdout.strip(), r.stderr.strip()
    except subprocess.TimeoutExpired:
        return 124, "", "took too long"


def do(what, **how):
    """Something on the outside: click x y, key names, type text, wheel by, shot name. Answers how much of the
    screen differs from the last do("desktop")."""
    try:
        return float(urllib.request.urlopen(f"http://10.0.2.2:8000/do/{what}?" + urllib.parse.urlencode(how), timeout=60).read())
    except OSError as e:
        say("  the host did not answer:", what, how, e)
        return 0.0


def click(x, y, wait=2):
    do("click", x=x, y=y)
    time.sleep(wait)


def keys(names, wait=1.5):
    do("key", names=names)
    time.sleep(wait)


def write(text, wait=1.5):
    do("type", text=text)
    time.sleep(wait)


def begin(cmd):
    """Start something the way the desktop does, in a box of its own, so that all of it can be stopped."""
    global units
    units += 1
    unit = f"try-{units}"
    code, _, err = user("systemd-run", "--user", "--collect", "--quiet", f"--unit={unit}", "-p", "KillMode=control-group", "-p", "TimeoutStopSec=5",
                        "-p", "ExitType=cgroup", "-E", "WAYLAND_DISPLAY=wayland-1", "-E", "XDG_CURRENT_DESKTOP=COSMIC", "bash", "-c", cmd)
    if code:
        say("  could not start:", cmd, err)
    return unit


def words_of(unit):
    out = subprocess.run(["journalctl", "-b", "--no-pager", "-o", "cat", f"_SYSTEMD_USER_UNIT={unit}.service"], capture_output=True, text=True).stdout
    return [l for l in out.splitlines() if re.search(r"panick|error|failed|cannot|critical|no such|not found|denied|unable", l, re.I)
            and not re.search(r"libEGL|MESA|vulkan|dri3|a11y|accessib", l, re.I)]


def memory_of(unit):
    out = user("systemctl", "--user", "show", "-P", "MemoryCurrent", unit)[1]
    return int(out) // 2**20 if out.isdigit() else 0


def close(unit):
    user("systemctl", "--user", "stop", unit)
    for _ in range(10):
        if do("look") < .02:
            return
        time.sleep(.5)
    keys("esc", 2)          # the bar for screenshots belongs to the desktop
    if do("look") < .02:
        return
    keys("alt f4", 2)       # something that runs outside of the box
    if do("look") >= .02:
        do("shot", name="left-over")
        say("  something stays on the screen")
        do("desktop")


def try_out(name, cmd, seconds=45, settle=4):
    t = time.time()
    unit = begin(cmd)
    while time.time() - t < seconds and do("look") < .02:
        time.sleep(.3)
    took = time.time() - t
    opened = do("look") >= .02
    time.sleep(settle)
    do("shot", name=name)
    check(opened, f"{name}: " + (f"window after {took:.1f} s, {memory_of(unit)} MB" if opened else f"no window after {seconds} s") + f"   ({cmd})")
    for line in dict.fromkeys(words_of(unit)[:12]):
        say("    ", line[:300])
    return unit


def entries():
    """What the Start menu can show."""
    for f in sorted(glob.glob("/usr/share/applications/*.desktop") + glob.glob("/var/lib/flatpak/exports/share/applications/*.desktop")):
        c = configparser.ConfigParser(interpolation=None, strict=False)
        c.optionxform = str
        try:
            c.read(f, encoding="utf-8")
            e = c["Desktop Entry"]
        except (configparser.Error, KeyError) as err:
            say("  cannot be read:", f, err)
            continue
        only = e.get("OnlyShowIn", "")
        hidden = e.get("NoDisplay", "").lower() == "true" or e.get("Hidden", "").lower() == "true" or (only and "COSMIC" not in only) or "COSMIC" in e.get("NotShowIn", "")
        yield f, e.get("Name", "?"), e.get("Exec", ""), bool(hidden)


def part(things):
    if not SHARE:
        return things
    n, of = map(int, SHARE.split("/"))
    size = -(-len(things) // of)
    return things[(n - 1) * size:n * size]


SETTINGS = ["open connections", "wired", "wireless", "bluetooth", "vpn", "open hotspot", "open phone", "open proxy", "open airplane",
            "open devices", "mouse", "touchpad", "keyboard", "open printers", "open controllers",
            "open display-section", "displays", "open brightness", "open sound-section", "sound", "open system-sounds",
            "open notifications", "open hub", "open personalisation", "wallpaper", "appearance", "open start-menu", "panel", "window-management", "workspaces", "open theme-packs",
            "open apps", "open all-apps", "default-apps", "startup-apps", "open background", "open windows-apps", "open android-apps", "legacy-applications",
            "open security", "open app-permissions", "open firewall", "open protection",
            "open accounts", "users", "open parental", "open cloud", "open ai", "open assistant", "open ai-internet", "open file-search",
            "open accessibility-section", "accessibility", "accessibility-magnifier", "accessibility-osk", "open reading-aloud",
            "open system-section", "power", "open storage", "region-language", "date-time", "open update", "open backup", "open earlier", "open windows-on-pc",
            "open remote-help", "open reset", "about", "open ext-earbuds", "open ext-keyboards", "open ext-mice", "open ext-vr"]


def main():
    idle = HOME + "/.config/cosmic/com.system76.CosmicIdle/v1"
    subprocess.run(["runuser", "-u", WHO.pw_name, "--", "bash", "-c", f"mkdir -p {idle} ~/.config/ultima; echo None > {idle}/screen_off_time; echo None > {idle}/suspend_on_ac_time"], env=ENV)
    user("pkill", "-f", "ultima-welcome")
    keys("ctrl alt f1", 4)
    keys("esc", 2)
    do("desktop")
    do("shot", name="desktop")
    if PART == "open":
        everything = list(entries())
        for f, name, _, hidden in everything:
            say("  in the menu" if not hidden else "  hidden     ", name, "|", os.path.basename(f))
        for f, name, command, hidden in part([e for e in everything if not e[3]]):
            close(try_out(re.sub(r"\W+", "-", name.lower()), f"gapplication launch {os.path.basename(f)[:-8]}" if "\nDBusActivatable=true" in open(f).read() else f"gio launch '{f}'"))
    if PART == "settings":
        subprocess.run(["runuser", "-u", WHO.pw_name, "--", "bash", "-c", """echo '{"installed": ["ext-earbuds", "ext-keyboards", "ext-mice", "ext-vr"]}' > ~/.config/ultima/extensions.json"""], env=ENV)
        first = try_out("settings", "cosmic-settings")
        for n, page in enumerate(part(SETTINGS)):
            code, out, err = user("timeout", "20", "cosmic-settings", *page.split())
            if code or err:
                say("   ", page, code, (out + err)[-300:])
            time.sleep(4)
            tag = f"{n:02d}-" + page.replace("open ", "").replace(" ", "-")
            do("shot", name=tag)
            do("mark")
            do("move", x=800, y=500)
            do("wheel", by=12)
            time.sleep(1)
            if do("since") > .02:
                do("shot", name=tag + "-more")
        check(user("pgrep", "-x", "cosmic-settings")[0] == 0, f"Settings is still open after all pages, {memory_of(first)} MB")
        for line in dict.fromkeys(words_of(first)):
            say("    ", line[:300])
    if PART == "files":
        user("mkdir", "-p", HOME + "/Documents/try")
        for name in urllib.request.urlopen("http://10.0.2.2:8000/samples/list.txt").read().decode().split("\n"):
            if name:
                user("curl", "-sSf", "-o", HOME + "/Documents/try/" + name, "http://10.0.2.2:8000/samples/" + name)
        for path in sorted(glob.glob(HOME + "/Documents/try/*")):
            kind = user("xdg-mime", "query", "filetype", path)[1]
            app = user("xdg-mime", "query", "default", kind)[1]
            name = os.path.basename(path)
            say("  ", name, "|", kind, "|", app or "NO APP FOR IT")
            close(try_out("file-" + name.replace(".", "-"), f"gio open '{path}'", seconds=30))
    if PART == "use":
        exec(urllib.request.urlopen("http://10.0.2.2:8000/test-use.py").read().decode(), globals())
    crashed = subprocess.run("coredumpctl --no-legend list", shell=True, capture_output=True, text=True).stdout.strip()
    check(not crashed, "no program crashed " + crashed)
    say(subprocess.run("journalctl -b --no-pager -o short-monotonic | grep -iE 'panicked|segfault' | tail -30; systemctl --failed --no-legend --plain", shell=True, capture_output=True, text=True).stdout)


try:
    main()
except Exception as e:
    import traceback
    traceback.print_exc()
    check(False, f"the test itself: {e!r}")
say("@@ APPS-END")
