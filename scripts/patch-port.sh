# LIVE_PATCH of the trial: the new programs in a live system that does not have them yet
cd /root; U=http://10.0.2.2:8000
curl -s $U/ultima-port > /usr/local/bin/ultima-port; chmod +x /usr/local/bin/ultima-port
for f in usr/bin/ultima-winbox usr/libexec/ultima/ultima-windows-run; do
  n=${f##*/}; curl -s $U/$n > $n; chmod 755 $n; chcon --reference=/$f $n; mount --bind $n /$f; ls -laZ /$f > /dev/ttyS0
done
# What /usr/share/user-tmpfiles.d/ultima-icons.conf does at login.
runuser -u liveuser -- mkdir -p /home/liveuser/.local/share/icons/hicolor/48x48/apps; pkill cosmic-panel; sleep 4
