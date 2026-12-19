#!/usr/bin/env bash
# Ultima OS Update & Test Installer Script (Fedora COSMIC Atomic 45)
# Supports:
#   --mode bootc         : Atomic OCI image rebase via `bootc switch` (or local `podman build`)
#   --mode user-overlay  : Safe user-space test overlay (~/.config/cosmic + ~/.local/bin + user units)
#   --rollback           : Revert `bootc` deployment, or restore the pre-Ultima ~/.config/cosmic,
#                          Flatpak global override and per-app overrides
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

DATA_HOME="${XDG_DATA_HOME:-${HOME}/.local/share}"
COSMIC_DIR="${HOME}/.config/cosmic"
# The user's own COSMIC config from before Ultima was first applied (what --rollback restores).
PRE_ULTIMA_COSMIC="${HOME}/.config/cosmic.pre-ultima"
ULTIMA_BACKUP_DIR="${DATA_HOME}/ultima/backups"
FLATPAK_OVERRIDES_DIR="${DATA_HOME}/flatpak/overrides"
# Written by ultima-secpakd (see ultima-security/crates/ultima-secpakd/src/overrides.rs).
SECPAK_MANAGED_HEADER="# Managed by ultima-secpakd"
SECPAK_BACKUP_DIR="${DATA_HOME}/ultima/security/flatpak-override-backups"
SECPAK_PREEXISTING_LIST="${DATA_HOME}/ultima/security/preexisting-flatpaks.json"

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
  --image <oci-ref>     Image for bootc mode, e.g. ghcr.io/<github-owner>/ultima-atomic-main:45
                        (required unless --local-build).
  --local-build         Build ultima-image/Containerfile locally with Podman before bootc switch.
  --skip-build          In user-overlay mode, skip `cargo build` and apply configs only.
  --rollback            Revert the bootc deployment, or in user-overlay mode restore your
                        pre-Ultima ~/.config/cosmic and Flatpak overrides.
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

# Oldest ~/.config/cosmic.bak.* left by older versions of this script (names sort by date).
first_legacy_cosmic_backup() {
  local b
  for b in "${HOME}/.config/cosmic.bak."*; do
    if [[ -d "$b" ]]; then
      printf '%s\n' "$b"
      return 0
    fi
  done
}

cosmic_config_has_ultima_panel() {
  grep -qs "org.ultima.Shell" "${COSMIC_DIR}/com.system76.CosmicPanel.Panel/v1/plugins_wings"
}

