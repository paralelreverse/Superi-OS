exec > /dev/ttyS0 2>&1
echo "@@ PROBE"; rpm -qa | grep -iE "wine|gecko"; ls -la /usr/share/wine /usr/share/wine/mono /usr/share/wine/gecko; ls /usr/share/wine/mono/* | head
cat > /tmp/w.sh <<'X'
export XDG_RUNTIME_DIR=/run/user/1000 WINEPREFIX=/tmp/p WINEDEBUG=+appwizcpl,+mscoree
mkdir -p $WINEPREFIX/dosdevices $WINEPREFIX/drive_c; ln -s ../drive_c $WINEPREFIX/dosdevices/c:; ln -s / $WINEPREFIX/dosdevices/z:
timeout 50 wine wineboot -u 2>&1 | grep -iE "mono|gecko|appwiz" | cut -c1-250 | sort | uniq -c | sort -rn | head -40
ls -la $WINEPREFIX/dosdevices; ls $WINEPREFIX/drive_c/windows/mono 2>&1 | head -3; wineserver -k
X
runuser -u liveuser -- bash /tmp/w.sh
echo "@@ PROBED"
