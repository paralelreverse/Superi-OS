#!/bin/bash
# release.sh <folder>: all files of a release, as docs/releases/v<version>.md lists them. The tools and the image have to be there (tools/dev/siapkan.sh), and Zig for the Windows version
# (tools/dev/zig.txt). It takes about ten minutes on four cores.
set -e
cd "$(dirname "$0")/.."; V=v$(sed -n 's/^version = "\(.*\)"/\1/p' host/Cargo.toml | head -1); mkdir -p "$1"; O=$(realpath "$1")
! ls "$O"/tinydroid-* > /dev/null 2>&1 || { echo "there are packages in $O already"; exit 1; }
bash tools/dev/java.sh
bash tools/dist.sh image "$O/tinydroid-$V-linux-x86_64.tar.xz"
bash tools/dist-win.sh image "$O/tinydroid-$V.zip"
unzip -p "$O/tinydroid-$V.zip" "tinydroid-windows/tinydroid-$V.exe" > "$O/tinydroid-$V.exe"
# the packages have these in them, the program alone does not
cp LICENSE "$O/LICENSE.txt"; cp NOTICE "$O/NOTICE.txt"
cd "$O"; sha256sum * > SHA256SUMS; cat SHA256SUMS
