#!/usr/bin/env python3
"""Runs inside an installed ProtOS (started by test-live-iso.py, mode ai): does the AI work?

Looks for files by what they mean and what is in the pictures, talks to the assistant, lets the PC speak
and write down again, and checks that the memory is given back. Writes to the serial port.
"""
import base64, io, json, os, pwd, re, sqlite3, subprocess, sys, time, urllib.request

WHO = pwd.getpwuid(1000)
HOME = os.path.realpath(WHO.pw_dir)
WEB = "http://10.0.2.2:8000/ai/"
DATA = HOME + "/.local/share/ultima"
ENV = {"HOME": HOME, "USER": WHO.pw_name, "LANG": "en_US.UTF-8", "PATH": "/usr/bin:/usr/sbin", "XDG_RUNTIME_DIR": "/run/user/1000",
       "DBUS_SESSION_BUS_ADDRESS": "unix:path=/run/user/1000/bus", "WAYLAND_DISPLAY": "wayland-1", "XDG_SESSION_TYPE": "wayland", "XDG_CURRENT_DESKTOP": "COSMIC"}
bad = []


def say(*words):
    print(*words, flush=True)


def check(ok, what):
    say("@@ AI", "ok  " if ok else "FAIL", what)
    if not ok:
        bad.append(what)


def user(*cmd, seconds=120, **more):
    try:
        r = subprocess.run(["runuser", "-u", WHO.pw_name, "--", *cmd], env=ENV, capture_output=True, text=True, timeout=seconds, cwd=HOME, **more)
        return r.returncode, r.stdout.strip(), r.stderr.strip()
    except subprocess.TimeoutExpired:
        return 124, "", "took too long"


def start(*cmd):
    subprocess.Popen(["runuser", "-u", WHO.pw_name, "--", *cmd], env=ENV, cwd=HOME, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, start_new_session=True)


def shot(name):
    say("@@ SHOT", name)
    time.sleep(3)


def root(cmd):
    return subprocess.run(["bash", "-c", cmd], capture_output=True, text=True).stdout.strip()


def memory(when):
    say("memory", when + ":", root("free -m | awk '/Mem/{print $3 \" MB used, \" $7 \" MB usable\"}'"), "|",
        root("ps -eo rss,args --sort=-rss | grep -E 'llama|ultima-(enrich|search)d' | grep -v grep | awk '{printf \"%s %d MB; \", $2, $1/1024}'"))


def ask(port, path, body, seconds=300):
    t = time.time()
    r = urllib.request.Request(f"http://127.0.0.1:{port}{path}", json.dumps(body).encode(), {"Content-Type": "application/json"})
    return json.load(urllib.request.urlopen(r, timeout=seconds)), time.time() - t


def search(q):
    t = time.time()
    for _ in range(40):
        hits, more = search_once(q)
        if not more:
            break
        time.sleep(1.5)         # as the Start menu does it
    return hits, time.time() - t


def search_once(q):
    code, out, err = user("busctl", "--user", "--json=short", "call", "org.ultima.Search", "/org/ultima/Search", "org.ultima.Search", "Search", "ssu", q, "all", "20")
    try:
        d = json.loads(json.loads(out)["data"][0])
    except (ValueError, KeyError, IndexError):
        say("  no answer", out[:200], err[:200])
        return [], False
    return [(h["filename"], h["confidence_pct"], h["match_label"]) for h in d["hits"]], d.get("more_coming", False)


# ---------------------------------------------------------------- what is there
say("@@ AI-START")
say(root("ultima-ai-dispatch --probe; ultima-ai-allowed && echo 'AI is on'; systemctl is-active ultima-ai.socket ultima-ai-search.socket"))
WEAK = subprocess.run(["ultima-ai-allowed"]).returncode != 0
session = next((s for s in root("loginctl list-sessions --no-legend | awk '{print $1}'").split()
                if "wayland" in root(f"loginctl show-session {s} -p Type") and WHO.pw_name in root(f"loginctl show-session {s} -p Name")), None)
vt = root(f"loginctl show-session {session} -p VTNr --value") if session else "1"
root(f"chvt {vt or 1}")
time.sleep(2)

