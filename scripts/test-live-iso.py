#!/usr/bin/env python3
"""Start a live ISO in a virtual PC, install it to an empty disk, then start that disk.

Usage: test-live-iso.py <iso> <uefi|bios> [clicks|text]
clicks installs through the installer's window with mouse and keyboard, the way a person
does; text installs with an answer file. Without either it only starts the live desktop.
LIVE_PATCH=<script> runs that script as root in the live system first, to try a change
without building a new ISO. Needs QEMU, KVM and (for uefi) OVMF. Leaves screenshots in shots/ and logs in *.log,
and exits with an error if a step does not get where it should.
"""
import http.server, json, os, re, socket, subprocess, sys, threading, time

ISO, FIRMWARE = sys.argv[1:3]
INSTALL = sys.argv[3] if len(sys.argv) > 3 else ""
PASSWORD = "ultimatest1"
os.makedirs("shots", exist_ok=True)
os.makedirs("www", exist_ok=True)

DIAG = """exec > /dev/ttyS0 2>&1
export SYSTEMD_PAGER=cat SYSTEMD_COLORS=0
echo; echo "@@ $1"; cat /etc/os-release /proc/cmdline; uname -r
echo "@@ failed units"; systemctl --failed --no-legend --plain
echo "@@ time"; systemd-analyze; systemctl get-default; systemctl is-active graphical.target
echo "@@ gpu"; lsmod | grep -E '^(nvidia|nouveau|amdgpu|i915|xe|virtio_gpu)'
echo "@@ disks"; lsblk -o NAME,SIZE,TYPE,FSTYPE,TRAN,MOUNTPOINTS; df -h / /var/tmp; findmnt -no OPTIONS /sysroot
echo "@@ sessions"; loginctl --no-legend; pgrep -a cosmic | head -30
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
timeout 1500 anaconda --text --noninteractive --kickstart=/tmp/test.ks
echo "@@ INSTALL-EXIT $?"
tail -n 60 /tmp/anaconda.log; grep -iE 'error|traceback' -A12 /tmp/program.log /tmp/storage.log | tail -60
echo "@@ INSTALL-DONE"
sync; systemctl poweroff
""")
if os.environ.get("LIVE_PATCH"):
    open("www/patch.sh", "w").write(open(os.environ["LIVE_PATCH"]).read() + """
echo "@@ PATCH-DONE" > /dev/ttyS0
for s in $(loginctl list-sessions --no-legend | awk '{print $1}'); do
  [ "$(loginctl show-session "$s" -P Type)" = wayland ] && chvt "$(loginctl show-session "$s" -P VTNr)"
done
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


threading.Thread(target=http.server.ThreadingHTTPServer(("127.0.0.1", 8000), Quiet).serve_forever, daemon=True).start()

SHIFTED = {"|": "backslash", ">": "dot", "&": "7", "_": "minus", ":": "semicolon"}
PLAIN = {" ": "spc", "/": "slash", "-": "minus", ".": "dot", "\n": "ret"}


class PC:
    def __init__(self, name, with_iso):
        self.name, self.t0 = name, time.time()
        self.serial = f"serial-{name}.log"
        cmd = ["qemu-system-x86_64", "-machine", "q35,accel=kvm", "-cpu", "host", "-smp", "4", "-m", "8192",
               "-device", "qemu-xhci,id=xhci", "-device", "usb-tablet", "-device", "virtio-vga", "-display", "none", "-no-reboot",
               "-nic", "user,model=virtio-net-pci", "-audiodev", "none,id=a0", "-device", "ich9-intel-hda", "-device", "hda-duplex,audiodev=a0",
               "-serial", f"file:{self.serial}", "-qmp", f"unix:{name}.sock,server,nowait",
               "-drive", "if=none,id=d0,format=raw,discard=unmap,file=disk.img", "-device", "ide-hd,bus=ide.0,drive=d0,bootindex=1" if not with_iso else "ide-hd,bus=ide.0,drive=d0"]
        if with_iso:
            cmd += ["-drive", f"if=none,id=stick,format=raw,readonly=on,file={ISO}",
                    "-device", "usb-storage,bus=xhci.0,drive=stick,removable=on,bootindex=1"]
        if FIRMWARE == "uefi":
            if not os.path.exists("vars.fd"):
                subprocess.run(["cp", "/usr/share/OVMF/OVMF_VARS_4M.fd", "vars.fd"], check=True)
            cmd += ["-drive", "if=pflash,format=raw,readonly=on,file=/usr/share/OVMF/OVMF_CODE_4M.fd", "-drive", "if=pflash,format=raw,file=vars.fd"]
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
        self.call("input-send-event", events=[{"type": "abs", "data": {"axis": "x", "value": x * 32767 // 1280}},
                                              {"type": "abs", "data": {"axis": "y", "value": y * 32767 // 800}}])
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

    def watch(self, seconds, every=10):
        end = time.time() + seconds
        while time.time() < end and self.vm.poll() is None:
            self.shot()
            time.sleep(every)

    def wait_serial(self, marker, seconds, every=30):
        end = time.time() + seconds
        while time.time() < end:
            if marker in open(self.serial, errors="replace").read():
                return True
            if self.vm.poll() is not None:
                return marker in open(self.serial, errors="replace").read()
            self.shot()
            time.sleep(every)
        return False

    def run(self, user, password, script, marker, seconds):
        """Log in on a text console and run one of the scripts above as root."""
        self.key("ctrl", "alt", "f3")
        time.sleep(4)
        self.type(user + "\n")
        time.sleep(3)
        if password:
            self.type(password + "\n")
            time.sleep(4)
        self.shot("-console")
        self.type(f"curl -s 10.0.2.2:8000/{script} > /tmp/t\n")
        time.sleep(3)
        self.type("sudo bash /tmp/t\n")
        if password:
            time.sleep(2)
            self.type(password + "\n")
        done = self.wait_serial(marker, seconds)
        self.shot("-after")
        return done

    def off(self):
        if self.vm.poll() is None:
            self.call("quit")
            self.vm.wait(30)


failures = []


def need(ok, what):
    print(("ok    " if ok else "FAIL  ") + what, flush=True)
    if not ok:
        failures.append(what)


def read(pc):
    return open(pc.serial, errors="replace").read()


subprocess.run(["truncate", "-s", "64G", "disk.img"], check=True)
pc = PC("live", True)
pc.watch(12, 3)
pc.shot("-menu")
pc.key("ret")
pc.watch(40, 2)
pc.watch(30, 10)
pc.shot("-desktop")
if os.environ.get("LIVE_PATCH"):
    need(pc.run("liveuser", "", "patch.sh", "@@ PATCH-DONE", 90), "change applied to the live system")
    time.sleep(5)
    pc.shot("-patched")
if INSTALL != "clicks":
    need(pc.run("liveuser", "", "live.sh", "@@ LIVE-DONE", 90), "live system answers")
    need('PRETTY_NAME="Ultima OS' in read(pc), "live system is called Ultima OS")
    need("cosmic-comp" in read(pc), "live desktop is running")
if INSTALL == "clicks":
    NEXT = 405, 702                     # stays in place on every page
    pc.click(764, 343)                  # "Install Ultima OS" in the welcome question
    pc.watch(60, 10)
    for page in "2-date", "3-method", "4-storage", "5-account":
        pc.click(*NEXT)
        time.sleep(12)
        pc.shot(f"-page{page}")
    for at, text in ((642, 288), "tester"), ((616, 357), PASSWORD), ((616, 462), PASSWORD):
        pc.click(*at)
        pc.type(text)
    time.sleep(2)
    pc.shot("-account-filled")
    pc.click(*NEXT)
    time.sleep(10)
    pc.shot("-page6-review")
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
elif INSTALL == "text" and not failures:
    pc.type("curl -s 10.0.2.2:8000/install.sh > /tmp/i\n")
    time.sleep(2)
    pc.type("sudo bash /tmp/i\n")
    # The installer switches the PC off itself when it is done.
    pc.wait_serial("@@ INSTALL-DONE", 2400)
    need("Installation complete" in read(pc) and not re.search(r"@@ INSTALL-EXIT [1-9]", read(pc)), "installer finishes")
if INSTALL and not failures:
    try:
        pc.vm.wait(60)
    except subprocess.TimeoutExpired:
        pass
    pc.off()
    pc = PC("disk", False)
    pc.watch(60, 3)
    pc.watch(30, 10)
    pc.type(PASSWORD + "\n")            # on the login screen
    pc.watch(60, 10)
    need(pc.run("tester", PASSWORD, "disk.sh", "@@ DISK-DONE", 90), "installed system starts and accepts the login")
    need('PRETTY_NAME="Ultima OS' in read(pc), "installed system is called Ultima OS")
    need("cosmic-panel" in read(pc), "installed system reaches the desktop")
pc.off()
sys.exit(1 if failures else 0)
