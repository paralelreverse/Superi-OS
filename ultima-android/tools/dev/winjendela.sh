#!/bin/bash
# winjendela.sh <data dir> <arguments for tinydroid>: the Windows program in its window on the X display DISPLAY (Xvfb :77 -screen 0 1920x1080x24)
. "$(dirname "$0")/env.sh"; export DISPLAY=${DISPLAY:-:77}; D=$1; shift; wpath "$@"
exec timeout ${T:-120} "$WINE" explorer /desktop=tinydroid,${DESK:-1920x1080} "Z:${EXE//\//\\}" --sys "Z:$WSYS" --data "Z:$D" "${a[@]}"
