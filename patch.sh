exec > /dev/ttyS0 2>&1
echo "@@ PROBE"
cat > /tmp/w.sh <<'X'
export XDG_RUNTIME_DIR=/run/user/1000 DBUS_SESSION_BUS_ADDRESS=unix:path=/run/user/1000/bus WAYLAND_DISPLAY=wayland-1 XDG_CURRENT_DESKTOP=COSMIC
cd ~; mkdir -p t; cp /usr/lib64/wine-wow64/wine/x86_64-windows/notepad.exe t/one.exe
export WINEDEBUG=+appwizcpl,+mscoree,+mountmgr
timeout 40 ultima-winbox install-exe one ~/t/one.exe --name One > t/out 2> t/err
pkill -u liveuser wineserver
grep -iE "mono|gecko|appwiz|mscoree" t/err | cut -c1-230 | sort | uniq -c | sort -rn | head -30
echo "-- drives"; grep -i mountmgr t/err | cut -c1-200 | head -20; tail -5 t/err | cut -c1-300
P=$(find ~/.local/share/ultima -name dosdevices | head -1); ls -la $P $(dirname $P); ls $P/../drive_c/windows/mono 2>&1 | head -3
X
runuser -u liveuser -- bash /tmp/w.sh
ausearch -m avc -ts recent 2>/dev/null | grep -i wine | head -5; journalctl -b --no-pager | grep -iE "avc.*(wine|bwrap)" | head -5
echo "@@ PROBED"
