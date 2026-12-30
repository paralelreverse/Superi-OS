#!/bin/bash
# dist-win.sh <image dir> <out.zip>: the Windows version, ready to run, and beside it openjdk-classes-src.tar.gz, which has to go wherever the package goes.
# Built on Linux with cargo-zigbuild and Zig. The program in it has the version in its name: whoever gets one sees at once whether it is another one.
set -e
cd "$(dirname "$0")/.."; I=$(realpath $1); O=$(realpath -m $2); T=$(mktemp -d); D=$T/tinydroid-windows; S=$T/s; E=tinydroid-v$(sed -n 's/^version = "\(.*\)"/\1/p' host/Cargo.toml | head -1).exe
bash tools/licences.sh "$I" "$(dirname "$O")"; python3 -B tools/mkimage.py --world "$I"
# a program for this computer with the switches for scripts, which the one for the package does not have
cargo build --profile quick -p tinydroid
# what belongs to this very version goes into the program, too (host/src/own.rs)
rm -rf target/own target/own.zip; mkdir -p target/own/system/framework target/own/system/app; cp target/tinydroid.dex target/own/system/framework/; cp target/home.apk target/own/system/app/; I18N=apex/com.android.i18n/etc/icu; mkdir -p target/own/$I18N; cp java/icu/translit66l.dat target/own/$I18N/
# and what Periksa.cmd (tinydroid.exe --check) tries out: two small apps, and who signed the first one
for a in suite hello; do [ -f target/$a.apk ] && [ -z "$(find tests/$a tests/apk.sh -newer target/$a.apk -type f)" ] || bash tests/apk.sh tests/$a target/$a.apk > /dev/null; done
C=target/own/system/etc/check; mkdir -p $C; cp target/suite.apk target/hello.apk $C/
java -jar ${BT:-${ALAT:-$HOME/tinydroid-alat}/android-15}/lib/apksigner.jar verify --print-certs target/suite.apk 2> /dev/null | sed -n 's/.*SHA-256 digest: //p' > $C/suite.sig; [ -s $C/suite.sig ]
(cd target/own && zip -q -9 -r ../own.zip system/framework/tinydroid.dex system/app/home.apk $I18N/translit66l.dat system/etc/check); export TINYDROID_OWN=$PWD/target/own.zip
# flags in the environment would take the place of those in .cargo/config.toml, and without them the program breaks at the first exception
unset RUSTFLAGS CARGO_ENCODED_RUSTFLAGS CARGO_BUILD_RUSTFLAGS CARGO_TARGET_X86_64_PC_WINDOWS_GNU_RUSTFLAGS
# (messages about faults name the file, but not where the libraries lie on the machine that builds)
cargo zigbuild --release -p tinydroid --no-default-features --target x86_64-pc-windows-gnu --config "target.x86_64-pc-windows-gnu.rustflags=['--remap-path-prefix=${CARGO_HOME:-$HOME/.cargo}/registry/src=/cargo']"
python3 -c 'import sys, struct; b = open(sys.argv[1], "rb").read(4096); o = struct.unpack_from("<I", b, 60)[0] + 24; n = struct.unpack_from("<Q", b, o + 72)[0]; n == 16 << 20 or sys.exit(f"the main thread has a stack of {n} bytes: the flags of .cargo/config.toml are missing")' target/x86_64-pc-windows-gnu/release/tinydroid.exe
mkdir -p $D/image $S
# Windows gives symbolic links only to administrators: a list of them instead
(cd $I && find . -type l -printf '/%P\t%l\n') > $D/image/links.txt
(cd $I && find . -type f -print0 | tar -cf - --null -T -) | tar -C $D/image -xf -
cp target/x86_64-pc-windows-gnu/release/tinydroid.exe $D/$E; cp NOTICE $D/NOTICE.txt; cp LICENSE $D/LICENSE.txt
sed "s/tinydroid\.exe/$E/g; s/\$/\r/" host/win/README.txt > $D/README.txt; sed 's/$/\r/' host/win/Periksa.cmd > $D/Periksa.cmd
mkdir -p $D/image/system/etc/check; cp $C/* $D/image/system/etc/check/
cp target/tinydroid.dex $D/image/system/framework/; mkdir -p $D/image/system/app; cp target/home.apk $D/image/system/app/; cp java/icu/translit66l.dat $D/image/$I18N/; python3 -B tools/words.py $D/image
# (an image that java.sh has not seen)
python3 tools/arrange.py $D/image
# the class index and what is known about the methods of the platform (core/src/facts.rs) are made on the first start, the latter in its pauses; they are the same on every system, so ship them
cp -a $I $S/image; cp $D/image/system/framework/*.dex $S/image/system/framework/; cp target/home.apk $S/image/system/app/
target/quick/tinydroid --sys $S/image --data $S/storage --no-adb --script "wait 12000" > /dev/null 2>&1
for x in classes facts; do rm -f $D/image/system/framework/$x-*.idx; cp $(ls -S $S/storage/data/cache/$x-*.idx | head -1) $D/image/system/framework/; done
mkdir -p $D/image/system/etc/apps; cp $S/storage/data/system/apps/system-app-home.apk.{txt,png} $D/image/system/etc/apps/ 2>/dev/null || true
mkdir -p $D/storage/data/app; echo "Apps that are put here are installed: .apk, .xapk, .apks and .apkm." | sed 's/$/\r/' > $D/storage/data/app/readme.txt
rm -f $O; (cd $T && python3 - $O <<'P'
import os, sys, zipfile
z = zipfile.ZipFile(sys.argv[1], 'w', zipfile.ZIP_DEFLATED, compresslevel=9)
for r, d, f in os.walk('tinydroid-windows'):
    d.sort()
    for n in sorted(f):
        p = os.path.join(r, n)
        i = zipfile.ZipInfo.from_file(p, p, strict_timestamps=False); i.compress_type = zipfile.ZIP_DEFLATED; i.create_system = 0; i.external_attr = 0x20
        z.writestr(i, open(p, 'rb').read(), zipfile.ZIP_DEFLATED, 9)
z.close()
P
); rm -rf $T; ls -la $O
