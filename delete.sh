#!/usr/bin/bash
# test-port-delete.sh <windows.vhdx> <folder with ultima-port and ultima-port-helper> [encrypted]: deletes Windows from a
# disk made of a file, laid out like a PC with both systems. Nothing but that file is touched.
set -uo pipefail
disk=$1 bin=$(realpath "$2") encrypted=${3:-}; chmod +x "$bin"/ultima-port*
sudo apt-get update -qq; sudo apt-get install -y -qq qemu-utils ntfs-3g btrfs-progs efibootmgr dosfstools > /dev/null
qemu-img convert -O raw "$disk" windows.img
from=$(sudo losetup -fP --show windows.img); part=$(ls "$from"p* | tail -1)
size=$(( $(sudo blockdev --getsize64 "$part") / 1048576 + 1 ))
truncate -s $((size + 6000))M pc.img
printf 'label: gpt\nsize=100M,type=U\nsize=16M,type=E3C9E316-0B5C-4DB8-817D-F92DF00215AE\nsize=%sM,type=EBD0A0A2-B9E5-4433-87C0-68B6B72699C7\nsize=600M,type=DE94BBA4-06D1-4D40-A16A-BFD50179D6AC\nsize=500M,type=EBD0A0A2-B9E5-4433-87C0-68B6B72699C7\nsize=4500M,type=L\n' "$size" | sfdisk -q pc.img
pc=$(sudo losetup -fP --show pc.img); echo "$pc"
sudo mkfs.vfat -n SYSTEM "${pc}p1" > /dev/null; sudo dd if="$part" of="${pc}p3" bs=4M status=none
sudo mkfs.ntfs -Q -q -L Recovery "${pc}p4"; sudo mkfs.ntfs -Q -q -L Photos "${pc}p5"; root=${pc}p6
if [ "$encrypted" ]; then
  echo -n secret | sudo cryptsetup luksFormat -q --pbkdf pbkdf2 "${pc}p6" -; echo -n secret | sudo cryptsetup open "${pc}p6" protos-root --key-file -; root=/dev/mapper/protos-root
fi
sudo mkfs.btrfs -q "$root"
sudo mkdir -p /mnt/{esp,photos,protos,windows}
sudo mount "${pc}p1" /mnt/esp; sudo mkdir -p /mnt/esp/EFI/{Microsoft/Boot,fedora}; echo w | sudo tee /mnt/esp/EFI/Microsoft/Boot/bootmgfw.efi /mnt/esp/EFI/fedora/shimx64.efi > /dev/null; sudo umount /mnt/esp
sudo ntfs-3g "${pc}p5" /mnt/photos; echo "a picture" | sudo tee /mnt/photos/a.jpg > /dev/null; sudo umount /mnt/photos
sudo mount "$root" /mnt/protos; sudo mkdir /mnt/protos/home /mnt/protos/etc; echo "# mine" | sudo tee /mnt/protos/etc/fstab > /dev/null; sudo chown "$(id -u)" /mnt/protos/home
windows() { sudo mount -t ntfs3 -o "ro,uid=$(id -u),gid=$(id -g)" "${pc}p3" /mnt/windows; }
windows; export HOME=/mnt/protos/home; unset XDG_DATA_HOME; list=$HOME/.local/share/ultima/port/move.json
bad=0
ok() { local what=$1; shift; if "$@"; then echo "ok    $what"; else echo "FAIL  $what"; bad=1; fi; }
delete() { sudo env PKEXEC_UID="$(id -u)" "$bin/ultima-port-helper" delete "$@" --target /mnt/protos --etc /mnt/protos/etc --list "$list" 2>&1 | tee last.txt; return "${PIPESTATUS[0]}"; }
no() { local what=$1; shift; if delete "$@"; then echo "FAIL  $what"; bad=1; else echo "ok    $what"; fi; ok "  and nothing is gone" test -s /mnt/windows/Windows/System32/config/SOFTWARE; }
whole() { sudo sha256sum "${pc}p3" | cut -c1-20; }
before=$(whole)
sudo "$bin/ultima-port-helper" look "${pc}p3" --target /mnt/protos | jq .
no "before anything is moved" "${pc}p3" --lost 0
"$bin/ultima-port" move /mnt/windows || bad=1
cp "$list" good.json
jq '.[2].state="waiting"' good.json > "$list"; no "when one thing is still waiting" "${pc}p3" --lost 0
jq 'del(.[1])' good.json > "$list"; no "when a place is missing in the list" "${pc}p3" --lost 0
jq '.[1].seen.bytes=5' good.json > "$list"; no "when something changed in Windows since" "${pc}p3" --lost 0
cp good.json "$list"
no "when the person knows of another number of lost files" "${pc}p3" --lost 3
box=$HOME/.local/share/ultima/winapps/late; mkdir -p "$box"; echo '[{"from":"/mnt/windows/Program Files/PuTTY","to":"/x"}]' > "$box/from-windows.json"
no "when a program was taken along after the move" "${pc}p3" --lost 0; echo '[]' > "$box/from-windows.json"
no "the partition of ProtOS" "${pc}p6" --lost 0
no "the partition with photos" "${pc}p5" --lost 0
no "the start partition" "${pc}p1" --lost 0
exec 9< "/mnt/windows/Projects/Boat/plan.txt"; no "while a file from Windows is open" "${pc}p3" --lost 0; exec 9<&-
ok "Windows has not changed by a single byte until now" test "$(whole)" = "$before"
room=$(df --output=avail -B1M /mnt/protos | tail -1)
ok "now Windows is deleted" delete "${pc}p3" --lost 0
sudo sfdisk -l "$pc"; sudo btrfs filesystem show /mnt/protos; now=$(df --output=avail -B1M /mnt/protos | tail -1)
if [ "$encrypted" ]; then
  sudo cat /mnt/protos/etc/fstab /mnt/protos/etc/crypttab; sudo ls -l /mnt/protos/etc/cryptsetup-keys.d
  ok "my own line is still there" grep -q "# mine" /mnt/protos/etc/fstab
  ok "Storage is there and is mine" touch /var/mnt/storage/mine
  now=$(df --output=avail -B1M /var/mnt/storage | tail -1); ok "it has the room of Windows: $now MB" test "$now" -gt $((size * 9 / 10))
  ok "what is on it cannot be read without the key" test "$(sudo blkid -c /dev/null -s TYPE -o value "${pc}p3")" = crypto_LUKS
  ok "nobody else can read the key" test "$(sudo stat -c %a:%U /mnt/protos/etc/cryptsetup-keys.d/storage.key)" = 400:root
