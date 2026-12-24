mkdir -p out; exec 2>&1; V=$1; S=$SECONDS; t() { echo "@@ $((SECONDS-S)) s: $*"; }
dnf5 install -y --setopt=install_weak_deps=False wine-core.x86_64 wine-mono wine-pulseaudio.x86_64 mingw32-wine-gecko mingw64-wine-gecko bubblewrap xorg-x11-server-Xvfb ImageMagick curl file procps-ng psmisc binutils llvm 2>&1 | grep -aE "^Total|No match|rror"
D=/usr/lib64/wine-wow64/wine; pe() { find "$@" -type f ! -name '*.a' -print0; }
file $D/i386-windows/kernel32.dll $D/i386-windows/ntdll.dll
case $V in strip-*) pe $D/*-windows | xargs -0 -P4 -n40 strip --strip-debug ;; strip64-*) pe $D/x86_64-windows | xargs -0 -P4 -n40 strip --strip-debug ;; llvm-*) pe $D/*-windows | xargs -0 -P4 -n40 llvm-strip --strip-debug ;; esac 2>&1 | sort | uniq -c | sort -rn | head -5
du -sm $D; file $D/i386-windows/kernel32.dll; ls -l $D/i386-windows/kernel32.dll $D/i386-windows/ntdll.dll
useradd -m u; H=/home/u; A=$H/.local/share/ultima/winapps/t; mkdir -p $A/prefix/drive_c $A/prefix/dosdevices /inst; ln -s ../drive_c $A/prefix/dosdevices/c:; ln -s /mnt/ultima-installer $A/prefix/dosdevices/r:
curl -sSfL -o /inst/npp.exe https://github.com/notepad-plus-plus/notepad-plus-plus/releases/download/v8.7.5/npp.8.7.5.Installer.x64.exe
cp /w/ultima-windows-run /usr/libexec/; chmod 755 /usr/libexec/ultima-windows-run; chown -R u:u $H /inst
Xvfb :9 -screen 0 1100x700x24 >/dev/null 2>&1 & sleep 2
E="DISPLAY=:9 HOME=$H PATH=/usr/bin WINEDEBUG=err+all,fixme-all"
box() { local sec=$1; shift; timeout $sec runuser -u u -- env $E bwrap --unshare-pid --unshare-ipc --unshare-uts --new-session --die-with-parent --unshare-net --ro-bind /usr /usr --ro-bind /etc /etc --symlink usr/lib /lib --symlink usr/lib64 /lib64 --symlink usr/bin /bin --symlink usr/sbin /sbin --proc /proc --dev /dev --tmpfs /tmp --tmpfs /run --tmpfs $H --bind $A $A --setenv XDG_DATA_HOME $A --setenv WINEPREFIX $A/prefix --ro-bind /inst /mnt/ultima-installer --ro-bind /tmp/.X11-unix /tmp/.X11-unix -- /usr/libexec/ultima-windows-run "$@"; }
open() { local sec=$1; shift; ln -sfn /inst /mnt/ultima-installer; timeout $sec runuser -u u -- env $E XDG_DATA_HOME=$A WINEPREFIX=$A/prefix /usr/libexec/ultima-windows-run "$@"; }
way=${V#*-}
($way 170 install npp.exe; t "ended $?") &
for n in 1 2 3 4 5 6 7; do sleep 22; t "look $n"; ps -eo pid,ppid,etimes,stat,wchan:20,args --forest | grep -iE "wine|\.exe|bwrap" | grep -v grep | cut -c1-170; ls $A/prefix/drive_c/windows/syswow64 2>/dev/null | wc -l; DISPLAY=:9 magick import -display :9 -window root /w/out/$V-$n.png; done
