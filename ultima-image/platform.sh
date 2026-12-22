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
if rpm -q akmod-nvidia; then echo "akmod-nvidia must not be in the image"; exit 1; fi
dnf5 remove -y rpmfusion-free-release rpmfusion-nonfree-release
depmod "$KV"
modinfo -k "$KV" nvidia-drm >/dev/null
# Laptops only, and it reports a failure on every PC without an NVIDIA card.
systemctl disable nvidia-powerd.service || true
# Fails on current AMD processors; the kernel logs hardware errors by itself.
systemctl disable mcelog.service || true
chmod 0755 /usr/libexec/ultima/ultima-nvidia-fallback
cat /usr/lib/dracut/dracut.conf.d/*nvidia*
systemctl enable nvidia-fallback.service

# --- Name. ID stays "fedora" so that every Fedora tool still knows the base ----
sed -i -E \
  -e 's|^NAME=.*|NAME="Ultima OS"|' \
  -e "s|^VERSION=.*|VERSION=\"${FV}\"|" \
  -e "s|^PRETTY_NAME=.*|PRETTY_NAME=\"Ultima OS ${FV}\"|" \
  -e 's|^VARIANT=.*|VARIANT="Desktop"|' \
  -e 's|^VARIANT_ID=.*|VARIANT_ID=ultima|' \
  -e 's|^LOGO=.*|LOGO=ultima-start-symbolic|' \
  -e 's|^DEFAULT_HOSTNAME=.*|DEFAULT_HOSTNAME="ultima"|' \
  -e 's|^ANSI_COLOR=.*|ANSI_COLOR="0;38;2;212;168;83"|' \
  -e '/^(HOME|DOCUMENTATION|SUPPORT|BUG_REPORT)_URL=/d' \
  /usr/lib/os-release
echo 'HOME_URL="https://github.com/paralelreverse/Superi-OS"' >> /usr/lib/os-release
grep -q '^PRETTY_NAME="Ultima OS' /etc/os-release
# The installer names the PC's boot entry after this file.
rm -f /etc/system-release
echo "Ultima OS release ${FV}" > /etc/system-release
printf '\\S\nKernel \\r on \\m (\\l)\n\n' > /etc/issue

# --- Boot screen, and an initramfs that carries it -----------------------------
plymouth-set-default-theme ultima
test "$(plymouth-set-default-theme)" = ultima
DRACUT_NO_XATTR=1 dracut --force --no-hostonly --reproducible --add ostree \
  "/usr/lib/modules/${KV}/initramfs.img" "$KV"
chmod 0600 "/usr/lib/modules/${KV}/initramfs.img"
lsinitrd "/usr/lib/modules/${KV}/initramfs.img" | grep -E 'themes/ultima/ultima.script|plymouth/(script|label).*\.so|modprobe.d/ultima' 
ls -lh "/usr/lib/modules/${KV}/initramfs.img"

dnf5 clean all
rm -rf /var/cache/* /var/log/* /var/lib/dnf /tmp/dnf*
