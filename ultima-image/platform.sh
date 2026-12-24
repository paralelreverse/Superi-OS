#!/usr/bin/env bash
# Runs inside the image build: graphics drivers, Ultima's name, Ultima's boot screen.
set -euxo pipefail
KV=$(rpm -q kernel-core --qf '%{version}-%{release}.%{arch}')
FV=$(rpm -E %fedora)
mkdir -p "$(realpath /root)" /var/tmp

# --- NVIDIA userspace next to the prebuilt modules ---------------------------
dnf5 install -y \
  "https://mirrors.rpmfusion.org/free/fedora/rpmfusion-free-release-${FV}.noarch.rpm" \
  "https://mirrors.rpmfusion.org/nonfree/fedora/rpmfusion-nonfree-release-${FV}.noarch.rpm"
dnf5 install -y /tmp/rpms/*.rpm xorg-x11-drv-nvidia xorg-x11-drv-nvidia-cuda \
  libva-nvidia-driver nvidia-gpu-firmware plymouth-plugin-script plymouth-plugin-label
# --- Ordinary videos (H.264, H.265) and photos of iPhones: Fedora leaves these out ------------
dnf5 install -y libavcodec-freeworld libva-intel-driver mesa-va-drivers-freeworld libheif-freeworld
if rpm -q akmod-nvidia || rpm -q akmod-wl; then echo "programs that build drivers must not be in the image"; exit 1; fi
# It switches off all other Broadcom drivers, also for chips that work well with them. Instead of that:
# modprobe.d/ultima-broadcom.conf and udev/rules.d/81-ultima-broadcom.rules.
rm /usr/lib/modprobe.d/broadcom-wl-blacklist.conf
udevadm verify --resolve-names=never /usr/lib/udev/rules.d/81-ultima-broadcom.rules
dnf5 remove -y rpmfusion-free-release rpmfusion-nonfree-release
depmod "$KV"
modinfo -k "$KV" nvidia-drm >/dev/null
modinfo -k "$KV" wl >/dev/null
# Laptops only, and it reports a failure on every PC without an NVIDIA card.
systemctl disable nvidia-powerd.service || true
# Fails on current AMD processors; the kernel logs hardware errors by itself.
systemctl disable mcelog.service || true
chmod 0755 /usr/libexec/ultima/ultima-nvidia-fallback
cat /usr/lib/dracut/dracut.conf.d/*nvidia*
systemctl enable nvidia-fallback.service

# --- Name. ID and VERSION_ID stay Fedora's: its package and update tools depend on them ----
NAME=ProtOS
VERSION=0.1
sed -i -E \
  -e "s|^NAME=.*|NAME=\"${NAME}\"|" \
  -e "s|^VERSION=.*|VERSION=\"${VERSION}\"|" \
  -e "s|^PRETTY_NAME=.*|PRETTY_NAME=\"${NAME} ${VERSION}\"|" \
  -e 's|^VARIANT=.*|VARIANT="Desktop"|' \
  -e 's|^VARIANT_ID=.*|VARIANT_ID=protos|' \
  -e 's|^LOGO=.*|LOGO=ultima-start-symbolic|' \
  -e 's|^DEFAULT_HOSTNAME=.*|DEFAULT_HOSTNAME="protos"|' \
  -e 's|^ANSI_COLOR=.*|ANSI_COLOR="0;38;2;212;168;83"|' \
  -e '/^(HOME|DOCUMENTATION|SUPPORT|BUG_REPORT)_URL=/d' \
  -e '/^(CPE_NAME|SUPPORT_END|VERSION_CODENAME|RELEASE_TYPE)=/d' \
  /usr/lib/os-release
echo 'HOME_URL="https://github.com/paralelreverse/Superi-OS"' >> /usr/lib/os-release
cat /etc/os-release
grep -qx 'PRETTY_NAME="ProtOS 0.1"' /etc/os-release
# The installer names the PC's boot entry after this file.
rm -f /etc/system-release
echo "${NAME} release ${VERSION}" > /etc/system-release
printf '\\S\nKernel \\r on \\m (\\l)\n\n' > /etc/issue

# --- Boot screen, and an initramfs that carries it -----------------------------
plymouth-set-default-theme ultima
test "$(plymouth-set-default-theme)" = ultima
chmod 0755 /usr/lib/dracut/modules.d/91ultima-two-parts/module-setup.sh
udevadm verify --resolve-names=never /usr/lib/udev/rules.d/65-ultima-two-parts.rules
DRACUT_NO_XATTR=1 dracut --force --no-hostonly --reproducible --add ostree \
  "/usr/lib/modules/${KV}/initramfs.img" "$KV"
chmod 0600 "/usr/lib/modules/${KV}/initramfs.img"
lsinitrd "/usr/lib/modules/${KV}/initramfs.img" > /tmp/initrd.txt
grep -E 'themes/ultima/ultima.script|plymouth/(script|label).*\.so|modprobe.d/ultima' /tmp/initrd.txt
grep -q 'rules.d/65-ultima-two-parts.rules' /tmp/initrd.txt
# A hard disk reads this file before anything else can happen. Graphics drivers and their firmware are
# not needed that early: the firmware's own picture carries the boot screen until they are loaded.
if grep -E 'drm/(amd|radeon|i915|xe|nouveau)/|firmware/(amdgpu|i915|xe|nvidia)/' /tmp/initrd.txt; then echo "large graphics drivers got into the initramfs"; exit 1; fi
awk '$5 ~ /^[0-9]+$/ {n=split($9, p, "/"); g=p[1]"/"p[2]"/"p[3]"/"p[6]"/"p[7]"/"p[8]; s[g]+=$5} END {for (g in s) if (s[g] > 2e6) printf "%7.1f MB  %s\n", s[g] / 1e6, g}' /tmp/initrd.txt | sort -rn | head -25
ls -lh "/usr/lib/modules/${KV}/initramfs.img"

dnf5 clean all
rm -rf /var/cache/* /var/log/* /var/lib/dnf /tmp/dnf*
