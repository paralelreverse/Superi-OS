#!/usr/bin/bash
# Says on the serial line whether the disk of ProtOS opens. If not: why, and whether the fix helps
open() { [[ $(</proc/mounts) == *" /sysroot "* ]]; }
say() { while IFS= read -r l; do echo "@@ $l"; done > /dev/ttyS0; }
done_() { if open; then echo "opens after $SECONDS s"; else echo "THE START GIVES UP"; fi | say; exit; }
trap done_ TERM
for n in {1..150}; do open && done_; sleep .1; done
trap - TERM
{ echo "DOES NOT OPEN"; echo "options: $(</proc/cmdline)"; while read -r l; do echo "part: $l"; done < /proc/partitions
  systemctl list-jobs --no-pager 2>&1
  for d in /sys/class/block/*; do d=${d##*/}; echo "--- $d"; udevadm info --query=property --name="/dev/$d" 2>&1; done
  for l in /dev/disk/by-uuid/*; do echo "link: $l $(readlink "$l" 2>&1)"; done; for l in /run/udev/links/*uuid*/*; do echo "claims: $l $(readlink "$l" 2>&1)"; done
  journalctl -b --no-pager -o short-monotonic 2>&1 | tail -150; } 2>&1 | say
echo "now the fix" | say
udevadm trigger --subsystem-match=block --property-match=ID_BTRFS_READY=0
for n in {1..20}; do open && { echo "THE FIX OPENS IT"; exit; } | say; open && exit; sleep .5; done
echo "the fix did not help; now everything again" | say; udevadm trigger --subsystem-match=block; sleep 10
open && echo "TRIGGER OF ALL OPENS IT" | say; { btrfs device scan; btrfs filesystem show; systemctl list-jobs --no-pager; journalctl -b --no-pager -o short-monotonic | tail -40; } 2>&1 | say
echo "END" | say