else
  ok "ProtOS has its room: $room MB before, $now MB now" test "$now" -gt $((room + size * 9 / 10))
fi
ok "the letter is still there" grep -q Anna "$HOME/Documents/From Windows/Letters/to Anna.txt"
sudo mount "${pc}p1" /mnt/esp; ok "the start files of ProtOS stay, those of Windows are gone" test -e /mnt/esp/EFI/fedora/shimx64.efi -a ! -e /mnt/esp/EFI/Microsoft; sudo umount /mnt/esp
sudo ntfs-3g "${pc}p5" /mnt/photos; ok "the other partition is untouched" grep -q picture /mnt/photos/a.jpg; sudo umount /mnt/photos
ok "the small partitions of Windows are gone" test "$(sudo sfdisk --json "$pc" | jq '.partitiontable.partitions | length')" = 4
if [ "$encrypted" ]; then
  # The next start: ProtOS asks for its password, and the drive opens with the key that is in it.
  sudo umount /var/mnt/storage /mnt/protos; sudo cryptsetup close storage; sudo cryptsetup close protos-root
  echo -n secret | sudo cryptsetup open "${pc}p6" protos-root --key-file -; sudo mount "$root" /mnt/protos
  read -r name from key how < <(sudo cat /mnt/protos/etc/crypttab); echo "$name $from $key $how"
  ok "the key opens the drive" sudo cryptsetup open "/dev/disk/by-uuid/${from#UUID=}" "$name" --key-file "/mnt/protos/etc/${key#/mnt/protos/etc/}"
  read -r from at kind how _ < <(sudo tail -1 /mnt/protos/etc/fstab)
  ok "it opens again after a restart" sudo mount -t "$kind" -o "${how%%,*}" "/dev/disk/by-uuid/${from#UUID=}" "$at"
  ok "and my file is on it" test -e /var/mnt/storage/mine
  exit $bad
fi
dd if=/dev/urandom of="$HOME/big" bs=1M count=4600 status=none; sum=$(sha256sum < "$HOME/big")
sudo umount /mnt/protos; sudo losetup -d "$pc"; pc=$(sudo losetup -fP --show pc.img); sudo btrfs device scan > /dev/null
ok "it opens again after a restart" sudo mount "${pc}p6" /mnt/protos
ok "a file larger than the old partition is whole" test "$(sha256sum < "$HOME/big")" = "$sum"
ok "the file system is healthy" sudo btrfs scrub start -B /mnt/protos
exit $bad
