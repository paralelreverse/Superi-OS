#!/bin/bash
# Compile the service layer against hidden framework APIs and produce one DEX.
B=${BT:-${ALAT:-$HOME/tinydroid-alat}/android-15}; S=${STUBS:-${ALAT:-$HOME/tinydroid-alat}/fwstubs.jar}; D=$(cd "$(dirname "$0")" && pwd); O=${1:-$D/../target/tinydroid.dex}
unset JAVA_TOOL_OPTIONS _JAVA_OPTIONS
T=$(mktemp -d); mkdir -p $T/c
javac -nowarn -g:source,lines --release 8 -cp $S:${LIB:-${ALAT:-$HOME/tinydroid-alat}/android-11/android.jar} -d $T/c $(find $D -name "*.java") > $T/log 2>&1; r=$?; grep -vE "^Note:|^warning|^[0-9]+ warning" $T/log | head -${MAXERR:-60}; [ $r = 0 ] || { rm -rf $T; exit 1; }
java -cp $B/lib/d8.jar com.android.tools.r8.D8 --release --min-api 30 --lib ${LIB:-${ALAT:-$HOME/tinydroid-alat}/android-11/android.jar} --classpath $S --output $T $(find $T/c -name "*.class") 2>&1 | grep -vE "^Warning|^$" | head -20
[ -f $T/classes.dex ] && mv $T/classes.dex $O && ls -la $O
# class path for apps that talk to the runtime, such as the home screen
(cd $T/c && zip -qr $T/tinydroid.jar .) && mv $T/tinydroid.jar ${O%.dex}-api.jar; rm -rf $T
