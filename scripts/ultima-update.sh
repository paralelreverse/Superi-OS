#!/usr/bin/env bash
# Ultima OS Update & Test Installer Script (Fedora COSMIC Atomic 45)
# Supports:
#   --mode bootc         : Atomic OCI image rebase via `bootc switch` (or local `podman build`)
#   --mode user-overlay  : Safe user-space test overlay (~/.config/cosmic + ~/.local/bin + user units)
#   --rollback           : Revert `bootc` deployment or restore latest ~/.config/cosmic backup
#   --dry-run            : Print every command without mutating the system

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/.." && pwd)"

MODE="user-overlay"
FLAVOR="main"
IMAGE_REF=""
LOCAL_BUILD=false
SKIP_BUILD=false
ROLLBACK=false
VERIFY=false
DRY_RUN=false

USER_UNITS=(
  "ultima-ai-rankerd.service"
  "ultima-searchd.service"
  "ultima-enrichd.service"
  "ultima-hubd.service"
  "ultima-secpakd.service"
  "ultima-perm-guard.service"
  "ultima-freezer.service"
  "ultima-alarmd.service"
  "ultima-ext-tier-a.service"
)

RUST_WORKSPACES=(
  "ultima-shell"
  "ultima-security"
  "ultima-search"
  "ultima-ai"
  "ultima-apps"
  "ultima-settings"
)

log()  { printf "\033[1;33m[ultima-update]\033[0m %s\n" "$*"; }
err()  { printf "\033[1;31m[ultima-update ERROR]\033[0m %s\n" "$*" >&2; }

run_cmd() {
  if [[ "$DRY_RUN" == "true" ]]; then
    printf "  [dry-run] %s\n" "$*"
  else
    "$@"
  fi
}

usage() {
  cat <<'EOF'
Usage: bash scripts/ultima-update.sh [OPTIONS]

Modes:
  --mode user-overlay   (Default) Safe non-destructive test install in $HOME:
                        backs up ~/.config/cosmic, applies 0px border + frosted theme +
                        48px bottom panel .ron configs, builds Rust workspaces into
                        ~/.local/bin, and enables Ultima user systemd daemons.
  --mode bootc          Immutable Fedora COSMIC Atomic 45 OCI rebase via `bootc switch`.

Options:
  --flavor main|nvidia  OCI flavor for bootc mode (default: main).
  --image <oci-ref>     Override GHCR image reference for bootc mode.
  --local-build         Build ultima-image/Containerfile locally with Podman before bootc switch.
  --skip-build          In user-overlay mode, skip `cargo build` and apply configs only.
  --rollback            Revert bootc deployment or restore latest ~/.config/cosmic.bak.* backup.
  --verify              Run live smoke-test checks on COSMIC .ron configs, daemons, and D-Bus names.
  --dry-run             Preview every command without making changes.
  -h, --help            Show this help message.
EOF
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --mode)
      MODE="${2:-}"
      shift 2
      ;;
    --flavor)
      FLAVOR="${2:-}"
      shift 2
      ;;
    --image)
      IMAGE_REF="${2:-}"
      shift 2
      ;;
    --local-build)
      LOCAL_BUILD=true
      shift
      ;;
    --skip-build)
      SKIP_BUILD=true
      shift
      ;;
    --rollback)
      ROLLBACK=true
      shift
      ;;
    --verify)
      VERIFY=true
      shift
      ;;
    --dry-run)
      DRY_RUN=true
      shift
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    *)
      err "Unknown option: $1"
      usage
      exit 1
      ;;
  esac
done

if [[ "$MODE" != "bootc" && "$MODE" != "user-overlay" ]]; then
  err "Invalid --mode '$MODE'. Expected 'bootc' or 'user-overlay'."
  exit 1
fi

if [[ "$FLAVOR" != "main" && "$FLAVOR" != "nvidia" ]]; then
  err "Invalid --flavor '$FLAVOR'. Expected 'main' or 'nvidia'."
  exit 1
fi