root("systemctl mask --runtime sleep.target suspend.target")     # nobody touches the keyboard for a long time
user("mkdir", "-p", HOME + "/.config/cosmic/com.system76.CosmicIdle/v1")
for what in "screen_off_time", "suspend_on_ac_time":
    user("tee", f"{HOME}/.config/cosmic/com.system76.CosmicIdle/v1/{what}", input="None")

photos = dict(l.split() for l in urllib.request.urlopen(WEB + "photos.txt").read().decode().splitlines())   # name in the PC -> what it shows
for folder in "Pictures", "Documents", "Music":
    user("mkdir", "-p", f"{HOME}/{folder}")
for name in photos:
    user("curl", "-sSfo", f"{HOME}/Pictures/{name}", WEB + name)
for name, text in {
    "scan-0412.txt": "Západoslovenská energetika\nFaktúra č. 7203311 za elektrinu, december 2026\nSpolu na úhradu: 84,20 EUR\nSplatnosť: 15. 1. 2027\n",
    "page-7.md": "# Sunday\n\nPeel six apples and slice them. Mix flour, sugar, butter and cinnamon. Bake at 180 degrees for 45 minutes.\n",
    "letter.txt": "Dear tenant,\n\nfrom 1 March the monthly payment for your flat goes up from 620 to 655 euros. Please change your standing order.\n",
}.items():
    user("tee", f"{HOME}/Documents/{name}", input=text)
user("python3", "-c", """
from PIL import Image, ImageDraw, ImageFont
import glob
i = Image.new("RGB", (900, 600), "white"); d = ImageDraw.Draw(i)
f = ImageFont.truetype(next(p for p in glob.glob("/usr/share/fonts/**/*.ttf", recursive=True) if "Regular" in p and "Sans" in p and "Symbol" not in p), 64)
d.text((60, 200), "CONCERT IN BRATISLAVA\\n17 APRIL AT 19:00", fill="black", font=f); i.save("Pictures/IMG_3001.png")""")
speech = "Do not forget to call the dentist on Friday morning."
t = time.time()
code, _, err = user("ultima-speak", "--out", f"{HOME}/Music/note-1.wav", speech)
check(code == 0 or WEAK, f"the PC speaks ({time.time() - t:.0f} s) {err[-200:]}")
say(root(f"ls -la {HOME}/Pictures {HOME}/Documents {HOME}/Music"))
memory("before")

# ---------------------------------------------------------------- looking into the files
user("systemctl", "--user", "set-environment", "ULTIMA_SETTLE_SECONDS=0")
user("systemctl", "--user", "restart", "ultima-enrichd.service")
if WEAK:
    time.sleep(20)
    for q, want in ("IMG_2003", "IMG_2003.jpg"), ("standing order", "letter.txt"), ("elektrinu", "scan-0412.txt"), ("cinnamon", "page-7.md"):
        hits, took = search(q)
        check(bool(hits) and hits[0][0] == want, f"finds {q!r} without AI ({took:.2f} s): {hits[:3]}")
    check(not root("pgrep -af 'llama-server|whisper'"), "no AI is running")
    memory("at the end")
    say("@@ AI-FAILED", bad)
    say("@@ AI-DONE")
    sys.exit()
time.sleep(5)
say("enrichd:", user("systemctl", "--user", "is-active", "ultima-enrichd.service")[1])
expected, t, seen = len(photos) + 5, time.time(), -1
while time.time() - t < 900:
    try:
        db = sqlite3.connect(f"file:{DATA}/search/search.db?mode=ro", uri=True, timeout=5)
        count = [db.execute(q).fetchone()[0] for q in ("SELECT COUNT(*) FROM files", "SELECT COUNT(DISTINCT file_id) FROM chunk_embeddings")]
    except sqlite3.Error as e:
        count = [0, 0]
    if count[1] != seen:
        seen = count[1]
        say(f"after {time.time() - t:.0f} s: {count[0]} files, {count[1]} understood, load {os.getloadavg()[0]:.1f}")
    if seen >= expected:
        break
    time.sleep(5)
