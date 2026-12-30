#!/usr/bin/bash
# test-setup-cleanup.sh: ultima-setup-cleanup on a disk made of a file: the installer's partition goes, ProtOS grows, the rest stays.
set -uo pipefail
bad=0; ok() { local what=$1; shift; if "$@"; then echo "ok    $what"; else echo "FAIL  $what"; bad=1; fi; }
truncate -s 6G setup.img
printf 'label: gpt\nsize=100M,type=U\nsize=1000M,type=EBD0A0A2-B9E5-4433-87C0-68B6B72699C7\nsize=2000M,type=L\nsize=1500M,type=50726f74-4f53-4e65-7874-536574757001\nsize=300M,type=DE94BBA4-06D1-4D40-A16A-BFD50179D6AC\n' | sfdisk -q setup.img
d=$(sudo losetup -fP --show setup.img); sudo mkfs.vfat "${d}p1" > /dev/null; sudo mkfs.btrfs -q "${d}p3"; head -c 100M /dev/urandom | sudo tee "${d}p2" "${d}p5" > /dev/null
same() { sudo cat "${d}p1" "${d}p2" "${d}p5" | sha256sum; }
before=$(same)
# The tool looks at /sysroot, /var and /boot/efi: give it its own view of them.
sudo mkdir -p /sysroot
run() { sudo unshare -m bash -c "mount ${d}p3 /sysroot && mount --bind /sysroot /var && findmnt -no SIZE /sysroot && bash $PWD/ultima-image/files/system/usr/libexec/ultima/ultima-setup-cleanup; df -BM --output=size /sysroot | tail -1 | tr -dc 0-9 > $PWD/size"; }
run; sudo sfdisk -l "$d"; echo "ProtOS has $(cat size) MB"
ok "ProtOS has grown into the room of the installer" test "$(cat size)" -gt 3400
ok "the installer is gone, the others are not" test "$(sudo sfdisk --json "$d" | jq '.partitiontable.partitions | length')" = 4
ok "nothing else has changed" test "$(same)" = "$before"
run; ok "a second time it does nothing" test "$(same)" = "$before" -a "$(cat size)" -gt 3400
exit $bad
