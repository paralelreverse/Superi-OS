curl -sf http://10.0.2.2:8000/cosmic-term -o /var/tmp/cosmic-term && chmod 755 /var/tmp/cosmic-term && chcon --reference=/usr/bin/cosmic-term /var/tmp/cosmic-term
mount --bind /var/tmp/cosmic-term /usr/bin/cosmic-term && echo "@@ new terminal: $(sha256sum < /usr/bin/cosmic-term)" > /dev/ttyS0
