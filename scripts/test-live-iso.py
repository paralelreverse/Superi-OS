#!/usr/bin/env python3
"""Start a live ISO in a virtual PC, install it to an empty disk, then start that disk.

Usage: test-live-iso.py <iso> <uefi|bios> [clicks|text|look|ai|apps-open|apps-settings|apps-files|apps-use]
clicks installs through the installer's window with mouse and keyboard, the way a person
does; text installs with an answer file; look clicks through the live desktop (Start menu, trash,
corner panel, Settings, Store) and leaves a picture of each; ai installs like text, then asks
the installed system's AI (test-ai.py); apps-... opens every app, Settings page or kind of file in the
live system, installed-... in the installed one, installed-update updates it, goes back and gives it a broken update (test-apps.py; apps-open:1/2 is the first half; the files are in www/samples; apps-use:text and so on use the apps, test-use.py). Without any of these it only starts the live desktop.
LIVE_PATCH=<script> runs that script as root in the live system first, to try a change
without building a new ISO; INSTALLED_PATCH=<script> does the same in the installed system before the
AI is asked. SCREEN is QEMU's graphics card. Needs QEMU, KVM and (for uefi) OVMF. Leaves screenshots in shots/ and logs in *.log,
and exits with an error if a step does not get where it should.
"""
import http.server, json, os, re, socket, subprocess, sys, threading, time, urllib.parse

ISO, FIRMWARE = sys.argv[1:3]
INSTALL = sys.argv[3] if len(sys.argv) > 3 else ""
BASIC = INSTALL.startswith("basic-")            # basic-apps-use:panel: starts with "basic graphics" from the menu
SECURE = ".ms" if INSTALL.startswith("secure-") else ""   # secure-clicks: Secure Boot is on, with the keys that PCs come with
BESIDE = INSTALL.startswith("beside-")          # beside-clicks: Windows gets smaller and stays
SETUP = INSTALL.startswith("setup-")            # setup-clicks: ProtOS Setup has put the installer on the disk of Windows (test-windows-setup.ps1)
OLD_WINDOWS = INSTALL.startswith("windows-") or BESIDE    # windows-clicks: the disk is full of an old Windows, which goes away
ENCRYPTED = INSTALL.startswith("encrypted-")    # encrypted-clicks: the disk gets a password
INSTALL = INSTALL.removeprefix("secure-").removeprefix("encrypted-").removeprefix("basic-").removeprefix("windows-").removeprefix("beside-").removeprefix("setup-")
PASSWORD = "protostest1"
SLOW = float(os.environ.get("SLOW", "1"))      # stretches every wait
os.makedirs("shots", exist_ok=True)
os.makedirs("www", exist_ok=True)

DIAG = """exec > /dev/ttyS0 2>&1
export SYSTEMD_PAGER=cat SYSTEMD_COLORS=0
echo; echo "@@ $1"; cat /etc/os-release /proc/cmdline; uname -r
echo "@@ failed units"; systemctl --failed --no-legend --plain
echo "@@ start check"; systemctl show -p LoadState,ActiveState,SubState,Result,UnitFileState,ExecMainStatus greenboot-healthcheck; journalctl -b --no-pager -u "greenboot*" | tail -40
echo "@@ time"; systemd-analyze; systemctl get-default; systemctl is-active graphical.target
echo "@@ secure"; mokutil --sb-state; cat /sys/kernel/security/lockdown; dmesg | grep -iE "secure boot|lockdown|module verification|Loading of unsigned"
echo "@@ gpu"; lsmod | grep -E '^(nvidia|nouveau|amdgpu|i915|xe|virtio_gpu)'
echo "@@ disks"; lsblk -o NAME,SIZE,TYPE,FSTYPE,TRAN,MOUNTPOINTS; df -h / /var/tmp; findmnt -no OPTIONS /sysroot
echo "@@ memory"; free -m; swapon --show; ps -eo rss,comm --sort=-rss | head -40
echo "@@ slowest"; systemd-analyze blame | head -25; systemd-analyze critical-chain | head -40
echo "@@ user services"; sudo -u "$(id -nu 1000)" XDG_RUNTIME_DIR=/run/user/1000 systemctl --user --no-pager --plain list-units 'ultima*' --all --no-legend < /dev/null
echo "@@ pressure"; head /proc/pressure/{cpu,io,memory}
echo "@@ sessions"; loginctl --no-legend; pgrep -a cosmic | head -30
echo "@@ ai"; systemctl is-active ultima-ai.socket ultima-ai-search.socket; ls -l /usr/share/ultima/ai/*; ultima-ai-allowed && echo "AI is on" || echo "AI is off"
echo "@@ names"; grep -rlE "^Name=.*(COSMIC|Ultima|Fedora)" /usr/share/applications /var/lib/flatpak/exports/share/applications; bootctl list 2>/dev/null | grep title; grep -h ^title /boot/loader/entries/*; efibootmgr
echo "@@ sound services"; systemctl --no-pager status ultima-sound-start ultima-sound-greeter | grep -E "Active|ultima-startup"
journalctl -b --no-pager | grep -iE "startup-sound|no target node|Device or resource busy" | tail
echo "@@ zone"; timedatectl | head -4; firewall-cmd --get-default-zone; flatpak list
echo "@@ errors"; journalctl -b -p 3 --no-pager | tail -60
"""
open("www/live.sh", "w").write(DIAG.replace("$1", "LIVE") + """
podman images
echo "@@ LIVE-DONE"
""")
open("www/install.sh", "w").write(f"""exec > /dev/ttyS0 2>&1
echo "@@ INSTALL"
pkill -f anaconda; pkill firefox; sleep 3; rm -f /run/anaconda.pid /var/run/anaconda.pid
cp /usr/share/anaconda/interactive-defaults.ks /tmp/test.ks
cat >> /tmp/test.ks <<K
lang en_US.UTF-8
keyboard us
timezone UTC --utc
ignoredisk --only-use=sda
zerombr
clearpart --all --initlabel
autopart --type=btrfs
rootpw --lock
user --name=tester --password={PASSWORD} --plaintext --groups=wheel
poweroff
K
export LANG=en_US.UTF-8 TERM=linux
dmesg -n 7; journalctl -kf -n0 -o cat -p 4 &
(while sleep 10; do echo "@@ copied $(tail -n1 /tmp/copying.log 2>/dev/null); free $(free -m | awk '/Mem/{{print $4}} /Mem/{{print "of it usable " $7}} /Swap/{{print "swap used " $3}}' | tr '\\n' ' ')$(grep -h full /proc/pressure/memory)"; done) &
timeout 5400 anaconda --text --noninteractive --kickstart=/tmp/test.ks
echo "@@ INSTALL-EXIT $?"
tail -n 60 /tmp/anaconda.log; grep -iE 'error|traceback' -A12 /tmp/program.log /tmp/storage.log | tail -60
echo "@@ INSTALL-DONE"
sync; systemctl poweroff
""")
open("www/after.sh", "w").write("""exec > /dev/ttyS0 2>&1
echo; echo "@@ AFTER"; coredumpctl --no-legend list 2>/dev/null && echo "@@ CRASHED"
free -m; pgrep -a 'cosmic|ultima'; journalctl --user -M liveuser@ -b -p 4 --no-pager 2>/dev/null | tail -80
journalctl -b --no-pager | grep -iE 'panick|segfault|ultima|homebound' | tail -80
echo "@@ AFTER-DONE"
""")
if os.environ.get("LIVE_PATCH"):
    open("www/patch.sh", "w").write(open(os.environ["LIVE_PATCH"]).read() + """
echo "@@ PATCH-DONE" > /dev/ttyS0
chvt 1
""")
open("www/disk.sh", "w").write(DIAG.replace("$1", "INSTALLED") + """
echo "@@ image"; bootc status
echo "@@ DISK-DONE"
""")