check(seen >= expected, f"all {expected} files were looked into ({seen} in {time.time() - t:.0f} s)")
memory("while looking into files")
time.sleep(60)          # the last step is a summary of the documents
db = sqlite3.connect(f"file:{DATA}/search/search.db?mode=ro", uri=True, timeout=5)
for row in db.execute("SELECT filename, file_type, summary, objects_csv, people_csv FROM files"):
    say("  file", row)
for row in db.execute("SELECT f.filename, c.chunk_type, c.start_sec, substr(c.text,1,160) FROM chunks c JOIN files f ON f.id=c.file_id"):
    say("  words", row)


is_a = {v: k for k, v in photos.items()}
QUESTIONS = [("dog", is_a["dog"]), ("a dog", is_a["dog"]), ("pes", is_a["dog"]), ("bird", is_a["eagle"]), ("žirafa", is_a["giraffe"]), ("horses in a field", is_a["horses"]), ("beach", is_a["kite"]),
             ("football player", is_a["messi5"]), ("woman with a hat", is_a["lena"]), ("fruit", is_a["fruits"]), ("butterfly", is_a["butterfly"]), ("photos of houses", is_a["home"]),
             ("electricity bill", "scan-0412.txt"), ("faktúra", "scan-0412.txt"), ("apple cake recipe", "page-7.md"), ("rent increase", "letter.txt"),
             ("concert", "IMG_3001.png"), ("dentist", "note-1.wav")]
for again in "first time", "again":
    good = 0
    for q, want in QUESTIONS:
        hits, took = search(q)
        ok = bool(hits) and hits[0][0] == want
        good += ok
        say(f"  search {q!r:24} {took:5.2f} s, {len(hits):2} found, {'right' if ok else 'WRONG, wanted ' + want}:", hits[:3])
    check(good >= len(QUESTIONS) - 2, f"search, {again}: {good} of {len(QUESTIONS)} have the right file on top")
for q in "spaceship", "asdfgh qwerty", "birthday party":
    hits, took = search(q)
    check(len(hits) <= 2, f"nothing fits {q!r}: {len(hits)} found {hits[:3]}")
memory("after searching")

# ---------------------------------------------------------------- the model of the assistant
say("doors:", root("ps -eZo label,args | grep [s]ocket-proxyd; journalctl -b --no-pager -o cat | grep -E 'avc:.*denied|connect to remote host' | sort | uniq -c | tail -8"))
try:
    d, took = ask(11435, "/v1/chat/completions", {"model": "lfm3-vl", "max_tokens": 40, "messages": [{"role": "user", "content": "What is the capital of Slovakia? One sentence."}]})
    say("first answer after", round(took), "s:", d["choices"][0]["message"]["content"], {k: round(v, 1) for k, v in d.get("timings", {}).items() if k.endswith("per_second")})
    check("Bratislava" in d["choices"][0]["message"]["content"], "the model answers a question")
    for thing in "dog", "kite", "fruits":
        with open(f"{HOME}/Pictures/{is_a[thing]}", "rb") as f:
            url = "data:image/jpeg;base64," + base64.b64encode(f.read()).decode()
        d, took = ask(11435, "/v1/chat/completions", {"model": "lfm3-vl", "max_tokens": 60, "messages": [{"role": "user", "content": [
            {"type": "image_url", "image_url": {"url": url}}, {"type": "text", "text": "What is in this picture? One short sentence."}]}]})
        text = d["choices"][0]["message"]["content"]
        check(re.search({"dog": "dog", "kite": "kite|beach", "fruits": "fruit|apple|orange"}[thing], text, re.I), f"the model sees the picture ({thing}, {took:.0f} s): {text}")
except Exception as e:
    check(False, f"the model answers: {e!r} {getattr(e, 'read', lambda: b'')()[:300]}")
    say(root("journalctl -b --no-pager -u ultima-llama-server -u ultima-ai-proxy | tail -40"))
memory("with the assistant's model")

# ---------------------------------------------------------------- the assistant's window
root("pkill -f ultima-welcome")
threads = DATA + "/assistant/threads.json"


