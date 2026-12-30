#!/bin/bash
# cts.sh <module> [pattern of classes]: a module of Android 11's compatibility tests (CTS), CtsTextTestCases for example: a process for each class: what fails and why.
# cts.sh satu <module> <class[#test]> ["script"]: one test with the log. cts.sh daftar: the modules there are.
# A module comes out of Google's package of these tests (Apache License 2.0) when it is asked for the first time, into ~/cts. What a run has said is in target/cts/<module>;
# with OLD=<a copy of that from before a change> also what is better or worse now. Tests that need hardware, or another app, fail.
# T=90 (s for a class) L=4 (log) ARGS=more options BIN=another program
. "$(dirname "$0")/env.sh"; C=${CTS:-$HOME/cts}; B=$(realpath -m "$BIN"); H=$R/tools/dev
get() { python3 -I "$H/zipget.py" https://dl.google.com/dl/android/cts/android-cts-11_r16-linux_x86-arm.zip "$@"; }
[ "$1" = daftar ] && { n=$(get) && comm -12 <(sed -n 's|.*/\(Cts.*\)\.apk$|\1|p' <<< "$n" | sort) <(sed -n 's|.*/\(Cts.*\)\.config$|\1|p' <<< "$n" | sort); exit; }
one=; [ "$1" = satu ] && { one=1; shift; }
m=${1:?which module: cts.sh daftar} p=${2:-.}; A=$C/$m.apk
[ -f "$A" ] || { mkdir -p "$C" && (cd "$C" && get android-cts/testcases/$m.config android-cts/testcases/$m.apk); } || exit 1
opt() { sed -n "s/.*<option name=\"$1\" value=\"\([^\"]*\)\".*/\1/p" "$C/$m.config" | head -1; }
P=$(opt package) RUNNER=${RUNNER:-$(opt runner)}
run() { timeout -k 5 ${T:-90} $B $A --sys $SYS --data "$1" --net --no-adb --log ${L:-4} --prop debug.probe=1 $ARGS --open "/data/app/base.apk intent:#Intent;action=tinydroid.instrument;component=$P/${RUNNER:-androidx.test.runner.AndroidJUnitRunner};S.tinydroid.form=-r;$2;end" "${@:3}"; }
[ -n "$one" ] && { D=$(mktemp -d); run $D "S.class=${2/\#/%23}" ${3:+--script "$3"} 2>&1; echo "exit $?"; rm -rf $D; exit; }
# what the tests have said (java/tinydroid/Probe.java): pieces with their length before them
said() { python3 -I -c 'import sys
b = open(sys.argv[1], "rb").read(); i = 0
while i < len(b): n = int.from_bytes(b[i:i + 4], "little"); sys.stdout.buffer.write(b[i + 4:i + 4 + n]); i += 4 + n' "$1/data/system/instrument" 2>/dev/null; }
O=${O:-$R/target/cts/$m}; mkdir -p $O; [ "$p" != . ] || rm -f $O/*
one() { local D; D=$(mktemp -d); run $D "S.class=$1" --script "wait ${T:-90}000" > $O/$1.log 2>&1; said $D > $O/$1.txt || echo "nothing said" > $O/$1.txt; rm -rf $D; }
# which classes there are: the runner names all tests without running them
[ -s "$C/$m.kelas" ] || { D=$(mktemp -d); run $D S.log=true --script "wait ${T:-90}000" > $D/log 2>&1; said $D | sed -n 's/^INSTRUMENTATION_STATUS: class=//p' | sort -u > "$C/$m.kelas"; [ -s "$C/$m.kelas" ] || { tail -20 $D/log; exit 1; }; rm -rf $D; }
s=$SECONDS
grep -E "$p" "$C/$m.kelas" | while read -r c; do one $c < /dev/null; done
python3 -I "$H/cts-baca.py" $O -v > $O/ringkas; [ "$p" = . ] || cat $O/ringkas; tail -n 1 $O/ringkas; [ -z "$OLD" ] || python3 -I "$H/cts-banding.py" "$OLD" $O $([ "$p" = . ] || echo -n "$p"); echo "$((SECONDS - s)) s; all of it: $O/ringkas, the logs beside it"
