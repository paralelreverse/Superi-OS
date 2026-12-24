# Starts the disk that the deletion of Windows leaves, again and again, without and with the fix
set -x
chmod +x programs/*; cp delete.sh d.sh
sed -i 's/^dd if=.dev.urandom.*/sudo umount \/mnt\/protos; sudo losetup -d "$pc"; exit 0/' d.sh
bash d.sh windows-disk/windows.vhdx programs 2>&1 | tail -4
pc=$(sudo losetup -fP --show pc.img); u=$(sudo blkid -s UUID -o value ${pc}p6); sudo losetup -d $pc; sudo chmod a+rw pc.img
bash mkcpio.sh
for d in 0 .001 .005 .01 .02 .04 .08 .15 .3; do rm -rf r; mkdir -p r/etc/udev/rules.d
  echo 'ACTION!="remove", SUBSYSTEM=="block", ENV{ID_BTRFS_READY}=="0", ENV{SLOW}!="1", ENV{SLOW}="1", PROGRAM="/usr/bin/sleep '$d'"' > r/etc/udev/rules.d/65-slow.rules
  (cd r; echo etc/udev/rules.d/65-slow.rules | cpio -o -H newc -R 0:0) > slow$d.cpio; done
mkdir -p f/usr/lib/udev/rules.d; cp two/rule f/usr/lib/udev/rules.d/65-ultima-two-parts.rules
(cd f; echo usr/lib/udev/rules.d/65-ultima-two-parts.rules | cpio -o -H newc -R 0:0) > fix.cpio
cp boot/i2.img base.img; truncate -s %4 base.img; cat www/look.cpio >> base.img
for d in none 0 .001 .005 .01 .02 .04 .08 .15 .3; do for k in without with; do
  { cat base.img; [ $d = none ] || cat slow$d.cpio; [ $k = without ] || cat fix.cpio; } > $k-$d.img; done; done; ls -l *.img | head -30
set +x; mkdir -p logs
one() { local k=$1 d=$2 n=$3 l=logs/$1-$2-$3.log p
  timeout 60 qemu-system-x86_64 -enable-kvm -machine q35 -cpu host -smp 4 -m 1800 -display none -serial file:$l -no-reboot -kernel boot/vmlinuz -initrd $k-$d.img \
    -drive file=pc.img,format=raw,if=none,id=a,snapshot=on -device ide-hd,drive=a,bus=ide.0 -append "root=UUID=$u rw console=tty0 panic=10 rd.shell=0 rd.emergency=reboot rhgb quiet" & p=$!
  while kill -0 $p 2>/dev/null; do sleep .5; grep -aqE "@@ (opens after|END|THE )" $l 2>/dev/null && break; done; sleep .3
  echo "## $k $d $(grep -aoE "@@ (opens|THE START.*|DOES NOT OPEN|THE FIX.*|TRIGGER.*)" $l | tr -d '\r' | sort -u | tr '\n' ' ')"
  kill $p 2>/dev/null; wait $p 2>/dev/null; }
export -f one; export u
for n in $(seq 12); do for d in none 0 .001 .005 .01 .02 .04 .08 .15 .3; do for k in without with; do echo $k $d $n; done; done; done | xargs -P 4 -L 1 bash -c 'one "$@"' _ | tee result.txt
