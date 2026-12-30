#!/bin/bash
# dist.sh <image dir> <out.tar.xz>: the Linux version, ready to run, and beside it openjdk-classes-src.tar.gz, which has to go wherever the package goes
set -e
cd "$(dirname "$0")/.."; I=$(realpath $1); O=$(realpath -m $2); T=$(mktemp -d); D=$T/tinydroid-linux-x86_64
bash tools/licences.sh "$I" "$(dirname "$O")"; python3 -B tools/mkimage.py --world "$I"
# a program with the switches for scripts, which the one for the package does not have
cargo build --profile quick -p tinydroid
# what belongs to this very version goes into the program, too (host/src/own.rs)
rm -rf target/own target/own.zip; mkdir -p target/own/system/framework target/own/system/app; cp target/tinydroid.dex target/own/system/framework/; cp target/home.apk target/own/system/app/; I18N=apex/com.android.i18n/etc/icu; mkdir -p target/own/$I18N; cp java/icu/translit66l.dat target/own/$I18N/
(cd target/own && zip -q -9 ../own.zip system/framework/tinydroid.dex system/app/home.apk $I18N/translit66l.dat); export TINYDROID_OWN=$PWD/target/own.zip
# (messages about faults name the file, but not where the libraries lie on the machine that builds)
cargo build --release -p tinydroid --no-default-features --config "target.x86_64-unknown-linux-gnu.rustflags=['--remap-path-prefix=${CARGO_HOME:-$HOME/.cargo}/registry/src=/cargo']"
mkdir -p $D
cp target/release/tinydroid README.md LICENSE NOTICE $D/; cp -a "$I" $D/image
cp target/tinydroid.dex $D/image/system/framework/; cp target/home.apk $D/image/system/app/; cp java/icu/translit66l.dat $D/image/$I18N/; python3 -B tools/words.py $D/image
# (an image that java.sh has not seen)
python3 tools/arrange.py $D/image
# the class index and what is known about the methods of the platform (core/src/facts.rs) are made on the first start, the latter in its pauses; ship them
target/quick/tinydroid --sys $D/image --data $T/storage --no-adb --script "wait 12000" > /dev/null 2>&1
for x in classes facts; do rm -f $D/image/system/framework/$x-*.idx; mv $(ls -S $T/storage/data/cache/$x-*.idx | head -1) $D/image/system/framework/; done
mkdir -p $D/image/system/etc/apps; mv $T/storage/data/system/apps/system-app-home.apk.{txt,png} $D/image/system/etc/apps/ 2>/dev/null || true
mkdir -p $D/storage/data/app
tar -C $T --sort=name --owner=0 --group=0 --numeric-owner -cf - tinydroid-linux-x86_64 | xz -T0 -6 > $O; rm -rf $T; ls -la $O