do_user_overlay_rollback() {
  log "Stopping Ultima user systemd daemons..."
  for unit in "${USER_UNITS[@]}"; do
    run_cmd systemctl --user disable --now "$unit" || true
  done

  if [[ -d "$PRE_ULTIMA_COSMIC" ]]; then
    log "Restoring your pre-Ultima COSMIC config from ${PRE_ULTIMA_COSMIC}"
    run_cmd rm -rf "$COSMIC_DIR"
    run_cmd mv "$PRE_ULTIMA_COSMIC" "$COSMIC_DIR"
  elif [[ -e "${PRE_ULTIMA_COSMIC}.none" ]]; then
    log "You had no ~/.config/cosmic before Ultima; removing the Ultima one"
    run_cmd rm -rf "$COSMIC_DIR"
    run_cmd rm -f "${PRE_ULTIMA_COSMIC}.none"
  else
    local legacy=""
    legacy="$(first_legacy_cosmic_backup)"
    if [[ -n "$legacy" ]]; then
      log "Restoring oldest COSMIC config backup: ${legacy}"
      run_cmd rm -rf "$COSMIC_DIR"
      run_cmd cp -a "$legacy" "$COSMIC_DIR"
    else
      log "No pre-Ultima COSMIC config backup found; leaving ~/.config/cosmic as it is."
    fi
  fi

  log "Removing Flatpak overrides written by ultima-secpakd..."
  if [[ -d "$FLATPAK_OVERRIDES_DIR" ]]; then
    local f first_line
    for f in "${FLATPAK_OVERRIDES_DIR}"/*; do
      [[ -f "$f" ]] || continue
      first_line=""
      IFS= read -r first_line < "$f" || true
      if [[ "$first_line" == "${SECPAK_MANAGED_HEADER}"* ]]; then
        run_cmd rm -f "$f"
      fi
    done
  fi
  if [[ -d "$SECPAK_BACKUP_DIR" ]]; then
    log "Restoring your own Flatpak overrides that ultima-secpakd replaced..."
    run_cmd mkdir -p "$FLATPAK_OVERRIDES_DIR"
    local b
    for b in "${SECPAK_BACKUP_DIR}"/*; do
      [[ -f "$b" ]] || continue
      run_cmd cp -a "$b" "${FLATPAK_OVERRIDES_DIR}/$(basename "$b")"
    done
    run_cmd rm -rf "$SECPAK_BACKUP_DIR"
  fi
  # Forget which apps were installed before Ultima, so a later install records it afresh.
  run_cmd rm -f "$SECPAK_PREEXISTING_LIST"

  if [[ -f "${ULTIMA_BACKUP_DIR}/flatpak-global-override" ]]; then
    log "Restoring your Flatpak global override"
    run_cmd cp -a "${ULTIMA_BACKUP_DIR}/flatpak-global-override" "${FLATPAK_OVERRIDES_DIR}/global"
    run_cmd rm -f "${ULTIMA_BACKUP_DIR}/flatpak-global-override"
  elif [[ -e "${ULTIMA_BACKUP_DIR}/flatpak-global-override.none" ]]; then
    log "Removing the Flatpak global override Ultima added"
    run_cmd rm -f "${FLATPAK_OVERRIDES_DIR}/global"
    run_cmd rm -f "${ULTIMA_BACKUP_DIR}/flatpak-global-override.none"
  fi

  log "Rollback done. Log out and back in (or restart cosmic-panel) to finish reverting."
}

do_bootc_update() {
  local target="ultima-atomic-${FLAVOR}"
  # No default registry: `sudo bootc switch` must only ever pull an image you chose.
  if [[ -z "$IMAGE_REF" && "$LOCAL_BUILD" != "true" ]]; then
    err "No image given. Pass --image ghcr.io/<github-owner>/${target}:45 (the account that"
    err "publishes your BlueBuild images), or build it here with --local-build."
    exit 1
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

  # Keep the user's own COSMIC config from before Ultima, once, for --rollback.
  if [[ ! -e "$PRE_ULTIMA_COSMIC" && ! -e "${PRE_ULTIMA_COSMIC}.none" ]]; then
    if cosmic_config_has_ultima_panel; then
      # Ultima was applied by an older version of this script: its first backup is the original.
      local legacy=""
      legacy="$(first_legacy_cosmic_backup)"
      if [[ -n "$legacy" ]]; then
        log "Keeping ${legacy} as your pre-Ultima COSMIC config (${PRE_ULTIMA_COSMIC})"
        run_cmd cp -a "$legacy" "$PRE_ULTIMA_COSMIC"
      else
        err "~/.config/cosmic already has the Ultima panel and no older backup exists;"
        err "--rollback will not be able to restore your original COSMIC config."
      fi
    elif [[ -d "$COSMIC_DIR" ]]; then
      log "Saving your current COSMIC config to ${PRE_ULTIMA_COSMIC} (restored by --rollback)"
      run_cmd cp -a "$COSMIC_DIR" "$PRE_ULTIMA_COSMIC"
    else
      run_cmd mkdir -p "$(dirname "$PRE_ULTIMA_COSMIC")"
      run_cmd touch "${PRE_ULTIMA_COSMIC}.none"
    fi
  fi

  if [[ -d "$COSMIC_DIR" ]]; then
    local ts
    ts="$(date +%Y%m%d-%H%M%S)"
    local backup_dir="${HOME}/.config/cosmic.ultima-bak.${ts}"
    log "Backing up existing ~/.config/cosmic to ${backup_dir}"
    run_cmd cp -a "$COSMIC_DIR" "$backup_dir"
  fi

  log "Applying Ultima OS COSMIC .ron defaults (0px active border, frosted glass, 48px bottom panel)..."
  run_cmd mkdir -p "${HOME}/.config/cosmic"
  run_cmd cp -a "${cosmic_src}/." "${HOME}/.config/cosmic/"

  log "Seeding user Flatpak read-only GTK3/GTK4 theme overrides..."
  local global_override="${FLATPAK_OVERRIDES_DIR}/global"
  if [[ ! -e "${ULTIMA_BACKUP_DIR}/flatpak-global-override" && ! -e "${ULTIMA_BACKUP_DIR}/flatpak-global-override.none" ]]; then
    run_cmd mkdir -p "$ULTIMA_BACKUP_DIR"
    if [[ -f "$global_override" ]] && ! cmp -s "$global_override" "$flatpak_src"; then
      log "Backing up your Flatpak global override to ${ULTIMA_BACKUP_DIR}/flatpak-global-override"
      run_cmd cp -a "$global_override" "${ULTIMA_BACKUP_DIR}/flatpak-global-override"
    else
      run_cmd touch "${ULTIMA_BACKUP_DIR}/flatpak-global-override.none"
    fi
  fi
  run_cmd mkdir -p "$FLATPAK_OVERRIDES_DIR"
  run_cmd cp -f "$flatpak_src" "$global_override"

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
