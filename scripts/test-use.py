"""The parts of test-apps.py that use the apps instead of only opening them: apps-use:text, :files, :media, :others, :plan,
:store, :panel, :backup. Runs inside test-apps.py, so everything defined there is known here."""


def ask(app, action, _path="/org/ultima/AppAutomation", **params):
    """An app does what the assistant could ask it to do."""
    code, out, err = user("busctl", "--user", "--json=short", "call", app, _path, "org.ultima.AppAutomation", "ExecuteAction", "ss", action, json.dumps(params))
    if code:
        return {"ok": False, "message": err}
    return json.loads(json.loads(out)["data"][0])


def shot(name):
    do("shot", name=name)


def read(path):
    try:
        return open(path, encoding="utf-8", errors="replace").read()
    except OSError:
        return ""


def put(path, text):
    user("mkdir", "-p", os.path.dirname(path))
    subprocess.run(["runuser", "-u", WHO.pw_name, "--", "tee", path], input=text, text=True, stdout=subprocess.DEVNULL)


def samples(folder, *names):
    user("mkdir", "-p", f"{HOME}/{folder}")
    for n in names:
        user("curl", "-sSf", "-o", f"{HOME}/{folder}/{n}", f"http://10.0.2.2:8000/samples/{n}")


def window(name, cmd, seconds=40, settle=3):
    return try_out(name, cmd, seconds, settle)


def playing():
    """Who sends sound to the speakers right now?"""
    out = user("pactl", "--format=json", "list", "sink-inputs")[1]
    return [i["properties"].get("application.name", "?") for i in json.loads(out or "[]") if not i.get("corked")]


def text():
    u = window("editor", "cosmic-edit")
    write("Hello from the test\nSecond line")
    keys("ctrl s", 3)
    shot("editor-save")
    keys("ctrl a", 1)
    write("written.txt\n", 3)
    shot("editor-saved")
    found = glob.glob(HOME + "/**/written.txt", recursive=True)
    check(found and "Second line" in read(found[0]), f"Text Editor: a new text is saved {found}")
    keys("ctrl f", 2)
    shot("editor-find")
    close(u)
    put(HOME + "/Documents/old.txt", "old line\n")
    u = window("editor-file", f"gio open {HOME}/Documents/old.txt")
    write("new ")
    keys("ctrl s", 2)
    check(read(HOME + "/Documents/old.txt").startswith("new old line"), f"Text Editor: a changed text is saved {read(HOME + '/Documents/old.txt')!r}")
    close(u)
    u = window("terminal", "cosmic-term")
    write("echo works > term.txt\n", 2)
    check(read(HOME + "/term.txt").strip() == "works", "Terminal: a command runs")
    close(u)
    user("rm", "-rf", HOME + "/Pictures/Screenshots")
    if "XDG_CURRENT_DESKTOP=COSMIC" not in user("systemctl", "--user", "show-environment")[1]:
        check(False, "login services know that this is COSMIC")
        user("systemctl", "--user", "set-environment", "XDG_CURRENT_DESKTOP=COSMIC")
        user("systemctl", "--user", "restart", "xdg-desktop-portal")
        time.sleep(3)
    begin("cosmic-screenshot")
    time.sleep(5)
    shot("screenshot")
    keys("ret", 4)
    shot("screenshot-taken")
    pictures = glob.glob(HOME + "/Pictures/**/*.png", recursive=True)
    check(bool(pictures), f"Screenshot: a picture is saved {pictures}")
    keys("esc", 2)
    keys("print", 5)
    shot("print-key")
    keys("esc", 2)
    code, out, err = user("timeout", "15", "busctl", "--user", "introspect", "org.freedesktop.portal.Desktop", "/org/freedesktop/portal/desktop")
    has = [n for n in ("Screenshot", "ScreenCast", "RemoteDesktop", "FileChooser", "OpenURI", "Settings") if f"org.freedesktop.portal.{n} " in out]
    check(len(has) == 6, f"apps in boxes may ask for: {has}")


def others():
    """Firefox, Ark, System Monitor, Disks, Proto-link, the assistant and a Windows program."""
    samples("Downloads", "page.html", "archive.zip", "archive.7z", "archive.tar.gz", "program.exe", "invoice.pdf", "letter.docx", "budget.xlsx")
    u = window("firefox-page", f"firefox --new-window https://example.org", settle=12)
    check(memory_of(u) > 0, f"Firefox: opens a page, {memory_of(u)} MB")
    close(u)
    for f in "archive.zip", "archive.7z", "archive.tar.gz":
        out = f"{HOME}/Downloads/out-{f[8:]}"
        user("mkdir", "-p", out)
        code, o, e = user("env", "QT_QPA_PLATFORM=wayland", "timeout", "30", "ark", "--batch", "-o", out, f"{HOME}/Downloads/{f}")
        check(os.path.exists(out + "/todo.txt"), f"Ark: unpacks {f} {os.listdir(out)} {(o + e)[-200:]}")
    u = window("ark-zip", f"gio open {HOME}/Downloads/archive.zip")
    close(u)
    busy = begin("exec -a busy-program sleep 500")
    u = window("monitor", "gio launch $(ls /usr/share/applications/*onitor*.desktop | head -1)", settle=6)
    write("sleep", 3)
    shot("monitor-search")
    close(u)
    close(busy)
    u = window("disks", "gio launch $(ls /usr/share/applications/*isk*tility*.desktop /usr/share/applications/*isks*.desktop 2>/dev/null | head -1)", settle=5)
    close(u)
    u = window("proto-link", "gio launch $(ls /usr/share/applications/*omebound*.desktop | head -1)", settle=8)
    close(u)
    u = window("assistant", "ultima-assistant", settle=5)
    write("What is seven times eight\n", 50)
    shot("assistant-answer")
    close(u)
    u = window("windows-program", f"gio open {HOME}/Downloads/program.exe", settle=8)
    keys("esc", 2)
    close(u)
    u = window("bottles", "gio launch $(ls /usr/share/applications/*ottles*.desktop | head -1)", settle=15)
    shot("bottles-later")
    close(u)


def files():
    for n in "a.txt", "b.txt":
        put(f"{HOME}/Documents/{n}", n + "\n")
    there = lambda: sorted(os.listdir(HOME + "/Documents"))
    u = window("files", f"cosmic-files {HOME}/Documents")
    click(560, 155)
    shot("files-chosen")
    keys("f2", 2)
    shot("files-rename")
    keys("ctrl a", 1)
    write("renamed.txt\n", 2)
    check(there() == ["b.txt", "renamed.txt"], f"Files: renames {there()}")
    click(560, 155)
    keys("ctrl c", 1)
    keys("ctrl v", 3)
    check(len(there()) == 3, f"Files: copies {there()}")
    shot("files-copied")
    keys("ctrl shift n", 2)
    shot("files-folder")
    write("neu\n", 2)
    check("neu" in there(), f"Files: makes a folder {there()}")
    click(560, 155)
    do("button", x=560, y=155, button="right")
    time.sleep(2)
    shot("files-menu")
    keys("esc", 1)
    before = there()
    click(560, 220)
    keys("delete", 3)
    shot("files-deleted")
    trash = glob.glob(HOME + "/.local/share/Trash/files/*")
    check(len(there()) == len(before) - 1 and len(trash) == 1, f"Files: moves to the trash {there()} {trash}")
    keys("ctrl z", 3)
    check(len(there()) == len(before), f"Files: takes the deletion back {there()}")
    keys("ctrl f", 2)
    write("renam", 3)
    shot("files-search")
    close(u)
    user("gio", "trash", HOME + "/Documents/b.txt")
    u = window("trash", "gio open trash:///")
    close(u)
    answer = ask("org.ultima.Files", "open_path", path=HOME)
    say("  open_path without a window:", answer)


