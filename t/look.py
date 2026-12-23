import base64, io, json, subprocess, sys, time, urllib.request
import numpy as np
from PIL import Image
eyes = sys.argv[1]
def get(path, body=None):
    q = urllib.request.Request("http://127.0.0.1:9000" + path, json.dumps(body).encode() if body else None, {"Content-Type": "application/json"})
    try: return json.load(urllib.request.urlopen(q, timeout=120))
    except urllib.error.HTTPError as e: print("HTTP", e.code, e.read()[:400]); raise SystemExit(1)
s = subprocess.Popen(["llama-server", "--host", "127.0.0.1", "--port", "9000", "--model", "m.gguf", "--mmproj", eyes, "--embeddings", "--ctx-size", "2048", "--batch-size", "2048", "--ubatch-size", "2048", "--parallel", "1", "-ngl", "0", *sys.argv[2:]], stderr=open("s.log", "w"), stdout=subprocess.STDOUT)
t = time.time()
for _ in range(120):
    try: urllib.request.urlopen("http://127.0.0.1:9000/health"); break
    except Exception: time.sleep(.5)
else: print(open("s.log").read()[-3000:]); raise SystemExit(1)
print("== eyes", eyes, sys.argv[2:], "started in", round(time.time() - t, 1), "s")
mark = get("/props").get("media_marker"); print("marker", mark)
def emb(content):
    d = get("/embeddings", {"input": content}); d = d if isinstance(d, list) else d["data"]
    v = np.array(d[0]["embedding"], float).reshape(-1); assert v.size >= 256, v.shape; v = v[:256]; return v / np.linalg.norm(v)
def rss():
    return [l for l in open(f"/proc/{s.pid}/status") if l.startswith("VmRSS")][0].split()[1]
print("memory MB", int(rss()) // 1024)
V, took = {}, []
for f in PICS if (PICS := sys.modules["__main__"].__dict__.get("PICS")) else __import__("glob").glob("p/*"):
    im = Image.open(f).convert("RGB"); im.thumbnail((768, 768)); b = io.BytesIO(); im.save(b, "JPEG", quality=88)
    t = time.time(); V[f[2:].rsplit(".", 1)[0]] = emb({"prompt_string": mark, "multimodal_data": [base64.b64encode(b.getvalue()).decode()]}); took.append(time.time() - t)
print("seconds a photo", [round(x, 1) for x in took], "memory MB", int(rss()) // 1024)
Q = {"a dog": "dog", "pes na dvore": "dog", "cat": None, "bird": "eagle", "Vogel": "eagle", "zebra": "giraffe", "žirafa": "giraffe", "horses in a field": "horses", "kone": "horses",
     "people flying kites on the beach": "kite", "pláž": "kite", "football player": "messi5", "Fußball": "messi5", "woman with a hat": "lena", "žena v klobúku": "lena", "fruit": "fruits", "ovocie": "fruits",
     "butterfly": "butterfly", "motýľ": "butterfly", "houses": "home", "skyscraper": "building", "electricity bill": None, "birthday cake": None, "tax return 2025": None, "puzzle with numbers": "sudoku"}
good = 0; right = []; wrong = []
for q, want in Q.items():
    t = time.time(); v = emb("task: search result | query: " + q); ms = (time.time() - t) * 1000
    o = sorted(((float(v @ x), n) for n, x in V.items()), reverse=True)
    if want: good += o[0][1] == want; right.append(dict((n, s) for s, n in o)[want]); wrong.append(max(s for s, n in o if n != want))
    else: wrong.append(o[0][0])
    print(f"{q:36} want {want or '-':10}", " ".join(f"{n}={s:.2f}" for s, n in o[:4]), f"{ms:.0f} ms", "" if not want or o[0][1] == want else "   <-- WRONG")
print("first place:", good, "of", sum(1 for x in Q.values() if x), " right ones", round(min(right), 2), "to", round(max(right), 2), " wrong ones up to", round(max(wrong), 2))
docs = ["Faktúra za elektrinu, december 2026, spolu 84 EUR", "Recipe for apple cake with cinnamon", "Meeting notes about the new website"]
D = [emb("title: none | text: " + d) for d in docs]
for q in ("electricity bill", "a dog", "cake", "asdfgh qwerty"): v = emb("task: search result | query: " + q); print(q, "documents", [round(float(v @ d), 2) for d in D], "best photo", round(max(float(v @ x) for x in V.values()), 2))
s.kill()
