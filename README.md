# Ultima OS

Ultima OS is an opinionated, privacy-first, modular Linux desktop distribution built on **Fedora COSMIC Atomic 45 (`bootc`)** and engineered for an **8 GB RAM hardware floor** (including older non-Xe Intel laptops without usable GPU compute).

## Core Design & Visual Defaults
- **Restrained Frosted-Glass Aesthetic:** Dual Kawase frosted glass (`is_frosted: true`), dark warm-charcoal translucency, warm muted gold accent (`#D4A853`), and **`0px` active window borders** (`active_hint: 0` / compositor `active_hint: false`).
- **48px Edge-to-Edge Bottom Panel (`entries = ["Panel"]`):**
  - **Left Wing:** Ultima Start button (`org.ultima.Shell.StartMenu`), Task View (`org.ultima.Shell.TaskView`), Pinned/Running App List (`com.system76.CosmicAppList`). No persistent taskbar search bar.
  - **Right Wing (Strictly Separated Click Zones):** Downloads Stack (`org.ultima.Shell.DownloadsStack`), Trash (`org.ultima.Shell.Trash`), **`[Wi-Fi | Vol | Battery]`** → **Control Dashboard** (`org.ultima.Shell.ControlDashboard`), **`[00:43]`** → standalone Calendar Popover (`org.ultima.Shell.Clock`), **`[Bell]`** → **The Hub** (`org.ultima.Shell.Hub`).
- **Power & Lock in Start Menu Footer:** Zero power/shutdown buttons on the taskbar; circular Power + Lock controls live strictly inside the bottom-left Start Menu footer.

## Workspace Topology (7 Decoupled Modules — Phases 1–5 Complete)

| Module | Stack | Responsibility | Status |
| :--- | :--- | :--- | :--- |
| **`ultima-image`** | BlueBuild `recipe.yml`, `Containerfile`, `bootc`, `.ron`, `systemd` | Signed `ultima-atomic-main` & `ultima-atomic-nvidia` OCI images, base packages, `.ron` theme & panel configs, desktop manifests, Polkit/udev, pre-sleep hook, and hardened systemd units. | **Phase 1 — Complete** |
| **`ultima-shell`** | Rust (`libcosmic`, `zbus`, `notify`) | Corner Start Menu (Ultima + Clear Wall modes, inline search, Steam `.acf` import, Power/Lock footer), bottom-up Control Dashboard, Downloads Stack, Trash, Clock/Calendar popover, Task View, and **The Hub** (`ultima-hubd` + `ultima-applet-hub` + EDS sync + AI urgency ranker). | **Phases 1 & 2 — Complete** |
| **`ultima-security`** | Rust (`zbus`, `nftables`, `cgroup v2`) | Unified Flatpak + Bottles/Wine permission matrix: `ultima-secpakd` (`flatpak#4654`/`#4151` per-app subpath negation), `ultima-perm-guard` (3-state Mic/Cam + `cosmic-comp#2856` + live `nftables` `socket cgroupv2` kill switch), `ultima-freezer` (0% CPU + `systemd#37590` pre-sleep thaw), Bottles v67+ & `~/Games`-only UMU sandboxing. | **Phase 3 — Complete** |
| **`ultima-search`** | Rust (`rusqlite`, `FTS5`, `sqlite-vec`, `blake3`, `xattr`, `notify`) | 2-layer pre-computed metadata (`ultima-enrichd` sequential idle queue + `ultima-searchd` `org.ultima.Search` D-Bus daemon, `xattr` + `metadata_store.db`, GeoNames, slot parser, RRF `k=60`). | **Phase 4 — Complete** |
| **`ultima-ai`** | Rust (`zbus`, `reqwest`, `sha2`, `libcosmic`) + `llama.cpp` | `ultima-ai-dispatch` (CUDA/Vulkan/forced CPU `-ngl 0` on non-Xe `i915`, GGUF SHA256 + `>=1.1.0`), `<NEED_THINKING>` router, Silero VAD + Parakeet voice, locked-down Siri-class MCP harness, `org.ultima.AI.RankNotification`, and Ultima Assistant GUI. | **Phase 5 — Complete** |
| **`ultima-apps`** | Rust (`zbus`, `chrono`, `xattr`) | Shared `org.ultima.AppAutomation` contract, `ultima-alarmd`, `ultima-files-xattr`, `ultima-calendar-eds` (EDS/RFC 5545 `.ics`), `ultima-media-core`, `ultima-store-catalog`. | **Phase 5 — Complete** |
| **`ultima-settings`** | Rust (`libcosmic`, `zbus`) | Persistent non-jumping `210px` 15-category Unified Settings UI, `org.ultima.SettingsExtension` declarative D-Bus renderer, Polkit `ultima-hid-helper` (`0xFF60` interface `01`), and Tier A hardware extensions. | **Phase 5 — Complete** |

## Testing & Updating
See [TESTING.md](TESTING.md) or run [scripts/ultima-update.sh](scripts/ultima-update.sh):
```bash
# Preview safely
bash scripts/ultima-update.sh --mode user-overlay --dry-run

# Fast theme/panel test or full local build + daemons
bash scripts/ultima-update.sh --mode user-overlay

# Full immutable Fedora COSMIC Atomic 45 bootc build & switch
bash scripts/ultima-update.sh --mode bootc --local-build --flavor main
```

## Scope Guardrails (Excluded from Phases 1–5)
- Deep structural theming (Windows XP/Aero chrome, macOS X bars, compositor GLSL fire shaders)
- Windows dual-boot partition shrinker, `.exe` hijacker, or native-swap nudges
- WinBoat / Windows KVM Virtualization (permanently dropped from core scope)
- Visual Computer Use (PipeWire ScreenCast + `libei` pixel clicking)
- Android App Support / Waydroid / Android Translation Layer (`ATL`)![Uploading 1000116370.png…]()
<img width="1344" height="756" alt="1000116369" src="https://github.com/user-attachments/assets/90c33067-b28d-4f00-8852-045ac4747595" />
<img width="1344" height="756" alt="1000116368" src="https://github.com/user-attachments/assets/04091006-9539-4a88-a4f6-11bb2cf55046" />
<img width="2720" height="1530" alt="1000116367" src="https://github.com/user-attachments/assets/59ec3ffe-c248-4a00-bb10-d255ec08e7ef" />
<img width="2720" height="1530" alt="1000116366" src="https://github.com/user-attachments/assets/a5096046-f2a8-4e83-a46f-8161d50447f9" />
<img width="2720" height="1530" alt="1000116365" src="https://github.com/user-attachments/assets/65133cac-b6c1-452d-8d8b-75d32d53230e" />
<img width="2720" height="1530" alt="1000116364" src="https://github.com/user-attachments/assets/8b800382-c66b-461b-b13a-5812212602ef" />
<img width="2720" height="1530" alt="1000116363" src="https://github.com/user-attachments/assets/358e3673-fb0b-441e-92d0-b78ee7b89d6f" />
<img width="2720" height="1530" alt="1000116362" src="https://github.com/user-attachments/assets/e7594b72-da6c-4caf-bafa-b5fb26ec6a7e" />
<img width="2720" height="1530" alt="1000116361" src="https://github.com/user-attachments/assets/42ee56b0-70ac-4a2f-90f8-257f4f81e902" />

