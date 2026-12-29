# Runs on GitHub's machine: gets Tinydroid (version $1), adb and the apps into www/android.
set -e
sdk=/usr/local/lib/android/sdk; mkdir -p www/android; cd www/android
f=tinydroid-$1-linux-x86_64.tar.xz; b=https://github.com/zhinea/tinydroid/releases/download/$1
curl -sSfLO --retry 4 $b/$f; curl -sSfLO --retry 4 $b/SHA256SUMS; grep " [*]\?$f" SHA256SUMS | sha256sum -c
mv $f tinydroid.tar.xz; echo $1 > version; cp $sdk/platform-tools/adb .
aapt=$(ls $sdk/build-tools/*/aapt2 | sort -V | tail -1)
get() { # package: the newest version, the file for arm64
  codes=$(curl -sSf --retry 4 https://f-droid.org/api/v1/packages/$1 | python3 -c "import json,sys; p=json.load(sys.stdin)['packages']; print(*[x['versionCode'] for x in p if x['versionName']==p[0]['versionName']][:6])")
  for c in $codes; do
    curl -sSfL --retry 4 -o $1.apk https://f-droid.org/repo/$1_$c.apk || continue
    unzip -l $1.apk > $1.list
    if grep -q "lib/arm64-v8a/" $1.list || ! grep -q " lib/" $1.list; then
      a=$($aapt dump badging $1.apk | sed -n "s/^launchable-activity: name='\([^']*\)'.*/\1/p" | head -1)
      echo "$1|$a|$c|$(stat -c %s $1.apk)" > $1.txt; return; fi; done
  rm -f $1.apk; echo "NO FILE FOR ARM64: $1"; }
for p in net.gsantner.markor org.videolan.vlc app.organicmaps org.schabi.newpipe org.mozilla.fennec_fdroid org.andstatus.game2048 com.beemdevelopment.aegis org.breezyweather org.fossify.calendar de.danoeh.antennapod com.unciv.app org.lichess.mobileV2; do (get $p || echo "FAILED $p") & done; wait
cat *.txt > apps; cat apps; ls -la
