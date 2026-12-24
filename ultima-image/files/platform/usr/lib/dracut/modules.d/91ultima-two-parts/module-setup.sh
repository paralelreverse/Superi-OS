#!/usr/bin/bash
# After Windows is deleted ProtOS lies on two partitions. Both have the same name on the disk, and udev marks the one
# that comes first as "not complete yet". Now and then it misses to look at that one again when the other has come, and
# then the start waits for ever. This looks again until the disk is open.
check() { return 0; }
depends() { echo btrfs systemd; }
install() {
  inst_multiple bash sleep udevadm
  inst_script "$moddir/ultima-two-parts" /usr/bin/ultima-two-parts
  inst_simple "$moddir/ultima-two-parts.service" "$systemdsystemunitdir/ultima-two-parts.service"
  $SYSTEMCTL -q --root "$initdir" add-wants initrd.target ultima-two-parts.service
}