def media():
    samples("Music", "song.mp3", "song.flac", "song.ogg", "song.wav", "song.m4a")
    samples("Videos", "video-h264.mp4", "video-h265.mkv", "video-vp9.webm", "video-old.avi")
    samples("Pictures", "picture.png", "picture.jpg", "picture.webp", "iphone.heic", "sideways.jpg")
    for f in "song.mp3", "song.flac", "song.ogg", "song.wav", "song.m4a":
        u = window("music-" + f.replace(".", "-"), f"gio open {HOME}/Music/{f}")
        check(bool(playing()), f"Music: {f} is heard {playing()}")
        if f == "song.mp3":
            say("  now playing:", ask("org.ultima.Music", "get_now_playing", "/org/ultima/Music"))
            say("  pause:", ask("org.ultima.Music", "pause", "/org/ultima/Music"))
            time.sleep(1)
            check(not playing(), f"Music: pause {playing()}")
        close(u)
    for f in "video-h264.mp4", "video-h265.mkv", "video-vp9.webm", "video-old.avi":
        u = window(f.replace(".", "-"), f"gio open {HOME}/Videos/{f}", settle=2)
        do("mark")
        time.sleep(1.5)
        moved, heard = do("since"), playing()
        check(moved > .001 and bool(heard), f"Player: {f}: the picture moves ({moved:.3f}), sound {heard}")
        close(u)
    u = window("photos", "ultima-photos", settle=6)
    do("mark")
    do("button", x=536, y=360, times=2)
    time.sleep(3)
    shot("photos-large")
    moved = do("since")
    check(moved > .05, f"Photos: a click on a photo shows it large ({moved:.3f})")
    close(u)
    u = window("picture-from-files", f"gio open {HOME}/Pictures/picture.jpg")
    keys("right", 2)
    shot("picture-next")
    close(u)
    for f in "iphone.heic", "sideways.jpg":
        close(window("picture-" + f.split(".")[0], f"gio open {HOME}/Pictures/{f}", settle=6))


def plan():
    import datetime
    now = datetime.datetime.now().astimezone()
    soon = now.replace(hour=20, minute=0, second=0, microsecond=0)
    u = window("calendar", "ultima-calendar", settle=6)
    r = ask("org.ultima.Calendar", "create_event", summary="Dentist visit", start=soon.isoformat(), end=(soon + datetime.timedelta(hours=1)).isoformat())
    say("  ", r)
    time.sleep(4)
    shot("calendar-event")
    listed = ask("org.ultima.Calendar", "list_events")
    check("Dentist" in json.dumps(listed), f"Calendar: an event is kept {json.dumps(listed)[:200]}")
    ask("org.ultima.Calendar", "new_event")
    time.sleep(2)
    shot("calendar-new")
    close(u)
    click(1169, 771)
    shot("clock-popup")
    keys("esc")
    click(1248, 771)
    shot("hub")
    keys("esc")
    u = window("clock", "ultima-clock")
    say("  timer:", ask("org.ultima.Clock", "timer.start", seconds=5, label="Tea"))
    time.sleep(8)
    shot("timer-rings")
    check(bool(playing()), f"Clock: the timer is heard {playing()}")
    close(u)
    t = datetime.datetime.now() + datetime.timedelta(minutes=2)
    u = window("clock-again", "ultima-clock")
    say("  alarm:", ask("org.ultima.Clock", "alarms.add", hour=t.hour, minute=t.minute, label="Wake up"))
    time.sleep(2)
    shot("alarm-set")
    close(u)
    while datetime.datetime.now() < t.replace(second=6):
        time.sleep(1)
    shot("alarm-rings")
    check(bool(playing()), f"Clock: an alarm rings with the window closed {playing()}")


def store():
    began = time.time()
    u = window("store", "ultima-store")
    for s in 10, 30:
        while time.time() - began < s:
            time.sleep(1)
        shot(f"store-{s:03d}")
    say("  ", ask("org.ultima.AppAutomation.Store", "store.search", query="calculator"))
    time.sleep(6)
    shot("store-search")
    say("  ", ask("org.ultima.AppAutomation.Store", "store.list_updates"))
    say("  ", ask("org.ultima.AppAutomation.Store", "store.open_page", page="installed"))
    time.sleep(4)
    shot("store-installed")
    say("  ", ask("org.ultima.AppAutomation.Store", "store.show_app", app_id="com.github.finefindus.eyedropper"))
    time.sleep(4)
    shot("store-app")
    click(390, 248)      # Install
    time.sleep(3)
    shot("store-installing")
    for _ in range(60):
        time.sleep(5)
        there = user("flatpak", "list", "--app", "--columns=application")[1]
        if "eyedropper" in there:
            break
    shot("store-after-install")
    click(390, 248)      # Open
    time.sleep(6)
    shot("store-opened")
    say(subprocess.run(["python3", "-c", """
import glob, gzip, re
for f in glob.glob("/var/lib/flatpak/appstream/flathub/*/active/appstream.xml.gz") + glob.glob("/home/*/.local/share/flatpak/appstream/flathub/*/active/appstream.xml.gz"):
    text = gzip.open(f, "rt").read()
    for app in "org.mozilla.firefox", "org.gimp.GIMP", "com.slack.Slack":
        m = re.search("<id>" + re.escape(app) + "</id>.*?</component>", text, re.S)
        print(app, re.findall("<icon.*?</icon>", m[0]) if m else "is not in the list", glob.glob(f.rsplit("/", 1)[0] + "/icons/*/*" + app + "*"))
"""], capture_output=True, text=True).stdout)
    say("  shops:", user("flatpak", "remotes")[1])
    check("eyedropper" in there, f"Store: installs an app {there.split()}")
    code, out, err = user("flatpak", "run", "com.github.finefindus.eyedropper", "--version")
    say("  the installed app says:", code, out, err[:200])
    close(u)
    if "eyedropper" in there:
        close(window("installed-app", "gio launch /var/lib/flatpak/exports/share/applications/com.github.finefindus.eyedropper.desktop"))
        user("flatpak", "uninstall", "-y", "--noninteractive", "com.github.finefindus.eyedropper", seconds=90)
        check("eyedropper" not in user("flatpak", "list", "--app", "--columns=application")[1], "Store: the app can be removed again")
    if WHO.pw_name != "liveuser":
        lock()


