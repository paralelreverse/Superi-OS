# Testing Ultima OS (`scripts/ultima-update.sh`)

You can test Ultima OS on **Fedora COSMIC Atomic 45** using [ultima-update.sh](scripts/ultima-update.sh) in either a fast non-destructive **user overlay** mode or a full immutable **`bootc`** atomic rebase.

## 1. Preview Safely First (`--dry-run`)
```bash
bash scripts/ultima-update.sh --mode user-overlay --dry-run
```

## 2. Fast Theme & 48px Panel Test (No Rust Build Needed)
Applies the `0px` active border, dark frosted-glass theme (`#D4A853` accent), and `48px` separated-zone bottom panel `.ron` layout into `~/.config/cosmic` (the first run saves your own config to `~/.config/cosmic.pre-ultima`, which `--rollback` restores; every run also keeps a `~/.config/cosmic.ultima-bak.<timestamp>` copy):
```bash
bash scripts/ultima-update.sh --mode user-overlay --skip-build
```

## 3. Full User-Space Build & Daemons Test (Phases 1–5)
Compiles all 6 Rust workspaces (`ultima-shell`, `ultima-security`, `ultima-search`, `ultima-ai`, `ultima-apps`, `ultima-settings`), installs binaries to `~/.local/bin`, installs `.desktop` applet manifests, and starts all Ultima user systemd daemons (`ultima-searchd`, `ultima-enrichd`, `ultima-hubd`, `ultima-secpakd`, `ultima-perm-guard`, `ultima-freezer`, `ultima-alarmd`, `ultima-ext-tier-a`):
```bash
bash scripts/ultima-update.sh --mode user-overlay
```

## 4. Verify Live Configs, Daemons & D-Bus Services
```bash
bash scripts/ultima-update.sh --verify
```

## 5. Full Immutable Fedora COSMIC Atomic 45 `bootc` Update
Build locally via Podman (`Containerfile` + `bootc container lint`) and stage an atomic `bootc switch`:
```bash
# AMD / Intel
bash scripts/ultima-update.sh --mode bootc --local-build --flavor main

# NVIDIA (open kernel modules + Runtime D3 PM)
bash scripts/ultima-update.sh --mode bootc --local-build --flavor nvidia
```

Or switch directly to a published signed GHCR image. There is no default image: pass the
account that publishes your BlueBuild images (`--image` is required unless you use `--local-build`):
```bash
bash scripts/ultima-update.sh --mode bootc --image ghcr.io/<github-owner>/ultima-atomic-main:45
```

## 6. Instant Rollback
```bash
# Revert user-overlay: stop daemons, restore your pre-Ultima ~/.config/cosmic and Flatpak
# global override, remove overrides written by ultima-secpakd, and restore any of your own
# per-app overrides it replaced
bash scripts/ultima-update.sh --mode user-overlay --rollback

# Revert atomic bootc deployment
bash scripts/ultima-update.sh --mode bootc --rollback
```
