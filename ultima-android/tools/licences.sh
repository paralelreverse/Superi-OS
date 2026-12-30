#!/bin/bash
# licences.sh <image dir> <folder>: what the licences of the image want from whoever passes it on. The notices have to be in it. And the source code of the classes that
# come from OpenJDK (GPL 2, section 3) has to be offered at the same place as every package and as the browser version, where the address of somebody else's server is
# not enough: openjdk-classes-src.tar.gz goes into the folder. dist.sh, dist-win.sh and web.sh call this.
set -e
cd "$(dirname "$0")/.."; I=$(realpath "$1"); O=$(realpath "$2"); F=target/openjdk-classes-src.tar.gz; G=https://android.googlesource.com/platform/libcore; T=refs/tags/android-11.0.0_r1
[ -f "$I/NOTICE.txt" ] || { echo "$I/NOTICE.txt is missing, the notices of what is in the image. An image from tools/dev/siapkan.sh has it."; exit 1; }
[ -f $F ] || {
    echo "fetching the source code of the OpenJDK classes"; W=$(mktemp -d); trap 'rm -rf "$W"' EXIT; D=$W/openjdk-classes-src; mkdir -p target $D/ojluni/src/main
    curl -fsSL --retry 6 -o $W/main.tar.gz $G/+archive/$T/ojluni/src/main.tar.gz; tar -xzf $W/main.tar.gz -C $D/ojluni/src/main
    # the server packs it anew each time, so the archive has no checksum of its own; but git has a number for everything that is in the folder
    export GIT_DIR=$W/git; git init -q; N=$(cd $D/ojluni/src/main; git --work-tree=. -c core.autocrlf=false -c core.excludesFile= add -Af .; git write-tree); unset GIT_DIR
    [ "$N" = 0cee849a9400399d472734f241324aa146b18f30 ] || { echo "that is not the folder ojluni/src/main of $T"; exit 1; }
    # the licence that the head of each file speaks of, and what the classes are built with
    for f in LICENSE JavaLibrary.bp openjdk_java_files.bp; do curl -fsSL --retry 6 "$G/+/$T/$f?format=TEXT" | base64 -d > $D/$f; [ -s $D/$f ]; done
    tar -C $W --sort=name --owner=0 --group=0 --numeric-owner --mode=u=rwX,go=rX --mtime=2020-09-08Z -cf - openjdk-classes-src | gzip -9n > $F.part; mv $F.part $F
}
[ $F -ef "$O/${F##*/}" ] || cp $F "$O/"
