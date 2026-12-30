#!/usr/bin/env bash
# Runs inside the finished image (scripts/build-iso.sh). Names every problem before it says no.
problems=0
ok() { # ok "what is wrong otherwise" command ...
  local what=$1; shift
  "$@" > /tmp/said 2>&1 && return
  echo "PROBLEM: ${what}"; tail -5 /tmp/said; problems=$((problems + 1))
}
none() { local what=$1; shift; ! "$@" > /tmp/said 2>&1 && return; echo "PROBLEM: ${what}"; head -20 /tmp/said; problems=$((problems + 1)); }
theme=/usr/share/cosmic/com.system76.CosmicTheme

for bin in ultima-applet-{start,control-dashboard,downloads,hub,taskview,trash,clock} ultima-hubd ultima-secpakd \
  ultima-perm-guard ultima-freezer ultima-searchd ultima-enrichd ultima-ai-dispatch ultima-ai-rankerd ultima-assistant \
  ultima-alarmd ultima-settings-app ultima-hid-helper ultima-ext-tier-a ultima-welcome cosmic-settings cosmic-monitor \
  cosmic-files cosmic-player ultima-store ultima-music ultima-photos llama-server whisper-cli \
  ultima-ai-allowed ultima-transcribe ultima-speak ultima-vision-worker; do
  ok "program ${bin} is missing" test -x "/usr/bin/${bin}"
done
ok "llama-server does not start" llama-server --version
ok "whisper-cli does not start" whisper-cli --help
ok "the Python parts of the AI are missing" python3 -c "import numpy, PIL, onnxruntime"
ok "Settings is not our Settings" test "$(readlink /usr/bin/ultima-settings-app)" = cosmic-settings
for f in model/model.gguf model/pictures.gguf model/LICENSE search/model.gguf voice/whisper.bin voice/speech-finder.bin \
  speech/onnx/{vocoder,text_encoder,vector_estimator,duration_predictor}.onnx speech/voice_styles/F1.json speech/LICENSE \
  faces/find.onnx faces/compare.onnx; do
  ok "AI model ${f} is missing" test -s "/usr/share/ultima/ai/${f}"
done

ok "start icon" test -f /usr/share/icons/hicolor/scalable/apps/ultima-start-symbolic.svg
ok "device pictures" test -f /usr/share/icons/hicolor/scalable/devices/protos-device-headphones.svg
ok "wallpaper picture" test -s /usr/share/backgrounds/ultima/ultima-amber-canopy.png
for mode in Dark Light; do
  ok "wallpaper setting ${mode}" grep -q ultima-amber-canopy.png "/usr/share/cosmic/com.system76.CosmicBackground.${mode}/v1/all"
done
ok "panel layout" test -f /usr/share/cosmic/com.system76.CosmicPanel.Panel/v1/plugins_wings
ok "outline of the active window" grep -qx false /usr/share/cosmic/com.system76.CosmicComp/v1/active_hint
ok "outline of the active window (theme)" grep -qx 0 "${theme}.Dark/v2/active_hint"
ok "the panel is not frosted" grep -qx true "${theme}.Dark/v2/frosted_panel"
ok "the dark theme is not gold" grep -qi 'base: "#D4A853' "${theme}.Dark/v2/accent"
echo "light theme: $(tr -d "\n" < "${theme}.Light/v2/accent" | cut -c1-60)"
for name in start greeter login; do ok "sound ${name}" test -s "/usr/share/sounds/protos/${name}.wav"; done

