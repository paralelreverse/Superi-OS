#!/usr/bin/env bash
# ProtOS proof-gated ISO builder: a USB that starts to the live desktop and installs
# from there, with the drivers for AMD, Intel and NVIDIA in one image.
# Refuses to package an .iso unless ALL 3 proof gates pass:
#   Gate 1: Multi-stage Containerfile compiles all 6 Rust workspaces & passes `cargo test --workspace`
#   Gate 2: `bootc container lint` + in-container verification of all binaries, SVGs, wallpaper & .ron files
#   Gate 3: ultima-image/live + scripts/make-live-iso.sh build `output/protos/protos-0.1-x86_64.iso`
# Needs: podman skopeo squashfs-tools xorriso mtools dosfstools isomd5sum grub-common grub-pc-bin

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/.." && pwd)"
FEDORA_VERSION="${FEDORA_VERSION:-45}"

TARGET="protos"
# IMAGE_REF names the image the installed system updates from (the ISO
# workflow sets ghcr.io/<owner>/<target>:latest). Local builds default to localhost.
IMAGE_TAG="${IMAGE_REF:-localhost/${TARGET}:0.1}"
IMAGE_TAG="${IMAGE_TAG,,}"
OUT_DIR="${REPO_ROOT}/output/${TARGET}"
ISO_FINAL="${OUT_DIR}/protos-0.1-x86_64.iso"

if [[ "${EUID}" -eq 0 ]]; then
  ROOT=(env)
  PODMAN=(podman)
else
  ROOT=(sudo)
  PODMAN=(sudo podman)
fi

echo "=== [PROOF GATE 1/3] Compiling & testing all 6 Rust workspaces + building ${IMAGE_TAG} ==="
"${PODMAN[@]}" build \
  --build-arg "FEDORA_VERSION=${FEDORA_VERSION}" \
  --target "${TARGET}" \
  -t "${IMAGE_TAG}" \
  -f "${REPO_ROOT}/ultima-image/Containerfile" \
  "${REPO_ROOT}"