def panel():
    places = {"start": 31, "windows": 100, "downloads": 916, "trash": 985, "controls": 1070, "clock": 1169, "hub": 1248}
    for name, x in places.items():
        do("desktop")
        click(x, 771)
        shot("panel-" + name)
        opened = do("look")
        keys("esc", 2)
        check(opened > .01, f"taskbar: {name} opens ({opened:.3f})")
        left = do("look")
        check(left < .02 or name == "trash", f"taskbar: Esc closes {name} ({left:.3f})")
        if left >= .02:
            keys("alt f4", 2)
    do("desktop")
    keys("meta_l", 3)
    shot("windows-key")
    check(do("look") > .05, "the Windows key opens the Start menu")
    write("terminal", 3)
    shot("windows-key-typed")
    keys("ret", 4)
    shot("start-opened")
    check(user("pgrep", "-x", "cosmic-term")[0] == 0, "Start menu: Enter opens the app that was typed")
    user("pkill", "-x", "cosmic-term")
    time.sleep(2)
    user("notify-send", "-a", "Test", "Hello", "A message for The Hub")
    time.sleep(2)
    shot("notification")
    time.sleep(8)
    click(1248, 771)
    shot("hub-message")
    keys("esc")
    a, b = begin("cosmic-edit"), None
    time.sleep(4)
    b = begin("ultima-clock")
    time.sleep(4)
    keys("alt tab", 1)
    shot("alt-tab")
    time.sleep(2)
    click(100, 771)
    shot("task-view")
    keys("esc")
    close(b)
    close(a)

    # What people press on Windows
    do("desktop")
    for press, program in ("meta_l e", "cosmic-files[ ]+[/f]"), ("meta_l i", "cosmic-setting[s]$"), ("ctrl shift esc", "cosmic-monito[r]"):
        running = lambda: user("pgrep", "-f", program)[1].split()
        before = running()
        keys(press, 5)
        shot("press-" + press.replace(" ", "-"))
        new = set(running()) - set(before)
        check(new, f"{press} starts {program}")
        if press == "meta_l e":
            for side in "left", "right", "up", "down":
                keys("meta_l " + side, 2)
                shot("window-" + side)
        for pid in new:
            user("kill", pid)
        time.sleep(1)

def overview():
    """The overview again and again, with windows that open and close meanwhile: nothing may crash."""
    desktop = lambda: user("pgrep", "-x", "cosmic-comp")[1].split()
    first, end, n = desktop(), time.time() + 420, 0
    say("  the desktop runs with:", subprocess.run("tr \"\\\\0\" \"\\\\n\" < /proc/$(pgrep -ox cosmic-comp)/environ | grep -E \"^(LP_|GALLIUM|COSMIC_DISABLE)\"", shell=True, capture_output=True, text=True).stdout)
    while time.time() < end and desktop() == first:
        how = n % 4
        opened = [begin("cosmic-edit"), begin("ultima-clock")]
        time.sleep(.3 if how == 3 else 3)
        click(100, 771, .4 if how == 2 else 2)
        if how == 1:
            for p in opened:
                close(p)
        keys("esc", .2 if how == 2 else 1)
        for p in opened:
            close(p)
        n += 1
    alive = desktop() == first
    say("  rounds:", n, "last kind:", (n - 1) % 4)
    if not alive:
        time.sleep(8)
        say(subprocess.run("coredumpctl info --no-pager cosmic-comp | cut -c1-160 | head -150; journalctl -b --no-pager -o short-monotonic _COMM=cosmic-comp | tail -25", shell=True, capture_output=True, text=True).stdout)
    check(alive, f"the desktop survives {n} rounds of the overview")


def kept():
    """Everything Settings could have written down."""
    found = {}
    for top in HOME + "/.config", HOME + "/.local/state", HOME + "/.local/share/ultima", "/var/lib/ultima", "/etc/systemd", "/etc/firewalld":
        for folder, _, files in os.walk(top):
            if not re.search("mozilla|dconf|chromium|pulse|/session", folder):
                for f in files:
                    found[folder + "/" + f] = read(folder + "/" + f)[:3000]
    for name, cmd in {"zone of the firewall": "firewall-cmd --get-default-zone", "time zone": "readlink /etc/localtime", "power": "tuned-adm active",
                      "language": "cat /etc/locale.conf", "people": "cut -d: -f1 /etc/passwd", "zoom": "gsettings get org.gnome.desktop.interface text-scaling-factor"}.items():
        found[name] = subprocess.run(cmd, shell=True, capture_output=True, text=True).stdout
    return found


def settings():
    """Presses real switches in Settings and looks at what they write down, and at the screen."""
    u = window("settings", "cosmic-settings")

    def go(page):
        user("timeout", "20", "cosmic-settings", *page.split())
        time.sleep(3)

    def press(what, *points, back=(), look=0):
        """Clicks and says what is different afterwards. back = clicks that undo it."""
        name = re.sub(r"\W+", "-", what.lower())
        before = kept()
        do("mark")
        for p in points:
            if p == "":
                shot("menu-" + name)
            elif isinstance(p, str):
                write(p, 2)
            else:
                click(*p, 2)
        time.sleep(2)
        shot("set-" + name)
        moved, after = do("since"), kept()
        new = [f"{k.replace(HOME, '~')} = {after.get(k, 'gone')[-90:]!r}" for k in {**before, **after} if before.get(k) != after.get(k)]
        check(bool(new) and moved >= look, f"Settings: {what}: {'; '.join(new)[:420] or 'nothing was written down'} (screen {moved:.2f})")
        for p in back:
            click(*p, 2)
        if back:
            time.sleep(1.5)
            now = kept()
            # Switched off again is as good as never touched; the search index changes on its own.
            same = lambda k: re.sub(r'[,\s]*"\w+": (false|true)', "", str(now.get(k))) == re.sub(r'[,\s]*"\w+": (false|true)', "", str(before.get(k))) if k.endswith("ultima/settings.json") else lines(now.get(k)) == lines(before.get(k))
            lines = lambda text: sorted(str(text).split())
            left = [k.replace(HOME, "~") for k in after if not same(k) and before.get(k) and not re.search("/themes/|CosmicTheme|/search/", k)]
            for k in left:
                say("  ", k, "before:", str(before.get(k.replace("~", HOME)))[:700], "now:", str(now.get(k.replace("~", HOME)))[:700])
            check(not left, f"Settings: {what}: back again {left[:4]}")

    def choose(what, x, y, n):
        """Opens a menu and takes the n-th choice in it."""
        press(what, (x, y), "", (x, y + 38 + 36 * n))
        keys("esc", .5)

    go("open system-sounds")
    press("start-up sounds off", (1053, 203), back=[(1053, 203)])
    go("open notifications")
    press("do not disturb", (1050, 177), back=[(1050, 177)])
    go("appearance")
    press("light colours", (1003, 255), back=[(850, 255)], look=.2)
    go("mouse")
    press("natural scrolling", (1050, 519), back=[(1050, 519)])
    go("panel")
    press("hide the panel", (1051, 228), back=[(1051, 228)])
    go("window-management")
    choose("windows key", 1000, 227, 1)
    choose("windows key back", 1000, 227, 0)
    go("open start-menu")
    press("start menu without search", (1051, 205), back=[(1051, 205)])
    go("open assistant")
    press("AI off", (1051, 203))
    time.sleep(4)
    press("AI on", (1051, 203))
    time.sleep(4)
    go("open ai-internet")
    press("assistant may use the internet", (1051, 203), back=[(1051, 203)])
    go("open file-search")
    press("search in pictures off", (1051, 278), back=[(1051, 278)])
    go("accessibility")
    press("high contrast", (1051, 326), back=[(1051, 326)])
    press("invert colours", (1051, 372), back=[(1051, 372)], look=.2)
    press("colour filter", (1051, 421), back=[(1051, 421)])
    go("accessibility-osk")
    press("screen keyboard", (1051, 197), back=[(1051, 197)])
    go("power")
    press("save battery", (484, 232))
    go("date-time")
    press("12-hour clock", (1049, 437), back=[(1049, 437)])
    click(1000, 337, 2)
    write("bratislava", 2)
    shot("set-time-zone")
    click(880, 248, 4)
    shot("set-time-zone-chosen")
    zone = subprocess.run("timedatectl show -P Timezone", shell=True, capture_output=True, text=True).stdout.strip()
    check(zone == "Europe/Bratislava", f"Settings: the time zone is {zone}")
    say("  ", subprocess.run("timedatectl | head -4", shell=True, capture_output=True, text=True).stdout)
    go("open firewall")
    choose("firewall menu", 907, 203, 1)
    time.sleep(2)
    shot("set-firewall-chosen")
    say("   zone", subprocess.run("firewall-cmd --get-default-zone", shell=True, capture_output=True, text=True).stdout)
    go("open proxy")
    choose("private dns menu", 1040, 340, 1)
    time.sleep(3)
    shot("set-dns-chosen")
    say("   dns", subprocess.run("resolvectl dns; resolvectl query example.org | tail -3; cat /etc/systemd/resolved.conf.d/*", shell=True, capture_output=True, text=True).stdout)
    go("keyboard")
    click(1027, 276, 2)
    write("slovak", 2)
    shot("set-add-a-keyboard")
    click(1060, 328, 3)
    shot("set-keyboard-chosen")
    layouts = read(HOME + "/.config/cosmic/com.system76.CosmicComp/v1/xkb_config")
    check("sk" in layouts, f"Settings: a Slovak keyboard is added {layouts[:300]}")
    go("users")
    do("mark")
    click(1054, 253, 3)
    shot("set-add-a-person")
    check(do("since") > .02, "Settings: the question for a new person opens")
    go("open reading-aloud")
    click(881, 348, 1)
    write("Good morning", 1)
    click(1038, 348, 3)
    shot("set-reading-aloud")
    heard = []
    for _ in range(20):
        heard = heard or playing()
        time.sleep(.4)
    check(bool(heard), f"Settings: reading aloud makes a sound {heard}")
    write("start menu", 3)
    shot("set-search")
    keys("esc", 1)
    go("wallpaper")
    press("another wallpaper", (775, 685), look=.1)
    go("open theme-packs")
    choose("theme menu", 1006, 203, 1)
    time.sleep(3)
    shot("set-theme-chosen")
    keys("esc", 1)
    click(1032, 327, 5)
    shot("set-theme-restored")
    go("displays")          # last: afterwards everything is somewhere else on the screen
    choose("bigger picture menu", 1035, 307, 1)
    time.sleep(3)
    shot("set-scale-chosen")
    say("  ", user("cosmic-randr", "list")[1][:600])
    check(user("pgrep", "-x", "cosmic-settings")[0] == 0, "Settings is still open after all switches")
    close(u)


