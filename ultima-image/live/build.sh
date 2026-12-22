#!/usr/bin/env bash
# Runs inside the live image build (see Containerfile).
set -euxo pipefail
: "${TARGET_IMAGE:?the image that installed systems update from}"
KV=$(rpm -q kernel-core --qf '%{version}-%{release}.%{arch}')
mkdir -p "$(realpath /root)" /var/tmp /var/lib/rpm-state

dnf5 install -y anaconda-live livesys-scripts dracut-live firefox zenity \
  libblockdev-btrfs libblockdev-lvm libblockdev-dm udisks2-btrfs grub2-efi-x64-cdboot
cp -a /tmp/live/files/. /
chmod 0755 /usr/libexec/ultima/ultima-live-welcome
echo "Ultima OS release $(rpm -E %fedora)" > /etc/system-release

# --- The live user and desktop -------------------------------------------------
ls /usr/libexec/livesys/sessions.d/
cat /usr/libexec/livesys/sessions.d/livesys-cosmic
sed -i 's/^livesys_session=.*/livesys_session=cosmic/' /etc/sysconfig/livesys
systemctl enable livesys.service livesys-late.service var-tmp.mount
# Jobs that only make sense on an installed system. The hibernation one would try to
# fill the PC's memory with a swap file.
for unit in ultima-hibernate-setup.service bootloader-update.service rpm-ostree-countme.timer \
  rpm-ostreed-automatic.timer bootc-fetch-apply-updates.timer greenboot-healthcheck.service \
  greenboot-set-rollback-trigger.service greenboot-grub2-set-counter.service \
  greenboot-grub2-set-success.service greenboot-task-runner.service greenboot-status.service \
  redboot-auto-reboot.service redboot-task-runner.service; do
  systemctl disable "$unit" 2>/dev/null || true
done
systemctl --global disable ultima-backup-auto.timer ultima-backup-auto.path 2>/dev/null || true
rm -f /etc/xdg/autostart/org.ultima.Welcome.desktop

# --- "Install Ultima OS" on the panel ---------------------------------------------
desktop=$(rpm -ql anaconda-live | grep -E 'applications/.*\.desktop$' | head -1)
sed -i -E -e 's|^Name=.*|Name=Install Ultima OS|' -e '/^Name\[/d' -e 's|^Icon=.*|Icon=ultima-start-symbolic|' "$desktop"
cat "$desktop"
favorites=/usr/share/cosmic/com.system76.CosmicAppList/v1/favorites
if [ -f "$favorites" ]; then sed -i "0,/\[/s//[\n    \"$(basename "$desktop" .desktop)\",/" "$favorites"; cat "$favorites"; fi

# --- Installer ------------------------------------------------------------------
# The disk scan waits for all hardware events before nearly every step, up to 5 minutes
# each. One graphics or USB-C driver that hangs while starting then looks like a disk
# scan that never ends. Real disks answer within seconds.
blivet=$(python3 -c 'import blivet, os; print(os.path.dirname(blivet.__file__))')
grep -rnE 'settle' "$blivet" --include=*.py | head -20
sed -i -E '/settle/s/300/20/; /def settle|timeout *= *300/s/300/20/' "$blivet/udev.py"
grep -nE 'settle|timeout' "$blivet/udev.py"
if grep -n '300' "$blivet/udev.py"; then echo "blivet still waits 300 s"; exit 1; fi

cat >> /usr/share/anaconda/interactive-defaults.ks <<KS

# Install the image stored on this USB stick (no internet needed); updates come from
# the registry.
bootc --source-imgref=containers-storage:${TARGET_IMAGE} --target-imgref=${TARGET_IMAGE}
bootloader --append "rootflags=compress=zstd:1 rhgb quiet"

%post --erroronfail
set -eu
# /home is a link to /var/home on this system.
awk -F: '\$3 == 1000 { print \$1 }' /etc/passwd | while read -r user; do
  usermod --home "/var/home/\$user" "\$user"
done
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
