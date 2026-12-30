#!/bin/bash
# build.sh <folder>: builds Android support for ProtOS into it: the program and Android's own files (system image).
# Everything it needs comes under open licences: Android's compiler tools from Google's Maven (r8: BSD), android.jar from the source code of Android (Apache 2.0), and the
# system image out of the last package of Tinydroid under the Apache License, which takes it from Android's source code release as well (its parts and their licences: NOTICE).
set -euo pipefail
cd "$(dirname "$0")"; here=$PWD; out=$(realpath -m "$1"); tools=${ANDROID_TOOLS:-/tmp/android-tools}
mkdir -p "$tools/lib"
get() { # file, sha256, address
  [ -f "$tools/$1" ] || curl -sSfL --retry 5 --retry-all-errors -o "$tools/$1" "$3"
  if [ "$2" = "?" ]; then sha256sum "$tools/$1"; else echo "$2  $tools/$1" | sha256sum -c --quiet; fi
}
get lib/d8.jar 204b2fc2b0f4e888dc0ef748b58090def1bf4185068d36abbb94841dbc7107a8 https://dl.google.com/android/maven2/com/android/tools/r8/8.9.35/r8-8.9.35.jar
get android.b64 a36af4efb51c42d7554b14ee00818d7841b44c108b27894db1e8dda1d36e4e97 "https://android.googlesource.com/platform/prebuilts/sdk/+/refs/tags/android-14.0.0_r1/30/public/android.jar?format=TEXT"
get tinydroid.tar.xz 5992849816d796eb83c7177674d06cd50eda7677cad707b0b0c2a509f7609105 https://github.com/zhinea/tinydroid/releases/download/v0.11.1/tinydroid-v0.11.1-linux-x86_64.tar.xz
get openjdk-classes-src.tar.gz c6f23102f8e894be9ecfd0fc13a8c9d0f859d808f8082d8f8955cdfde3dc98cd https://github.com/zhinea/tinydroid/releases/download/v0.11.1/openjdk-classes-src.tar.gz
base64 -d "$tools/android.b64" > "$tools/android.jar"

echo "== Android's files"
rm -rf "$out"; mkdir -p "$out" target
tar -xJf "$tools/tinydroid.tar.xz" -C "$out" --strip-components=1 --wildcards '*/image'
image=$out/image
echo "== our Java"
export BT=$tools LIB=$tools/android.jar STUBS=$tools/stubs.jar
python3 -B tools/dev/dexstub.py "$STUBS" "$image"/system/framework/classes*.dex
bash java/build.sh "$here/target/tinydroid.dex"; test -s target/tinydroid.dex
python3 -B tools/arrange.py target/tinydroid.dex
install -m644 target/tinydroid.dex "$image/system/framework/tinydroid.dex"
install -m644 java/icu/translit66l.dat "$image/apex/com.android.i18n/etc/icu/"
python3 -B tools/words.py "$image"
echo "== the program"
cargo build ${LOCKED:---locked} --release -p tinydroid --no-default-features
install -m755 target/release/tinydroid "$out/ultima-android"
install -m644 LICENSE NOTICE README.md "$tools/openjdk-classes-src.tar.gz" "$out/"
echo "== what the first start would have to work out"
# (which classes lie where, and what is known about them: made once here instead of on every PC)
rm -f "$image"/system/framework/{classes,facts}-*.idx; try=$(mktemp -d)
"$out/ultima-android" --sys "$image" --data "$try" --no-adb --script "wait 12000; shot $here/target/home.png" > target/first.log 2>&1 || { tail -30 target/first.log; exit 1; }
for x in classes facts; do f=$(ls -S "$try"/data/cache/$x-*.idx | head -1); mv "$f" "$image/system/framework/"; done
mkdir -p "$image/system/etc/apps"; mv "$try"/data/system/apps/system-app-home.apk.{txt,png} "$image/system/etc/apps/" 2> /dev/null || true
rm -rf "$try"; du -sh "$out" "$image"; ls -la "$out"
