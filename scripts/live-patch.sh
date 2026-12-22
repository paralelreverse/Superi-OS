curl -s 10.0.2.2:8000/space > /usr/libexec/ultima/ultima-live-install-space
chmod 0755 /usr/libexec/ultima/ultima-live-install-space
cat >> /usr/share/anaconda/interactive-defaults.ks <<'K'

%pre-install --log=/dev/ttyS0
set -x
/usr/libexec/ultima/ultima-live-install-space start
findmnt /var/tmp; df -h /var/tmp
%end
%post --nochroot --log=/dev/ttyS0
set -x
findmnt -R /mnt/sysimage | head -20
df -h /var/tmp
/usr/libexec/ultima/ultima-live-install-space stop
findmnt /var/tmp
%end
K
( while sleep 20; do echo "@@ $(date +%T) $(df --output=used,avail,target /var/tmp /mnt/sysimage 2>/dev/null | tail -n +2 | tr '\n' ' ')" > /dev/ttyS0; done ) &
{ echo "@@ BG"; journalctl -b --no-pager | grep -iE 'cosmic-bg|applet|AppList|ultima-' | tail -80; } > /dev/ttyS0 2>&1
