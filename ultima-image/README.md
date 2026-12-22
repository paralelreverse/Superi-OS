# `ultima-image`

Immutable OCI desktop image definitions for **Ultima OS**, built on **Fedora COSMIC Atomic 45 (`bootc`)** from one multi-stage `Containerfile` (built by CI and by the ISO workflow) with zero client-side `rpm-ostree` package layering.

## One image for every PC

`ultima-atomic-main` holds the drivers for AMD (`amdgpu`), Intel (`xe` / `i915`) and NVIDIA. There is no separate NVIDIA image.

| `Containerfile` stage | What it does |
| :--- | :--- |
| `rust-builder` | Compiles and tests the six Rust workspaces. |
| `nvidia-kmod` | Compiles NVIDIA's open kernel modules (RPM Fusion) for exactly the kernel in the base image. An installed system is read-only and cannot do this itself. |
| `ultima-platform` | Fedora COSMIC Atomic plus the drivers, Ultima's name and the boot screen (`platform.sh`, `files/platform/`). |
| `ultima-base` → `ultima-atomic-main` | The Ultima apps, services and COSMIC defaults (`files/system/`). |

**NVIDIA:** cards from the GTX 16 series on use NVIDIA's driver. Older cards, and PCs with Secure Boot on (the modules are not signed), fall back to `nouveau` through `nvidia-fallback.service`.

## Live USB (`live/`)

`live/Containerfile` adds the installer and a live user to the image, and `scripts/make-live-iso.sh` turns that into an ISO for UEFI and older BIOS PCs. The ISO contains the image itself, so installing needs no internet. The installer waits at most 20 seconds per step for hardware to finish starting (Fedora waits 5 minutes), so a driver that hangs no longer looks like an endless disk scan.

- Build it: run the GitHub workflow **Build Ultima OS ISO**, or `bash scripts/build-iso.sh`.
- Test it: `python3 scripts/test-live-iso.py <iso> uefi --install` starts it in a virtual PC, installs it and starts the installed system. The workflow does this after every build.

## Local Build & `bootc` Deployment

Build locally with Podman from the repository root (includes `bootc container lint`):

```bash
podman build --target ultima-atomic-main -t localhost/ultima-atomic-main:45 -f ultima-image/Containerfile .
```

Rebase an existing Fedora Atomic / `bootc` installation to the signed GHCR image:

```bash
sudo bootc switch ghcr.io/<org>/ultima-atomic-main:45
systemctl reboot
```

## Baked System Defaults (`/usr/share/cosmic/`)
- **`0px` Active Window Border:** `com.system76.CosmicComp/v1/active_hint = false`, `com.system76.CosmicTheme.Dark/v1/active_hint = 0`, and `com.system76.CosmicTheme.Dark.Builder/v1/active_hint = 0`.
- **Frosted-Glass Dark Theme:** `com.system76.CosmicTheme.Mode/v1/is_dark = true`, `is_frosted = true`, warm muted gold accent (`#D4A853`), and dark warm-charcoal translucent base surfaces. Full preset mirrored in `/usr/share/ultima/themes/ultima-default-dark.ron`.
- **`48px` Edge-to-Edge Bottom Panel (`entries = ["Panel"]`):**
  - `anchor = Bottom`, `expand_to_edges = true`, `size = M` (`40px`) + `padding = 4` (`2 × 4px` vertical) = `48px` total bar height, `plugins_center = None`.
  - **Left Wing:** `org.ultima.Shell.StartMenu`, `org.ultima.Shell.TaskView`, `com.system76.CosmicAppList`.
  - **Right Wing:** `org.ultima.Shell.DownloadsStack`, `org.ultima.Shell.Trash`, `org.ultima.Shell.ControlDashboard`, `org.ultima.Shell.Clock`, `org.ultima.Shell.Hub`.
  - Zero taskbar search bar and zero taskbar power/shutdown buttons (Power & Lock live inside the Start Menu footer).
- **Cross-Toolkit Theme Consistency:**
  - `com.system76.CosmicTk/v1/apply_theme_global = true` + `adw-gtk3-dark` GSchema override.
  - `bootc`-safe `systemd-tmpfiles` rule (`/usr/lib/tmpfiles.d/ultima-flatpak.conf`) seeding `/var/lib/flatpak/overrides/global` with read-only `xdg-config/gtk-3.0:ro` and `xdg-config/gtk-4.0:ro` exposure.
  - Native layered `firefox` (preserving multi-process user-namespace sandboxing) with `/etc/firefox/policies/policies.json` setting `widget.gtk.libadwaita-colors.enabled = false`.