def helping():
    """Remote help: it starts from Settings, and a helper sees the screen, clicks and types."""
    import socket, struct
    u = window("remote-help", "cosmic-settings open remote-help", settle=5)
    click(1043, 210, 8)
    shot("remote-help-on")
    door = subprocess.run("ss -ltn | grep 5900; firewall-cmd --list-services", shell=True, capture_output=True, text=True).stdout
    check(":5900" in door and "vnc-server" in door, f"Remote help: it is on and the firewall lets the helper in {door!r}")
    # The sentence with the password is above it now.
    for y in 272, 293, 314, 336:
        if user("pgrep", "-x", "wayvnc")[0] == 0:
            click(1043, y, 4)
    shot("remote-help-off")
    check(user("pgrep", "-x", "wayvnc")[0] != 0, "Remote help: Stop ends it")
    close(u)
    subprocess.run("pkill -x wayvnc", shell=True)
    time.sleep(1)
    v = begin("wayvnc 127.0.0.1 5901 2> ~/wayvnc.txt")
    time.sleep(3)
    try:
        s = socket.create_connection(("127.0.0.1", 5901), 10)
        s.settimeout(20)

        def get(n):
            data = b""
            while len(data) < n:
                more = s.recv(n - len(data))
                if not more:
                    raise OSError("the connection ended")
                data += more
            return data

        s.sendall(get(12))
        kinds = get(get(1)[0])
        s.sendall(bytes([1]))
        get(4)
        s.sendall(bytes([1]))
        w, h = struct.unpack(">HH", get(4))
        get(struct.unpack(">I", get(20)[16:])[0])
        s.sendall(struct.pack(">BBH", 2, 0, 1) + struct.pack(">i", 0))
        colours, pictures, end = set(), 0, time.time() + 25
        while len(colours) < 50 and time.time() < end:      # the first picture may still be empty
            s.sendall(struct.pack(">BBHHHH", 3, 0, 0, 0, w, h))
            kind = get(1)[0]
            if kind == 0:
                for _ in range(struct.unpack(">H", get(3)[1:])[0]):
                    _, _, rw, rh, how = struct.unpack(">HHHHi", get(12))
                    colours |= set(struct.iter_unpack("4s", get(rw * rh * 4))) if how == 0 else set()
                pictures += 1
            elif kind == 3:
                get(struct.unpack(">I", get(7)[3:])[0])
            time.sleep(1)
        check(len(colours) > 50, f"Remote help: the helper sees the screen {w}x{h}, {len(colours)} colours after {pictures} pictures {read(HOME + '/wayvnc.txt')[-600:]}")
        do("mark")
        for mask in 0, 1, 0:
            s.sendall(struct.pack(">BBHH", 5, mask, 24, 776))
            time.sleep(.3)
        time.sleep(3)
        shot("remote-help-click")
        check(do("since") > .05, "Remote help: a click of the helper opens the Start menu")
        for c in "calc":
            for down in 1, 0:
                s.sendall(struct.pack(">BBHI", 4, down, 0, ord(c)))
                time.sleep(.05)
        time.sleep(3)
        shot("remote-help-typed")
        s.close()
    except OSError as e:
        check(False, f"Remote help: the helper connects: {e} {read(HOME + '/wayvnc.txt')[-900:]}")
    close(v)
    keys("esc", 1)


def closing():
    """Every app is opened and closed again and again, with Alt+F4 and with the X in its corner. None may crash."""
    apps = ["ultima-clock", "ultima-photos", "ultima-music", "ultima-calendar", "ultima-backup", "cosmic-files", "ultima-store", "cosmic-settings",
            "cosmic-player", "ultima-assistant", "ultima-welcome", "cosmic-edit", "cosmic-term"]
    dumps = lambda: subprocess.run("coredumpctl list --no-legend --no-pager 2>/dev/null | wc -l", shell=True, capture_output=True, text=True).stdout.strip()
    seen, end, n = {}, time.time() + 900, 0
    while time.time() < end:
        for app in apps:
            for how in "alt+f4", "x":
                before, p, t = int(dumps()), begin(app), time.time()
                while time.time() - t < 15 and do("look") < .02:
                    time.sleep(.2)
                time.sleep(.4 + n % 3)
                if how == "x":
                    keys("meta_l m", 1)
                    if n == 0:
                        shot("closing-" + app)
                    click(1255, 24, 1)
                else:
                    keys("alt f4", 1)
                time.sleep(1)
                a = seen.setdefault((app, how), [0, 0, 0])
                a[0] += 1
                a[1] += user("systemctl", "--user", "is-active", p)[1] == "active"
                close(p)
                a[2] += int(dumps()) - before
        n += 1
    for (app, how), (tries, still, crashes) in sorted(seen.items()):
        check(crashes == 0, f"{app} closed {tries} times with {how}, {crashes} crashes, {still} times still open")
    say(subprocess.run("coredumpctl info --no-pager -1 2>/dev/null | grep -v Module | cut -c1-150 | head -170", shell=True, capture_output=True, text=True).stdout)


