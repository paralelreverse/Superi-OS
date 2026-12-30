# source me: where things are on this computer. Everything can be set from outside; the scripts in java/, tests/ and tools/ look at the same names.
R=$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)
export ALAT=${ALAT:-$HOME/tinydroid-alat}      # tools/dev/siapkan.sh fills it: android-15 (build-tools), android-11 (platform 30), platform-tools, fwstubs.jar
export SYS=${SYS:-$R/image}                 # the system image
WSYS=${WSYS:-$R/image-win}                  # the same without symbolic links, for the Windows program (tools/dev/winimage.sh)
BIN=${BIN:-$R/target/quick/tinydroid}
EXE=${EXE:-$R/target/x86_64-pc-windows-gnu/quick/tinydroid.exe}
WINE=${WINE:-wine}; export WINEPREFIX=${WINEPREFIX:-$ALAT/wine} WINEDEBUG=${WINEDEBUG:--all} WINEARCH=win64
export LC_ALL=C.UTF-8
# paths of this computer as the Windows program wants them
wpath() { local x; a=(); for x in "$@"; do case "$x" in /*) a+=("Z:${x//\//\\}");; *) a+=("$x");; esac; done; }
