#!/usr/bin/env bash
# Turns a live image into an ISO that starts from USB or DVD, on UEFI and older PCs.
# Usage (root): make-live-iso.sh <live-image> <payload-image> <target-ref> <out.iso>
#   payload-image  what gets installed; stored on the ISO so no internet is needed
#   target-ref     the name it is stored under, and where installed systems update from
set -euo pipefail
LIVE=$1 PAYLOAD=$2 TARGET=$3 OUT=$4
LABEL=ULTIMA_OS_45
WORK=$(mktemp -d "${TMPDIR:-/var/tmp}/ultima-iso.XXXXXX")
ISO=$WORK/iso
ctr=$(podman create "$LIVE" true)
root=$(podman mount "$ctr")
cleanup() {
  umount "$root/var/lib/containers/storage" 2>/dev/null || true
  podman rm -f "$ctr" >/dev/null || true
  rm -rf "$WORK"
}
trap cleanup EXIT

echo "=== Storing the system image on the live USB ==="
mkdir -p "$WORK/store" "$root/var/lib/containers/storage"
skopeo copy --quiet "containers-storage:${PAYLOAD}" "containers-storage:[overlay@${WORK}/store+/run/ultima-iso-store]${TARGET}"
skopeo inspect --format "stored {{.Name}} ({{.Created}})" "containers-storage:[overlay@${WORK}/store+/run/ultima-iso-store]${TARGET}"
umount "$WORK/store/overlay" 2>/dev/null || true
mount --bind "$WORK/store" "$root/var/lib/containers/storage"

# 256 KiB blocks: a little larger than with 1 MiB, but reading small files, which is most of
# an install, does not unpack a whole MiB each time.
echo "=== Compressing (files shared by the live system and the stored image are kept once) ==="
mkdir -p "$ISO"/{LiveOS,images/pxeboot,EFI/BOOT,boot/grub2}
mksquashfs "$root" "$ISO/LiveOS/squashfs.img" -noappend -no-progress -comp zstd -Xcompression-level "${ZSTD_LEVEL:-15}" -b 256K \
  -wildcards -e sysroot ostree 'proc/*' 'sys/*' 'dev/*' 'run/*' 'tmp/*'
ls -lh "$ISO/LiveOS/squashfs.img"

echo "=== Boot files ==="
cp "$root"/usr/lib/modules/*/vmlinuz "$ISO/images/pxeboot/vmlinuz"
cp "$root"/usr/lib/modules/*/initramfs.img "$ISO/images/pxeboot/initrd.img"
efi() { find "$root/usr/lib/efi" "$root/boot" -iname "$1" -print -quit | grep . || { echo "missing $1" >&2; exit 1; }; }
cp "$(efi shimx64.efi)" "$ISO/EFI/BOOT/BOOTX64.EFI"
cp "$(efi mmx64.efi)" "$ISO/EFI/BOOT/mmx64.efi"
cp "$(efi gcdx64.efi)" "$ISO/EFI/BOOT/grubx64.efi"
args="root=live:CDLABEL=${LABEL} rd.live.image enforcing=0"
cat > "$ISO/boot/grub2/grub.cfg" <<GRUB
set default=0
set timeout=8
insmod all_video
insmod gzio
insmod part_gpt
insmod iso9660
insmod fat
set gfxpayload=keep
set menu_color_normal=light-gray/black
set menu_color_highlight=yellow/black
search --no-floppy --set=root -l '${LABEL}'

menuentry 'Start Ultima OS' {
  linux /images/pxeboot/vmlinuz ${args} quiet rhgb
  initrd /images/pxeboot/initrd.img
}
menuentry 'Start Ultima OS (basic graphics, if the screen stays black)' {
  linux /images/pxeboot/vmlinuz ${args} quiet rhgb nomodeset modprobe.blacklist=nvidia,nvidia_drm,nvidia_modeset,nvidia_uvm,nouveau
  initrd /images/pxeboot/initrd.img
}
menuentry 'Check this USB stick, then start' {
  linux /images/pxeboot/vmlinuz ${args} quiet rd.live.check
  initrd /images/pxeboot/initrd.img
}
GRUB
cp "$ISO/boot/grub2/grub.cfg" "$ISO/EFI/BOOT/grub.cfg"
truncate -s 24M "$WORK/efiboot.img"
mkfs.vfat -n ULTIMA_EFI "$WORK/efiboot.img" >/dev/null
mcopy -s -i "$WORK/efiboot.img" "$ISO/EFI" ::
cp -r /usr/lib/grub/i386-pc "$ISO/boot/grub2/"
grub-mkimage -O i386-pc-eltorito -p /boot/grub2 -o "$ISO/images/eltorito.img" iso9660 biosdisk

echo "=== Writing the ISO ==="
mkdir -p "$(dirname "$OUT")"
xorriso -as mkisofs -quiet -o "$OUT" -R -J -V "$LABEL" -iso-level 3 \
  --grub2-mbr /usr/lib/grub/i386-pc/boot_hybrid.img \
  -partition_offset 16 -appended_part_as_gpt \
  -append_partition 2 C12A7328-F81F-11D2-BA4B-00A0C93EC93B "$WORK/efiboot.img" \
  -iso_mbr_part_type EBD0A0A2-B9E5-4433-87C0-68B6B72699C7 \
  -c boot.cat --boot-catalog-hide \
  -b images/eltorito.img -no-emul-boot -boot-load-size 4 -boot-info-table --grub2-boot-info \
  -eltorito-alt-boot -e '--interval:appended_partition_2:all::' -no-emul-boot \
  "$ISO"
implantisomd5 "$OUT"
( cd "$(dirname "$OUT")" && sha256sum "$(basename "$OUT")" > "$(basename "$OUT").sha256" )
ls -lh "$OUT"
