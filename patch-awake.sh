systemctl mask --runtime sleep.target suspend.target hibernate.target hybrid-sleep.target suspend-then-hibernate.target
d=/home/liveuser/.config/cosmic/com.system76.CosmicIdle/v1; mkdir -p $d
for k in screen_off_time suspend_on_battery_time suspend_on_ac_time; do printf None > $d/$k; done
chown -R liveuser: /home/liveuser/.config/cosmic/com.system76.CosmicIdle
