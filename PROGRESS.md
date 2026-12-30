# ProtOS (`Superi-OS`) — Engineering Progress & Agent Handoff

> **Last updated:** 2026-12-24  
> **Repository:** `paralelreverse/Superi-OS` (public). Work for the ISO happens on the branch `protos-0.1`.  
> **Plan:** `docs/master-plan.md` (the owner's master plan + decisions log). Windows apps: `docs/windows-apps.md`. ISO: `docs/next-iso.md`.  
> **Target base OS:** Fedora COSMIC Atomic 45 (`quay.io/fedora-ostree-desktops/cosmic-atomic:45`, `bootc`)  
> **Current state:** all 6 phases are in the ISO. Every build is installed in virtual PCs (UEFI, BIOS, 4 GB, next to Windows) and all apps are used there by `scripts/test-apps.py`, `test-use.py` and `test-ai.py`; see section 4.


---

## 1. Current Goals & Non-Negotiable Guardrails

ProtOS is an opinionated, privacy-first, modular Linux desktop distribution built on **Fedora COSMIC Atomic 45 (`bootc`)** and engineered for an **8 GB RAM hardware floor** (including older non-Xe Intel `i915` laptops without usable GPU compute).

### Mandatory UX & Naming Rules
1. **Always use `"Control Dashboard"`** — never `"Control Center"` anywhere in UI labels, code identifiers, `.desktop` files, or documentation.
2. **Power & Lock live strictly inside the bottom-left Start Menu footer** — never on the taskbar/panel. The circular coral-red Power button (`#D94A3D`) opens Suspend / Restart / Shut Down alongside Lock.
3. **Separated `48px` edge-to-edge bottom panel click zones (`entries = ["Panel"]`)** — zero persistent taskbar search bar:
   - **Left Wing:** Ultima Start button (`org.ultima.Shell.StartMenu`), Task View (`org.ultima.Shell.TaskView`), Pinned/Running App List (`com.system76.CosmicAppList`).
   - **Right Wing:** Downloads Stack (`org.ultima.Shell.DownloadsStack`), Trash (`org.ultima.Shell.Trash`), **`[Wi-Fi | Vol | Battery]`** → **Control Dashboard** (`org.ultima.Shell.ControlDashboard`), **`[00:43]`** → standalone Calendar Popover (`org.ultima.Shell.Clock`), **`[Bell]`** → **The Hub** (`org.ultima.Shell.Hub`).
4. **Visual defaults:** `0px` active window border (`CosmicComp` `active_hint = false`, `CosmicTheme.Dark` & `Builder` `active_hint = 0`), Dual Kawase frosted glass (`is_frosted = true`), warm muted gold accent (`#D4A853`), amber-canopy SVG wallpaper (`/usr/share/backgrounds/ultima/ultima-amber-canopy.svg`).
5. **8 GB RAM floor:** Sequential single-model idle queue in `ultima-enrichd`; forced CPU-only `-ngl 0` on non-Xe `i915` Intel GPUs in `ultima-ai-dispatch`.

### Explicitly Excluded / Deferred Scope (Do Not Build in Core Phases 1–5)
- Deep structural themes or compositor shaders (Windows XP/Aero chrome, macOS X menu bars, GLSL fire shaders).
- Windows dual-boot partition shrinker or native-swap migration tooling. (The `.exe` install handler moved to Phase 3 on 2026-12-20; see `docs/windows-apps.md`.)
- WinBoat / Windows KVM virtualization (permanently dropped from core scope).
- Visual Computer Use (PipeWire ScreenCast + `libei` pixel clicking).

---

## 2. What Has Been Done & How It Is Implemented

All 7 decoupled modules (6 Rust workspaces + `ultima-image`) are implemented with real Linux/D-Bus/SQLite/`zbus`/`libcosmic` backends:

### Module 1: `ultima-image/` (OCI Image, COSMIC `.ron` Defaults, System Integration)
- **Recipes & Containerfile:**
  - `ultima-image/Containerfile`: Multi-stage `bootc` build parameterized with `ARG FEDORA_VERSION=45`.
    - Stage 1 (`rust-builder`, `registry.fedoraproject.org/fedora:45`): installs Rust/Cargo/Clang/Wayland/xkbcommon/dbus/sqlite/openssl headers, shares `CARGO_TARGET_DIR=/tmp/cargo-target`, disables dev/test debug symbols (`CARGO_PROFILE_DEV_DEBUG=0`, `CARGO_PROFILE_TEST_DEBUG=0`), strips release symbols (`CARGO_PROFILE_RELEASE_STRIP=symbols`), runs `cargo test --workspace` + `cargo build --release --workspace` for all 6 workspaces, copies all 20 `ultima-*` executables into `/out/usr/bin/`, and deletes `/tmp/cargo-target /root/.cargo /build/ultima-*` before committing the layer.
    - Stage 2 (`ultima-base`, `quay.io/fedora-ostree-desktops/cosmic-atomic:45`): copies binaries and `ultima-image/files/system/`, installs core Mesa/Vulkan/PipeWire/CUPS/SANE/Bottles/Podman/Bubblewrap/Flatpak/nftables/EDS/Firefox packages via `dnf5`, runs an optional `dnf5 install -y --skip-unavailable playerctl umu-launcher || true`, cleans dnf caches/tmp, compiles GLib schemas, sets executable bit on `90-ultima-freezer-thaw`, enables `cups.socket` & `podman.socket`, and runs `systemctl --global enable` for all 9 user daemons.
    - Stage `nvidia-kmod` prebuilds NVIDIA's open modules for the image's kernel; stage `ultima-platform` adds all graphics drivers, Ultima's name (`os-release`) and the boot screen.
    - One target, `protos` (AMD, Intel and NVIDIA), ends with `bootc container lint`.
  - BlueBuild recipes: removed 2026-12-20. The `Containerfile` is the only image definition, built by `build-ultima-image.yml` and `build-ultima-iso.yml`.
  - Live USB: `ultima-image/live/` + `scripts/make-live-iso.sh` (live desktop, offline install with Anaconda).
- **COSMIC `.ron` defaults (`ultima-image/files/system/usr/share/cosmic/`):**
  - `com.system76.CosmicComp/v1/active_hint` (`false`), `CosmicTheme.Dark/v1/{active_hint,is_frosted}` (`0`, `true`), `CosmicTheme.Dark.Builder/v1/*` (`#D4A853` warm gold accent, dark charcoal glass, `0` border), `CosmicTheme.Mode/v1/is_dark`, `CosmicTk/v1/apply_theme_global`.
  - `com.system76.CosmicPanel/v1/entries` (`["Panel"]`) and `CosmicPanel.Panel/v1/*` (`48px` edge-to-edge bottom panel, separated `plugins_wings`).
  - `com.system76.CosmicBackground{,.Dark,.Light}/v1/{all,same-on-all}` pointing to `ultima-amber-canopy.png` (COSMIC reads the Dark and Light ones).
  - `com.system76.CosmicAppList/v1/favorites`.
- **Assets, Policies & Units:**
  - `ultima-start-symbolic.svg`, `ultima-amber-canopy.svg`, Firefox enterprise policy (`etc/firefox/policies/policies.json`), Bluetooth DeviceID (`etc/bluetooth/main.conf` for `librepods-rs`), `tmpfiles.d/ultima-flatpak.conf`, `90-ultima-theme.gschema.override`, `models.sha256.json`, `global-overrides`.
  - `org.ultima.hid-helper.policy` + `org.ultima.HidHelper` system D-Bus policy/activation + `ultima-hid-helper.service` (hardened, `DeviceAllow=char-hidraw`). **No udev rule grants any `/dev/hidraw*` access** (closing `vial-qmk#979`); raw HID is reached only through the polkit-gated helper.
  - `90-ultima-freezer-thaw` pre-sleep hook (mandatory cgroup thaw before suspend, closing `systemd#37590`).
  - 9 `.desktop` manifests (`7` `X-CosmicApplet=true` applets + `org.ultima.Assistant` + `org.ultima.Settings`).
  - System unit: `ultima-llama-server.service` (`DynamicUser=yes`, `ProtectSystem=strict`).
  - 9 user units: `ultima-hubd`, `ultima-secpakd`, `ultima-perm-guard`, `ultima-freezer`, `ultima-searchd`, `ultima-enrichd`, `ultima-ai-rankerd`, `ultima-alarmd`, `ultima-ext-tier-a`.

### Module 2: `ultima-shell/` (7 Crates — Panel Applets & Universal Hub Daemon)
- `ultima-shell-common`: Shared theme constants, Start Menu config (`Ultima` vs `Clear Wall`), `~/.config/ultima/settings.json` persistence, FreeDesktop `.desktop` scanner/launcher, Steam `.acf` auto-importer, and `zbus` client proxies (`org.ultima.Search`, `org.ultima.Assistant`).
- `ultima-applet-start` (`org.ultima.Shell.StartMenu`): Real `.desktop` grid + Steam games under `Games`, inline categorized search (`Docs`, `Photos`, `Audio / Songs`, `Videos` with `user.ultima.*` tags & timestamp jumps), custom category tabs, and circular coral-red Power + Lock strictly in the footer (`loginctl lock-session`, `systemctl suspend/reboot/poweroff`).
- `ultima-applet-control-dashboard` (`org.ultima.Shell.ControlDashboard`): Bottom-up ergonomic layout (top scrollable Bluetooth device cards + MPRIS2 media player; bottom docked brightness/volume sliders + 3-column quick-toggle grid + battery/freezer footer). Backed by `/sys/class/power_supply`, `/sys/class/backlight`, PipeWire `wpctl`, `nmcli`, `bluetoothctl`, `playerctl`, `org.ultima.Hub`, and `org.ultima.Freezer`.
- `ultima-applet-downloads` (`org.ultima.Shell.DownloadsStack`): `~/Downloads` stack popup listing recent files with click-to-open and `Open in Files`.
- `ultima-applet-tray`: Houses 3 binaries — `ultima-applet-taskview` (`org.ultima.Shell.TaskView` → `cosmic-workspaces`), `ultima-applet-trash` (`org.ultima.Shell.Trash` → `cosmic-files trash:///` with full/empty icon check), and `ultima-applet-clock` (`org.ultima.Shell.Clock` → standalone month calendar popover reading local EDS `.ics` events).
- `ultima-hubd` (`org.freedesktop.Notifications` + `org.ultima.Hub`): Urgency-ranked notification daemon with JSON persistence, EDS `.ics` `▲ FUTURE` timeline sync, inline `Reply`, 1-click calendar event `Confirm`, time-decayed `● EARLIER` section, DND toggle, and AI ranking integration.
- `ultima-applet-hub` (`org.ultima.Shell.Hub`): Right-side `THE HUB` panel applet with filter pills (`All`, `Future`, `Messages`, `Alerts`, `System`), live search toggle, DND bell toggle, inline reply draft bar, and `Clear` earlier action.

### Module 3: `ultima-security/` (4 Crates — Sandboxing, Guards & App Freezer)
- `ultima-security-core`: Shared unified policy model (`AppPermissionPolicy`, `AppRuntimeKind`), focus/liveness cross-check helpers closing `cosmic-comp#2856` (+ 1.5s Alt-Tab debounce), and Windows/Bottles sandbox rules.
- `ultima-secpakd` (`org.ultima.Secpak`): Sweeps and watches Flatpak install roots via `notify`, generates per-app Flatpak overrides with subpath negation (`!~/.ssh`, etc., closing `flatpak#4654` & `#4151`), persists unified Flatpak + Bottles v67+ policies, and creates `~/Games`-only `ultima-umu-run`.
- `ultima-perm-guard`: 3-state Mic/Cam policy enforcement paired with live `nftables` `socket cgroupv2` network kill-switch rules.
- `ultima-freezer`: `cgroup v2` freezer daemon dropping idle background apps to 0% CPU while respecting audio/active focus; paired with `90-ultima-freezer-thaw` pre-sleep hook closing `systemd#37590`.

### Module 4: `ultima-search/` (3 Crates — 2-Layer Pre-Computed Local Search)
- `ultima-search-core`: Single SQLite WAL `search.db` with `FTS5` (`unicode61 remove_diacritics 2`), sanitized query escaping, `file_id_by_path`, optional `sqlite-vec` `vec0` (256d cosine) + fallback `chunk_embeddings` blob store, `xattr` + `metadata_store.db` fallback, GeoNames reverse-geocoding helper, slot parser, and Reciprocal Rank Fusion (`k = 60`).
- `ultima-enrichd`: Startup bounded walk + live recursive `notify` watcher over `~/Documents`, `~/Downloads`, `~/Pictures`, `~/Music`, `~/Videos` with 30s save debounce, `blake3` hash deduplication, real AC power + `/proc/loadavg` checks, and sequential single-model idle queue (`Classic` → `Tier 1` vision/OCR/ASR → optional `Tier 2` vectors & doc summaries).
- `ultima-searchd` (`org.ultima.Search`): Low-latency hybrid FTS5 + vector + slot-filtered search daemon serving categorized hits to the Start Menu and Assistant.

### Module 5: `ultima-ai/` (3 Crates + 4 Binaries — Local Inference, MCP Harness & Assistant GUI)
- `ultima-ai-dispatch`: Hardware probe selecting CUDA / Vulkan / **forced CPU-only `-ngl 0` on non-Xe `i915` Intel GPUs**, GGUF SHA256 verification against `models.sha256.json`, and `llama.cpp >= 1.1.0` version guard.
- `ultima-ai-harness`:
  - `mcp_tools`: Locked-down whitelist of 22 OS & agent tools across 9 domains (`FileSystem`, `Applications`, `MediaAndAudio`, `SystemControls`, `CalendarAndAlarms`, `UtilitiesAndMemory`, `WebAndOnline`, `CodeSandbox`, `McpExtensions`), dynamic per-turn shortlisting (`search_tools_for_turn`), offline-by-default gating (`assistant_internet_enabled = false`, overridden by `ai_master_enabled`), `run_code` opt-in gating (`assistant_code_execution_enabled = false`), clipboard-read mandatory confirmation, and prompt-injection protection (once any tool returns `<web_content>`, EVERY state-changing tool requires explicit confirmation for the rest of the turn).
  - Agent & utility tools: unified `web_search` (SearXNG/Brave/Kagi/Mullvad Leta, `libsecret` keys, SSRF private-IP/redirect guard, parallel top-3 fetch, readability + `pdftotext`, 5-min cache, `<web_content>` wrapping), deterministic `calculator` + `unit_convert` + online ECB `currency_convert` (24h cache), XDG FileChooser portal attachments (`attachments.rs` + `attachment_read` 4 KB pagination, text/PDF/Office/images+OCR), Bubblewrap Python sandbox (`code_sandbox.rs`: `bwrap --unshare-all`, no network, no `/home`, 10s CPU / 256 MB RAM / 1 MB output, inline PNG charts), local persistent memory (`memory.rs`: `memory_save`/`memory_search`/`memory_delete` in `~/.local/share/ultima/assistant/memory.json` + optional 256d EmbeddingGemma vectors + sensitive-fact confirmation), Open-Meteo `weather` (no key, no GPS/IP geolocation), read-only XDG Screenshot portal `screen_context`, Wayland `clipboard` (`wl-paste`/`wl-copy`), and `notifications_summary` (`org.ultima.Hub.GetSnapshot()`).
  - Security & usability hardening (Part 2 review): `O_NOFOLLOW` + PNG magic validation + `$XDG_RUNTIME_DIR` (`0700`) staging in `run_code`/`attachments`, Assistant-scoped loopback nftables rule (port 11435 only), web-taint lock over dynamic `app__*` mutations, full `<`/`>` escaping inside `<web_content>`, local/LAN SearXNG API origin allowlist + setup hints, `0600` `memory.json`, and removal of `/tmp` fallbacks.
  - `executor`, `thinking` (`--jinja` OpenAI `/v1/chat/completions` multi-round `tool_calls` + multimodal `image_url` + `<NEED_THINKING>` escalation router to local `llama-server` on `127.0.0.1:11435`), `app_automation` (`org.ultima.AppAutomation` discovery & dispatch), `eds` (direct EDS calendar read/create/delete), `desktop_apps`, `mcp_stdio` (opt-in local stdio MCP client), `voice` (Silero VAD + Parakeet state machine), `notification_ranker`.
  - Binary `ultima-ai-rankerd`: Session D-Bus service (`org.ultima.AI.RankNotification`) ranking incoming notifications for `ultima-hubd`.
- `ultima-assistant` (`org.ultima.Assistant`): Launches inside `app-ultima-assistant.scope` (synced with `ultima-perm-guard`'s loopback-safe nftables kill switch). `libcosmic` GUI with header (`Local · LFM3-VL 2B`, `System Ready · 0% CPU`), left sidebar (`+ New Chat`, `RECENT CHATS`, grouped `Tools & MCP Extensions` with live per-domain toggles & MCP approval), collapsible tool trace (`✓` / `✗` / `🌐`), paperclip attachment picker & removable chips, clickable web source citations, inline `run_code` PNG charts, confirmation banner, voice toggle bar, and dynamic offline/online privacy footer.

### Module 6: `ultima-apps/` (6 Crates — Automation Contracts & Core Helpers)
- `ultima-app-automation`: Shared `org.ultima.AppAutomation` contract.
- `ultima-alarmd`: Persistent alarms & timers D-Bus daemon.
- `ultima-files-xattr`: `user.ultima.*` extended attribute helpers.
- `ultima-calendar-eds`: Evolution Data Server / RFC 5545 `.ics` read/write helpers.
- `ultima-media-core`: Media/audio metadata helpers.
- `ultima-store-catalog`: Curated application catalog helpers.

### Module 7: `ultima-settings/` (4 Crates — Unified Settings & Declarative Extensions)
- `ultima-settings-ext-protocol`: Declarative `org.ultima.SettingsExtension` D-Bus UI schema (`Toggle`, `Slider`, `Dropdown`, `ActionButton`, `StatusBanner`, `KeymapPreview`).
- `ultima-settings-app` (`org.ultima.Settings`): Persistent non-jumping `210px` left sidebar with all 15 categories, horizontal switchboards, live Linux/D-Bus status actions, persisted `Clear Wall` Start Menu & `Tier 2` search flags, rich `Local AI & Search` page (`ai_settings_page.rs`: Master AI switch, `"Let Assistant use the internet"` synced with `ultima-perm-guard`, web search provider & `libsecret` keyring key management, default weather city, Sandboxed Python `run_code` toggles, and `"What Assistant remembers"` viewer/editor/delete for `memory.json`), and dynamic `EXTENSIONS` discovery/dispatch.
- `ultima-hid-helper`: root system service. `OpenViaDevice` returns an fd for one `/dev/hidrawN` only after a runtime polkit check of the caller (`org.ultima.hid-helper.configure-via`) and a sysfs check that the node is USB interface `01` whose report descriptor names **only** usage page `0xFF60` (keyboard/mouse/composite interfaces rejected). `ListViaHidrawDevices` lists matching nodes without granting access.
- `ultima-ext-tier-a` (`org.ultima.SettingsExtension.TierA`): Reference out-of-process Tier A extensions (`Printers`, `QmkVia`, `BluetoothAudio`, `VrPeripherals`).

### Tooling, CI & Preview
- `scripts/ultima-update.sh`: User-overlay tester (`--mode user-overlay`, `--dry-run`, `--skip-build`, `--verify`, `--rollback`) and atomic `bootc` updater (`--mode bootc`).
- `scripts/build-iso.sh`: 3-gate proof ISO builder (auto-detects root vs `sudo`), Gate 1 (`Containerfile` test/build + `bootc container lint`), Gate 2 (in-container check of all 20 binaries, SVGs, wallpaper, and `0px` `active_hint` `.ron` values), Gate 3 (live USB image and ISO).
- `build-iso-windows.bat` / `build-iso-windows.ps1`: Windows WSL2 wrapper with automatic sparse VHDX enablement and `fstrim /`.
- `.github/workflows/`:
  - `rust-workspace-ci.yml`: Per-workspace `cargo check --workspace && cargo test --workspace` matrix.
  - `build-ultima-image.yml`: builds `ultima-image/Containerfile`. PRs: build only. `main`, daily and manual runs: push to `ghcr.io` and cosign-sign, only when the `SIGNING_SECRET` secret is set.
  - `build-ultima-iso.yml`: Manual 3-gate ISO builder uploading `protos-0.1-x86_64.iso` + `.sha256`, then `scripts/test-live-iso.py` starts, installs and restarts it in a virtual PC (0 GB local disk usage).
- `preview/ultima-desktop-preview.html`: Interactive browser preview of the desktop layout.

### Complete List of 20 Verified Binaries
`ultima-ai-dispatch`, `ultima-ai-rankerd`, `ultima-alarmd`, `ultima-applet-clock`, `ultima-applet-control-dashboard`, `ultima-applet-downloads`, `ultima-applet-hub`, `ultima-applet-start`, `ultima-applet-taskview`, `ultima-applet-trash`, `ultima-assistant`, `ultima-enrichd`, `ultima-ext-tier-a`, `ultima-freezer`, `ultima-hid-helper`, `ultima-hubd`, `ultima-perm-guard`, `ultima-searchd`, `ultima-secpakd`, `ultima-settings-app`.

---

## 3. Build Verification & Lessons Learned (Read Before Editing!)

### What Is Proven
- All **6 Rust workspaces (27 crates, 20 binaries)** compiled and passed `cargo test --workspace` + `cargo build --release --workspace` inside `registry.fedoraproject.org/fedora:45` (`rustc 1.100.0`, `libcosmic 1.0.0`, `iced 0.14.0`).
- On the original dev machine, stripped Fedora 45 binaries (`~223 MB`) were backed up locally to `output/prebuilt-fedora45-bin/` (excluded from Git via `.gitignore`).

### Critical Technical Gotchas Already Solved
1. **`libcosmic 1.0.0` (`iced 0.14.0`) APIs:**
   - `cosmic::iced_winit` is private / not re-exported. Use `cosmic::surface::action::{app_popup, destroy_popup}` dispatched with `cosmic::task::message(cosmic::Action::Surface(...))`. Passing `None` as the view closure in `app_popup::<Self>(...)` delegates rendering to `view_window(&self, id)`.
   - `cosmic::widget::{column, row}` require 1 `IntoIterator` argument. Use `cosmic::widget::{Column, Row}` (`Column::new()`, `Row::new()`) for builder-style `.push(...)` chains.
   - Implement `fn style(&self) -> Option<cosmic::iced::theme::Style> { Some(cosmic::applet::style()) }` on all panel applets.
2. **Fedora 45 packages:**
   - `quay.io/fedora-ostree-desktops/cosmic-atomic:45` is live and verified.
   - `umu-launcher` is **not** in default Fedora 45 repositories — keep it (and `playerctl`) in a `--skip-unavailable` `dnf5` step.
3. **Podman / WSL2 disk & layer commits:**
   - Never leave Rust `target/` directories inside a container layer; Podman's `storage-untar` stalls for 45+ minutes committing 16+ GB of `.o`/`.rlib` artifacts. Always use `CARGO_TARGET_DIR=/tmp/cargo-target`, `DEBUG=0`, `STRIP=symbols`, and `rm -rf /tmp/cargo-target /root/.cargo /build/ultima-*` in the same `RUN` step.
   - Building full `bootc` ISOs on Windows WSL2 consumes ~30–40 GB in non-sparse `ext4.vhdx`. Prefer **GitHub Actions** (`build-ultima-iso.yml`) or testing on a **non-atomic Fedora COSMIC Spin** first.
4. **Line endings:** `.gitattributes` enforces pure LF on all shell scripts, `Containerfile`, `.ron`, `.service`, `.rules`, `.policy`, `.yml`, `.rs`, and `.md` files.

---

## 3b. Master Plan Gap Tracker (step-by-step completion of the full build plan)

Compared against the full Master Build Plan, Phases 1–5 as first delivered left gaps. They are being closed in order.
Code added after 2026-12-19 was written in a session **without a Rust toolchain** (Android ARM64 PRoot), so it is **not compiled or tested yet**; CI (`rust-workspace-ci.yml`) or the `Containerfile` gate must confirm it.

### Step 1 — Phase 1 gaps ✅ done (2026-12-19) — Rust verified by CI (`cargo check` + `cargo test`, all 6 workspaces green on branch `phase1-welcome-safety-nets`); image not built yet (see Known blockers)
- **greenboot**: `greenboot` package (not `greenboot-default-health-checks`, whose DNS check restarts a PC without internet); it only runs when there is an older version to go back to; units enabled if present (covers both bash greenboot and greenboot-rs unit names). Required check `etc/greenboot/check/required.d/50-ultima-core.sh` (COSMIC + core Ultima binaries, D-Bus, logind, writable `/var`) → 3 failed boots roll back. Wanted check reports cups/pcscd/hibernation.
- **Clipboard persistence**: `COSMIC_DATA_CONTROL_ENABLED=1` (appended to `/etc/environment` + `environment.d`) and `ultima-clipboard-persist.service` (user unit, runs `wl-clip-persist` only if installed; package is `--skip-unavailable`). ⚠️ Verify live that cosmic-comp exposes data-control with this variable and that `wl-clip-persist` is packaged for Fedora 45.
- **Suspend-then-Hibernate**: `ultima-hibernate-setup.service` → `/usr/libexec/ultima/ultima-hibernate-setup` creates a RAM-sized swapfile in `/var/swap` (btrfs `mkswapfile`, SELinux `swapfile_t`, fstab `pri=0` so zram stays primary) and only then writes a logind drop-in to `/etc/systemd/logind.conf.d/`. Skips cleanly (plain suspend) under Secure Boot lockdown, without a `disk` sleep state, or without RAM + 5 GiB free; writes a plain-language reason to `/var/lib/ultima/hibernate-status`. `sleep.conf.d` sets `HibernateDelaySec=2h`.
- **Cross-toolkit theme sync**: `ultima-flatpak-theme-sync.service` installs `org.gtk.Gtk3theme.adw-gtk3{,-dark}` from Flathub on first online boot and sets the global Flatpak `GTK_THEME` override.
- **Smart cards / eID**: `pcsc-lite`, `pcsc-lite-ccid`, `opensc`, `p11-kit`; `pcscd.socket` enabled; Firefox policy loads `p11-kit-proxy.so`.
- **Recipe parity** (superseded 2026-12-20: the BlueBuild recipes were removed): `common-modules.yml` now enables the 9 Ultima user daemons (previously only the `Containerfile` did), plus all of the above; `Containerfile` now enables `ipp-usb.service` like the recipe.
- **Ultima Welcome** (`ultima-shell/crates/ultima-welcome`, binary #21 `ultima-welcome`, `org.ultima.Welcome`): 4-step wizard — Desktop Layout (Ultima / Clear Wall / FruitOS-like, written as per-user `~/.config/cosmic` panel overrides; Ultima/Clear Wall remove them), Drivers & Hardware (GPU detection from `/sys/class/drm`, shows whether NVIDIA's driver or the basic one is running, Bottles "Windows Apps" bottle + `~/Games`), Cloud Accounts (choices saved to `settings.json` `cloud_providers` for the Phase 5 sync service), Safety Nets (`bootc-fetch-apply-updates.timer` toggle, rollback + hibernation status). Autostarts via `/etc/xdg/autostart` with `--first-run`, exits once `~/.config/ultima/welcome-done` exists. `UltimaUserSettings` gained `desktop_layout` + `cloud_providers` with `#[serde(default)]` (old files still load).
- `scripts/build-iso.sh` Gate 2 now checks 21 binaries and the new Phase 1 files.

### Remaining steps (in order)
2. **Phase 2 apps** — ✅ Merged into `phase2-core-apps` (Store, Calendar, The Hub, Clock + `ultima-alarmd`, Photos, Files, Player, Backup & Recovery, Music).
3. **Phase 3 (PR #13)** — ✅ `ultima-secpakd` storage presets + `Uninstall(app_id, keep_data)`, `ultima-perm-guard` WirePlumber ACLs + live `nftables` kill switch, `ultima-freezer` Background Access toggles, `ultima-winbox` (`bottles-cli new` inside sandbox, `bottle.yml` `Parameters: sandbox: false`, `--new-session`, `bwrap`), `ultima-winhandler` (using `sha2` crate + real upstream Zorin DB + `LICENSE_GPL` + starter `catalog.json` + `org.ultima.WinHandler.desktop` registered in `mimeapps.list`), `ultima-winhandler-gui` (`libcosmic` dialog), Store `ultima-bottle` backend (catalog + Installed tab + Uninstall via `org.ultima.Secpak`), Settings → Apps page, Start Menu `[Win]` badge & context menu. Live COSMIC runtime test pending.
4. **Phase 4 (PR #14)** — ✅ Pre-computed `user.ultima.*` metadata (including `user.ultima.transcript` with automatic >2 KB SQLite overflow to `metadata_store.db`), dual-tier local search (`ultima-enrichd` / `ultima-searchd` + `org.ultima.Search.GetFileTranscript`), Ultima Music `GetFileTranscript` fallback for long transcripts, Start Menu inline search polish, removed non-existent `ultima-parakeet-asr` call, added optional `tesseract` + `ffmpeg-free` to `Containerfile`. Live COSMIC runtime test pending.
   - **Speech recognition has no engine in the image yet.** `whisper-cpp` was removed (2026-12-22): Fedora's package pulled in 5 GB of ROCm developer tools, and no voice model ships, so it could not transcribe anything. Voice typing, captions and audio transcripts need a small engine plus a model.
5. **Phase 5 (PR #15 + PR #16 Assistant tool overhaul)** — ✅ Opt-in local AI assistant with real OpenAI `/v1/chat/completions` `tools` / `tool_calls` multi-round loop (up to 6 rounds, `--jinja` on `llama-server`, `search_tools_filtered` shortlisting schemas only and never pre-executing tools), typed JSON-Schema parameters for all tools, configurable state-change confirmation gate (`assistant_confirm_state_changes` in Settings, pausing & resuming the tool loop via `ConfirmDestructive`), fixed `ultima-alarmd` D-Bus signatures (`AddAlarm(alarm_json)` + `StartTimer(label, seconds)` + `ListAlarms`/`RemoveAlarm`/`ListTimers`/`CancelTimer`), checked D-Bus replies & CLI exit statuses across all tools, raw-`zbus` `org.ultima.AppAutomation` discovery & invocation across all Phase 2 apps (and quick-action buttons like `Show in Files` / `Play from M:SS`), direct Evolution Data Server calendar reads/writes/deletes (private `.ics` deleted), full FreeDesktop `.desktop` app scanner/launcher via `gio launch` (native, Flatpak, and Windows apps, zero shell), optional local stdio JSON-RPC 2.0 MCP client (off by default, per-server approval) + grouped sidebar tool toggles, active `Send to Chat` button in Ultima Files calling `org.ultima.Assistant.OpenWithPrompt`, `ultima-voice-daemon` + systemd/D-Bus units, 9 Tier A hardware & continuity Settings extensions, and hardened `wayvnc` Remote Help. Live COSMIC runtime test pending.
6. **Phase 6 (PR #16)** — ✅ `ultima-themer` (Aero/XP/FruitOS Aqua + GLSL ES 3.00 shaders), `ultima-winmigrate` (BitLocker/NTFS pre-flight, resilient non-aborting copy migrator with `warnings`, polkit-gated `ultima-bootnext-helper` for one-shot Windows `BootNext`), `ultima-android-atl` (pure-Rust ZIP/AXML + `bwrap` sandbox with clean `RuntimeUnavailable` degradation when ATL is absent), `ultima-ext-phase6` discovered by `ultima-settings-app`, `ultima-computer-use` (COSMIC `zcosmic_toplevel_info_v1` focus verification, daemon-owned `libcosmic` confirmation dialog, real XDG Portal `Request`/`Response` handshake + `dispatch_portal_action` execution), systemd/D-Bus/polkit image files, optional `efibootmgr` + `grim`. **Note:** Live COSMIC runtime testing and GitHub Actions CI re-run pending account billing limit.

### Known blockers
- Signed images: `build-ultima-image.yml` builds the `Containerfile` and pushes and signs only when the `SIGNING_SECRET` secret is set. The owner creates the key and commits `cosign.pub` to the repo root. Installed systems can only pull updates once the GHCR package (or the repo) is public. Signature enforcement on clients (`/etc/containers/policy.json`) is added once `cosign.pub` exists. The NVIDIA modules are not signed, so PCs with Secure Boot on use `nouveau`.
- Rust CI only runs on PRs/pushes to `main`; for other branches use `gh workflow run rust-workspace-ci.yml --ref <branch>`.
- UI mockups: Welcome layout cards still lack preview screenshots; the Bottles option is a toggler (checkbox API not yet used in the repo).

## 4. How the ISO is tested, and what remains

**Tests** (all in virtual PCs on GitHub, nothing on the owner's PC): `build-ultima-iso.yml` builds the ISO and then runs `scripts/test-live-iso.py <iso> uefi|bios <part>`:
- `clicks`, `text`, `look`, `ai`: starts the live system, installs it by clicking or by text, starts the installed system.
- `windows-clicks` (over Windows), `beside-clicks` (next to Windows, which is made smaller).
- `apps-open`, `apps-settings`, `apps-files`: opens every app, every Settings page and every kind of file.
- `apps-use:text|files|media|others|plan|store|panel|backup|saving|windows|overview|closing|settings|helping|people|android|android_apps|pausing|listening`: uses the apps. `installed-…` does it on the installed system, `basic-…` in basic graphics (no 3D driver).
- `encrypted-clicks`: an encrypted disk. `installed-update`: an update, going back, and an update that is broken on purpose.

**Learned the hard way:**
- Without a 3D driver the desktop must not ask Mesa for shared fences (`ultima-image/build/comp-blur.py`), or it crashes when windows open during the overview.
- An app that uses the toolkit must end with `end_now()`; the usual way out crashes now and then in libwayland.
- `oo7-daemon.service` keeps the passwords of apps and has to be enabled for all users. Since version 0.7 its socket wants GVariant messages, and it only accepts the person themself (root arrives as 65534).
- The installer's `%post` runs without SELinux labels: `usermod` there left `/etc/shadow` as `etc_t`, and nobody could change their password. `setfiles` at its end puts that right; the part `installed-use:saving` checks it.
- An update that crashes before the start check is counted by nobody in greenboot. `ultima-start-menu` counts it itself (`protos_tries`) and goes back after three; `installed-nostart` tests it.
- The taskbar reads the list of icon folders once, at login. `ultima-icons.conf` makes the folder for the icons of Windows programs before that.
- Two partitions of one btrfs share a link in `/dev/disk/by-uuid`. If the one marked incomplete finishes last, it takes the link, and the start waits for ever or gives up. It happened once in two starts, and not once in 60 on a small disk. `65-ultima-two-parts.rules` settles it. A start that worked once proves nothing: force the race (a udev rule that sleeps on `ID_BTRFS_READY=0`).
- The desktop puts the PC to sleep after half an hour without asking whether something is running. `ultima-idle-sleep` asks first; everything that can take long holds a `systemd-inhibit --what=idle` lock (`awake.rs`, `ultima-settings-helper update`).
- For a moment after `sfdisk` every partition counts as removed. That message can come after the new drive is already open, and systemd then closes it again. `ultima-port-helper` waits (`udevadm settle`) and checks that the drive stays open.
- The live system keeps everything it writes in `/run`, which gets only 20 % of the memory. `ultima-live-room.service` makes that 40 %, or a PC with 4 GB has no room to install apps from the USB stick.
- `gio launch` loses the start of a `DBusActivatable` app about 1 time in 20: it ends before its call has left. Use `gapplication launch <id>`, which waits for the answer.
- The installer locks the whole disk that it was started from. `ultima-image/live/own-partition.py` makes that only its own partition when ProtOS Setup has put it on the PC's disk.
- `secure-clicks` and `secure-text` run a test with Secure Boot on, with the keys that PCs come with.
- The menu at power-on is fixed (bootupd) and only reads `/boot/grub2/custom.cfg`. `ultima-start-menu` writes that file: basic graphics, Windows, and more time when the last start did not get as far as a login. "Restart into Windows" goes through it too.
- Without `panic=10 rd.shell=0 rd.emergency=reboot` (`/usr/lib/bootc/kargs.d`) an update that cannot start hangs for ever, and greenboot never gets to its three tries.
- Broadcom's Wi-Fi driver (`wl`) claims every Wi-Fi card, and its package switches off all other Broadcom drivers. Here it is loaded only for the chips in `81-ultima-broadcom.rules`.
- What works on the live USB can fail when installed: /usr is a composefs there. SELinux then asks a second time, for the kernel (`kernel_t`), when Wine adjusts its libraries in memory; `ultima-image/build/protoswine.cil` allows that half. Test Windows programs with `installed-use:windows`.
- COSMIC gives every new window the keyboard. `comp-blur.py` leaves it alone for small windows without a title of Windows programs, or typed letters get lost.
- `firewall-cmd --state` asks for the administrator's password, `--get-default-zone` does not.
- A drop-down inside a clickable row of Settings opens in the wrong place (libcosmic); use `popup_dropdown`.
- The desktop's programs draw with Vulkan. Mesa's software Vulkan lacks 16-bit floats on processors without F16C (most from before 2013), and every COSMIC program crashes there as it starts. `ultima-graphics-drivers.service` hides that driver on them, and they draw with OpenGL. The setting `VK_LOADER_DRIVERS_DISABLE` is no use: COSMIC's programs replace it with their own. Tests with `CPU=Westmere` show it.
- The same service hides NVIDIA's driver where it does not run. Vulkan loads it in every program, finds no card and drops it again; a program that starts another one in that moment crashes in NVIDIA's fork handler. The Store did that when a new PC opened it for the first time, about once in 200 times (`apps-use:starting` repeats it).
- `ultima-freezer` pauses an app only if its windows are known and none can be seen (`focus.rs`). The window manager throws out a paused program as soon as the mouse moves over its window: it does not read its messages.
- Who plays or records is decided by the process group and the sandbox (`sound.rs`), never by the name a program gives itself.
- COSMIC's Terminal, panel and window manager are built from their own source with a small repair each (`ultima-image/build/*.py`). The build stops if a new version no longer fits the repair.

**Moving from Windows** (`docs/port-app.md`): `ProtOS-Setup.exe` (`windows-setup/`, built with the ISO) installs from within Windows without a USB stick; the app "From Windows" (`ultima-from-windows`, `ultima-security/crates/ultima-port`) shows files and runs programs of the Windows on the same PC, moves everything over and deletes Windows. `scripts/test-windows-setup.ps1` and then `setup-clicks` go the whole way.

**Android apps in the Store:** they come from F-Droid's free catalogue. `ultima-androidbox refresh` gets the list and checks its signature against F-Droid's certificate, which is in the program (`src/f-droid.pem`); `ultima-androidbox get <package>` downloads one, checks it and installs it. The Store (`backend/android.rs`) shows the list on its page "Android apps" and in the search. `/usr/share/ultima/android/tested.json` says what was tried: `first` is shown first, `good` opens, `bad` does not and is hidden; everything else says "Not tested". An app counts as good when it still runs after 18 seconds and has drawn something, not when every part of it works. On 30 December 2026 all 3874 apps of the list were tried: 3685 are good, 181 bad (crashed, stayed empty, or have no window of their own, like plug-ins). Not from Google Play: that needs Google's services and breaks its terms.

**Android apps:** `ultima-android/` runs one app in one window, without a virtual machine. It is a changed copy of the last version of Tinydroid under the Apache License. Nothing may be taken from later versions (see its README). `ultima-androidbox` (`ultima-security`) installs an `.apk` and starts each app in a box of its own: no home folder, no message bus, no sound server; notifications, web pages and sound go through a pipe. `ultima-androidhandler-gui` (`ultima-shell`) is the window that asks. Rules and removal are under Settings, Apps, like for all other apps (`android:<package>`). Lessons: `ultima-android` packs away its own memory, so nothing in it may call the kernel past the C functions that `host/src/unix/page.rs` replaces (rustix is built with `use-libc` for that; else "Bad address"). A file opened with an app is a copy in `Opened/<folder>/`, which comes back when the app has saved it, also after the app was closed. Test typing with a real keyboard layout: `wtype` sends its first letter as Esc.

**What remains:**
1. Results from the real test PC (Gigabyte GB-BACE-3160, 4 GB, hard drive): speed, sound, Wi-Fi, Bluetooth, sleep.
2. Updates for installed PCs need a signing key that only the owner can create (see Known blockers). Updating itself is tested (`installed-update`), with an image of the test.
3. The drivers of NVIDIA and Broadcom (`wl`) do not load with Secure Boot on: they need a key of our own, which only the owner can create.
4. The name ProtOS has to be checked before a public release.