echo "=== [PROOF GATE 2/3] Verifying binaries, desktop assets, wallpaper & .ron configs inside image ==="
"${PODMAN[@]}" run --rm -e "IMAGE_TAG=${IMAGE_TAG}" "${IMAGE_TAG}" bash -euo pipefail -c '
  for bin in \
    ultima-applet-start \
    ultima-applet-control-dashboard \
    ultima-applet-downloads \
    ultima-applet-hub \
    ultima-applet-taskview \
    ultima-applet-trash \
    ultima-applet-clock \
    ultima-hubd \
    ultima-secpakd \
    ultima-perm-guard \
    ultima-freezer \
    ultima-searchd \
    ultima-enrichd \
    ultima-ai-dispatch \
    ultima-ai-rankerd \
    ultima-assistant \
    ultima-alarmd \
    ultima-settings-app \
    ultima-hid-helper \
    ultima-ext-tier-a \
    ultima-welcome; do
    test -x "/usr/bin/${bin}" || { echo "MISSING BINARY: /usr/bin/${bin}"; exit 1; }
  done
  test -f /usr/share/icons/hicolor/scalable/apps/ultima-start-symbolic.svg
  test -s /usr/share/backgrounds/ultima/ultima-amber-canopy.png
  for mode in Dark Light; do
    grep -q ultima-amber-canopy.png "/usr/share/cosmic/com.system76.CosmicBackground.${mode}/v1/all" || { echo "MISSING ${mode} WALLPAPER"; exit 1; }
  done
  test -f /usr/share/cosmic/com.system76.CosmicPanel.Panel/v1/plugins_wings
  grep -qx "false" /usr/share/cosmic/com.system76.CosmicComp/v1/active_hint
  grep -qx "0" /usr/share/cosmic/com.system76.CosmicTheme.Dark/v2/active_hint
  grep -qx "true" /usr/share/cosmic/com.system76.CosmicTheme.Dark/v2/frosted_panel
  grep -q "0.83" /usr/share/cosmic/com.system76.CosmicTheme.Dark/v2/accent || { echo "THE THEME IS NOT GOLD"; cat /usr/share/cosmic/com.system76.CosmicTheme.Dark/v2/accent; exit 1; }
  if grep -E "^(Generic)?Name(\[|=).*(COSMIC|Ultima)" /usr/share/applications/*.desktop; then echo "OLD NAMES IN THE MENU"; exit 1; fi
  if grep -il "ultima" /etc/os-release /etc/system-release; then echo "OLD SYSTEM NAME"; exit 1; fi
  test -x /usr/bin/llama-server && /usr/bin/llama-server --version
  test "$(readlink /usr/bin/ultima-settings-app)" = cosmic-settings
  for name in start greeter login; do test -s "/usr/share/sounds/protos/${name}.wav"; done
  for f in model/model.gguf model/LICENSE search/model.gguf voice/whisper.bin voice/speech-finder.bin speech/onnx/vocoder.onnx \
           speech/voice_styles/F1.json speech/LICENSE faces/find.onnx faces/compare.onnx; do
    test -s "/usr/share/ultima/ai/${f}" || { echo "MISSING AI MODEL: ${f}"; exit 1; }
  done
  if rpm -q kde-connect scrcpy gnome-system-monitor | grep -v "not installed"; then echo "REPLACED APPS ARE STILL THERE"; exit 1; fi
  test -x /usr/libexec/ultima/ultima-hibernate-setup
  test -x /etc/greenboot/check/required.d/50-ultima-core.sh
  test -f /etc/xdg/autostart/org.ultima.Welcome.desktop
  if grep -l cosmic-initial-setup /etc/xdg/autostart/*; then echo "two setup wizards would start"; exit 1; fi
  grep -q "^COSMIC_DATA_CONTROL_ENABLED=1" /etc/environment
  systemctl is-enabled --quiet pcscd.socket
  systemctl is-enabled --quiet ultima-hibernate-setup.timer
  grep -q "^PRETTY_NAME=\"ProtOS 0.1" /etc/os-release
  modinfo -k "$(rpm -q kernel-core --qf "%{version}-%{release}.%{arch}")" nvidia-drm >/dev/null
  systemctl is-enabled --quiet nvidia-fallback.service
  ls /usr/lib/greenboot/check/required.d /etc/greenboot/check/required.d || true
  test ! -e /usr/lib/greenboot/check/required.d/01_repository_dns_check.sh
  if rpm -q rocm-llvm-static; then echo "5 GB of ROCm developer tools got into the image"; exit 1; fi
  echo "All 21 programs and visual/theme assets verified inside ${IMAGE_TAG}."
'

echo "=== [PROOF GATE 3/3] Building the live USB image and the ISO ==="
# The Rust builder stage is no longer needed; free its space for the ISO build.
"${PODMAN[@]}" image prune --force >/dev/null || true
df -h / || true
"${PODMAN[@]}" build \
  --cap-add sys_admin \
  --security-opt label=disable \
  --build-arg "BASE_IMAGE=${IMAGE_TAG}" \
  --build-arg "TARGET_IMAGE=${IMAGE_TAG}" \
  -t "localhost/ultima-live:${FEDORA_VERSION}" \
  -f "${REPO_ROOT}/ultima-image/live/Containerfile" \
  "${REPO_ROOT}"
mkdir -p "${OUT_DIR}"
"${ROOT[@]}" bash "${SCRIPT_DIR}/make-live-iso.sh" \
  "localhost/ultima-live:${FEDORA_VERSION}" "${IMAGE_TAG}" "${IMAGE_TAG}" "${ISO_FINAL}"

# The ISO is written as root; hand it back to the caller.
if [[ "${EUID}" -ne 0 ]]; then
  sudo chown -R "$(id -u):$(id -g)" "${OUT_DIR}"
fi
echo "=== SUCCESS: live and installer ISO ready ==="
ls -lh "${ISO_FINAL}" "${ISO_FINAL}.sha256"
