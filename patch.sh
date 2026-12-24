rpm -qa | grep -iE "wine|gecko"; ls -la /usr/share/wine /usr/share/wine/mono /usr/share/wine/gecko; ls /usr/share/wine/mono/* | head
systemctl is-active cosmic-greeter; id liveuser
cat > /tmp/w.sh <<'X'
export XDG_RUNTIME_DIR=/run/user/1000 WINEPREFIX=/tmp/p WINEDEBUG=+appwizcpl,+mscoree
mkdir -p $WINEPREFIX/dosdevices $WINEPREFIX/drive_c; ln -s ../drive_c $WINEPREFIX/dosdevices/c:; [ "$1" = z ] && ln -s / $WINEPREFIX/dosdevices/z:
timeout 60 wine wineboot -u 2>&1 | grep -iE "mono|gecko|appwiz" | cut -c1-250 | sort | uniq -c | sort -rn | head -40
ls -la $WINEPREFIX/dosdevices; ls $WINEPREFIX/drive_c/windows/mono 2>&1 | head -3; wineserver -k; rm -rf $WINEPREFIX
X
echo "@@ with z"; runuser -u liveuser -- bash /tmp/w.sh z; echo "@@ without"; runuser -u liveuser -- bash /tmp/w.sh
echo "@@ PROBED"