def again(how="gapplication launch org.gnome.DiskUtility", times=80):
    """Disks once did not open: gio launch ends before its request has left. The assistant uses gapplication instead."""
    good = 0
    for n in range(times):
        if n % 2:           # as if the PC had just started
            subprocess.run(["systemctl", "stop", "udisks2"])
            open("/proc/sys/vm/drop_caches", "w").write("3")
        unit, t = begin(how), time.time()
        while time.time() - t < 20 and do("look") < .02:
            time.sleep(.3)
        if do("look") >= .02:
            good += 1
        else:
            shot(f"no-disks-{n}")
            say(f"@@ NO WINDOW {n}", subprocess.run("journalctl -b --no-pager --since -30s | grep -v audit | tail -40", shell=True, capture_output=True, text=True).stdout)
        close(unit)
        subprocess.run(["pkill", "-x", "gnome-disks"])
        time.sleep(1)
    check(good == times, f"Disks opens every time ({good} of {times}, {how})")


def again_menu():
    again("exec gnome-disks")           # the Start menu runs the Exec line


def android():
    """Tinydroid: does it start on ProtOS, which Android apps open, and what do they need?"""
    web, td = "http://10.0.2.2:8000/android/", HOME + "/td"
    version = urllib.request.urlopen(web + "version").read().decode().strip()
    user("mkdir", "-p", td)
    r = user("sh", "-c", f"cd {td} && curl -sSf {web}tinydroid.tar.xz | tar xJ --strip-components=1; curl -sSf -o adb {web}adb; chmod +x adb; ls; du -sh .", seconds=120)
    say("@@ VERSION", version, r)
    apps = [l.split("|") for l in urllib.request.urlopen(web + "apps").read().decode().split("\n") if l]

    def ours():
        out = subprocess.run(["pgrep", "-f", "^[^ ]*tinydroid( |$)"], capture_output=True, text=True).stdout
        return [int(p) for p in out.split()]

    def memory(names=None):
        total = 0
        for p in names or ours():
            m = re.search(r"^Pss: +(\d+)", read(f"/proc/{p}/smaps_rollup"), re.M)
            total += int(m[1]) if m else 0
        return total // 1024

    def seconds():
        s = 0
        for p in ours():
            f = read(f"/proc/{p}/stat").rpartition(")")[2].split()
            s += (int(f[11]) + int(f[12])) / 100 if f else 0
        return s

    def free():
        return int(re.search(r"MemAvailable: +(\d+)", read("/proc/meminfo"))[1]) // 1024

    def adb(*w, seconds=60):
        return user(td + "/adb", "-s", "localhost:5555", *w, seconds=seconds)

    before = free()
    quiet = "--no-stats" if version >= "v0.11.4" else ""
    server = begin(f"cd {td} && ./tinydroid --serve 8080 --net --adb {quiet} --share {HOME}/Videos > {HOME}/td.log 2>&1")
    t = time.time()
    while time.time() - t < 60 and user("curl", "-sf", "-o", "/dev/null", "http://localhost:8080")[0]:
        time.sleep(.5)
    check(time.time() - t < 60, f"Android: Tinydroid starts ({time.time() - t:.1f} s)")
    say(read(HOME + "/td.log")[-1500:])
    page = begin("firefox --no-remote --profile $(mktemp -d) --kiosk http://localhost:8080")
    time.sleep(15)
    shot("android-home")
    keys("ret", 2)
    shot("android-home-2")
    say(f"@@ HOME {memory()} MB, free before {before} MB, now {free()} MB with Firefox as its window")
    say(user(td + "/adb", "connect", "localhost:5555"))
    for package, activity, code, size in apps:
        user("curl", "-sSf", "-o", td + "/a.apk", web + package + ".apk", seconds=120)
        t = time.time()
        r = adb("install", "-r", td + "/a.apk", seconds=240)
        say(f"@@ INSTALL {package} {code} {int(size) >> 20} MB: {time.time() - t:.1f} s {r[1][-120:]} {r[2][-200:]}")
    user("rm", "-f", td + "/a.apk")
    shot("android-installed")
    begin(f"timeout 3000 {td}/adb -s localhost:5555 logcat > {HOME}/logcat.txt 2>&1")
    good = 0
    extra = {"org.videolan.vlc": "-a android.intent.action.VIEW -t video/mp4 -d file:///sdcard/Movies/film.mp4 -n org.videolan.vlc/org.videolan.vlc.gui.video.VideoPlayerActivity",
             "org.mozilla.fennec_fdroid": "-a android.intent.action.VIEW -d https://en.wikipedia.org/wiki/Bratislava -n org.mozilla.fennec_fdroid/org.mozilla.fenix.IntentReceiverActivity"}
    user("sh", "-c", f"mkdir -p ~/Videos; curl -sSf -o ~/Videos/film.mp4 http://10.0.2.2:8000/android/film.mp4")
    say(adb("shell", "mkdir", "-p", "/sdcard/Movies"), adb("push", HOME + "/Videos/film.mp4", "/sdcard/Movies/film.mp4"))
    for package, activity, code, size in apps:
        name = package.split(".")[-1]
        seen = len(read(HOME + "/logcat.txt"))
        for turn, how in enumerate([f"-n {package}/{activity}"] + ([extra[package]] if package in extra else [])):
            t, c = time.time(), seconds()
            r = adb("shell", "am start -W " + how, seconds=60)
            took = time.time() - t
            time.sleep(4)
            shot(f"android-{name}-{turn}-a")
            time.sleep(14)
            shot(f"android-{name}-{turn}-b")
            click(640, 420, 1)
            time.sleep(4)
            shot(f"android-{name}-{turn}-c")
            top = adb("shell", "dumpsys activity activities | grep -iE 'resumed' | head -2")[1]
            sound = playing()
            say(f"@@ APP {name}/{turn}: start {took:.1f} s, {memory()} MB, processor {seconds() - c:.0f} s of {time.time() - t:.0f}, free {free()} MB, sound {sound}, front {top.strip()[:160]}, {r[1][-200:]!r} {r[2][-200:]!r}")
        log = read(HOME + "/logcat.txt")[seen:]
        bad = [l for l in log.splitlines() if re.search(r"FATAL EXCEPTION|Fatal signal|has died|ANR in|UnsatisfiedLink|panicked", l)]
        here = package in top
        good += here and not bad
        check(here and not bad, f"Android: {name} runs {bad[:3]}")
        for l in [l for l in log.splitlines() if " E " in l or "AndroidRuntime" in l][:14]:
            say("   ", l[:230])
        adb("shell", "am", "force-stop", package)
        time.sleep(1)
    say(f"@@ GOOD {good} of {len(apps)}")
    say("@@ LOG", read(HOME + "/td.log")[-3000:])
    say(subprocess.run("journalctl -b --no-pager -o cat | grep -iE 'avc: *denied|segfault|oom' | tail -8; swapon --show; free -m", shell=True, capture_output=True, text=True).stdout)
    say(user("du", "-sh", td)[1])
    close(page)
    close(server)


