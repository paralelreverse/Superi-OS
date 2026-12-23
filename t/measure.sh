set -uo pipefail
m=$1; url=https://huggingface.co/ggerganov/whisper.cpp/resolve/main; lscpu | grep -E 'Model name|^CPU\(s\)'
B=$PWD/b/bin; curl -sSfL -o f16.bin $url/ggml-$m.bin &
curl -sSfL -o q5.bin $url/ggml-$2.bin & wait
for q in q4_0 q8_0; do $B/whisper-quantize f16.bin $q.bin $q > /dev/null 2>&1; done; ls -l *.bin
ref() { case $1 in de) echo "Heute ist das Wetter schön und wir gehen mit den Kindern in den Park.";; sk) echo "Dnes je pekné počasie a ideme s deťmi do parku.";; sk2) echo "Pošli mi, prosím, zajtra ráno tú faktúru za elektrinu a zavolaj babke.";; cs) echo "Zítra musím zavolat do banky a zaplatit účet za elektřinu.";; short) echo "Yes, please.";; en) echo "Open the settings and turn on the night light, then remind me to call the dentist on Friday.";; esac; }
try() { name=$1; clips=$2; shift 2; for f in $clips; do s=$(date +%s%N); h=$(timeout 100 $B/whisper-cli "$@" -l auto -t 4 -nt -f w/$f.wav 2>err | tr '\n' ' '); e=$(date +%s%N); python3 -c "
import re,difflib,sys
a,b=(re.findall(r'\w+',t.lower()) for t in sys.argv[1:3]); print('%-22s %-6s %5.1f s  alike %.2f  %-12s %s'%('$name','$f',($e-$s)/1e9,difflib.SequenceMatcher(None,a,b).ratio(),sys.argv[3],sys.argv[2][:110]))" "$(ref $f)" "$h" "$(grep -oE 'language: .*' err | head -1 | cut -c11-)"; done; }
try "$m q5 768" "de sk" -m q5.bin -ac 768
try "$m q4_0 768" "de sk" -m q4_0.bin -ac 768
try "$m q8_0 768" "de sk sk2 cs short en" -m q8_0.bin -ac 768
try "$m q8_0 640" "de sk short en" -m q8_0.bin -ac 640
try "$m q8_0 full" "sk" -m q8_0.bin
try "$m q4_0 768" "sk2 cs short en" -m q4_0.bin -ac 768
