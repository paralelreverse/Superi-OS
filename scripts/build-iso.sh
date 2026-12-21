#!/usr/bin/env bash
# Ultima OS Proof-Gated Bootable PC Installer ISO Builder (Fedora COSMIC Atomic 45)
# Refuses to package an .iso unless ALL 3 proof gates pass:
#   Gate 1: Multi-stage Containerfile compiles all 6 Rust workspaces & passes `cargo test --workspace`
#   Gate 2: `bootc container lint` + in-container verification of all binaries, SVGs, wallpaper & .ron files
#   Gate 3: `bootc-image-builder --type anaconda-iso` builds `output/ultima-os-45-<flavor>-x86_64.iso`

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/.." && pwd)"
FLAVOR="${1:-main}"
FEDORA_VERSION="${FEDORA_VERSION:-45}"

if [[ "$FLAVOR" != "main" && "$FLAVOR" != "nvidia" ]]; then
  echo "Usage: bash scripts/build-iso.sh [main|nvidia]" >&2
  exit 1
fi

TARGET="ultima-atomic-${FLAVOR}"
# IMAGE_REF names the image the installed system updates from (the ISO
# workflow sets ghcr.io/<owner>/<target>:latest). Local builds default to localhost.
IMAGE_TAG="${IMAGE_REF:-localhost/${TARGET}:45}"
IMAGE_TAG="${IMAGE_TAG,,}"
OUT_DIR="${REPO_ROOT}/output/${TARGET}"
ISO_FINAL="${OUT_DIR}/ultima-os-45-${FLAVOR}-x86_64.iso"

if [[ "${EUID}" -eq 0 ]]; then
  PODMAN=(podman)
  MODPROBE=(modprobe)
else
  PODMAN=(sudo podman)
  MODPROBE=(sudo modprobe)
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
  test -f /usr/share/backgrounds/ultima/ultima-amber-canopy.svg
  test -f /usr/share/cosmic/com.system76.CosmicBackground/v1/all
  test -f /usr/share/cosmic/com.system76.CosmicPanel.Panel/v1/plugins_wings
  grep -qx "false" /usr/share/cosmic/com.system76.CosmicComp/v1/active_hint
  grep -qx "0" /usr/share/cosmic/com.system76.CosmicTheme.Dark/v1/active_hint
  test -x /usr/libexec/ultima/ultima-hibernate-setup
  test -x /etc/greenboot/check/required.d/50-ultima-core.sh
  test -f /etc/xdg/autostart/org.ultima.Welcome.desktop
  grep -q "^COSMIC_DATA_CONTROL_ENABLED=1" /etc/environment
  systemctl is-enabled --quiet pcscd.socket
  systemctl is-enabled --quiet ultima-hibernate-setup.service
  echo "All 21 Ultima binaries and visual/theme assets verified inside ${IMAGE_TAG}."
'

echo "=== [PROOF GATE 3/3] Packaging bootable PC installer ISO via bootc-image-builder ==="
# The Rust builder stage is no longer needed; free its space for the ISO build.
"${PODMAN[@]}" image prune --force >/dev/null || true
df -h / || true
"${MODPROBE[@]}" loop 2>/dev/null || true
mkdir -p "${OUT_DIR}"
"${PODMAN[@]}" run \
  --rm \
  --privileged \
  --pull=newer \
  --security-opt label=type:unconfined_t \
  -v "${REPO_ROOT}/ultima-image/iso/config.toml:/config.toml:ro" \
  -v "${OUT_DIR}:/output" \
  -v /var/lib/containers/storage:/var/lib/containers/storage \
  quay.io/centos-bootc/bootc-image-builder:latest \
  --type anaconda-iso \
  --rootfs btrfs \
  "${IMAGE_TAG}"

# bootc-image-builder writes its output as root; hand it back to the caller.
if [[ "${EUID}" -ne 0 ]]; then
  sudo chown -R "$(id -u):$(id -g)" "${OUT_DIR}"
fi

if [[ -f "${OUT_DIR}/bootiso/install.iso" ]]; then
  mv -f "${OUT_DIR}/bootiso/install.iso" "${ISO_FINAL}"
  sha256sum "${ISO_FINAL}" > "${ISO_FINAL}.sha256"
  echo "=== SUCCESS: Bootable PC installer ISO ready ==="
  ls -lh "${ISO_FINAL}" "${ISO_FINAL}.sha256"
else
  echo "ERROR: bootc-image-builder did not produce bootiso/install.iso" >&2
  exit 1
fi
