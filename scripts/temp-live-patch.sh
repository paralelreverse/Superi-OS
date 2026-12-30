#!/bin/bash
# puts the new Store into the running live system
exec > /dev/ttyS0 2>&1; set -x
mkdir -p /run/ov/up /run/ov/wk; chcon --reference=/usr /run/ov/up /run/ov/wk
mount -t overlay overlay -o lowerdir=/usr,upperdir=/run/ov/up,workdir=/run/ov/wk /usr
w=http://10.0.2.2:8000/new; mkdir -p /tmp/n /usr/share/ultima/android
ls -la /usr/bin/openssl /usr/bin/unzip /usr/bin/curl
for f in openssl unzip; do test -x /usr/bin/$f || { curl -sf -o /tmp/n/$f $w/$f && install -m755 /tmp/n/$f /usr/bin/$f; }; done
for f in ultima-store ultima-androidbox; do curl -sf -o /tmp/n/$f $w/$f && install -m755 /tmp/n/$f /usr/bin/$f; done
curl -sf -o /usr/share/ultima/android/tested.json $w/tested.json
restorecon -RF /usr/bin/ultima-* /usr/bin/openssl /usr/bin/unzip /usr/share/ultima/android; ls -laZ /usr/bin/ultima-store /usr/bin/ultima-androidbox /usr/bin/openssl /usr/share/ultima/android
openssl version; echo "patched, now back to the desktop"
