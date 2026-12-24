p="scripts/test-live-iso.py"; s=open(p).read()
def one(a,b):
    global s
    assert s.count(a)==1,(s.count(a),a); s=s.replace(a,b)
# Straight to the deletion
one("        pc = into_windows(pc)\n",'''        pc.type("sudo systemctl reboot\\n"); time.sleep(5); pc.type(PASSWORD + "\\n")
        try: pc.vm.wait(180)
        except subprocess.TimeoutExpired: pass
        pc.off(); pc = PC("protos", False)
''')
# The listener goes into the start stage of the disk
one('''echo "@@ GONE-DONE"''','''mount -o remount,rw /boot; curl -s 10.0.2.2:8000/look.cpio > /tmp/look.cpio
for i in /boot/ostree/*/initramfs*; do truncate -s %4 $i; cat /tmp/look.cpio >> $i; ls -l $i; done; sync; mount -o remount,ro /boot
sfdisk -d /dev/sda; for p in /dev/sda[1-9]; do blkid -p $p; done; btrfs inspect-internal dump-super /dev/sda3 /dev/sda7 | grep -E "devid|generation|total_bytes|num_dev|fsid|csum "
echo "@@ GONE-DONE"''')
one("            pc = without_windows(pc)\n",'''            pc = without_windows(pc)
            pc.type("sudo poweroff\\n"); time.sleep(5); pc.type(PASSWORD + "\\n")
            try: pc.vm.wait(120)
            except subprocess.TimeoutExpired: pass
            pc.off(); os.environ["DISK_OPTS"] = ",snapshot=on"
            for n in range(40):
                pc = PC(f"again{n}", False); end = time.time() + 75
                while time.time() < end and not re.search("@@ (opens after|END|THE FIX)", read(pc)): time.sleep(.5)
                time.sleep(1); print("##", n, re.findall("@@ (opens after.*|DOES NOT OPEN|THE FIX.*|TRIGGER.*)", read(pc)), flush=True); pc.off()
''')
open(p,"w").write(s)
