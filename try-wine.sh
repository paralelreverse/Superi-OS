mkdir -p out; exec 2>&1
dnf5 -q repoquery --whatprovides wine-core --qf '%{name} %{evr} %{arch} %{downloadsize} %{installsize}\n'
dnf5 -q repoquery 'wine*' --qf '%{name}.%{arch} %{evr} %{installsize}\n' | sort
for set in "wine-core.x86_64" "wine-core.x86_64 wine-mono wine-gecko" "wine-core.x86_64 wine-core.i686" "wine"; do echo "=== $set"; dnf5 install --assumeno --setopt=install_weak_deps=False $set | grep -aE "^ [a-z]|Total|need|After" | tail -60; done
dnf5 install -y -q --setopt=install_weak_deps=False wine-core.x86_64 bubblewrap xorg-x11-server-Xvfb ImageMagick curl file procps-ng iproute xwd >/dev/null 2>&1 || dnf5 install -y --setopt=install_weak_deps=False wine-core.x86_64 bubblewrap xorg-x11-server-Xvfb ImageMagick curl file procps-ng iproute | tail -20
rpm -qa | grep -i wine; rpm -ql wine-core | grep -E "bin/|menubuilder|winewayland|syswow64|i386-windows" | head -40; ls /usr/lib*/wine; du -sh /usr/lib*/wine
cd /tmp
curl -sSfL -o 7z.exe https://github.com/ip7z/7zip/releases/download/24.09/7z2409.exe
curl -sSfL -o npp.exe https://github.com/notepad-plus-plus/notepad-plus-plus/releases/download/v8.7.5/npp.8.7.5.Installer.x64.exe
curl -sSfL -o 7z.msi https://github.com/ip7z/7zip/releases/download/24.09/7z2409-x64.msi
file *.exe *.msi
Xvfb :9 -screen 0 1280x800x24 & sleep 2
export DISPLAY=:9 HOME=/tmp/home XDG_DATA_HOME=/tmp/home/data WINEPREFIX=/tmp/home/pfx WINEDEBUG=-all; mkdir -p $XDG_DATA_HOME
box() { unshare -n "$@"; }
time box timeout 120 wineboot -i; echo "boot $?"; du -sh $WINEPREFIX; ls $WINEPREFIX/drive_c $WINEPREFIX/drive_c/windows | head -40
for i in "7z.exe /S" "npp.exe /S" "msiexec /i 7z.msi /qn"; do echo "--- $i"; time box timeout 150 wine $i; echo "exit $?"; done
sleep 5; find $XDG_DATA_HOME /tmp/home -name "*.desktop" -not -path "*/pfx/*" | while read f; do echo "== $f"; cat "$f"; done; find $XDG_DATA_HOME -name "*.png" | head
find $WINEPREFIX -name "*.lnk"; ls "$WINEPREFIX/drive_c/Program Files" "$WINEPREFIX/drive_c/Program Files (x86)"
import() { magick import -window root "$1" 2>/dev/null || magick "x:root" "$1"; }
box timeout 40 wine "C:\\Program Files\\Notepad++\\notepad++.exe" & sleep 25; import /w/out/npp.png; 
box timeout 40 wine /tmp/7z.exe & sleep 12; import /w/out/setup.png
ls -la /w/out; timeout 20 wineserver -k; du -sh $WINEPREFIX