do_bootc_rollback() {
  log "Rolling back atomic bootc deployment..."
  run_cmd sudo bootc rollback
  log "Rollback staged. Reboot with 'systemctl reboot' to return to the previous deployment."
}

do_user_overlay_rollback() {
  log "Stopping Ultima user systemd daemons..."
  for unit in "${USER_UNITS[@]}"; do
    run_cmd systemctl --user disable --now "$unit" || true
  done

  local latest_backup=""
  latest_backup="$(ls -1dt "${HOME}/.config/cosmic.bak."* 2>/dev/null | head -n 1 || true)"
  if [[ -n "$latest_backup" ]]; then
    log "Restoring COSMIC config backup: ${latest_backup}"
    run_cmd rm -rf "${HOME}/.config/cosmic"
    run_cmd mv "$latest_backup" "${HOME}/.config/cosmic"
    log "Backup restored. Log out and back in (or restart cosmic-panel) to finish reverting."
  else
    log "No ~/.config/cosmic.bak.* backup found; only user daemons were stopped."
  fi
}

do_bootc_update() {
  local target="ultima-atomic-${FLAVOR}"
  if [[ -z "$IMAGE_REF" ]]; then
    IMAGE_REF="ghcr.io/ultima-os/${target}:45"
  fi

  if [[ "$LOCAL_BUILD" == "true" ]]; then
    local local_tag="localhost/${target}:45"
    log "Building ${local_tag} locally from ultima-image/Containerfile..."
    run_cmd podman build \
      --target "$target" \
      -t "$local_tag" \
      -f "${REPO_ROOT}/ultima-image/Containerfile" \
      "${REPO_ROOT}"
    IMAGE_REF="containers-storage:${local_tag}"
  fi

  log "Switching Fedora COSMIC Atomic 45 system to ${IMAGE_REF}..."
  run_cmd sudo bootc switch "$IMAGE_REF"
  log "Atomic update staged! Run 'systemctl reboot' to boot into Ultima OS (${target})."
}

do_user_overlay_update() {
  local cosmic_src="${REPO_ROOT}/ultima-image/files/system/usr/share/cosmic"
  local apps_src="${REPO_ROOT}/ultima-image/files/system/usr/share/applications"
  local units_src="${REPO_ROOT}/ultima-image/files/system/usr/lib/systemd/user"
  local flatpak_src="${REPO_ROOT}/ultima-image/files/system/usr/share/ultima/flatpak/global-overrides"

  if [[ -d "${HOME}/.config/cosmic" ]]; then
    local ts
    ts="$(date +%Y%m%d-%H%M%S)"
    local backup_dir="${HOME}/.config/cosmic.bak.${ts}"
    log "Backing up existing ~/.config/cosmic to ${backup_dir}"
    run_cmd cp -a "${HOME}/.config/cosmic" "$backup_dir"
  fi

  log "Applying Ultima OS COSMIC .ron defaults (0px active border, frosted glass, 48px bottom panel)..."
  run_cmd mkdir -p "${HOME}/.config/cosmic"
  run_cmd cp -a "${cosmic_src}/." "${HOME}/.config/cosmic/"

  log "Seeding user Flatpak read-only GTK3/GTK4 theme overrides..."
  run_cmd mkdir -p "${HOME}/.local/share/flatpak/overrides"
  run_cmd cp -f "$flatpak_src" "${HOME}/.local/share/flatpak/overrides/global"

  log "Installing .desktop applet & app manifests to ~/.local/share/applications..."
  run_cmd mkdir -p "${HOME}/.local/share/applications"
  run_cmd cp -f "${apps_src}/org.ultima."*.desktop "${HOME}/.local/share/applications/"

  log "Installing user systemd units to ~/.config/systemd/user..."
  run_cmd mkdir -p "${HOME}/.config/systemd/user"
  for unit in "${USER_UNITS[@]}"; do
    if [[ -f "${units_src}/${unit}" ]]; then
      if [[ "$DRY_RUN" == "true" ]]; then
        printf "  [dry-run] install %s -> ~/.config/systemd/user/%s (ExecStart -> %%h/.local/bin)\n" "$unit" "$unit"
      else
        sed 's|ExecStart=/usr/bin/|ExecStart=%h/.local/bin/|g' "${units_src}/${unit}" > "${HOME}/.config/systemd/user/${unit}"
      fi
    fi
  done

  if [[ "$SKIP_BUILD" == "false" ]]; then
    if ! command -v cargo >/dev/null 2>&1; then
      err "cargo not found in PATH. Install Rust (rustup) or re-run with --skip-build to test configs only."
      exit 1
    fi
    run_cmd mkdir -p "${HOME}/.local/bin"
    for ws in "${RUST_WORKSPACES[@]}"; do
      log "Building workspace ${ws} (release)..."
      run_cmd cargo build --release --workspace --manifest-path "${REPO_ROOT}/${ws}/Cargo.toml"
      if [[ "$DRY_RUN" == "false" ]]; then
        find "${REPO_ROOT}/${ws}/target/release" -maxdepth 1 -type f -executable -name 'ultima-*' \
          -exec cp -f {} "${HOME}/.local/bin/" \;
      fi
    done

    log "Reloading user systemd and starting Ultima daemons..."
    run_cmd systemctl --user daemon-reload
    for unit in "${USER_UNITS[@]}"; do
      run_cmd systemctl --user enable --now "$unit" || true
    done
  else
    log "Skipping Rust build (--skip-build). COSMIC .ron theme, 0px border, and 48px panel configs applied."
  fi

  log "Update complete! Ensure ~/.local/bin is in PATH and re-login (or restart cosmic-panel) to test."
}