def saving():
    """On the installed system: a real backup to a USB drive, and a deleted file comes back out of it."""
    put(HOME + "/Documents/important.txt", "keep me\n")
    u = window("backup", "ultima-backup", settle=8)
    keys("meta_l up", 2)
    ask("org.ultima.Backup", "open_page", page="destinations")
    time.sleep(3)
    shot("saving-drives")
    for x, y in SAVING["choose"]:
        click(x, y, 4)
    time.sleep(5)
    ask("org.ultima.Backup", "open_page", page="backups")
    time.sleep(3)
    shot("saving-set-up")
    say("  passwords:", user("sh", "-c", "systemctl --user is-active oo7-daemon; busctl --user get-property org.freedesktop.secrets /org/freedesktop/secrets/collection/login org.freedesktop.Secret.Collection Locked; ls -la ~/.local/share/keyrings"))
    for x, y in SAVING["passwords"]:
        click(x, y)
        write("backup-secret-1")
    shot("saving-password")
    click(*SAVING["go"], 15)
    shot("saving-ready")
    say("  ", str(ask("org.ultima.Backup", "back_up_now")))
    for _ in range(24):
        time.sleep(5)
        state = str(ask("org.ultima.Backup", "get_status"))
        if re.search(r"last_success_unix.{1,6}[0-9]{6}", state):
            break
    say("  ", state[:900])
    shot("saving-done")
    check(re.search(r"last_success_unix.{1,6}[0-9]{6}", state), "Backup: a backup to the USB drive is made")
    user("rm", HOME + "/Documents/important.txt")
    ask("org.ultima.Backup", "open_page", page="dashboard")
    time.sleep(3)
    shot("saving-dashboard")
    click(*SAVING["browse"], 12)
    shot("saving-browse")
    there = glob.glob("/run/user/1000/ultima-backup/restore/**/important.txt", recursive=True) or user("sh", "-c", "find /run/user/1000/ultima-backup -name important.txt")[1].split()
    check(bool(there), f"Backup: the deleted file is in the backup {there}")
    say(user("sh", "-c", "secret-tool search --all service org.ultima.Backup 2>&1 | grep -v secret; ls /run/media/*/*")[1])
    close(u)
    new_password()


def kept_log():
    return subprocess.run("journalctl -b --no-pager -o cat _SYSTEMD_USER_UNIT=oo7-daemon.service | tail -25", shell=True, capture_output=True, text=True).stdout


def kept_open(password):
    """The store of kept passwords starts again, as at a login, and gets this password. Says what it then shows of them."""
    user("systemctl", "--user", "restart", "oo7-daemon")
    time.sleep(8)
    say("  ", kept_ask(0, "", password))
    time.sleep(2)
    got = user("timeout", "10", "secret-tool", "lookup", "service", "org.ultima.Backup")[1]
    keys("esc", 1)          # it may ask for the password in a window
    return got


def kept_ask(what, old, new):
    """Speaks to the store as the login does: 0 = open, 1 = change the password."""
    message = bytes([what]) + WHO.pw_name.encode() + b"\0"
    ends = [len(message), len(message) + len(old)]
    message += old.encode() + new.encode() + bytes(reversed(ends))
    message = len(message).to_bytes(4, "little") + message
    return user("python3", "-c", """import socket, sys
s = socket.socket(socket.AF_UNIX); s.settimeout(15); s.connect(sys.argv[1]); s.sendall(bytes.fromhex(sys.argv[2])); print(s.recv(500))""",
                f"/run/user/{WHO.pw_uid}/oo7-pam.sock", message.hex())


def new_password():
    """A new login password in Settings: the wrong old one is refused, and the kept passwords follow the new one."""
    wrong = subprocess.run("restorecon -nvR /etc; restorecon -nv /var/home /var/home/*", shell=True, capture_output=True, text=True).stdout
    check("Would relabel" not in wrong, "Installer: the account files and the home folder have their security labels " + wrong[:900])
    u = window("users", "cosmic-settings users", settle=5)
    click(1068, 204, 3)
    shot("password-page")
    click(*PASSWORD["change"], 3)
    shot("password-dialog")
    for old in "not-this-one", "protostest1":
        for (x, y), text in zip(PASSWORD["fields"], (old, "protostest2", "protostest2")):
            click(x, y)
            keys("ctrl a", 0.3)
            write(text)
        shot("password-typed-" + old[:3])
        click(*PASSWORD["save"], 6)
        shot("password-saved-" + old[:3])
    ask_right = "import subprocess,sys; sys.exit(subprocess.run(['/usr/sbin/unix_chkpwd','tester','nullok'],input=sys.argv[1].encode()+bytes(1)).returncode)"
    check(user("python3", "-c", ask_right, "protostest2")[0] == 0, "Settings: the login password is changed")
    say("  ", kept_log())
    check(kept_open("protostest1") == "", "Settings: the kept passwords no longer open with the old login password")
    check("backup-secret-1" in kept_open("protostest2"), "Settings: the kept passwords open with the new login password")
    click(*PASSWORD["change"], 3)
    for (x, y), text in zip(PASSWORD["fields"], ("protostest2", "password123", "password123")):
        click(x, y)
        write(text)
    click(*PASSWORD["save"], 6)
    shot("password-weak")
    check(user("python3", "-c", ask_right, "protostest2")[0] == 0, "Settings: a password that is easy to guess is not taken at once")
    click(*PASSWORD["save"], 6)
    shot("password-weak-again")
    write("protostest2")
    keys("ret", 6)
    shot("password-weak-taken")
    check(user("python3", "-c", ask_right, "password123")[0] == 0, "Settings: saved again, it is taken after all")
    close(u)


# Where to click on the page "You and other people" and in its dialog.
PASSWORD = {"change": (1001, 386), "fields": [(640, 304), (640, 380), (640, 456)], "save": (868, 528)}


# Where to click in the full window of Backup & Recovery.
SAVING = {"choose": [(1167, 165)], "passwords": [(600, 443), (600, 485)], "go": (350, 528), "browse": (480, 355)}


def windows():
    """Real Windows programs: an installer with a window, a program without one, a file saved in it."""
    for name in "npp.exe", "7z.exe", "putty.exe":
        user("curl", "-sSf", "--create-dirs", "-o", f"{HOME}/Downloads/{name}", f"http://10.0.2.2:8000/samples/windows/{name}")
    menu = HOME + "/.local/share/applications"
    u = window("windows-ask", f"gio open {HOME}/Downloads/npp.exe", settle=4)
    keys("esc", 1)
    close(u)
    busy = begin(f"ultima-winbox install-exe npp {HOME}/Downloads/npp.exe --name Notepad++ > {HOME}/npp.txt 2> {HOME}/npp.err")
    for n in range(14):
        time.sleep(8)
        shot(f"windows-install-{n:02d}")
        if n > 1:
            keys("ret", 1)
        if glob.glob(menu + "/ultima-winapp-npp*.desktop"):
            break
    time.sleep(6)
    shot("windows-installed")
    say("  ", read(HOME + "/npp.txt"), read(HOME + "/npp.err")[-1500:])
    for f in glob.glob(menu + "/ultima-winapp-*"):
        say("  ", f, read(f))
    check(glob.glob(menu + "/ultima-winapp-npp.desktop"), "Windows: Notepad++ is installed and in the menu")
    close(busy)
    subprocess.run("pkill -f [n]otepad", shell=True)
    time.sleep(3)
    do("desktop")
    click(24, 776, 4)
    write("notepad", 4)
    shot("windows-start-menu")
    keys("ret", 15)
    shot("windows-open")
    keys("ctrl n", 2)
    write("written in windows, with every letter where it belongs", 2)
    shot("windows-typed")
    keys("ctrl s", 4)
    shot("windows-save-as")
    click(541, 270, 3)          # "Documents" in the list at the side
    click(830, 591, 1)
    keys("ctrl a", .5)
    write("fromwindows.txt", 1)
    shot("windows-save")
    keys("ret", 4)
    shot("windows-saved")
    say(user("sh", "-c", "ls -la ~/.local/share/ultima/winapps/npp/prefix/drive_c/users/*/")[1])
    saved = user("sh", "-c", "find ~/Documents -name 'fromwindows*'; ls -la ~/Documents ~/Documents/*/")[1]
    check("fromwindows" in saved.split("total")[0], f"Windows: what is saved lands in Documents {saved[:600]}")
    text = user("sh", "-c", "cat ~/Documents/*/fromwindows*")[1]
    check(text == "written in windows, with every letter where it belongs", f"Windows: every typed letter arrives {text!r}")
    keys("alt f4", 3)
    say(user("systemctl", "--user", "--no-pager", "list-units", "app-ultima-bottle*")[1])
    begin(f"ultima-winbox install-exe putty {HOME}/Downloads/putty.exe --name PuTTY > {HOME}/putty.txt 2>&1")
    time.sleep(45)
    shot("windows-putty")
    keys("alt f4", 25)
    say("  ", read(HOME + "/putty.txt"))
    check(glob.glob(menu + "/ultima-winapp-putty.desktop"), "Windows: a program without installer is kept in the menu")
    shot("windows-end")
    say(user("sh", "-c", "du -sh ~/.local/share/ultima/winapps/*")[1])


