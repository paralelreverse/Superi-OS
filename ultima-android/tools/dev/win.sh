#!/bin/bash
# win.sh <data dir> <arguments for tinydroid>: the Windows program under Wine, without a window (--script "...")
. "$(dirname "$0")/env.sh"; D=$1; shift; wpath "$@"
# (Wine 9 falls with "free(): invalid pointer" in some environments, with many or long variables: it gets only what it needs)
v=(); for x in $(compgen -e TINYDROID_; compgen -e WINE; compgen -e DISPLAY; compgen -e XAUTHORITY; compgen -e XDG_RUNTIME_DIR); do v+=("$x=${!x}"); done
exec env -i HOME="$HOME" PATH="$PATH" LC_ALL="$LC_ALL" "${v[@]}" timeout ${T:-120} "$WINE" "$EXE" --sys "Z:$WSYS" --data "Z:$D" "${a[@]}"