none "old names in the app menu" grep -E '^(Generic)?Name(\[|=).*(COSMIC|Ultima|SuperiOS)' -r /usr/share/applications
# LOGO is the file name of a picture, nobody reads it.
none "old system name" grep -iE '^[^L].*(ultima|superios)' /etc/os-release /etc/system-release
ok "the system is not called ProtOS 0.1" grep -q '^PRETTY_NAME="ProtOS 0.1' /etc/os-release
for old in kde-connect scrcpy gnome-system-monitor rocm-llvm-static; do none "${old} is in the image" rpm -q "${old}"; done
ok "Proto-link is missing" test -s /usr/share/applications/io.github.homebound.Homebound.desktop
ok "flatpak does not find Proto-link" bash -c "flatpak list --app --columns=application | grep -qx io.github.homebound.Homebound"
none "something is only under /var, where the installer loses it" bash -c "find /var/lib/flatpak -name '*.desktop' 2>/dev/null | grep ."
ok "the AI may not open its door (SELinux)" bash -c "semanage boolean -l -C | grep -c 'systemd_socket_proxyd.*on' | grep -qx 2"
ok "blocking an app's internet would ask for a password" test -x /usr/libexec/ultima/ultima-netguard-helper
ok "the AI's door stays in the wrong SELinux role" bash -c "semodule -l | grep -qw door"
ok "Windows programs may not load their parts (SELinux)" bash -c "semodule -l | grep -qw protoswine"

ok "nobody opens PDFs" test -s /usr/share/applications/org.gnome.Evince.desktop
ok "nobody shows fonts" test -s /usr/share/applications/org.gnome.font-viewer.desktop
ok "the text editor calls itself COSMIC" bash -c "! grep -aq 'cosmic-text-editor = COSMIC Text Editor' /usr/bin/cosmic-edit"
ok "nobody keeps passwords: Backup and others cannot save theirs" test -L /etc/systemd/user/default.target.wants/oo7-daemon.service -a -e /usr/lib64/security/pam_oo7.so
ok "the login screen does not unlock the passwords" grep -rq pam_oo7 /etc/pam.d/cosmic-greeter /usr/lib/pam.d/cosmic-greeter
ok "Windows programs cannot start: Wine is missing" test -x /usr/bin/wineserver -a -x /usr/libexec/ultima/ultima-windows-run -a -d /usr/lib64/wine-wow64/wine/i386-windows
ok "Wine still carries its debug data (900 MB)" bash -c "[ $(du -sm /usr/lib64/wine-wow64 | cut -f1) -lt 800 ]"
ok "Android apps cannot start" bash -c "test -x /usr/bin/ultima-androidbox -a -x /usr/bin/ultima-androidhandler-gui && ldd /usr/lib/ultima-android/ultima-android | grep -c 'not found' | grep -qx 0"
ok "Android's own files are missing" bash -c "test -s /usr/lib/ultima-android/image/system/framework/framework-res.apk -a -s /usr/lib/ultima-android/NOTICE && ls /usr/lib/ultima-android/image/system/framework/classes-*.idx"
ok "web pages in Android apps have no engine" test -x /usr/lib64/chromium-browser/headless_shell
ok "the list of Android apps cannot be checked" bash -c "test -x /usr/bin/openssl -a -x /usr/bin/unzip -a -x /usr/bin/curl && python3 -m json.tool /usr/share/ultima/android/tested.json > /dev/null"
ok "an .apk does not open" bash -c "grep -q '^application/vnd.android.package-archive=org.ultima.AndroidHandler' /etc/xdg/mimeapps.list && grep -q '\*.xapk' /usr/share/mime/globs2"
ok "the calculator is missing" test -x /usr/bin/gnome-calculator
ok "on a processor without F16C the desktop's programs crash as they start" bash -c 'test -x /usr/libexec/ultima/ultima-graphics-drivers && systemctl is-enabled -q ultima-graphics-drivers.service && ls /usr/share/vulkan/icd.d/lvp_icd.*'
ok "NVIDIA's driver cannot be taken off the list of graphics drivers" bash -c 'ls /usr/share/vulkan/icd.d/*nvidia* /usr/share/glvnd/egl_vendor.d/*nvidia*'
ok "login services do not know the desktop, so no screenshots" grep -qx XDG_CURRENT_DESKTOP=COSMIC /usr/lib/environment.d/50-protos.conf
ok "Fedora adds its own app shop next to Flathub" test "$(readlink /etc/systemd/system/flatpak-add-fedora-repos.service)" = /dev/null
ok "Windows+E does not open Files" grep -q '\[Super\], key: "e"): System(HomeFolder)' /usr/share/cosmic/com.system76.CosmicSettings.Shortcuts/v1/defaults
ok "the Windows key does not open the Start menu" grep -q 'Launcher: "busctl.*StartMenu' /usr/share/cosmic/com.system76.CosmicSettings.Shortcuts/v1/system_actions
ok "the PC falls asleep in the middle of an update" bash -c "grep -q 'Suspend: \"/usr/libexec/ultima/ultima-idle-sleep\"' /usr/share/cosmic/com.system76.CosmicSettings.Shortcuts/v1/system_actions && test -x /usr/libexec/ultima/ultima-idle-sleep"
ok "the assistant cannot start apps that wait on D-Bus" test -x /usr/bin/gapplication
for kind in image/jpeg image/png text/calendar video/mp4 audio/mpeg application/pdf image/svg.xml \
  application/vnd.openxmlformats-officedocument.wordprocessingml.document application/vnd.ms-excel; do
  ok "no standard app for ${kind}" grep -q "^${kind}=" /etc/xdg/mimeapps.list
