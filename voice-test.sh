set -uo pipefail
dnf5 install -y python3-numpy python3-pillow python3-onnxruntime vulkan-loader util-linux libgomp procps-ng ffmpeg-free > /dev/null 2>&1
cp -r /w/ultima-image/files/system/usr/bin/. /usr/bin/; chmod +x /usr/bin/ultima-*; mkdir -p /var/lib/ultima; touch /var/lib/ultima/ai-on
lscpu | grep -E 'Model name|^CPU\(s\)'; cd /tmp; ls -l /usr/share/ultima/ai/voice; bad=0
t() { ultima-speak --lang $1 --out t.wav "$2" 2> e; cat e; ffmpeg -v error -y -i t.wav -ar 16000 -ac 1 w.wav; s=$(date +%s%N); h=$(ultima-transcribe w.wav); e=$(date +%s%N); python3 -c "
import re,sys
a,b=(re.findall(r'\w+',t.lower()) for t in sys.argv[1:3]); print('OK ' if a==b else 'BAD', '%.1f s'%(($e-$s)/1e9), sys.argv[2]); sys.exit(a!=b)" "$2" "$h" || bad=$((bad+1)); }
t de "Heute ist das Wetter schön und wir gehen mit den Kindern in den Park."
t sk "Dnes je pekné počasie a ideme s deťmi do parku."
t sk "Pošli mi, prosím, zajtra ráno tú faktúru za elektrinu a zavolaj babke."
t cs "Zítra musím zavolat do banky a zaplatit účet za elektřinu."
t en "Yes, please."
t fr "Bonjour, je voudrais réserver une table pour deux personnes ce soir."
t en "Open the settings and turn on the night light. Then remind me to call the dentist on Friday. After that, write a short message to my brother and tell him that we will arrive on Sunday evening, not on Saturday, because the train was cancelled."
echo "--- with times"; ultima-transcribe --times w.wav
echo "wrong: $bad"; [ $bad -le 1 ]
