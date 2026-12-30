#!/bin/bash
# winimage.sh: the system image without symbolic links, as the Windows program has it; links.txt says what they were
. "$(dirname "$0")/env.sh"; set -e; I=$(realpath "$SYS"); rm -rf "$WSYS"; mkdir -p "$WSYS"
(cd "$I" && find . -type l -printf '/%P\t%l\n') > "$WSYS/links.txt"
(cd "$I" && find . -type f -print0 | tar -cf - --null -T -) | tar -C "$WSYS" -xf -
