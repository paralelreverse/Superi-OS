set -ex; mkdir -p o/usr/bin o/etc/systemd/system/initrd.target.wants www
cp look.sh o/usr/bin/; cp look.service o/etc/systemd/system/; ln -s ../look.service o/etc/systemd/system/initrd.target.wants/look.service
(cd o; find usr/bin/look.sh etc/systemd/system/look.service etc/systemd/system/initrd.target.wants/look.service | cpio -o -H newc -R 0:0) > www/look.cpio
