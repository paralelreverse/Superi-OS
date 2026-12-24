mkdir -p out; exec 2>&1; S=$SECONDS; t() { echo "@@ $((SECONDS-S)) s: $*"; }
dnf5 -q repoquery --latest-limit=1 'wine-mono' 'mingw*-wine-gecko' 'wine-pulseaudio.x86_64' 'wine-dxvk*' --qf '%{name}.%{arch} %{evr} %{downloadsize} %{installsize}\n'
G=$(dnf5 -q repoquery --latest-limit=1 'mingw*-wine-gecko' --qf '%{name}\n' | sort -u | tr '\n' ' ')
dnf5 install -y --setopt=install_weak_deps=False wine-core.x86_64 wine-mono wine-pulseaudio.x86_64 $G $(dnf5 -q repoquery --latest-limit=1 'wine-*fonts*' --qf '%{name}\n' | sort -u | tr '\n' ' ') bubblewrap xorg-x11-server-Xvfb ImageMagick curl file procps-ng binutils cage 2>&1 | grep -aE "Total|After|No match|rror"
t installed; rpm -qa | grep -iE "wine|gecko" | sort; rpm -ql wine-core wine-filesystem wine-common | grep -E "bin/|menubuilder" ; du -sh /usr/lib64/wine-wow64 /usr/share/wine /usr/share/wine/* 2>/dev/null
for d in /usr/lib64/wine-wow64/wine/*; do du -sh $d; done
before=$(du -sm /usr/lib64/wine-wow64 | cut -f1)
find /usr/lib64/wine-wow64 -path '*-windows/*' -type f \( -name '*.dll' -o -name '*.exe' -o -name '*.drv' -o -name '*.sys' -o -name '*.ocx' -o -name '*.cpl' -o -name '*.acm' -o -name '*.ax' \) -print0 | xargs -0 -P4 -n40 strip --strip-debug --enable-deterministic-archives 2>&1 | sort | uniq -c | head -5
t "stripped: $before MB, now $(du -sm /usr/lib64/wine-wow64 | cut -f1) MB"
find /usr/lib64/wine-wow64 -name '*.a' -printf '%s\n' | awk '{s+=$1} END {print "import libraries", s/1e6, "MB"}'
useradd -m u; H=/home/u; A=$H/.local/share/ultima/winapps/t; mkdir -p "$H/Documents/Windows apps" $A/prefix/drive_c $A/prefix/dosdevices /inst; ln -s ../drive_c $A/prefix/dosdevices/c:; ln -s /mnt/ultima-installer $A/prefix/dosdevices/r:
cd /inst
curl -sSfL -o 7z.exe https://github.com/ip7z/7zip/releases/download/24.09/7z2409.exe
curl -sSfL -o npp.exe https://github.com/notepad-plus-plus/notepad-plus-plus/releases/download/v8.7.5/npp.8.7.5.Installer.x64.exe
curl -sSfL -o 7zx.msi https://github.com/ip7z/7zip/releases/download/24.09/7z2409-x64.msi
curl -sSfL -o putty.exe https://the.earth.li/~sgtatham/putty/0.83/w64/putty.exe
curl -sSfL -o np.zip https://github.com/dotnet/samples/archive/refs/heads/main.zip >/dev/null 2>&1; rm -f np.zip
cp /w/ultima-windows-run /usr/libexec/; chmod 755 /usr/libexec/ultima-windows-run; chown -R u:u $H /inst
Xvfb :9 -screen 0 1100x700x24 >/dev/null 2>&1 & sleep 2; export DISPLAY=:9
box() { local sec=$1; shift; timeout $sec runuser -u u -- env DISPLAY=:9 HOME=$H PATH=/usr/bin bwrap --unshare-pid --unshare-ipc --unshare-uts --new-session --die-with-parent --unshare-net --ro-bind /usr /usr --ro-bind /etc /etc --symlink usr/lib /lib --symlink usr/lib64 /lib64 --symlink usr/bin /bin --symlink usr/sbin /sbin --proc /proc --dev /dev --tmpfs /tmp --tmpfs /run --tmpfs $H --setenv HOME $H --bind $A $A --setenv XDG_DATA_HOME $A --setenv WINEPREFIX $A/prefix --bind "$H/Documents/Windows apps" $H/Documents --bind "$H/Documents/Windows apps" $H/Downloads --ro-bind /inst /mnt/ultima-installer --ro-bind /tmp/.X11-unix /tmp/.X11-unix -- /usr/libexec/ultima-windows-run "$@"; }
pic() { magick import -display :9 -window root /w/out/$1.png; }

cat > /usr/libexec/raw <<'X'
#!/usr/bin/bash
cd $WINEPREFIX/drive_c; "$@"
X
chmod 755 /usr/libexec/raw
sed 's/wine start \/wait "R:\\\\$2"/wine start \/wait "R:\\\\$2" \/S/' /usr/libexec/ultima-windows-run > /usr/libexec/silent; chmod 755 /usr/libexec/silent
eval "$(declare -f box | sed 's/^box/sbox/; s/ultima-windows-run/silent/')"; eval "$(declare -f box | sed 's/^box/rbox/; s/ultima-windows-run/raw/')"
sbox 100 install npp.exe; t "npp silent exit $?"
L="$A/prefix/drive_c/ProgramData/Microsoft/Windows/Start Menu/Programs/Notepad++.lnk"
find $A -maxdepth 5 -not -path '*/prefix/*'; grep -ai menubuilder $A/prefix/*.reg /usr/share/wine/wine.inf | head
rbox 40 env WINEDEBUG=+menubuilder wine winemenubuilder -w 'C:\ProgramData\Microsoft\Windows\Start Menu\Programs\Notepad++.lnk' 2>&1 | grep -v MESA | head -40; t "made entry"
rbox 40 env WINEDEBUG=+menubuilder wine winemenubuilder -t "$L" $A/npp.png 2>&1 | grep -v MESA | head -20; t "made picture"
find $A -maxdepth 7 -not -path '*/prefix/*' | xargs -d '\n' ls -ld; find $A -name '*.desktop' -not -path '*/prefix/*' -exec cat {} +
dnf5 -q repoquery --latest-limit=1 '*icoutils*' 'icotool*' '*wrestool*'; rpm -qa --qf '%{name} %{size}\n' | grep -iE 'wine.*font'
(box 25 install putty.exe) & sleep 14; pic putty; wait $!
cp $A/*.png $A/icons/*/*/*/*.png /w/out; ls -la /w/out