def answer(prompt, fits, name):
    if name == "1":
        start("ultima-assistant", prompt)
    else:
        user("busctl", "--user", "call", "org.ultima.Assistant", "/org/ultima/Assistant", "org.ultima.Assistant", "OpenWithPrompt", "s", prompt)
    t = time.time()
    while time.time() - t < 240:
        m = messages()
        if len(m) >= 2 and m[0]["text"] == prompt and not m[-1]["is_user"]:
            break
        time.sleep(1)
    else:
        shot("assistant-" + name)
        check(False, f"assistant {prompt!r}: no answer in 4 minutes (perhaps it asks for permission)")
        return
    time.sleep(1)
    shot("assistant-" + name)
    m = messages()[-1]
    check(re.search(fits, m["text"], re.I), f"assistant {prompt!r} ({time.time() - t - 4:.0f} s): {m['text'][:900]!r} steps {(m.get('trace') or {}).get('steps')} buttons {[a['label'] for a in m['actions']]}")


def messages():
    """The newest chat."""
    try:
        return json.load(open(threads))[0]["messages"]
    except (OSError, ValueError, IndexError):
        return []


answer("What is the capital of Slovakia?", "Bratislava", "1")
answer("What is 17% of 2480?", r"421[.,]6", "2")
answer("Find my electricity bill", "scan-0412|84", "3")
answer("Which of my photos shows a dog?", re.escape(is_a["dog"].split(".")[0]), "4")
answer("How much is my electricity bill and until when must I pay it?", "84", "5")
answer("Aké je hlavné mesto Francúzska?", "Par[ií][žs]", "6")
answer("Write me two sentences about old computers.", "comput", "7")
answer("Open the calculator", "open|start|here", "8")
check(user("pgrep", "-f", "gnome-calculator")[0] == 0, "the calculator is really open")
answer("Koľko mám zaplatiť za elektrinu?", "84", "9")
say("cut off from the internet:", root("nft list ruleset | grep -A9 ultima_netguard"))
check(not root("pgrep -af 'pkexec|polkit-agent-helper'"), "nobody is asked for a password")
check(user("pgrep", "-x", "ultima-assistan")[0] == 0, "the assistant's window is still open")

# ---------------------------------------------------------------- speech to text, faces
t = time.time()
user("ffmpeg", "-y", "-loglevel", "error", "-i", f"{HOME}/Music/note-1.wav", "-ar", "16000", "-ac", "1", f"{HOME}/n.wav")
code, heard, err = user("ultima-transcribe", f"{HOME}/n.wav")
check("dentist" in heard, f"writes down speech ({time.time() - t:.0f} s): {heard!r} {err[-200:]}")
code, out, err = user("ultima-vision-worker", f"{HOME}/Pictures/{is_a['lena']}")
check(code == 0 and len(json.loads(out)["faces"]) == 1, f"finds the face in a photo {err[-200:]}")

# ---------------------------------------------------------------- afterwards
user("pkill", "-x", "ultima-assistan")
say(root("coredumpctl --no-legend list 2>/dev/null"))
check(not root("coredumpctl --no-legend list 2>/dev/null"), "no program crashed")
say(root("systemctl --failed --no-legend --plain"), user("systemctl", "--user", "--failed", "--no-legend", "--plain")[1])
say(root("journalctl -b --no-pager -o cat -u 'ultima-ai*' -u ultima-llama-server | grep -vE '^slot|^srv' | tail -40"))
say(root("journalctl -b --no-pager _UID=1000 -p 5 | grep -iE 'ultima' | tail -40"))
shot("before-waiting")
say("waiting until the models leave the memory")
t = time.time()
while time.time() - t < 780 and "active" in root("systemctl is-active ultima-llama-server ultima-ai-search").split():
    time.sleep(15)
check("active" not in root("systemctl is-active ultima-llama-server ultima-ai-search").split(), f"unused models leave the memory ({(time.time() - t) / 60:.0f} min)")
memory("at the end")
say("@@ AI-FAILED", bad)
say("@@ AI-DONE")
