#!/bin/bash
# The new drive, as the helper makes it, on a disk with partitions: the old way and the new way.
disk=/dev/vda; L=/dev/vda1; cp /etc/fstab /tmp/fstab; grep -v /var/mnt/storage /tmp/fstab > /tmp/f2; cp /tmp/f2 /tmp/fstab
way() { # old|new
  local good=0 n at=/var/mnt/storage u bad= failed=0 t
  for n in $(seq 25); do
    umount $at 2>/dev/null; cp /tmp/fstab /etc/fstab; systemctl daemon-reload; umount $at 2>/dev/null
    wipefs -qaf $L; mkfs.ntfs -Q -q -L Windows $L > /dev/null 2>&1; sfdisk -q --no-reread --force --part-type $disk 1 EBD0A0A2-B9E5-4433-87C0-68B6B72699C7; udevadm settle; sleep .3
    # as in delete.rs
    wipefs -qaf $L; sfdisk -q --no-reread --force --part-type $disk 1 0FC63DAF-8483-4772-8E79-3D69D8477DE4
    [ $1 = new ] && udevadm settle --timeout=10
    mkfs.btrfs --force --quiet --label Storage $L || { failed=$((failed+1)); continue; }
    mkdir -p /mnt/t $at; mount -t btrfs $L /mnt/t || { failed=$((failed+1)); continue; }; umount /mnt/t
    u=$(blkid -c /dev/null -o value -s UUID $L); echo "UUID=$u $at btrfs nofail,x-systemd.device-timeout=30 0 0" >> /etc/fstab
    if [ $1 = new ]; then udevadm trigger --action=change --name-match=$L; udevadm settle --timeout=10; fi
    systemctl daemon-reload; t=$(date +%T.%N)
    if [ $1 = new ]; then for i in 1 2 3 4 5 6 7 8 9 10; do mount -t btrfs $L $at 2>/dev/null; sleep .5; findmnt -nro TARGET --mountpoint $at > /dev/null && break; done; tries="$tries $i"
    else mount -t btrfs $L $at; fi
    sleep 2; if findmnt -nro TARGET --mountpoint $at > /dev/null; then good=$((good+1)); else bad="$bad $n"; [ "${#shown}" -lt 3 ] && shown=x$shown && { echo "-- mounted at $t"; journalctl -b --since "-6 s" --no-pager -o short-precise | tail -25; }; fi
  done
  echo "@@ $1: $good of 25, making it failed $failed times, missing:$bad tries:$tries"
}
way old; way new; umount /var/mnt/storage; cp /tmp/fstab /etc/fstab
