curl -sf http://10.0.2.2:8000/cosmic-comp -o /var/tmp/cosmic-comp && chmod 755 /var/tmp/cosmic-comp && chcon --reference=/usr/bin/cosmic-comp /var/tmp/cosmic-comp
mount --bind /var/tmp/cosmic-comp /usr/bin/cosmic-comp && echo "@@ new window manager: $(sha256sum < /usr/bin/cosmic-comp)" > /dev/ttyS0
rm -f /run/greetd.run /run/greetd-*.run
systemctl restart greetd 2>/dev/null || systemctl restart cosmic-greeter 2>/dev/null || systemctl restart display-manager
sleep 25
