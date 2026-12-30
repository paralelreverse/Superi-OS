#!/bin/bash
# dis.sh <classes list> <a.b.Class | Lx;> [method]: disassemble one class. The list: python3 tools/dev/mkclasses.py image/system/framework > classes.txt
L=$1; C=$2; M=$3
case $C in L*\;) D=$C;; *) D="L$(echo $C | tr . /);";; esac
F=$(grep -F -- "$D " $L | awk -v d="$D" '$1==d{print $2; exit}')
[ -z "$F" ] && { echo "class $D not found"; exit 1; }
O=/tmp/dump-$(basename $(dirname $F))-$(basename $F).txt
X=${ALAT:-$HOME/tinydroid-alat}/android-15/dexdump; [ -x $X ] || X=$(command -v dexdump) || { echo "no dexdump: apt install dexdump"; exit 1; }
[ -s $O ] || $X -d $F > $O 2>/dev/null
awk -v d="$D" -v m="$M" '
/^Class #/ {inc=0}
/Class descriptor/ {inc=(index($0,"\x27" d "\x27")>0)}
inc { if (m=="") print; else { if ($0 ~ /^    #[0-9]+ +: \(in/) {hold=$0; on=0} else if ($0 ~ /^      name +:/) {on=(index($0,"\x27" m "\x27")>0); if (on) print hold} if (on) print } }' $O