class Quiet(http.server.SimpleHTTPRequestHandler):
    def __init__(self, *a, **k):
        super().__init__(*a, directory="www", **k)

    def log_message(self, *a):
        pass

    def do_GET(self):
        """The programs inside can ask for the mouse, the keyboard and pictures."""
        if not self.path.startswith("/do/"):
            return super().do_GET()
        what, _, how = self.path[4:].partition("?")
        said = str(pc.do(what, dict(urllib.parse.parse_qsl(how)))).encode()
        self.send_response(200)
        self.send_header("Content-Length", str(len(said)))
        self.end_headers()
        self.wfile.write(said)


threading.Thread(target=http.server.ThreadingHTTPServer(("127.0.0.1", 8000), Quiet).serve_forever, daemon=True).start()

SHIFTED = {"|": "backslash", ">": "dot", "&": "7", "_": "minus", ":": "semicolon", **{c: c.lower() for c in "ABCDEFGHIJKLMNOPQRSTUVWXYZ"}}
PLAIN = {" ": "spc", "/": "slash", "-": "minus", ".": "dot", ",": "comma", ";": "semicolon", "=": "equal", "\n": "ret"}


class PC:
    def __init__(self, name, with_iso):
        self.name, self.t0 = name, time.time()
        self.serial = f"serial-{name}.log"
        cmd = ["qemu-system-x86_64", "-machine", "q35,accel=kvm" + (",smm=on" if SECURE else ""), "-cpu", os.environ.get("CPU", "host"), "-smp", "4", "-m", os.environ.get("MEMORY", "8192"),
               "-device", "qemu-xhci,id=xhci", "-device", "usb-tablet", "-device", os.environ.get("SCREEN", "virtio-vga"), "-display", "none", "-no-reboot",
               "-nic", "user,model=virtio-net-pci", "-audiodev", "none,id=a0", "-device", "ich9-intel-hda", "-device", "hda-duplex,audiodev=a0",
               "-serial", f"file:{self.serial}", "-qmp", f"unix:{name}.sock,server,nowait",
               "-drive", "if=none,id=d0,format=raw,discard=unmap,file=disk.img" + os.environ.get("DISK_OPTS", ""), "-device", "ide-hd,bus=ide.0,drive=d0,bootindex=1" if not with_iso else "ide-hd,bus=ide.0,drive=d0"]
        if with_iso:
            cmd += ["-drive", f"if=none,id=stick,format=raw,readonly=on,file={ISO}" + os.environ.get("STICK_OPTS", ""),
                    "-device", "usb-storage,bus=xhci.0,drive=stick,removable=on,bootindex=1"]
        if INSTALL == "apps-use:backup" or THEN == "use:saving" and not with_iso:
            subprocess.run("truncate -s 3G second.img && mkfs.exfat -L Backup second.img > /dev/null", shell=True, check=True)
            cmd += ["-drive", "if=none,id=second,format=raw,file=second.img", "-device", "usb-storage,bus=xhci.0,drive=second,removable=on"]
        if INSTALL == "apps-use:from_windows" or INSTALL == "apps-use:windows_window" or THEN == "use:windows_window" and not with_iso:   # made by make-test-windows.ps1
            cmd += ["-drive", "if=none,id=windows,format=vhdx,snapshot=on,file=windows.vhdx", "-device", "virtio-blk-pci,drive=windows"]
        if FIRMWARE == "uefi":
            if not os.path.exists("vars.fd"):
                subprocess.run(["cp", f"/usr/share/OVMF/OVMF_VARS_4M{SECURE}.fd", "vars.fd"], check=True)
            if SECURE:
                cmd += ["-global", "driver=cfi.pflash01,property=secure,value=on"]
            cmd += ["-drive", f"if=pflash,format=raw,readonly=on,file=/usr/share/OVMF/OVMF_CODE_4M{SECURE}.fd", "-drive", "if=pflash,format=raw,file=vars.fd"]
        self.vm = subprocess.Popen(cmd)
        time.sleep(2)
        s = socket.socket(socket.AF_UNIX)
        s.connect(f"{name}.sock")
        self.qmp = s.makefile("rw")
        self.qmp.readline()
        self.call("qmp_capabilities")

    def call(self, name, **args):
        try:
            self.qmp.write(json.dumps({"execute": name, "arguments": args}) + "\n")
            self.qmp.flush()
        except (BrokenPipeError, ConnectionError):
            return {}                   # the PC has switched itself off
        while True:
            try:
                line = self.qmp.readline()
            except ConnectionError:
                return {}
            if not line:
                return {}
            reply = json.loads(line)
            if "return" in reply or "error" in reply:
                return reply

    def key(self, *names):
        self.call("send-key", keys=[{"type": "qcode", "data": n} for n in names])
        time.sleep(.07)

    def type(self, text):
        for c in text:
            if c in SHIFTED:
                self.key("shift", SHIFTED[c])
            else:
                self.key(PLAIN.get(c, c))

    def click(self, x, y):
        """Click at a point of the 1280x800 screen."""
        for near in 3, 0:               # twice: the first movement after a rest can get lost
            self.call("input-send-event", events=[{"type": "abs", "data": {"axis": "x", "value": (x - near) * 32767 // 1280}},
                                                  {"type": "abs", "data": {"axis": "y", "value": (y - near) * 32767 // 800}}])
            time.sleep(.2)
        for down in True, False:
            self.call("input-send-event", events=[{"type": "btn", "data": {"button": "left", "down": down}}])
            time.sleep(.1)

    def shot(self, tag=""):
        self.call("screendump", filename=os.path.abspath(f"shots/{self.name}-{int(time.time() - self.t0):04d}{tag}.png"), format="png")

    def pixel(self, x, y):
        """Colour of one point of the screen."""
        self.call("screendump", filename=os.path.abspath("now.ppm"))
        magic, size, _, data = open("now.ppm", "rb").read().split(b"\n", 3)
        at = (y * int(size.split()[0]) + x) * 3
        return tuple(data[at:at + 3])

    def screen(self):
        self.call("screendump", filename=os.path.abspath("now.ppm"))
        return open("now.ppm", "rb").read().split(b"\n", 3)[3][:1280 * 740 * 3][::51]      # without the panel

    def do(self, what, how):
        """For test-apps.py. Answers how much of the screen has changed since "desktop" (or since "mark")."""
        differs = lambda a, b: sum(abs(x - y) > 24 for x, y in zip(a, b)) / max(len(a), 1)
        at = lambda: [{"type": "abs", "data": {"axis": axis, "value": int(how[axis]) * 32767 // size}} for axis, size in (("x", 1280), ("y", 800))]
        if what == "desktop":
            self.empty = self.screen()
        elif what == "mark":
            self.marked = self.screen()
        elif what == "since":
            return differs(self.marked, self.screen())
        elif what == "look":
            return differs(self.empty, self.screen())
        elif what == "shot":
            self.shot("-" + how["name"])
        elif what == "click":
            self.click(int(how["x"]), int(how["y"]))
        elif what == "move":
            self.call("input-send-event", events=at())
        elif what == "wheel":
            for _ in range(abs(int(how["by"]))):
                for down in True, False:
                    self.call("input-send-event", events=[{"type": "btn", "data": {"button": "wheel-down" if int(how["by"]) > 0 else "wheel-up", "down": down}}])
                time.sleep(.03)
        elif what == "button":
            self.call("input-send-event", events=at())
            time.sleep(.2)
            for _ in range(int(how.get("times", 1))):
                for down in True, False:
                    self.call("input-send-event", events=[{"type": "btn", "data": {"button": how.get("button", "left"), "down": down}}])
                    time.sleep(.05)
        elif what == "key":
            self.key(*how["names"].split())
        elif what == "type":
            self.type(how["text"])
        elif what == "find":
            return self.find(how["colour"])
        return 0

    def find(self, colour):
        """Middle of the lowest button of that colour, as x * 1000 + y; 0 if there is none."""
        fits = {"gold": lambda r, g, b: abs(r - 212) + abs(g - 168) + abs(b - 83) < 24,
                "red": lambda r, g, b: r > 90 and r - g > 30 and r - b > 30 and abs(g - b) < 45}[colour]
        data, rows = self.screen_all(), []
        for y in range(40, 740):
            line, start, best = data[y * 3840:(y + 1) * 3840], None, (0, 0)
            for x in range(0, 1281):
                if x < 1280 and fits(*line[x * 3:x * 3 + 3]):
                    start = x if start is None else start
                elif start is not None:
                    best, start = max(best, (x - start, start)), None
            if best[0] >= 60:
                rows.append((y, best[1], best[1] + best[0]))
        found = []
        for y, left, right in rows:         # the writing on a button interrupts its rows
            if found and y - found[-1][1] < 24 and left < found[-1][3] and right > found[-1][2]:
                found[-1][1:] = [y, min(left, found[-1][2]), max(right, found[-1][3])]
            else:
                found.append([y, y, left, right])
        found = [f for f in found if f[1] - f[0] >= 20]
        return (found[-1][2] + found[-1][3]) // 2 * 1000 + (found[-1][0] + found[-1][1]) // 2 if found else 0

    def screen_all(self):
        self.call("screendump", filename=os.path.abspath("now.ppm"))
        return open("now.ppm", "rb").read().split(b"\n", 3)[3]

    def lit(self):
        """Is there a picture on the screen, or is it black?"""
        self.call("screendump", filename=os.path.abspath("now.ppm"))
        data = open("now.ppm", "rb").read().split(b"\n", 3)[3][::97]
        return sum(data) / len(data) > 8

    def watch(self, seconds, every=10):
        end = time.time() + seconds * SLOW
        while time.time() < end and self.vm.poll() is None:
            self.shot()
            time.sleep(every)

    def wait_serial(self, marker, seconds, every=30):
        end = time.time() + seconds * SLOW
        while time.time() < end:
            if marker in open(self.serial, errors="replace").read():
                return True
            if self.vm.poll() is not None:
                return marker in open(self.serial, errors="replace").read()
            state = self.call("query-status").get("return", {}).get("status")
            if state == "suspended":
                need(False, "PC stays awake while installing")
                return False
            self.shot()
            time.sleep(every)
        return False

    def run(self, user, password, script, marker, seconds):
        """Log in on a text console and run one of the scripts above as root."""
        self.key("ctrl", "alt", "f3")
        time.sleep(4 * SLOW)
        self.type(user + "\n")
        time.sleep(3 * SLOW)
        if password:
            self.type(password + "\n")
            time.sleep(4 * SLOW)
        self.shot("-console")
        self.type(f"curl -s 10.0.2.2:8000/{script} > /tmp/t\n")
        time.sleep(3)
        self.type("sudo bash /tmp/t\n")
        if password:
            time.sleep(2 * SLOW)
            self.type(password + "\n")
        done = self.wait_serial(marker, seconds)
        self.shot("-after")
        return done

    def run_quiet(self, command):
        """Start a program on the desktop with the keyboard, through the launcher's terminal."""
        open("www/do.sh", "w").write(command + " &\n")
        self.key("ctrl", "alt", "f3")
        time.sleep(2)
        if not getattr(self, "logged_in", False):
            self.type("liveuser\n")
            time.sleep(3)
            self.type("export XDG_RUNTIME_DIR=/run/user/1000 WAYLAND_DISPLAY=wayland-1\n")
            self.logged_in = True
        self.type("curl -s 10.0.2.2:8000/do.sh > d; setsid bash d > /dev/null 2>&1\n")
        time.sleep(1.5)
        self.key("ctrl", "alt", "f1")

    def off(self):
        if self.vm.poll() is None:
            self.call("quit")
            self.vm.wait(30)


failures = []


def need(ok, what):
    print(("ok    " if ok else "FAIL  ") + what, flush=True)
    if not ok:
        failures.append(what)
    return ok


def prepare_ai():
    """Photos whose names say nothing about what they show, for test-ai.py."""
    os.makedirs("www/ai", exist_ok=True)
    web = "https://raw.githubusercontent.com/"
    with open("www/ai/photos.txt", "w") as names:
        for n, (what, where) in enumerate([(w, "pjreddie/darknet/master/data") for w in ("dog", "eagle", "giraffe", "horses", "kite")]
                                          + [(w, "opencv/opencv/4.x/samples/data") for w in ("messi5", "lena", "fruits", "butterfly", "home")], 2001):
            subprocess.run(["curl", "-sSfL", "--retry", "5", "-o", f"www/ai/IMG_{n}.jpg", f"{web}{where}/{what}.jpg"], check=True)
            names.write(f"IMG_{n}.jpg {what}\n")
    here = os.path.dirname(os.path.abspath(__file__))
    subprocess.run(["cp", here + "/test-ai.py", "www/ai/"], check=True)
    patch = os.environ.get("INSTALLED_PATCH")
    open("www/patch.sh", "w").write(open(patch).read() if patch else "")
    open("www/ai.sh", "w").write("""curl -s 10.0.2.2:8000/patch.sh > /tmp/patch.sh; bash /tmp/patch.sh > /dev/ttyS0 2>&1
curl -s 10.0.2.2:8000/ai/test-ai.py > /tmp/ai.py
python3 -I /tmp/ai.py > /dev/ttyS0 2>&1; echo "@@ AI-DONE" > /dev/ttyS0
""")


def sleep_and_wake(pc):
    """The screen goes off, the PC goes to sleep, and both come back."""
    open("www/idle.sh", "w").write("""sudo systemctl unmask --runtime sleep.target suspend.target
cd ~/.config/cosmic/com.system76.CosmicIdle/v1; echo 'Some(60000)' > screen_off_time; echo 'Some(300000)' > suspend_on_ac_time
systemd-run --user systemd-inhibit --what=idle --who=test sleep 500      # like an update
""")
    open("www/woke.sh", "w").write("(journalctl -b --no-pager | sed -n '/PM: suspend entry/,$p' | grep -v audit | head -150; echo '@@ WOKE') > /dev/ttyS0\n")
    pc.key("ctrl", "alt", "f3")
    time.sleep(3)
    pc.type("curl -s 10.0.2.2:8000/idle.sh > i; bash i\n")
    time.sleep(3)
    pc.type(PASSWORD + "\n")
    time.sleep(3)
    pc.key("ctrl", "alt", "f1")
    time.sleep(3)
    pc.key("shift")
    time.sleep(90)
    pc.shot("-screen-off")
    need(not pc.lit(), "the screen goes off when nobody is there")
    pc.key("shift")
    time.sleep(8)
    pc.shot("-screen-on")
    need(pc.lit(), "the screen comes back with a key")
    pc.type(PASSWORD + "\n")
    time.sleep(8)
    pc.shot("-unlocked")
    asleep = lambda: pc.call("query-status").get("return", {}).get("status") == "suspended"
    end = time.time() + 330
    while time.time() < end and not asleep():
        time.sleep(5)
    need(not asleep(), "the PC stays awake as long as something long is running")
    end = time.time() + 240
    while time.time() < end and not asleep():
        time.sleep(5)
    if not need(asleep(), "after that the PC goes to sleep"):
        return
    time.sleep(10)
    pc.call("system_wakeup")
    time.sleep(15)
    pc.shot("-woken")
    pc.key("shift")
    time.sleep(10)
    pc.shot("-woken-key")
    need(pc.lit(), "the screen comes back after sleeping")
    pc.type(PASSWORD + "\n")
    time.sleep(10)
    pc.shot("-woken-unlocked")
    need(pc.run("tester", PASSWORD, "woke.sh", "@@ WOKE", 90), "the PC works after sleeping")
    pc.key("ctrl", "alt", "f1")
    time.sleep(5)
    pc.shot("-woken-desktop")


def open_disk(pc):
    """The boot screen of an encrypted PC asks for the password of the disk."""
    if ENCRYPTED:
        pc.watch(30, 3)
        pc.shot("-disk-password")
        pc.type("wrong one\n")
        time.sleep(8)
        pc.shot("-disk-password-wrong")
        pc.type(PASSWORD)
        pc.shot("-disk-password-typed")
        pc.type("\n")


def into_windows(pc):
    """Windows is in the start menu, and "Restart into Windows" works, with and without the help of the firmware."""
    head = "exec > /dev/ttyS0 2>&1; "
    look = head + "cat /proc/cmdline /boot/grub2/custom.cfg; grub2-editenv /boot/grub2/grubenv list; efibootmgr; ls -l /run/ultima/; systemctl --no-pager status ultima-start-menu | head -20; pgrep -a cosmic-panel; lsmod | grep '^wl ' && echo '@@ wl without a chip'; modprobe wl && echo '@@ wl loads'; modprobe -r wl; "
    # The virtual PC has no Broadcom chip, so its network card plays one.
    chip = r"""
card=$(readlink -f /sys/class/net/e*/device | head -1); while [ "$card" ] && [ "$(basename "$(readlink -f $card/subsystem)")" != pci ]; do card=${card%/*}; done
mkdir -p /run/udev/rules.d; sed "s/0x14e4/$(cat $card/vendor)/; s/0x43a0/$(cat $card/device)/" /usr/lib/udev/rules.d/81-ultima-broadcom.rules > /run/udev/rules.d/81-ultima-broadcom.rules
udevadm control --reload; echo "@@ chip: $(udevadm test --action=add $card 2>&1 | grep -E "^ *(RUN|.*modprobe wl|.*kmod load)" | tr '\n' ' ')"
rm /run/udev/rules.d/81-ultima-broadcom.rules; udevadm control --reload
echo "@@ no chip: $(udevadm test --action=add $card 2>&1 | grep -E "modprobe wl|kmod load" | tr '\n' ' ')"
"""
    open("www/menu.sh", "w").write(look + chip + 'echo "@@ MENU-DONE"\n')
    open("www/entry.sh", "w").write(look + "d=$(blkid -L SYSTEM); efibootmgr --create-only -d ${d%[0-9]} -p ${d: -1} -L 'Windows Boot Manager' -l '\\EFI\\Microsoft\\Boot\\bootmgfw.efi'; /usr/libexec/ultima/ultima-start-menu windows-next; efibootmgr; echo \"@@ ENTRY-DONE\"\n")

    def in_menu(*keys):
        """Choose in the menu at power-on."""
        end = time.time() + 60
        while time.time() < end and "basic graphics" not in read(pc):
            time.sleep(.2)
        for key in keys:
            pc.key(key)
            time.sleep(.3)
        pc.shot("-menu")
        pc.key("ret")

    def in_windows():
        # The firmware may write every word twice: once for the screen, once for the cable.
        return re.search(r"WINDOWS\s+(STARTS)+\s+HERE", read(pc))

    def windows_starts(how):
        pc.watch(40, 5)
        need(in_windows(), how + ": Windows starts")
        pc.off()

    def goes_off(how):
        try:
            pc.vm.wait(180)
        except subprocess.TimeoutExpired:
            pc.shot("-no-restart")
        need(pc.vm.poll() is not None, how + ": the PC restarts")
        pc.off()

    need(pc.run("tester", PASSWORD, "menu.sh", "@@ MENU-DONE", 60), "the start menu can be read")
    need("--id windows" in read(pc), "Windows is in the start menu")
    need("--id protos-basic" in read(pc), "basic graphics is in the start menu")
    need("@@ wl loads" in read(pc) and "@@ wl without" not in read(pc), "Broadcom's Wi-Fi driver fits the kernel and only runs when needed")
    said = dict(re.findall(r"@@ (chip|no chip): (.*)", read(pc)))
    # "RUN{…} :" is what is left at the end. Before that it says what each rule wanted.
    need("RUN{program} : /usr/bin/modprobe wl" in said.get("chip", "") and "RUN{builtin} : kmod load" not in said.get("chip", ""), "a Broadcom chip gets Broadcom's driver and no other")
    need("RUN{builtin} : kmod load" in said.get("no chip", "") and "modprobe wl" not in said.get("no chip", ""), "other cards keep their driver")
    pc.key("ctrl", "alt", "f1")
    time.sleep(4)
    pc.key("esc")
    time.sleep(2)
    pc.click(24, 776)                   # Start
    time.sleep(4)
    pc.click(550, 708)                  # the power button
    time.sleep(3)
    pc.shot("-power")
    pc.click(192, 664)                  # "Restart into Windows"
    time.sleep(3)
    pc.shot("-clicked")
    goes_off("Restart into Windows")
    pc = PC("windows-1", False)
    windows_starts("Restart into Windows")
    pc = PC("windows-2", False)
    in_menu("end")
    windows_starts("chosen in the menu")
    pc = PC("basic", False)
    in_menu("end", "up")
    pc.watch(60, 5)
    pc.watch(30, 10)
    pc.type(PASSWORD + "\n")
    pc.watch(60, 5)
    time.sleep(100)
    need(pc.run("tester", PASSWORD, "entry.sh", "@@ ENTRY-DONE", 90), "ProtOS starts with basic graphics")
    need("nomodeset" in read(pc) and "cosmic-panel" in read(pc), "basic graphics reaches the desktop")
    need("BootNext" in read(pc), "the firmware is told to start Windows next")
    pc.type("sudo systemctl reboot\n")
    goes_off("After basic graphics")
    pc = PC("windows-3", False)
    windows_starts("through the firmware")
    pc = PC("protos", False)
    time.sleep(40)
    pc.shot("-start")
    need("GRUB version" in read(pc) and not in_windows(), "after that ProtOS starts again")
    return pc


def without_windows(pc):
    """Move everything over and delete the Windows next to ProtOS. Then ProtOS is on two partitions, and has to start."""
    def desktop():
        pc.watch(60, 5)
        pc.watch(30, 10)
        pc.type(PASSWORD + "\n")
        pc.watch(40, 5)
        time.sleep(40)

    open("www/gone.sh", "w").write(r"""exec > /dev/ttyS0 2>&1; export LC_ALL=C
b=/usr/bin; h=/usr/libexec/ultima
if [ ! -x $h/ultima-port-helper ]; then      # not in this ISO yet
  b=/var/tmp/port; h=$b; mkdir -p $b; for f in ultima-port ultima-port-helper; do curl -s 10.0.2.2:8000/$f > $b/$f; done; chmod -R a+rx $b
fi
me() { runuser -u tester -- env HOME=/home/tester XDG_RUNTIME_DIR=/run/user/1000 "$@"; }
export PKEXEC_UID=$(id -u tester)
$h/ultima-port-helper attach; w=$(findmnt -nro SOURCE /var/mnt/windows); echo "Windows is on $w"; before=$(df --output=size -BG /var | tail -1)
me $b/ultima-port move | tail -30; me $b/ultima-port status | cut -c1-1500; echo
cp /boot/grub2/custom.cfg /tmp/custom.cfg
$h/ultima-port-helper look $w; echo; $h/ultima-port-helper delete $w --lost 0 && echo "@@ deleted"
lsblk -o NAME,SIZE,FSTYPE,PARTTYPENAME; btrfs filesystem show /var; echo "before $before now $(df --output=size -BG /var | tail -1)"; cat /etc/fstab; efibootmgr; cat /etc/kernel/cmdline /proc/cmdline 2>/dev/null
echo "@@ GONE-DONE"
""")
    open("www/later.sh", "w").write(r"""exec > /dev/ttyS0 2>&1; export LC_ALL=C
btrfs filesystem show /var; df -h /var; lsblk -o NAME,SIZE,FSTYPE; systemctl --failed --no-pager; cat /boot/grub2/custom.cfg; journalctl -b -p err --no-pager | tail -20
[ "$(btrfs filesystem show /var | grep -c 'path ')" = 2 ] && [ $(df --output=size -BG /var | tail -1 | tr -d ' G') -ge 80 ] && echo "@@ has the room"
[ "$(find /home/tester -name '*.jpg' -size +40M | wc -l)" = 20 ] && find /home/tester -name letter.txt -exec grep -h "Dear Bob" {} + && find /home/tester -name memo.txt -exec grep -h "do not lose" {} + && echo "@@ files are here"
btrfs scrub start -B /var | tail -4
grep -q -- "--id windows" /boot/grub2/custom.cfg || echo "@@ no Windows in the start menu"
printf '[Unit]\nAfter=graphical.target\n[Service]\nType=oneshot\nExecStart=/usr/bin/bash -c "echo @@ STARTED > /dev/ttyS0"\n[Install]\nWantedBy=graphical.target\n' > /etc/systemd/system/protos-test.service
systemctl enable protos-test.service
echo "@@ LATER-DONE"
""")
    desktop()
    need(pc.run("tester", PASSWORD, "gone.sh", "@@ GONE-DONE", 400) and "@@ deleted" in read(pc), "everything is moved over and Windows is deleted")
    pc.type("sudo systemctl reboot\n")
    time.sleep(5)
    pc.type(PASSWORD + "\n")
    try:
        pc.vm.wait(180)
    except subprocess.TimeoutExpired:
        pc.shot("-no-restart")
    pc.off()
    pc = PC("alone", False)
    desktop()
    need(pc.run("tester", PASSWORD, "later.sh", "@@ LATER-DONE", 300), "without Windows ProtOS starts, on two partitions")
    need("@@ has the room" in read(pc), "ProtOS has the room of Windows")
    need("@@ files are here" in read(pc), "the files from Windows are in ProtOS")
    need("no errors found" in read(pc), "the file system is healthy")
    need("@@ no Windows in the start menu" in read(pc), "the start menu does not offer Windows any more")
    # Which partition comes first is a matter of luck, so one start that worked proves little.
    pc.type("sudo systemctl poweroff\n")
    time.sleep(5)
    pc.type(PASSWORD + "\n")
    try:
        pc.vm.wait(180)
    except subprocess.TimeoutExpired:
        pass
    pc.off()
    before, good = os.environ.get("DISK_OPTS", ""), 0
    os.environ["DISK_OPTS"] = before + ",snapshot=on"
    for n in range(20):
        pc = PC(f"again-{n}", False)
        end = time.time() + 120
        while time.time() < end and "@@ STARTED" not in read(pc) and pc.vm.poll() is None:
            time.sleep(1)
        good += "@@ STARTED" in read(pc)
        if "@@ STARTED" not in read(pc) and pc.vm.poll() is None:
            pc.shot("-stuck")
        pc.off()
    os.environ["DISK_OPTS"] = before
    need(good == 20, f"it starts every time ({good} of 20)")
    return pc


def updates(pc):
    """An update, the way back, and an update that is broken and has to undo itself."""
    here = os.path.dirname(os.path.abspath(__file__))
    subprocess.run(["cp", here + "/../ultima-image/files/system/etc/greenboot/check/required.d/50-ultima-core.sh", "www/check.sh"], check=True)
    head = """exec > /dev/ttyS0 2>&1
export SYSTEMD_PAGER=cat SYSTEMD_COLORS=0; cd /root
systemd-inhibit --what=idle --who=test sleep 7200 &      # preparing the updates takes long, and nobody touches the PC
state() { echo "@@ version $(cat /usr/share/protos-test-version 2>/dev/null || echo original), files: $(cat /home/tester/mine.txt /etc/mine.conf 2>&1 | tr '\\n' ' ')"; bootc status; df -h /sysroot | tail -1; free -m | head -2; }
make() { curl -s 10.0.2.2:8000/check.sh > check.sh; printf 'FROM localhost/bootc:latest\\nCOPY check.sh /etc/greenboot/check/required.d/50-ultima-core.sh\\nRUN chmod 755 /etc/greenboot/check/required.d/50-ultima-core.sh; echo %s > /usr/share/protos-test-version; %s\\n' "$1" "$2" > Containerfile; podman build --network none -t localhost/protos:test . ; }
health() { grub2-editenv list; journalctl -b --no-pager -o cat -u greenboot-healthcheck | tail -30; journalctl --list-boots --no-pager | tail -8; }
"""
    def script(name, text):
        open(f"www/{name}.sh", "w").write(head.replace("\\\\", "\\") + text + f'\necho "@@ {name}-DONE"\n')
    script("up1", """echo papers > /home/tester/mine.txt; echo changed > /etc/mine.conf; state
time bootc image copy-to-storage; podman images
make 2 true
time bootc switch --transport containers-storage localhost/protos:test && echo "@@ switched"
make 3 true
(for n in {1..60}; do systemd-inhibit --list --no-pager | grep -q "ProtOS is being updated" && echo "@@ it keeps the PC awake" && break; sleep .5; done) &
time /usr/libexec/ultima/ultima-settings-helper update && echo "@@ updated"
state""")
    script("up2", "state; health; /usr/libexec/ultima/ultima-settings-helper rollback && echo '@@ rolled back'")
    script("up3", """state; health
make 4 'ln -sf /usr/bin/false /usr/bin/cosmic-comp'
bootc switch --transport containers-storage localhost/protos:test && echo "@@ broken update is in"
state""")
    script("up4", """state; health
make 5 'f=$(ls /usr/lib/modules/*/initramfs.img); truncate -s 3M $f; ls -l $f'
bootc switch --transport containers-storage localhost/protos:test && echo "@@ update without a start is in"
state""")
    script("up5", "state; health; cat /proc/cmdline")
    # Only the last part of all this, in a third of the time.
    script("quick", """echo papers > /home/tester/mine.txt; echo changed > /etc/mine.conf
bootc image copy-to-storage
make 5 'f=$(ls /usr/lib/modules/*/initramfs.img); truncate -s 3M $f; ls -l $f'
bootc switch --transport containers-storage localhost/protos:test && echo "@@ update without a start is in"
if curl -sf 10.0.2.2:8000/ultima-start-menu > start-menu; then
    chmod 755 start-menu; chcon --reference=/usr/libexec/ultima/ultima-start-menu start-menu
    mount --bind start-menu /usr/libexec/ultima/ultima-start-menu; systemctl start ultima-start-menu; /usr/libexec/ultima/ultima-start-menu; cat /boot/grub2/custom.cfg
fi
state""")

    def again(name):
        """Restart and log in again."""
        nonlocal pc
        pc.type("sudo systemctl reboot\n")
        time.sleep(3)
        pc.type(PASSWORD + "\n")
        try:
            pc.vm.wait(180)
        except subprocess.TimeoutExpired:
            pass
        pc.off()
        pc = PC(name, False)
        pc.watch(90, 10)

    def login(name, seconds):
        pc.type(PASSWORD + "\n")
        pc.watch(40, 5)
        return pc.run("tester", PASSWORD, name + ".sh", f"@@ {name}-DONE", seconds)

    def until_it_stays(name, seconds):
        """Every restart ends the virtual PC, so start it again until it keeps running."""
        nonlocal pc
        again(name + "-0")
        for n in range(1, 8):
            try:
                pc.vm.wait(seconds)
            except subprocess.TimeoutExpired:
                break
            print("   the PC restarts itself", flush=True)
            pc.off()
            pc = PC(f"{name}-{n}", False)
            pc.watch(60, 10)

    def without_a_start():
        until_it_stays("nostart", 200)
        need(login("up5", 200), "ProtOS starts again after the update that could not start")
        need("@@ version original, files: papers changed" in read(pc), "the update that could not start has undone itself")

    if THEN == "nostart":
        need(pc.run("tester", PASSWORD, "quick.sh", "@@ quick-DONE", 3000), "an update that cannot even start is put in")
        without_a_start()
        pc.off()
        return

    need(pc.run("tester", PASSWORD, "up1.sh", "@@ up1-DONE", 3000), "the update gets ready")
    need("@@ switched" in read(pc) and "@@ updated" in read(pc), "the update is downloaded and waits for the restart")
    need("@@ it keeps the PC awake" in read(pc), "the PC does not fall asleep during an update")
    again("updated")
    need(login("up2", 300), "ProtOS starts after the update")
    need("@@ version 3, files: papers changed" in read(pc), "the new version runs, with all files and settings")
    need("@@ rolled back" in read(pc), "going back is accepted")
    again("back")
    need(login("up3", 1500), "ProtOS starts after going back")
    need("@@ version original, files: papers changed" in read(pc), "the old version runs again, with all files and settings")
    need("@@ broken update is in" in read(pc), "a broken update is put in")
    until_it_stays("broken", 330)
    need(login("up4", 1500), "ProtOS starts again after the broken update")
    need("@@ version original, files: papers changed" in read(pc), "the broken update has undone itself")
    need("@@ update without a start is in" in read(pc), "an update that cannot even start is put in")
    without_a_start()
    pc.key("ctrl", "alt", "f1")
    time.sleep(5)
    pc.shot("-end")
    pc.off()


def read(pc):
    return open(pc.serial, errors="replace").read()


THEN = ""
if INSTALL.startswith("installed-"):       # installed-use:store: like text, then that part of test-apps.py on the installed system
    INSTALL, THEN = "text", INSTALL[10:]
if not SETUP:
    subprocess.run(["truncate", "-s", "64G", "disk.img"], check=True)
if OLD_WINDOWS or SETUP:
    # A stand-in for Windows: it writes one line where the test can read it, and waits.
    open("windows.cfg", "w").write("serial --unit=0 --speed=115200\nterminal_output serial console\necho WINDOWS STARTS HERE\nsleep 600\n")
    subprocess.run("grub-mkstandalone -O x86_64-efi -o windows.efi --modules='serial terminal echo sleep' boot/grub/grub.cfg=windows.cfg", shell=True, check=True)
if SETUP:
    subprocess.run("""set -e; qemu-img convert -O raw pc.vhdx disk.img; rm pc.vhdx; mkdir -p mnt; sfdisk -l disk.img
l=$(sudo losetup -fP --show disk.img); sudo mount ${l}p1 mnt; sudo mkdir -p mnt/EFI/Microsoft/Boot; sudo cp windows.efi mnt/EFI/Microsoft/Boot/bootmgfw.efi; find mnt; sudo umount mnt; sudo losetup -d $l""", shell=True, check=True)
    # What the Windows program writes into the start list of a real PC.
    var = lambda name, data: {"name": name, "guid": "8be4df61-93ca-11d2-aa0d-00e098032b8c", "attr": 7, "data": data.hex()}
    json.dump({"version": 2, "variables": [var("Boot0050", open("entry.bin", "rb").read()), var("BootNext", b"\x50\x00")]}, open("next.json", "w"))
    subprocess.run(["virt-fw-vars", "-i", f"/usr/share/OVMF/OVMF_VARS_4M{SECURE}.fd", "-o", "vars.fd", "--set-json", "next.json"], check=True)
elif OLD_WINDOWS:
    subprocess.run("""set -e; printf 'label: gpt\nsize=100M,type=U\nsize=16M,type=E3C9E316-0B5C-4DB8-817D-F92DF00215AE\ntype=EBD0A0A2-B9E5-4433-87C0-68B6B72699C7\n' | sfdisk -q disk.img
l=$(sudo losetup -fP --show disk.img); sudo mkfs.vfat -n SYSTEM ${l}p1 > /dev/null; sudo mkfs.ntfs -Q -L Windows ${l}p3 > /dev/null; mkdir -p mnt
sudo mount ${l}p1 mnt; sudo mkdir -p mnt/EFI/Microsoft/Boot; sudo cp windows.efi mnt/EFI/Microsoft/Boot/bootmgfw.efi; sudo umount mnt
sudo ntfs-3g ${l}p3 mnt; sudo mkdir -p mnt/Windows/System32 mnt/Users/Anna/Documents; echo old | sudo tee mnt/Users/Anna/Documents/old.txt; sudo umount mnt; sudo losetup -d $l
""", shell=True, check=True)
pc = PC("live", not SETUP)
# The menu goes on by itself after some seconds. A key that comes later than that would answer the welcome question.
end = time.time() + 40 * SLOW
while time.time() < end and "GRUB version" not in read(pc):
    time.sleep(.5)
time.sleep(1.5)
if BASIC:
    pc.key("down")
    time.sleep(.5)
pc.shot("-menu")
pc.key("ret")
pc.watch(40, 2)
pc.watch(30, 10)
pc.shot("-desktop")
if os.environ.get("LIVE_PATCH"):
    need(pc.run("liveuser", "", "patch.sh", "@@ PATCH-DONE", 90), "change applied to the live system")
    time.sleep(5)
    pc.shot("-patched")
def check_live():
    need(pc.run("liveuser", "", "live.sh", "@@ LIVE-DONE", 90), "live system answers")
    need('PRETTY_NAME="ProtOS 0.1' in read(pc), "live system is called ProtOS 0.1")
    need("cosmic-comp" in read(pc), "live desktop is running")
if INSTALL.startswith("apps-"):
    here = os.path.dirname(os.path.abspath(__file__))
    subprocess.run(["cp", here + "/test-apps.py", here + "/test-use.py", "www/"], check=True)
    pc.key("ctrl", "alt", "f3")
    time.sleep(4)
    pc.type("liveuser\n")
    time.sleep(3)
    pc.type("curl -s 10.0.2.2:8000/test-apps.py > a.py\n")
    time.sleep(2)
    open("www/apps.sh", "w").write(f"echo @@ APPS-BEGIN > /dev/ttyS0\npython3 -I a.py {INSTALL[5:]} > /dev/ttyS0 2>&1\n")
    pc.type("curl -s 10.0.2.2:8000/apps.sh > a; sudo bash a\n")
    end = time.time() + 120 * SLOW
    while time.time() < end and "@@ APPS-BEGIN" not in read(pc):
        time.sleep(2)
    pc.shot("-apps-begin")
    if "@@ APPS-BEGIN" not in read(pc):
        need(False, "the test began")
        pc.off()
        sys.exit(1)
    end = time.time() + 3000
    while time.time() < end and "@@ APPS-END" not in read(pc) and pc.vm.poll() is None:
        time.sleep(2)
    for line in re.findall(r"@@ APPS (ok  |FAIL) (.*)", read(pc)):
        need(line[0] != "FAIL", line[1].strip()[:300])
    need("@@ APPS-END" in read(pc), "the test came to its end")
    pc.off()
    sys.exit(1 if failures else 0)
if INSTALL not in ("clicks", "look", "ai"):
    check_live()
if INSTALL == "look":
    pc.key("esc")                       # the welcome question
    time.sleep(4)
    pc.shot("-look0-desktop")

    def look(name, *clicks, wait=6, close=True):
        for at in clicks:
            pc.click(*at)
            time.sleep(wait * SLOW)
        pc.shot(f"-look-{name}")
        if close:
            pc.key("esc")
            time.sleep(2)
            if name.startswith("panel"):
                pc.shot(f"-look-{name}-closed")

    BOTTOM = 776
    look("start-menu", (24, BOTTOM), close=False)
    pc.type("settings")
    time.sleep(3)
    pc.shot("-look-start-search")
    pc.key("ret")
    time.sleep(12 * SLOW)
    pc.shot("-look-settings")
    pc.key("alt", "f4")
    time.sleep(3)
    # The right end of the panel: downloads, trash, corner, clock, Hub.
    for x in 917, 951, 985, 1070, 1168, 1247:
        look(f"panel-{x}", (x, BOTTOM))
    for page in "sound", "about", "open assistant", "open file-search", "open storage", "open update", "open hotspot", "open firewall", "open all-apps", "open ext-earbuds", "appearance", "wired":
        pc.run_quiet(f"cosmic-settings {page}")
        time.sleep(9 * SLOW)
        pc.shot("-look-settings-" + page.replace(" ", "-"))
    pc.run_quiet("cosmic-store settings-extensions")
    time.sleep(20 * SLOW)
    pc.shot("-look-store")
    for app in "ultima-assistant", "cosmic-term", "cosmic-files --trash", "ultima-photos", "cosmic-monitor", "flatpak run io.github.homebound.Homebound":
        pc.run_quiet(app)
        time.sleep(14 * SLOW)
        pc.shot("-look-app-" + app.split()[-1].replace("--", ""))
    check_live()
    need(pc.run("liveuser", "", "after.sh", "@@ AFTER-DONE", 60), "desktop is still alive after clicking around")
    need("@@ CRASHED" not in read(pc), "nothing crashed")
if INSTALL == "clicks":
    NEXT = 405, 702                     # stays in place on every page
    pc.click(764, 400 if SETUP else 343)  # "Install ProtOS" in the welcome question, which says more on the PC's own disk
    time.sleep(5)
    pc.shot("-zone")
    pc.type("vienna")                   # the search has the keyboard
    time.sleep(2)
    pc.shot("-zone-typed")
    pc.key("ret")
    pc.watch(60, 10)
    for page in "2-date", "3-method", "4-storage", "5-account":
        if page == "4-storage" and BESIDE:
            pc.click(*NEXT)             # opens "Reclaim space"
            time.sleep(8)
            pc.shot("-reclaim")
            pc.click(1105, 469)         # make the large partition smaller
            time.sleep(4)
            pc.shot("-shrink")
            pc.click(320, 463)          # on the slider: Windows keeps about 28 of its 68 GB
            time.sleep(2)
            pc.shot("-shrink-typed")
            pc.click(951, 463)          # "Resize"
            time.sleep(4)
            pc.shot("-shrunk")
            pc.click(173, 565)          # "Reclaim space"
            time.sleep(8)
        elif page == "4-storage" and OLD_WINDOWS:
            pc.click(283, 417)          # "Use entire disk"
            time.sleep(3)
            pc.shot("-entire-disk")
            pc.click(*NEXT)
        else:
            pc.click(*NEXT)
        time.sleep(12)
        pc.shot(f"-page{page}")
        if page == "4-storage" and ENCRYPTED:
            pc.click(281, 232)          # "Encrypt my data"
            time.sleep(2)
            pc.shot("-encrypt")
            for y in 416, 528:
                pc.click(500, y)
                pc.type(PASSWORD)
                time.sleep(1)
            pc.shot("-encrypt-typed")
    for at, text in ((642, 288), "tester"), ((616, 357), PASSWORD), ((616, 462), PASSWORD):
        pc.click(*at)
        pc.type(text)
    time.sleep(2)
    pc.shot("-account-filled")
    pc.click(*NEXT)
    time.sleep(10)
    pc.shot("-page6-review")
    if OLD_WINDOWS:
        pc.click(283, 658)              # "I understand that all existing data will be erased"
        time.sleep(2)
        pc.shot("-understood")
    pc.click(*NEXT)
    pc.watch(30, 5)
    # The first of the four progress marks is green while installing; at the end the
    # whole page changes.
    end = time.time() + 2400
    while time.time() < end:
        r, g, b = pc.pixel(179, 346)
        if not (g > r + 20 and g > b + 20):
            break
        pc.shot()
        time.sleep(20)
    time.sleep(10)
    pc.shot("-installed")
    pc.click(564, 298)                  # "Reboot"; the virtual PC switches off instead
    try:
        pc.vm.wait(120)
    except subprocess.TimeoutExpired:
        pc.shot("-no-reboot")
    need(pc.vm.poll() is not None, "installer finishes and restarts the PC")
elif INSTALL in ("text", "ai") and not failures:
    if INSTALL == "ai":
        prepare_ai()
        pc.key("ctrl", "alt", "f3")
        time.sleep(4)
        pc.type("liveuser\n")
        time.sleep(3)
    pc.type("curl -s 10.0.2.2:8000/install.sh > /tmp/i\n")
    time.sleep(2)
    pc.type("sudo bash /tmp/i\n")
    # The installer switches the PC off itself when it is done.
    pc.wait_serial("@@ INSTALL-DONE", 2400)
    # It switches the PC off right after "Complete!", sometimes before anything else is written.
    need(re.search("Installation complete|Complete!", read(pc)) and not re.search(r"@@ INSTALL-EXIT [1-9]", read(pc)), "installer finishes")
if INSTALL in ("clicks", "text", "ai") and not failures:
    try:
        pc.vm.wait(60)
    except subprocess.TimeoutExpired:
        pass
    pc.off()
    pc = PC("disk", False)
    open_disk(pc)
    pc.watch(60, 3)
    pc.watch(30, 10)
    pc.type(PASSWORD + "\n")            # on the login screen
    pc.watch(60, 5)
    time.sleep(150)
    need(pc.run("tester", PASSWORD, "disk.sh", "@@ DISK-DONE", 90), "installed system starts and accepts the login")
    need('PRETTY_NAME="ProtOS 0.1' in read(pc), "installed system is called ProtOS 0.1")
    need("cosmic-panel" in read(pc), "installed system reaches the desktop")
    if ENCRYPTED:
        need("crypto_LUKS" in read(pc), "the disk is encrypted")
    if SETUP:
        open("www/room.sh", "w").write("""exec > /dev/ttyS0 2>&1; export LC_ALL=C SYSTEMD_PAGER=cat
systemctl status ultima-setup-cleanup | head -20; lsblk -b -o NAME,SIZE,PARTTYPE,FSTYPE,LABEL; df -h /var; efibootmgr; ls -R /boot/efi/EFI | head -40
lsblk -nro PARTTYPE | grep -qi 50726f74 || echo "@@ installer is gone"
[ $(df --output=size -B1G /var | tail -1) -ge 50 ] && echo "@@ ProtOS has grown"
[ -e /boot/efi/EFI/ProtOS-Setup ] || echo "@@ first step is gone"
d=$(lsblk -nrpo NAME,FSTYPE | awk '$2 == "ntfs" { print $1; exit }'); mkdir -p /run/w; mount -t ntfs3 -o ro $d /run/w && cat /run/w/Users/Anna/Documents/letter.txt && ls /run/w/Users/Anna/Pictures | wc -l
echo "@@ ROOM-DONE"
""")
        need(pc.run("tester", PASSWORD, "room.sh", "@@ ROOM-DONE", 90), "ProtOS runs from the disk")
        need("Dear Bob" in read(pc), "the files of Windows are still there")
        need("@@ installer is gone" in read(pc) and "@@ first step is gone" in read(pc), "the installer has taken itself off the disk")
        need("@@ ProtOS has grown" in read(pc), "ProtOS has its room")
    if BESIDE or SETUP:
        pc = into_windows(pc)
        if SETUP:
            pc = without_windows(pc)
        pc.off()
        sys.exit(1 if failures else 0)
    if THEN in ("update", "nostart"):
        updates(pc)
        sys.exit(1 if failures else 0)
    if THEN:
        here = os.path.dirname(os.path.abspath(__file__))
        subprocess.run(["cp", here + "/test-apps.py", here + "/test-use.py", "www/"], check=True)
        open("www/apps.sh", "w").write(f"curl -s 10.0.2.2:8000/test-apps.py > /tmp/a.py; python3 -I /tmp/a.py {THEN} > /dev/ttyS0 2>&1\n")
        pc.type("curl -s 10.0.2.2:8000/apps.sh > /tmp/a; sudo bash /tmp/a\n")
        time.sleep(3)
        pc.type(PASSWORD + "\n")
        end = time.time() + 1800
        while time.time() < end and "@@ APPS-END" not in read(pc) and pc.vm.poll() is None:
            time.sleep(2)
        for line in re.findall(r"@@ APPS (ok  |FAIL) (.*)", read(pc)):
            need(line[0] != "FAIL", line[1].strip()[:300])
        need("@@ APPS-END" in read(pc), "the test came to its end")
        pc.off()
        sys.exit(1 if failures else 0)
    if INSTALL == "ai":
        pc.type("curl -s 10.0.2.2:8000/ai.sh > /tmp/a; sudo bash /tmp/a\n")
        time.sleep(3)
        pc.type(PASSWORD + "\n")
        seen, end = 0, time.time() + 4500
        while time.time() < end and "@@ AI-DONE" not in read(pc) and pc.vm.poll() is None:
            for name in re.findall(r"@@ SHOT (\S+)", read(pc))[seen:]:
                seen += 1
                pc.shot("-" + name)
            time.sleep(.5)
        for line in re.findall(r"@@ AI (ok  |FAIL) (.*)", read(pc)):
            need(line[0] != "FAIL", "AI: " + line[1].strip()[:300])
        need("@@ AI-FAILED" in read(pc), "AI test came to its end")
        # Search in the Start menu, as a person does it.
        for n, text in enumerate(("dog", "electricity bill", "beach")):
            pc.click(24, 776)
            time.sleep(4)
            pc.type(text)
            time.sleep(6)
            pc.shot(f"-start-{n}-" + text.replace(" ", "-"))
            pc.key("esc")
            time.sleep(1)
            pc.key("esc")
            time.sleep(2)
        sleep_and_wake(pc)
        pc.off()
        sys.exit(1 if failures else 0)
    # The everyday start: the first one after installing does extra work.
    pc.type("sudo systemctl poweroff\n")
    time.sleep(3 * SLOW)
    pc.type(PASSWORD + "\n")
    try:
        pc.vm.wait(120 * SLOW)
    except subprocess.TimeoutExpired:
        pass
    pc.off()
    pc = PC("again", False)
    open_disk(pc)
    pc.watch(60, 2)
    pc.watch(30, 10)
    pc.type(PASSWORD + "\n")
    pc.watch(60, 3)
    time.sleep(150)
    need(pc.run("tester", PASSWORD, "disk.sh", "@@ DISK-DONE", 90), "installed system starts a second time")
pc.off()
sys.exit(1 if failures else 0)
