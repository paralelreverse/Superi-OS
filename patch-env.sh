[ "$WHAT" = none=0 ] || echo "$WHAT" >> /etc/environment
rm -f /run/greetd.run /run/greetd-*.run
systemctl restart greetd 2>/dev/null || systemctl restart cosmic-greeter 2>/dev/null || systemctl restart display-manager
sleep 25
