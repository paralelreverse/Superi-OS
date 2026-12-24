mkdir -p out; exec 2>&1; V=$1; S=$SECONDS; t() { echo "@@ $((SECONDS-S)) s: $*"; }
dnf5 install -y --setopt=install_weak_deps=False wine-core.x86_64 wine-mono wine-pulseaudio.x86_64 mingw32-wine-gecko mingw64-wine-gecko bubblewrap xorg-x11-server-Xvfb ImageMagick curl file procps-ng psmisc binutils xz tar 2>&1 | grep -aE "^Total|No match|rror"
D=/usr/lib64/wine-wow64/wine; pe() { find "$@" -type f ! -name '*.a' -print0; }
file $D/i386-windows/kernel32.dll $D/i386-windows/ntdll.dll
want=$(cat $D/x86_64-windows/{mscoree.dll,appwiz.cpl} | tr -d '\0' | grep -aoE 'wine-mono-[0-9]+\.[0-9]+\.[0-9]+' | sort | uniq -c); echo "@@ wants: $want"
strings -el $D/x86_64-windows/mscoree.dll | grep -iE 'mono|^[0-9]+\.[0-9]+\.[0-9]+$' | head -20
strings -el $D/x86_64-windows/appwiz.cpl | grep -iE 'mono|gecko|^[0-9]+\.[0-9.]+$' | head; strings $D/x86_64-windows/appwiz.cpl | grep -iE 'wine-(mono|gecko)|^[0-9]+\.[0-9]+(\.[0-9]+)?$' | head
ls -la /usr/share/wine /usr/share/wine/mono /usr/share/wine/gecko; du -sm /usr/share/wine/*
v=$(cat $D/x86_64-windows/{mscoree.dll,appwiz.cpl} | tr -d '\0' | grep -aoE 'wine-mono-[0-9]+\.[0-9]+\.[0-9]+' | sort -V | tail -1); v=${v#wine-mono-}; echo "@@ version wanted: $v"
if [ -n "$v" ]; then case $V in
 link-*) [ -e /usr/share/wine/mono/wine-mono-$v ] || ln -s "$(basename $(ls -d /usr/share/wine/mono/wine-mono-* | head -1))" /usr/share/wine/mono/wine-mono-$v ;;
 tar-*) [ -e /usr/share/wine/mono/wine-mono-$v ] || { curl -sSfL https://dl.winehq.org/wine/wine-mono/$v/wine-mono-$v-x86.tar.xz | tar xJ -C /usr/share/wine/mono; } ;;
esac; fi; ls -l /usr/share/wine/mono; du -sm /usr/share/wine/mono/*
case $V in *-strip) pe $D/*-windows | xargs -0 -P4 -n40 strip --strip-debug ;; esac 2>&1 | tail -2; du -sm $D
useradd -m u; H=/home/u; A=$H/.local/share/ultima/winapps/t; mkdir -p $A/prefix/drive_c $A/prefix/dosdevices /inst; ln -s ../drive_c $A/prefix/dosdevices/c:; ln -s /mnt/ultima-installer $A/prefix/dosdevices/r:
curl -sSfL -o /inst/npp.exe https://github.com/notepad-plus-plus/notepad-plus-plus/releases/download/v8.7.5/npp.8.7.5.Installer.x64.exe
cp /w/ultima-windows-run /usr/libexec/; chmod 755 /usr/libexec/ultima-windows-run; find /usr/share/wine/mono -maxdepth 2 | xargs ls -ld; ls -la /usr/share/wine/mono/*/support; rpm -V wine-mono
case $V in
 z-*) ln -s / $A/prefix/dosdevices/z: ;;
 fresh-*) rm -rf $A/prefix/dosdevices $A/prefix/drive_c ;;
 m-*) ln -s /usr/share/wine $A/prefix/dosdevices/m: ;;
esac
chown -R u:u $H /inst
Xvfb :9 -screen 0 1100x700x24 >/dev/null 2>&1 & sleep 2
T=; case $V in trace-*) T=",+mscoree,+msi,+appwizcpl";; esac; O=; case $V in off-*) O=WINEDLLOVERRIDES=mscoree,mshtml=;; esac
E="$O DISPLAY=:9 HOME=$H PATH=/usr/bin WINEDEBUG=err+all,fixme-all$T"
box() { local sec=$1; shift; timeout $sec runuser -u u -- env $E bwrap --unshare-pid --unshare-ipc --unshare-uts --new-session --die-with-parent --unshare-net --ro-bind /usr /usr --ro-bind /etc /etc --symlink usr/lib /lib --symlink usr/lib64 /lib64 --symlink usr/bin /bin --symlink usr/sbin /sbin --proc /proc --dev /dev --tmpfs /tmp --tmpfs /run --tmpfs $H --bind $A $A --setenv XDG_DATA_HOME $A --setenv WINEPREFIX $A/prefix --ro-bind /inst /mnt/ultima-installer --ro-bind /tmp/.X11-unix /tmp/.X11-unix -- /usr/libexec/ultima-windows-run "$@"; }
open() { local sec=$1; shift; ln -sfn /inst /mnt/ultima-installer; timeout $sec runuser -u u -- env $E XDG_DATA_HOME=$A WINEPREFIX=$A/prefix /usr/libexec/ultima-windows-run "$@"; }
way=box; case $V in *-open) way=open;; esac
($way 170 install npp.exe; t "ended $?") &
for n in 1 2 3 4 5 6 7; do sleep 22; t "look $n"; ps -eo pid,ppid,etimes,stat,wchan:20,args --forest | grep -iE "wine|\.exe|bwrap" | grep -v grep | cut -c1-170; ls $A/prefix/drive_c/windows/syswow64 2>/dev/null | wc -l; DISPLAY=:9 magick import -display :9 -window root /w/out/$V-$n.png; done
echo '@@ TRACE'; ls -la $A/prefix/dosdevices; ls $A/prefix/drive_c 'Program Files' 2>/dev/null; du -sm $A/prefix
