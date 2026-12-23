set -uo pipefail
dnf5 install -y python3-numpy python3-pillow python3-onnxruntime vulkan-loader util-linux libgomp procps-ng curl > /dev/null 2>&1
cp -r /w/ultima-image/files/system/usr/bin/. /usr/bin/; chmod +x /usr/bin/ultima-*; mkdir -p /var/lib/ultima; touch /var/lib/ultima/ai-on; export HOME=/tmp/home; mkdir -p $HOME
lscpu | grep -E 'Model name|^CPU\(s\)|Core'; cd /tmp
curl -sSfL -o small.bin https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-small-q5_1.bin
say() { ultima-speak --out $1.wav "$2" 2>/dev/null; python3 -c "
import wave,numpy as np
w=wave.open('$1.wav');r=w.getframerate();a=np.frombuffer(w.readframes(w.getnframes()),np.int16).astype(float)
b=np.interp(np.arange(0,len(a),r/16000),np.arange(len(a)),a).astype(np.int16)
o=wave.open('$1-16.wav','wb');o.setnchannels(1);o.setsampwidth(2);o.setframerate(16000);o.writeframes(b.tobytes())"; echo "$2" > $1.txt; }
say de "Heute ist das Wetter schön und wir gehen mit den Kindern in den Park."
say sk "Dnes je pekné počasie a ideme s deťmi do parku."
say cs "Zítra musím zavolat do banky a zaplatit účet za elektřinu."
say short "Yes, please."
B=/usr/share/ultima/ai/voice/whisper.bin
whisper-cli -m $B -l auto -f de-16.wav -np 2>&1 | head -0
whisper-cli -m $B -l auto -f sk-16.wav 2>&1 | grep -iE 'backend|device|vulkan|system_info|encode time|decode time|total time|load time' | head -20
echo; try() { name=$1; shift; for f in de sk cs short; do s=$(date +%s%N); h=$(timeout 100 whisper-cli "$@" -l auto -np -nt -f $f-16.wav 2>/dev/null | tr '\n' ' '); e=$(date +%s%N); python3 -c "
import re,difflib,sys
a,b=(re.findall(r'\w+',t.lower()) for t in sys.argv[1:3]); print('%-22s %-6s %5.1f s  alike %.2f  %s'%('$name','$f',($e-$s)/1e9,difflib.SequenceMatcher(None,a,b).ratio(),sys.argv[2][:90]))" "$(cat $f.txt)" "$h"; done; }
try "turbo cpu 1500" -m $B -ng -t 4
try "turbo cpu 768" -m $B -ng -t 4 -ac 768
try "turbo cpu 512" -m $B -ng -t 4 -ac 512
try "small cpu 1500" -m small.bin -ng -t 4
try "small cpu 768" -m small.bin -ng -t 4 -ac 768
