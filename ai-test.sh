set -euo pipefail
dnf5 install -y python3-numpy python3-pillow python3-onnxruntime vulkan-loader curl util-linux openssl-libs libgomp > /tmp/dnf.txt 2>&1 || { tail -30 /tmp/dnf.txt; exit 1; }
grep -E 'Installing:|Total|onnx|rocm' /tmp/dnf.txt | head -20; tail -5 /tmp/dnf.txt
rpm -qa --qf '%{size} %{name}\n' | sort -rn | head -12
cp -r /w/ultima-image/files/system/usr/bin/. /usr/bin/; chmod +x /usr/bin/ultima-*; mkdir -p /var/lib/ultima; touch /var/lib/ultima/ai-on
export HOME=/tmp/home; mkdir -p $HOME
rc=0; say() { echo; echo "@@ $*"; }
say "1 speak and write down again"
i=0
for t in "en|The weather is nice today, and we are going to the park with the children." "sk|Dnes je pekné počasie a ideme s deťmi do parku." "de|Heute ist das Wetter schön und wir gehen mit den Kindern in den Park."; do
  l=${t%%|*}; x=${t#*|}; s=$(date +%s.%N)
  ultima-speak --out /tmp/$l.wav "$x"; m=$(date +%s.%N)
  python3 - /tmp/$l.wav /tmp/$l-16.wav <<'P'
import sys, wave, numpy as np
w = wave.open(sys.argv[1]); r = w.getframerate(); a = np.frombuffer(w.readframes(w.getnframes()), np.int16).astype(float)
print("seconds of sound", round(len(a) / r, 1), "loudest", int(abs(a).max()))
b = np.interp(np.arange(0, len(a), r / 16000), np.arange(len(a)), a).astype(np.int16)
o = wave.open(sys.argv[2], "wb"); o.setnchannels(1); o.setsampwidth(2); o.setframerate(16000); o.writeframes(b.tobytes())
P
  h=$(ultima-transcribe /tmp/$l-16.wav); e=$(date +%s.%N)
  echo "said:  $x"; echo "heard: $h"; echo "speaking took $(echo "$m-$s" | bc 2>/dev/null || python3 -c "print(round($m-$s,1))") s, writing down $(python3 -c "print(round($e-$m,1))") s"
  python3 - "$x" "$h" <<'P' || rc=1
import sys, re, difflib
a, b = (re.findall(r"\w+", t.lower()) for t in sys.argv[1:3])
s = difflib.SequenceMatcher(None, a, b).ratio(); print("alike:", round(s, 2)); sys.exit(s < 0.6)
P
done
say "2 with times"; ultima-transcribe --times /tmp/en-16.wav | head -3
say "3 faces"
curl -sSfL -o /tmp/a.jpg https://raw.githubusercontent.com/opencv/opencv/4.x/samples/data/messi5.jpg
curl -sSfL -o /tmp/b.jpg https://raw.githubusercontent.com/opencv/opencv/4.x/samples/data/lena.jpg
python3 -c "
from PIL import Image, ImageOps
i=Image.open('/tmp/b.jpg'); ImageOps.mirror(i).rotate(8).resize((380,380)).save('/tmp/c.jpg')"
for p in a b c; do ultima-vision-worker /tmp/$p.jpg | python3 -c "import json,sys; d=json.load(sys.stdin); print('$p faces', len(d['faces']), [f['confidence'] for f in d['faces']])"; done
ultima-vision-worker --name Lena /tmp/b.jpg
for p in a b c; do echo "$p: $(getfattr --only-values -n user.ultima.people /tmp/$p.jpg 2>/dev/null || python3 -c "
import os
try: print(os.getxattr('/tmp/$p.jpg','user.ultima.people').decode())
except OSError as e: print('no name')")"; done
ultima-vision-worker /tmp/c.jpg | grep -q '"name": "Lena"' || { echo "the same face was not recognised"; rc=1; }
say "4 search by meaning"
llama-server --host 127.0.0.1 --port 11438 --model /usr/share/ultima/ai/search/model.gguf --alias embeddinggemma-2 --embeddings --ctx-size 2048 --parallel 1 -ngl 0 > /tmp/s.log 2>&1 &
for i in {1..60}; do curl -sf -o /dev/null http://127.0.0.1:11438/health && break; sleep 1; done
python3 - <<'P' || { tail -20 /tmp/s.log; rc=1; }
import json, urllib.request, numpy as np, sys
def e(t):
    r = urllib.request.Request("http://127.0.0.1:11438/v1/embeddings", json.dumps({"model": "embeddinggemma-2", "input": t}).encode(), {"Content-Type": "application/json"})
    v = np.array(json.load(urllib.request.urlopen(r, timeout=60))["data"][0]["embedding"])[:256]; return v / np.linalg.norm(v)
q = e("task: search result | query: electricity bill")
d = {t: float(q @ e("title: none | text: " + t)) for t in ("Faktúra za elektrinu, december, 84 EUR", "Invoice from the power company for November", "Recipe for apple cake with cinnamon", "Holiday photos from Croatia")}
print(json.dumps(d, ensure_ascii=False, indent=1)); s = sorted(d.values()); sys.exit(not (min(list(d.values())[:2]) > max(list(d.values())[2:])))
P
say "5 assistant"
llama-server --host 127.0.0.1 --port 11436 --model /usr/share/ultima/ai/model/model.gguf --mmproj /usr/share/ultima/ai/model/pictures.gguf --alias lfm3-vl --ctx-size 4096 --jinja --reasoning off --parallel 1 -ngl 0 -t 4 > /tmp/l.log 2>&1 &
for i in {1..90}; do curl -sf -o /dev/null http://127.0.0.1:11436/health && break; sleep 1; done
curl -s http://127.0.0.1:11436/v1/chat/completions -H 'Content-Type: application/json' -d '{"model":"lfm3-vl","max_tokens":60,"messages":[{"role":"user","content":"What is the capital of France? Answer in one sentence."}]}' | tee /tmp/a.json | python3 -c "import json,sys; d=json.load(sys.stdin); print(d['choices'][0]['message']['content'], d.get('timings',{}).get('predicted_per_second'))" || { cat /tmp/a.json; tail -20 /tmp/l.log; rc=1; }
grep -q Paris /tmp/a.json || rc=1
free -m | head -2; exit $rc