do_verify() {
  log "Running Ultima OS live smoke-test verification..."
  local failures=0

  if [[ -f "${HOME}/.config/cosmic/com.system76.CosmicComp/v1/active_hint" ]] && \
     grep -qx "false" "${HOME}/.config/cosmic/com.system76.CosmicComp/v1/active_hint"; then
    log "  [OK] 0px active window border configured"
  else
    err "  [FAIL] CosmicComp active_hint is not false in ~/.config/cosmic"
    failures=$((failures + 1))
  fi

  if [[ -f "${HOME}/.config/cosmic/com.system76.CosmicPanel.Panel/v1/plugins_wings" ]] && \
     grep -q "org.ultima.Shell.ControlDashboard" "${HOME}/.config/cosmic/com.system76.CosmicPanel.Panel/v1/plugins_wings"; then
    log "  [OK] 48px separated-zone bottom panel configured"
  else
    err "  [FAIL] Bottom panel plugins_wings missing Ultima applets"
    failures=$((failures + 1))
  fi

  for unit in "${USER_UNITS[@]}"; do
    if systemctl --user is-active --quiet "$unit" 2>/dev/null; then
      log "  [OK] Active user daemon: ${unit}"
    else
      log "  [WARN] Inactive user daemon: ${unit} (run without --skip-build to build & start)"
    fi
  done

  if command -v busctl >/dev/null 2>&1; then
    for bus in org.ultima.AI.RankNotification org.ultima.Search org.ultima.Hub org.ultima.Secpak org.ultima.PermGuard org.ultima.Freezer; do
      if busctl --user list --no-legend 2>/dev/null | awk '{print $1}' | grep -qx "$bus"; then
        log "  [OK] D-Bus service online: ${bus}"
      else
        log "  [WARN] D-Bus service not yet online: ${bus}"
      fi
    done
  fi

  if [[ "$failures" -gt 0 ]]; then
    err "Verification found ${failures} configuration failure(s)."
    exit 1
  fi
  log "Smoke-test verification complete."
}

if [[ "$VERIFY" == "true" ]]; then
  do_verify
  exit 0
fi

if [[ "$ROLLBACK" == "true" ]]; then
  if [[ "$MODE" == "bootc" ]]; then
    do_bootc_rollback
  else
    do_user_overlay_rollback
  fi
  exit 0
fi

if [[ "$MODE" == "bootc" ]]; then
  do_bootc_update
else
  do_user_overlay_update
fi
