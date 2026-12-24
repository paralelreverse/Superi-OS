#!/usr/bin/bash
# test-port-scan.sh <windows.vhdx from make-test-windows.ps1> <ultima-port>: does the scan find what is there?
set -euo pipefail
disk=$1 port=$(realpath "$2"); chmod +x "$port"
sudo apt-get update -qq; sudo apt-get install -y -qq qemu-utils ntfs-3g > /dev/null
qemu-img convert -O raw "$disk" windows.img
loop=$(sudo losetup -fP --show windows.img); lsblk -o NAME,SIZE,FSTYPE,LABEL "$loop"
sudo mkdir -p /mnt/windows; part=$(ls "$loop"p* | tail -1); mine="uid=$(id -u),gid=$(id -g)"
# ProtOS uses ntfs3. GitHub's kernel does not always have it.
sudo mount -t ntfs3 -o "ro,$mine" "$part" /mnt/windows || sudo ntfs-3g -o "ro,allow_other,efs_raw,$mine" "$part" /mnt/windows
findmnt /mnt/windows
before=$(sudo sha256sum "$loop" | cut -c1-64)
time "$port" scan /mnt/windows | tee found.txt
"$port" scan /mnt/windows --json > found.json
export HOME=$PWD/home; mkdir -p "$HOME/Documents"; unset XDG_DATA_HOME
"$port" link /mnt/windows | tee -a found.txt
bad=0
ok() { local what=$1; shift; if "$@" > /dev/null 2>&1; then echo "ok    $what"; else echo "FAIL  $what"; bad=1; fi; }
is() { ok "$1" jq -e "$2" found.json; }
echo; is "Windows has a name" '.windows.name | test("Windows")'
is "Notepad++ can be tried, and its folder and file are known" '.programs[] | select(.name|test("^Notepad\\+\\+")) | .verdict.answer=="can_be_tried" and .folder=="C:\\Program Files\\Notepad++" and (.opens[0].file|test("notepad\\+\\+.exe$"))'
is "WinMerge" '.programs[] | select(.name|test("^WinMerge")) | .verdict.answer=="can_be_tried" and (.opens|length>0)'
is "Firefox is not needed" '.programs[] | select(.name|test("^Mozilla Firefox")) | .verdict.answer=="not_needed"'
is "Chrome is in the Store" '.programs[] | select(.name=="Google Chrome") | .verdict.answer=="in_store"'
is "the unpacked program is found by its shortcut" '.programs[] | select(.name=="Tiny tool") | .folder|test("Tools.Tiny$")'
is "PuTTY is one program with its four parts" '[.programs[] | select(.folder|test("PuTTY$"))] | length==1 and (.[0].opens|length==4) and (.[0].name|test("^PuTTY"))'
is "a program in the folder of its maker" '.programs[] | select(.name|test("^MySQL Server")) | .folder|test("MySQL.MySQL Server")'
is "Edge is in the Store" '.programs[] | select(.name=="Microsoft Edge") | .verdict.answer=="in_store"'
is "parts of Windows are not listed" '[.programs[] | select(.name|test("Media Player|WSL"))] | length==0'
is "Documents in OneDrive are found" '[.people[].places[] | select(.kind=="Documents") | .windows_path|test("OneDrive")] | any'
is "documents left behind are found too" '[.people[].places[] | select(.kind=="Documents")] | length==2'
is "the file that is only online is noticed" '[.people[].places[].amount.only_online] | add==1'
is "a folder of their own" '[.people[].places[].name] | index("My novel")'
is "a folder directly on the disk" '[.elsewhere[].windows_path] | index("C:\\Projects")'
ok "a letter opens through the shortcut" grep -q Anna "$HOME/Documents/From Windows/Letters/to Anna.txt"
ok "a name with other letters" ls "$HOME/Pictures/From Windows/Žofia na pláži.jpg"
# Moving, stopped by force every now and then
for t in 0.02 0.05 0.1 0.3; do timeout -s KILL $t "$port" move /mnt/windows > /dev/null 2>&1 || true; done
"$port" move /mnt/windows | tee -a found.txt || bad=1
cat "$HOME/.local/share/ultima/port/move.json" | jq -c '.[]' | cut -c1-300
ok "Documents is a real folder now" test -d "$HOME/Documents/From Windows" -a ! -L "$HOME/Documents/From Windows"
same() { diff -rq --no-dereference "$1" "$2" | grep -vE "desktop.ini|only online|My Pictures" ; test ${PIPESTATUS[1]} = 1; }
for f in "$HOME/Documents/From Windows=/mnt/windows/Users/runneradmin/OneDrive/Documents" "$HOME/Documents/From Windows 2=/mnt/windows/Users/runneradmin/Documents" "$HOME/From Windows/Projects=/mnt/windows/Projects" "$HOME/From Windows/Tools=/mnt/windows/Users/runneradmin/Tools"; do
  ok "the same as in Windows: ${f%%=*}" same "${f%%=*}" "${f#*=}"
done
ok "the file that is only online is in the list of what is missing" jq -e '[.[].left_out[] | select(.why=="only_online")] | length==1' "$HOME/.local/share/ultima/port/move.json"
ok "nothing half finished is left" bash -c "! find '$HOME' -name '*protos-moving*' | grep ."
ok "a second time nothing happens" "$port" move /mnt/windows
"$port" unlink
ok "taking the shortcuts away does not touch what was moved" test -s "$HOME/Documents/From Windows/Letters/to Anna.txt"
ok "the shortcuts are gone again" bash -c "! find '$HOME' -type l | grep ."
ok "the files are still in Windows" test -s "/mnt/windows/Projects/Boat/plan.txt"
ok "the disk has not changed by a single byte" test "$(sudo sha256sum "$loop" | cut -c1-64)" = "$before"
exit $bad
