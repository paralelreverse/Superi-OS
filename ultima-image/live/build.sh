#!/usr/bin/env bash
# Runs inside the live image build (see Containerfile).
set -euxo pipefail
: "${TARGET_IMAGE:?the image that installed systems update from}"
KV=$(rpm -q kernel-core --qf '%{version}-%{release}.%{arch}')
mkdir -p "$(realpath /root)" /var/tmp /var/lib/rpm-state

dnf5 install -y anaconda-live livesys-scripts dracut-live firefox zenity \
  libblockdev-btrfs libblockdev-lvm libblockdev-dm udisks2-btrfs grub2-efi-x64-cdboot
cp -a /tmp/live/files/. /
chmod 0755 /usr/libexec/ultima/ultima-live-{welcome,zone,install-space}
/usr/libexec/ultima/ultima-live-zone --list

# --- The live user and desktop -------------------------------------------------
ls /usr/libexec/livesys/sessions.d/
cat /usr/libexec/livesys/sessions.d/livesys-cosmic
grep -rl localhost-live /usr/libexec/livesys | xargs -r sed -i "s/localhost-live/protos-live/g"
sed -i 's/^livesys_session=.*/livesys_session=cosmic/' /etc/sysconfig/livesys
systemctl enable livesys.service livesys-late.service var-tmp.mount ultima-live-room.service
# Jobs that only make sense on an installed system. The hibernation one would try to
# fill the PC's memory with a swap file.
for unit in ultima-start-menu.service ultima-emergency-restart.service ultima-hibernate-setup.timer ultima-store-list.timer bootloader-update.service rpm-ostree-countme.timer \
  rpm-ostreed-automatic.timer bootc-fetch-apply-updates.timer greenboot-healthcheck.service \
  greenboot-set-rollback-trigger.service greenboot-grub2-set-counter.service \
  greenboot-grub2-set-success.service greenboot-task-runner.service greenboot-status.service \
  redboot-auto-reboot.service redboot-task-runner.service; do
  systemctl disable "$unit" 2>/dev/null || true
done
systemctl --global disable ultima-backup-auto.timer ultima-backup-auto.path 2>/dev/null || true
rm -f /etc/xdg/autostart/org.ultima.Welcome.desktop

# Never sleep and keep the screen on. COSMIC sends an idle PC to sleep after 30 minutes
# (15 on battery), which stopped every longer installation in the middle.
systemctl mask sleep.target suspend.target hibernate.target hybrid-sleep.target suspend-then-hibernate.target
idle=/usr/share/cosmic/com.system76.CosmicIdle/v1
mkdir -p "$idle"
for key in screen_off_time suspend_on_battery_time suspend_on_ac_time; do printf None > "$idle/$key"; done

# --- "Install ProtOS" on the panel ---------------------------------------------
desktop=/usr/share/applications/liveinst.desktop
sed -i -E -e 's|^Name=.*|Name=Install ProtOS|' -e '/^Name\[/d' -e 's|^Icon=.*|Icon=ultima-start-symbolic|' "$desktop"
sed -i -E 's|^Exec=.*|Exec=/usr/libexec/ultima/ultima-live-welcome install|' "$desktop"
grep -vE "^(Generic|Comment)" "$desktop"
favorites=/usr/share/cosmic/com.system76.CosmicAppList/v1/favorites
if [ -f "$favorites" ]; then sed -i "0,/\[/s//[\n    \"$(basename "$desktop" .desktop)\",/" "$favorites"; cat "$favorites"; fi
# livesys would write Fedora's list of pinned apps over ours.
livesys=/usr/libexec/livesys/sessions.d/livesys-cosmic
sed -i "/^cat > .*favorites << FAVS_EOF/,/^FAVS_EOF/c cp $favorites /home/liveuser/.config/cosmic/com.system76.CosmicAppList/v1/favorites" "$livesys"
grep -q '^cp .*favorites$' "$livesys"
sh -n "$livesys"

# --- Installer ------------------------------------------------------------------
# The disk scan waits for all hardware events before nearly every step, up to 5 minutes
# each. One graphics or USB-C driver that hangs while starting then looks like a disk
# scan that never ends. Real disks answer within seconds.
blivet=$(python3 -c 'import blivet, os; print(os.path.dirname(blivet.__file__))')
sed -i 's/--timeout=300/--timeout=20/' "$blivet/udev.py"
grep -n -e '--timeout=20"' "$blivet/udev.py"
if rpm -q anaconda-webui; then echo "web installer"; else echo "classic installer"; fi

# While the system is copied, the installer showed one line that never changed. Say how far it is.
python3 /tmp/live/progress.py
python3 /tmp/live/own-partition.py
du -sxB1 --exclude=/proc --exclude=/sys --exclude=/tmp / | cut -f1 > /usr/share/ultima/size-all
du -sxB1 /usr/share/ultima/ai | cut -f1 > /usr/share/ultima/size-ai

cat >> /usr/share/anaconda/interactive-defaults.ks <<KS

# Install the image stored on this USB stick (no internet needed); updates come from
# the registry.
bootc --source-imgref=containers-storage:${TARGET_IMAGE} --target-imgref=${TARGET_IMAGE}
bootloader --append "rootflags=compress=zstd:1 rhgb quiet"

# Unpack on the new disk instead of in memory.
%pre-install
/usr/libexec/ultima/ultima-live-install-space start
%end

%post --erroronfail
set -eu
# Always start to the desktop, also after a text mode install.
systemctl set-default graphical.target
# /home is a link to /var/home on this system.
awk -F: '\$3 == 1000 { print \$1 }' /etc/passwd | while read -r user; do
  usermod --home "/var/home/\$user" "\$user"
done
# Basic graphics and Windows in the start menu, from the first start on.
/usr/libexec/ultima/ultima-start-menu installed || echo "The start menu could not be completed"
# The commands above write the account files anew, without their security label. Then nobody could
# change their own password on the installed system. The home folder comes without its label too.
setfiles /etc/selinux/targeted/contexts/files/file_contexts /etc /var/home || echo "The security labels could not be set"
%end

%post --nochroot
/usr/libexec/ultima/ultima-live-install-space stop
%end
KS
cat /usr/share/anaconda/interactive-defaults.ks

# --- Boot files --------------------------------------------------------------------
DRACUT_NO_XATTR=1 dracut --force --no-hostonly --reproducible \
  --add "dmsquash-live dmsquash-live-autooverlay" "/usr/lib/modules/${KV}/initramfs.img" "$KV"
chmod 0644 "/usr/lib/modules/${KV}/initramfs.img"
find /usr/lib/efi /boot -iname '*.efi'
rm -f /etc/localtime && ln -s ../usr/share/zoneinfo/UTC /etc/localtime
# systemd-tmpfiles cannot label the install target when /mnt is a link.
if [ -L /mnt ]; then rm /mnt && mkdir /mnt; fi
dnf5 clean all
rm -rf /var/cache/* /var/log/*