done
ok "cosmic-store is not our Store" test "$(readlink /usr/bin/cosmic-store)" = ultima-store
ok "the panel does not start" bash -c "ldd /usr/bin/cosmic-panel | grep -c 'not found' | grep -qx 0"

ok "the window manager does not start" bash -c "ldd /usr/bin/cosmic-comp | grep -c 'not found' | grep -qx 0"
ok "H.264 videos have no picture" bash -c "gst-inspect-1.0 avdec_h264 && gst-inspect-1.0 avdec_h265"
ok "old Intel graphics cannot help with videos" test -e /usr/lib64/dri/i965_drv_video.so
ok "photos of iPhones cannot be read" bash -c "command -v heif-dec && command -v heif-thumbnailer"
ok "start menu" test -x /usr/libexec/ultima/ultima-start-menu
ok "restart after a crash while starting" grep -q panic=10 /usr/lib/bootc/kargs.d/10-protos-restart.toml
ok "hibernation" test -x /usr/libexec/ultima/ultima-hibernate-setup
ok "check after updates" test -x /etc/greenboot/check/required.d/50-ultima-core.sh
none "greenboot restarts PCs without internet" test -e /usr/lib/greenboot/check/required.d/01_repository_dns_check.sh
ok "first-start wizard" test -f /etc/xdg/autostart/org.ultima.Welcome.desktop
none "two first-start wizards" grep -l cosmic-initial-setup -r /etc/xdg/autostart
ok "clipboard" grep -q "^COSMIC_DATA_CONTROL_ENABLED=1" /etc/environment
for unit in pcscd.socket ultima-hibernate-setup.timer nvidia-fallback.service ultima-ai.socket ultima-sound-start.service \
  ultima-sound-greeter.service ultima-store-list.timer firewalld.service ultima-start-menu.service ultima-emergency-restart.service; do
  ok "${unit} is not switched on" systemctl is-enabled "${unit}"
done
kernel=$(rpm -q kernel-core --qf '%{version}-%{release}.%{arch}')
ok "no NVIDIA driver for kernel ${kernel}" modinfo -k "${kernel}" nvidia-drm

ok "no Broadcom driver for kernel ${kernel}" modinfo -k "${kernel}" wl
none "other Broadcom chips lose their driver" grep -rlE "^blacklist (bcma|ssb|brcm)" /usr/lib/modprobe.d /etc/modprobe.d

[ "${problems}" = 0 ] || { echo "=== ${problems} problems in ${IMAGE_TAG:-the image}, no ISO is made ==="; exit 1; }
echo "=== Everything is in ${IMAGE_TAG:-the image} ==="
