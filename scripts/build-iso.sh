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
# PARTS: a folder with results of scripts/build-parts.py, one folder for each stage.
CONTAINERFILE="${REPO_ROOT}/ultima-image/Containerfile"
READY=()
if [[ -n "${PARTS:-}" ]]; then
  (cd "${REPO_ROOT}" && python3 scripts/build-parts.py containerfile) > "${PARTS}/Containerfile"
  CONTAINERFILE="${PARTS}/Containerfile"
  stages="$(cd "${REPO_ROOT}" && python3 scripts/build-parts.py stages)"
  for stage in ${stages}; do
    test -d "${PARTS}/${stage}" || { echo "MISSING PART: ${stage}"; exit 1; }
    READY+=(--build-context "${stage}=${PARTS}/${stage}")
  done
fi
# --layers=false: otherwise the whole image is saved again after every small step, two minutes each.
"${PODMAN[@]}" build \
  --layers=false \
  "${READY[@]}" \
  --build-arg "FEDORA_VERSION=${FEDORA_VERSION}" \
  --target "${TARGET}" \
  -t "${IMAGE_TAG}" \
  -f "${CONTAINERFILE}" \
  "${REPO_ROOT}"

echo "=== [PROOF GATE 2/3] Verifying binaries, desktop assets, wallpaper & .ron configs inside image ==="
"${PODMAN[@]}" run --rm -i -e "IMAGE_TAG=${IMAGE_TAG}" "${IMAGE_TAG}" bash < "${SCRIPT_DIR}/check-image.sh"

echo "=== [PROOF GATE 3/3] Building the live USB image and the ISO ==="
# The parts are no longer needed; free their space for the ISO build.
if [[ -n "${PARTS:-}" ]]; then "${ROOT[@]}" rm -rf "${PARTS:?}"/*; fi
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
