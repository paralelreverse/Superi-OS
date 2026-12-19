# `ultima-image`

Immutable OCI desktop image definitions for **Ultima OS**, built on **Fedora COSMIC Atomic 45 (`bootc`)** from one multi-stage `Containerfile` (built by CI and by the ISO workflow) with zero client-side `rpm-ostree` package layering.

## Image Flavors

| Image | Target Hardware | Included Layers |
| :--- | :--- | :--- |
| **`ultima-atomic-main`** | AMD (`amdgpu`) & Intel (`xe` / `i915`) | Open Mesa/Vulkan, `ntsync` kernel module autoload, PipeWire/WirePlumber, CUPS/`ipp-usb`/`sane-airscan`, `bottles`, `umu-launcher`, `podman`, `evolution-data-server`, `adw-gtk3-theme`, native `firefox`, COSMIC `.ron` defaults. |
| **`ultima-atomic-nvidia`** | NVIDIA GPUs | Everything in `ultima-atomic-main` plus signed open NVIDIA kernel modules (`akmod-nvidia-open`), CUDA userspace, VA-API bridge, and PCI Runtime D3 power management rules (`NVreg_DynamicPowerManagement=0x02`). |

## Local Build & `bootc` Deployment

Build locally with Podman (includes `bootc container lint`):

```bash
# AMD / Intel image
podman build --target ultima-atomic-main -t localhost/ultima-atomic-main:45 -f ultima-image/Containerfile ultima-image

# NVIDIA open kernel module + Runtime D3 PM image
podman build --target ultima-atomic-nvidia -t localhost/ultima-atomic-nvidia:45 -f ultima-image/Containerfile ultima-image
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