def from_windows():
    """The disk of a real Windows is in the PC: its programs run from there, and its files open."""
    run = lambda c: (lambda r: (r.stdout + r.stderr).strip())(subprocess.run(c, shell=True, capture_output=True, text=True))
    windows, menu, apps = "/var/mnt/windows", HOME + "/.local/share/applications", HOME + "/.local/share/ultima/winapps"
    port = next((p for p in ("/usr/bin/ultima-port", "/usr/local/bin/ultima-port") if os.path.exists(p)), "ultima-port")
    part = run("blkid -L Windows")
    say(run(f"mkdir -p {windows}; mount -t ntfs3 -o ro,nosuid,nodev,uid={WHO.pw_uid},gid={WHO.pw_gid} {part} {windows}; findmnt {windows}; ls {windows}/Users"))
    before = run(f"sha256sum {part} | cut -c1-20")
    code, out, err = user(port, "scan", windows, "--json")
    check(code == 0, f"From Windows: the scan works {err[-500:]}")
    found = json.loads(out or '{"programs": []}')
    say(user(port, "link", windows))
    check("Anna" in user("sh", "-c", "cat ~/Documents/*/Letters/*")[1], "From Windows: a letter opens through the shortcut")
    u = window("from-windows-files", f"gio open '{HOME}/Documents/From Windows'", settle=5)
    close(u)

    def carry(start):
        name = next((p["name"] for p in found["programs"] if p["name"].startswith(start)), "")
        began = time.time()
        code, out, err = user(port, "carry", windows, "--program", name)
        slug = out.strip().split("\n")[-1]
        say("  ", name, "|", slug, "|", err[-900:], f"| {time.time() - began:.0f} s")
        entries = glob.glob(f"{menu}/ultima-winapp-{slug}*.desktop") if slug else []
        check(code == 0 and entries, f"From Windows: {name} is in the start menu {[os.path.basename(e) for e in entries]}")
        for e in entries:
            say("     ", read(e).replace("\n", " | "))
        say(run(f"du -sh {apps}/{slug}; cat {apps}/{slug}/from-windows.json; ls {apps}/{slug}/prefix/drive_c/users -la"))
        return slug

    def open_from_menu(word, tag, seconds=20):
        do("desktop")
        click(24, 776, 4)
        write(word, 4)
        shot(f"{tag}-menu")
        keys("ret", seconds)
        shot(f"{tag}-open")

    npp = carry("Notepad++")
    open_from_menu("notepad", "npp")
    keys("ctrl n", 2)
    write("a program from windows, read from the windows disk", 2)
    shot("npp-typed")
    say(run(f"find {apps}/{npp}/prefix/drive_c/users -name 'from-anna.txt' -o -name config.xml | head"))
    check(run(f"find {apps}/{npp}/prefix/drive_c/users -name from-anna.txt 2>/dev/null"), "From Windows: the settings of Notepad++ came along")
    keys("alt f4", 3)
    shot("npp-closing")
    keys("n", 3)                # "Save?" - no
    run("pkill -f [n]otepad")
    time.sleep(3)
    merge = carry("WinMerge")
    open_from_menu("winmerge", "winmerge", 25)
    text = run(f"grep -a -i -A3 'ProtOSTest' {apps}/{merge}/prefix/user.reg")
    check("taken along" in text, f"From Windows: the registry of WinMerge came along {text}")
    keys("alt f4", 4)
    run("pkill -f [W]inMerge")
    tiny = carry("Tiny tool")
    open_from_menu("tiny", "tiny")
    keys("alt f4", 5)
    check(run(f"sha256sum {part} | cut -c1-20") == before, "From Windows: not a byte has changed on the Windows disk")
    say(run(f"umount {windows}"))
    time.sleep(8)
    open_from_menu("notepad", "without-disk", 4)


