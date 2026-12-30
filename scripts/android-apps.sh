#!/usr/bin/env bash
# Real Android apps from F-Droid in www/android, for test-use.py android and android_apps. Runs on Ubuntu (GitHub's machines).
# android-apps.sh [package ...]
set -euo pipefail
mkdir -p www/android && cd www/android
get() { # package: the newest version, the file that has code for ARM64 or none at all
  local codes c
  codes=$(curl -sSf --retry 4 "https://f-droid.org/api/v1/packages/$1" | python3 -c "import json,sys; p=json.load(sys.stdin)['packages']; print(*[x['versionCode'] for x in p if x['versionName']==p[0]['versionName']][:6])")
  for c in $codes; do
    curl -sSfL --retry 4 -o "$1.apk" "https://f-droid.org/repo/$1_$c.apk" || continue
    unzip -l "$1.apk" > "$1.list"
    if grep -q "lib/arm64-v8a/" "$1.list" || ! grep -q " lib/" "$1.list"; then echo "$1|$c|$(stat -c %s "$1.apk")" > "$1.app"; return; fi
  done
  rm -f "$1.apk"; echo "no file for ARM64: $1"
}
[ $# -gt 0 ] || set -- net.gsantner.markor org.videolan.vlc app.organicmaps org.schabi.newpipe org.andstatus.game2048 com.beemdevelopment.aegis org.breezyweather org.fossify.calendar de.danoeh.antennapod com.unciv.app org.lichess.mobileV2 org.fossify.gallery
for p in "$@"; do (get "$p" || echo "failed: $p") & done; wait
cat ./*.app > apps; cat apps
