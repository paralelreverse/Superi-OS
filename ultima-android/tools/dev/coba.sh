#!/bin/bash
# coba.sh <apk> [script]: open an app without network in a fresh device, 720x1280; the log is /tmp/coba-<name>.log, pictures /tmp/coba-<name>-*.png
# BIN=, SYS=, LOG= (2..7), XARGS= (more arguments), FROM=<folder>: starts with that data
. "$(dirname "$0")/env.sh"; A=$(realpath "$1"); N=$(basename "$A" .apk); D=${D:-/tmp/coba-$N}; rm -rf "$D"; [ -n "$FROM" ] && cp -r "$FROM" "$D"
S=${2:-"wait 12000; shot /tmp/coba-$N-1.png; wait 12000; shot /tmp/coba-$N-2.png; mem; threads"}
timeout ${T:-120} "$BIN" "$A" --sys "$SYS" --data "$D" --log ${LOG:-4} $XARGS --script "$S" > "/tmp/coba-$N.log" 2>&1; r=$?
echo "== $N: exit $r"; grep -E "Crash|crash\"|panick| mem :|^exit|frames per second" "/tmp/coba-$N.log" | cut -c1-330 | tail -${LINES_:-8}