def windows_window():
    """The window "From Windows" on an installed system, from the first look to deleting Windows."""
    run = lambda c: (lambda r: (r.stdout + r.stderr).strip())(subprocess.run(c, shell=True, capture_output=True, text=True))
    if not os.path.exists("/usr/bin/ultima-from-windows"):
        # Not in this ISO yet: put on top until the next restart.
        say(run(r"""bootc usr-overlay || { mkdir -p /run/ov/u /run/ov/w; mount -t overlay overlay -o lowerdir=/usr,upperdir=/run/ov/u,workdir=/run/ov/w /usr; }
U=http://10.0.2.2:8000
get() { curl -s "$U/${1##*/}" > "$1.new" && chmod "$2" "$1.new" && chcon --reference="$3" "$1.new"; mv "$1.new" "$1"; ls -laZ "$1"; }
for b in ultima-port ultima-winbox ultima-from-windows; do get /usr/bin/$b 755 /usr/bin/ultima-backup; done
for b in ultima-port-helper ultima-windows-run; do get /usr/libexec/ultima/$b 755 /usr/libexec/ultima/ultima-start-menu; done
get /usr/share/polkit-1/actions/org.ultima.port.policy 644 /usr/share/polkit-1/actions/org.ultima.windows-next.policy
[ -e /usr/share/polkit-1/actions/org.ultima.windows-next.policy ] || chcon --reference=/usr/share/polkit-1/actions/org.freedesktop.policykit.policy /usr/share/polkit-1/actions/org.ultima.port.policy
get /usr/share/applications/org.ultima.FromWindows.desktop 644 /usr/share/applications/org.ultima.Backup.desktop
get /usr/share/icons/hicolor/scalable/apps/org.ultima.FromWindows.svg 644 /usr/share/icons/hicolor/scalable/apps/org.ultima.Backup.svg
systemctl daemon-reload; systemctl restart polkit; pkill -x cosmic-osd; sleep 5; pgrep -a cosmic-osd"""))      # which asks for the password and has to tell the new polkit that it is there
    status = lambda: json.loads(user("ultima-port", "status")[1] or "{}")
    # Only an installed system asks for a password.
    installed = not os.path.exists("/run/initramfs/live")

    def button(colour="gold", wait=2):
        """Click the lowest button of that colour; the red one is at the end of a long page."""
        at = int(do("find", colour=colour))
        if at:
            click(at // 1000, at % 1000, wait)
        return at

    def wheel(by):
        do("move", x=700, y=400)        # over the page, not over the list at the side
        do("wheel", by=by)

    def until(what, seconds):
        end = time.time() + seconds
        while time.time() < end:
            now = status()
            if what(now):
                return True
            time.sleep(2)
        return False

    def password(name):
        if installed:
            time.sleep(3)
            shot(name)
            write("protostest1\n", 1)

    say(json.dumps(status())[:600], run("lsblk -o NAME,FSTYPE,LABEL,SIZE,TRAN,RM,PARTUUID,START; cat /etc/fstab"))
    u = window("fw-start", "ultima-from-windows", settle=4)
    check(button(), "From Windows: there is a button to look into Windows")
    password("fw-password")
    check(until(lambda s: s.get("attached"), 40), "From Windows: the Windows disk is open")
    say(run("cat /etc/fstab; findmnt /var/mnt/windows; journalctl -b --no-pager -o cat -u polkit | tail -5; ausearch -m avc -ts recent 2>/dev/null | tail -5"))
    time.sleep(6)
    shot("fw-files")
    button()
    check(until(lambda s: s.get("links"), 20), "From Windows: the shortcuts are made")
    shot("fw-links")
    wheel(15)
    time.sleep(1)
    shot("fw-files-more")
    # One program, the way the button "Set up" does it. The page shows it as set up when it is looked at again.
    say(user("ultima-port", "carry", "--program", "tinytool", seconds=240))
    pages = {"files": 233, "programs": 268, "move": 304, "delete": 340}
    for page in "programs", "delete", "move":
        click(320, pages[page], 3)
        shot("fw-" + page)
        wheel(8)
        time.sleep(1)
        shot("fw-" + page + "-more")
        wheel(60)
        time.sleep(1)
        shot("fw-" + page + "-end")
    click(320, pages["move"], 2)
    wheel(-60)
    time.sleep(1)
    check(button(wait=1), "From Windows: there is a button to move everything")
    shot("fw-moving")
    everything = lambda s: s.get("moves") and all(m["state"] == "moved" for m in s["moves"]) and not s["still_in_windows"]
    check(until(everything, 400), "From Windows: everything is moved")
    time.sleep(3)
    shot("fw-moved")
    say(json.dumps(status())[:2500])
    click(320, pages["delete"], 6)
    shot("fw-delete-ready")
    wheel(60)
    time.sleep(1)
    shot("fw-delete-ready-end")
    if installed:
        device = status().get("device") or "/dev/nothing"
        # The field to write in is right above the red button, which is grey until the words are right.
        at = int(do("find", colour="red")) or 520 * 1000 + 610
        click(at // 1000 + 60, at % 1000 - 48, 1)
        write("delete windows", 2)
        shot("fw-delete-wrong")
        button("red", 3)
        check(run(f"blkid -s TYPE -o value {device}") == "ntfs", "From Windows: other words delete nothing")
        click(at // 1000 + 60, at % 1000 - 48, 1)
        keys("ctrl a", .5)
        write("DELETE WINDOWS", 2)
        shot("fw-delete-typed")
        check(button("red", 1), "From Windows: with the right words the button is there")
        password("fw-delete-password")
        time.sleep(25)
        shot("fw-deleted")
        say(run(f"lsblk -o NAME,FSTYPE,LABEL,SIZE,MOUNTPOINTS; cat /etc/fstab; ls -la /var/mnt/storage; journalctl -b --no-pager -o cat -u polkit | tail -5"))
        check(run(f"blkid -c /dev/null -s TYPE -o value {device}") == "btrfs", "From Windows: Windows is deleted")
        if os.path.isdir("/var/mnt/storage"):
            check(user("touch", "/var/mnt/storage/mine")[0] == 0, "From Windows: the room of Windows is a drive that can be used")
        check(run(f"find {HOME}/Documents -name 'to Anna*' | head -1"), "From Windows: the letter is in Documents")
    close(u)


def lock():
    """On the installed system: the live one has no password and does not lock."""
    keys("meta_l l", 5)
    shot("locked")
    ids = [l.split()[0] for l in subprocess.run(["loginctl", "list-sessions", "--no-legend"], capture_output=True, text=True).stdout.splitlines() if WHO.pw_name in l]
    hints = [subprocess.run(["loginctl", "show-session", i, "-P", "LockedHint"], capture_output=True, text=True).stdout.strip() for i in ids]
    say("   Windows+L: see the picture", str(hints))
    write("protostest1\n", 5)
    shot("unlocked")


def people():
    """On the installed system: a second person, limits for a child, a wrong password at the lock, and the second person logs in."""
    run = lambda c: subprocess.run(c, shell=True, capture_output=True, text=True).stdout.strip()
    asked = lambda: run("journalctl -b --no-pager -o cat -u polkit | grep -i 'authenticat' | tail -5; coredumpctl list --no-pager --no-legend 2>/dev/null | tail -3")
    for page in "firewall", "protection", "remote-help":
        u = window("people-" + page, f"cosmic-settings open {page}", settle=5)
        close(u)
    check(not asked(), f"Settings: looking at a page asks for no password {asked()}")
    u = window("people", "cosmic-settings users", settle=5)
    click(1054, 253, 3)
    write("Ema", 1)
    shot("people-dialog")
    for text in "ema", "ema-secret-1", "ema-secret-1":
        keys("tab", .5)
        write(text, .5)
    shot("people-typed")
    keys("ret", 6)
    shot("people-added")
    write("protostest1\n", 5)
    shot("people-allowed")
    say("   asked:", asked())
    check(run("getent passwd ema"), f"Settings: a second person is added {run('getent passwd ema; id ema')}")
    close(u)
    if not run("getent passwd ema"):
        run("useradd -m -c Ema ema; echo ema:ema-secret-1 | chpasswd")
    u = window("child", "cosmic-settings open parental")
    click(1043, 210, 6)
    shot("child-limits")
    click(638, 507, 4)
    write("protostest1\n", 5)
    shot("child-limits-allowed")
    keys("alt f4", 1)
    close(u)
    session = lambda who: next((l.split()[0] for l in run("loginctl list-sessions --no-legend").splitlines() if f" {who} " in l and "seat0" in l), "")
    locked = lambda: do("look") > .01        # the picture is not the empty desktop
    time.sleep(2)
    do("desktop")
    keys("meta_l l", 5)
    shot("people-locked")
    check(locked(), f"Windows+L locks the PC ({do('look'):.3f})")
    write("wrong-one\n", 6)
    shot("people-wrong")
    check(locked(), "A wrong password does not open it")
    write("protostest1\n", 6)
    shot("people-unlocked")
    check(not locked(), f"The right password opens it ({do('look'):.3f})")
    run(f"loginctl terminate-session {session(WHO.pw_name)}")
    time.sleep(12)
    shot("people-login")
    for x, y in PEOPLE:
        click(x, y, 2)
        shot("people-chosen")
    write("ema-secret-1\n", 25)
    shot("people-ema")
    check(session("ema"), f"The second person can log in: {run('loginctl list-sessions --no-legend')}")
    say(run("journalctl -b --no-pager -p err -o cat | sort | uniq -c | sort -rn | cut -c1-200 | head -15"))


# Where to click on the login screen to get to the second person.
PEOPLE = [(381, 453), (320, 493)]


def backup():
    u = window("backup", "ultima-backup", settle=5)
    for page in "backups", "rollbacks", "reset", "destinations":
        ask("org.ultima.Backup", "open_page", page=page)
        time.sleep(3)
        shot("backup-" + page)
    say("  ", str(ask("org.ultima.Backup", "get_status"))[:900])
    say(user("lsblk", "-o", "NAME,LABEL,FSTYPE,SIZE,TRAN,HOTPLUG,MOUNTPOINT")[1])
    close(u)
    u = window("disks", "gio launch /usr/share/applications/org.gnome.DiskUtility.desktop")
    close(u)


if SHARE in ("text", "files", "media", "others", "plan", "store", "panel", "backup", "saving", "windows", "from_windows", "windows_window", "overview", "closing", "settings", "helping", "people", "again", "again_menu", "android"):
    globals()[SHARE]()
else:
    check(False, f"there is no part {SHARE}")
