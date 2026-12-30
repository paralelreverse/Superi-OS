#!/bin/bash
# siapkan.sh [-y]: what is needed on a new Linux computer (or WSL2) besides its own packages: Google's tools into $ALAT (default ~/tinydroid-alat), the system image of
# Android 11 into image/ at the top of the source tree, and stubs of its hidden classes to compile against. Fetches 570 MB and takes 1.4 GB while it works; 0.4 GB stay.
# What is there already is left alone; an older image gets the languages that it lacks. The packages come under Google's Android SDK License Agreement; -y says that you have read it and accept it.
set -e
. "$(dirname "$0")/env.sh"; PATH=$PATH:/usr/sbin:/sbin; bad=
for c in curl:curl unzip:unzip python3:python3 java:openjdk-17-jdk debugfs:e2fsprogs; do command -v ${c%:*} > /dev/null || bad+=" ${c#*:}"; done
[ -z "$bad" ] || { echo "missing: sudo apt install$bad"; exit 1; }
[ "$1" = -y ] || {
    echo "This fetches packages of the Android SDK: build tools, platform 30, platform tools, and the system image aosp_atd for Android 11.
Google's licence for them: https://developer.android.com/studio/terms"
    read -rp "Have you read it, and do you accept it? [y/N] " a; [[ "$a" = [yY]* ]] || exit 1
}
mkdir -p "$ALAT"; cd "$ALAT"; G=https://dl.google.com/android/repository
get() { [ -e "$2" ] && return; echo "$1"; curl -fL --retry 3 -o t.zip "$G/$1"; rm -rf t.d; mkdir t.d; unzip -q t.zip -d t.d; mv t.d/* "$2"; rm -rf t.zip t.d; }
get build-tools_r35_linux.zip android-15
get platform-30_r03.zip android-11
get platform-tools-latest-linux.zip platform-tools
# the image: of the disk in that package only what apps need
{ [ -d "$SYS/system" ] && python3 "$R/tools/mkimage.py" --world "$SYS" 2> /dev/null; } || {
    I=arm64-v8a-30_r02.zip; echo "$I"; [ -f $I ] || { curl -fL --retry 3 -o t.zip "$G/sys-img/aosp_atd/$I"; mv t.zip $I; }
    echo "7aedf542eebcdb865ed2a03682abeb9518171556  $I" | sha1sum -c --quiet; rm -rf sysroot "$SYS.new"; python3 "$R/tools/dev/sysroot.py" $I sysroot
    if [ -d "$SYS/system" ]; then python3 "$R/tools/mkimage.py" --world "$SYS" sysroot
    else python3 "$R/tools/mkimage.py" sysroot "$SYS.new" --d8 android-15/lib/d8.jar; mv "$SYS.new" "$SYS"; fi
    rm -rf sysroot $I
}
[ -f fwstubs.jar ] || python3 "$R/tools/dev/dexstub.py" fwstubs.jar "$SYS"/system/framework/classes*.dex
for c in cargo:rustup clang:clang ld.lld:lld javac:openjdk-17-jdk zip:zip; do command -v ${c%:*} > /dev/null || echo "not there yet: ${c#*:}"; done
echo "Ready. Next: bash tools/dev/java.sh; cargo build --profile quick -p tinydroid"
