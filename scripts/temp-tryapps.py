"""tryapps.py <list.json> <share> <of how many> [most] [packages...]: does each app start, stay and draw something? One line of JSON per app in tried/."""
import concurrent.futures, hashlib, json, os, random, re, shutil, subprocess, sys, time
from PIL import Image
LIST, SHARE, OF, MOST = sys.argv[1], int(sys.argv[2]), int(sys.argv[3]), int(sys.argv[4]) if len(sys.argv) > 4 else 10**9
MIRRORS = ["https://mirror.fcix.net/fdroid/repo", "https://opencolo.mm.fcix.net/fdroid/repo", "https://plug-mirror.rcac.purdue.edu/fdroid/repo", "https://f-droid.org/repo"]
apps = sorted(json.load(open(LIST))["apps"], key=lambda a: a["package"])
ALWAYS = "net.gsantner.markor org.videolan.vlc org.schabi.newpipe app.organicmaps org.lichess.mobileV2 org.andstatus.game2048 com.beemdevelopment.aegis de.danoeh.antennapod com.unciv.app org.fossify.gallery".split()
if MOST < 1000:
    random.Random(1).shuffle(apps); apps = [a for a in apps if a["package"] in ALWAYS] + [a for a in apps if a["package"] not in ALWAYS and a["size"] < 60e6][:MOST - len(ALWAYS)]
if sys.argv[5:]: apps = [a for a in apps if a["package"] in sys.argv[5:]]
apps = [a for a in apps if a["size"] < 400e6][SHARE::OF]
os.makedirs("tried/shots", exist_ok=True); os.makedirs("tried/logs", exist_ok=True)
T0 = time.time()

def picture(f):
    try: i = Image.open(f).convert("RGB")
    except Exception: return 0, 0.0, None
    s = i.resize((108, 192)); c = s.getcolors(30000); most = max(n for n, _ in c)
    return len(c), 1 - most / (108 * 192), i

def one(a):
    r = once(a)
    # A second try for what failed: a busy machine or a lost connection must not count against an app.
    if r.get("why") or r.get("exit") or r.get("crash") or r.get("colours", 0) < 12 and not r.get("secret"):
        again = once(a); again["first"] = {k: r.get(k) for k in ("why", "exit", "crash", "colours")}; return again
    return r

def once(a):
    p = a["package"]; d = f"/tmp/t/{p}"; r = {"package": p, "code": a["code"], "size": a["size"]}
    os.makedirs(d, exist_ok=True); f = f"{d}/a.apk"
    try:
        for m in MIRRORS[SHARE % 3:3] + MIRRORS[:SHARE % 3] + MIRRORS[3:]:
            if subprocess.run(["curl", "-fsSL", "--connect-timeout", "10", "--max-time", "240", "-o", f, m + a["file"]]).returncode == 0 and hashlib.sha256(open(f, "rb").read()).hexdigest() == a["sha256"]: break
        else: return {**r, "why": "download"}
        t = time.time()
        # (the network is there, as for somebody who installs it from the Store)
        o = subprocess.run(["timeout", "-k", "5", "100", "/usr/lib/ultima-android/ultima-android", f, "--sys", "/usr/lib/ultima-android/image", "--data", d + "/data", "--no-adb", "--net", "--size", "800x1280", "--landscape", "--dpi", "160", "--script", f"wait 14000; shot {d}/a.png; wait 4000; shot {d}/b.png; mem"], capture_output=True, text=True, errors="replace")
        log = o.stdout + o.stderr; r["secs"] = round(time.time() - t, 1); r["exit"] = o.returncode
        # only what ends the app: many write errors into the log and go on
        fatal = [l[:300] for l in log.splitlines() if "Crash(" in l or "panicked" in l]
        r["crash"] = (fatal + [l[:300] for l in log.splitlines() if "Caused by" in l])[:4] if fatal else []
        r["secret"] = "black in this picture" in log; r["web"] = next((l[:200] for l in log.splitlines() if l.startswith("web:")), "")
        r["drew"] = "Drawn(" in log
        r["colours"], r["drawn"], i = picture(d + "/b.png")
        if i: i.resize((320, 200)).save(f"tried/shots/{p}.jpg", quality=60)
        if r["exit"] or r["crash"] or (r["colours"] < 12 and not r["secret"]) or MOST < 1000: open(f"tried/logs/{p}.txt", "w").write(log[:3000] + "\n...\n" + log[-9000:])
        return r
    except Exception as e: return {**r, "why": repr(e)[:200]}
    finally: shutil.rmtree(d, ignore_errors=True)

with concurrent.futures.ThreadPoolExecutor(int(os.environ.get("AT_ONCE", "4"))) as pool, open(f"tried/{SHARE}.jsonl", "w") as out:
    for r in pool.map(one, apps):
        print(json.dumps(r), file=out, flush=True); print(round(time.time() - T0), json.dumps(r)[:400], flush=True)
