# Ultima OS master plan

The owner's plan, kept as written; the decisions log at the end records later changes. Progress is tracked in `PROGRESS.md`.

## The Mission
Ultima OS is an opinionated, privacy-first Linux desktop built on Fedora COSMIC Atomic 45 (`bootc`) designed to feel effortless for everyday, non-technical users while running smoothly on an 8 GB RAM laptop (including older Intel non-Xe hardware).

* Zero-Terminal Reliability: Every routine task—settings, permissions, backups, updates, peripheral controls, and recovery—works graphically with plain-language explanations and automatic atomic rollbacks.
* True Digital Autonomy: Apps default to GrapheneOS-style zero-trust isolation (no default `~/` access, live per-app network kill switches, 3-state mic/cam controls, and 0% CPU background freezing).
* 100% Local, Opt-In AI: Search, voice dictation, and the desktop assistant run completely offline on-device with zero telemetry, strict RAM discipline, and a single master off-switch.
* Practical Engineering First: Reuse proven open-source plumbing (`Flatpak`, `Bottles`, `UMU`, `PipeWire`, `CUPS`, `EDS`, `SQLite`, `llama.cpp`) so custom Rust code focuses strictly on UX continuity, security enforcement, and local indexing.

## Global UI Continuity Rules (For Antigravity Reference)
Every window and shell surface shown in the attached mockups shares one strict visual language:

* Surface & Theme: Dark translucent frosted glass (Dual Kawase blur), muted warm-gold active accents, `0px` active window borders, subtle `1px` low-opacity dividers, and rounded containers.
* Taskbar (`48px` Bottom Edge-to-Edge):
   * Left: Ultima Start, Task View (`Win+Tab`), Pinned/Running Apps.
   * Right (Strictly Separated): Aqua Downloads Stack, Trash, `[Wi-Fi | Vol | Battery]` → Control Dashboard, `[Clock]` → Calendar Popover, `[Bell]` → The Hub. No power button in the taskbar.
* Shared Window Architecture: Persistent, non-jumping left sidebar (`210px`) with gold active indicator bar, clean top search/action row, and consistent card padding across all system apps.

## App-by-App UI & Functional Breakdown

* Start Menu & Inline Search: Bottom-left frosted popup with top unified search/ask pill, compact app grid, unlimited bottom category tabs, and circular Power + Lock buttons in the footer; includes a "Clear Wall" toggle (apps + Power/Lock only). Typing switches inline to categorized search cards (`Docs`, `Photos`, `Audio / Songs`, `Videos`) with `user.ultima.*` tags and timestamp jumps (`Play from 0:28`).
* Control Dashboard: Right-side panel with scrollable top hardware cards (Bluetooth devices with inline ANC / Transparency / Ambient / Find / Battery controls + MPRIS2 Music Player) and bottom-anchored Brightness/Volume sliders, 3×5 quick-toggle grid, and Battery / AI Freezer status footer.
* The Hub: Right-side universal notification drawer (`All / Future / Messages / Alerts / System` pills), `▲ FUTURE` timeline synced to Evolution Data Server (EDS), urgency-ranked `● NOW · TODAY` with inline `Reply` and AI `Confirm (Add to Future)` buttons, and time-decayed `● EARLIER`.
* Ultima Welcome (First-Run Onboarding): 4-step guided wizard (`Desktop Layout`, `Drivers & Hardware`, `Cloud Accounts`, `Automatic Safety Nets`) letting newcomers pick `Ultima OS`, `Clear Wall`, or `FruitOS-like` and pre-configure Bottles/Proton without touching a terminal.
* Ultima Files (`cosmic-files` fork): 3-pane layout—left sidebar (`Places`, `Devices` including read-only Windows `C:`, `Network`, `Tags`), center file grid/list, and right Metadata & `xattr` Inspector showing file preview, `blake3` hash, offline GeoNames location, season, editable `user.ultima.tags`, and AI summary.
* Unified Settings: Persistent 15-category left sidebar + bottom `EXTENSIONS` divider (`Printers & Scanners`, `Audio Peripherals`, `Keyboards QMK/VIA`, `VR & Peripherals`) rendered out-of-process via D-Bus. Houses the GrapheneOS-style per-app permission matrix across both Flatpak and Bottles/Wine apps.
* Ultima Store (`cosmic-store` fork): Single Flathub-backed store hiding package format clutter—displays green `Verified Official` badges, `Secpak Sandboxed` / `Scoped` permission pills, a dedicated `System Extensions` category, and pre-configured `Bottles` Windows profiles.
* Ultima Clock (`cosmic-ext-clock` fork): Top pill tabs (`Alarms`, `World Clock`, `Timer`, `Stopwatch`) backed by a standalone `ultima-alarmd` systemd daemon so alarms fire reliably even when the window is closed.
* Ultima Calendar (`cosmic-ext-calendar` fork): Month/Week/Day/Agenda grid paired with a right-side `Today & Tomorrow` schedule panel, unified on Evolution Data Server (EDS) as the single source of truth for Calendar, Clock popover, The Hub, and Ultima Assistant.
* Ultima Music: Left library/playlist sidebar, top Now Playing card with album art and MPRIS2 controls, and bottom Lyrics & Spoken Transcript panel synced live to the playback timeline from local ASR.
* Ultima Player (`cosmic-player` fork): Hardware-accelerated VA-API video playback with live ASR caption overlay, clickable timeline event markers (`0:12 Singing`, `0:28 Cake Blowout`), and bottom Timeline Events & Chapters thumbnail strip.
* Ultima Photos: Offline-first photo manager reading `user.ultima.*` metadata directly—left sidebar (`Timeline`, `Favorites`, `People & Faces`, `Places Map`, `Albums`, and YOLO `Object Tags` with counts) and chronological location-grouped photo grid.
* Ultima Backup & Recovery: Unified safety-net app combining plug-and-play encrypted USB file backups (`BorgBackup` / `Pika` backend), Atomic System Rollback Points (`bootc` + `greenboot` checkpoints with 1-click Roll Back), and a Reset This PC (`systemd-factory-reset`) button.
* Ultima Assistant: Local AI chat window with left chat history + active MCP tool list, collapsible local tool-execution trace, quick action buttons (`Open in FreeCAD`, `Show in Files`), and hold-Space Parakeet voice input.

## Master Bullet-Point Build Plan
### Phase 1 — Immutable Base, Everyday Safety Nets & Shell Foundation (`ultima-image` + `ultima-shell`)

* Build Fedora COSMIC Atomic 45 (`bootc`) CI pipeline via BlueBuild emitting two signed OCI flavors: `ultima-atomic-main` (AMD/Intel open Mesa, `ntsync`, VA-API codecs, CUPS/`ipp-usb`/`sane-airscan`, `bottles`, `umu-launcher`, `evolution-data-server`) and `ultima-atomic-nvidia` (signed open NVIDIA kernel modules + D3 power management).
* Bake in core everyday reliability defaults:
   * `greenboot` automated boot health checks for hands-free rollback on failed updates.
   * `ext-data-control-v1` clipboard persistence daemon so copied text survives closing Wayland apps.
   * Suspend-then-Hibernate and clean Hibernation enabled out of the box to eliminate `s2idle` overnight battery drain.
   * Cross-toolkit theme sync (`adw-gtk3`, GTK3/4 Flatpak overrides, Firefox `libadwaita` policy) and native non-Flatpak browser layering for full sandboxing + eID smart-card (`pcscd`) compatibility.
* Ship the single restrained dark frosted-glass theme (`active_hint = 0px`) and `48px` bottom panel `.ron` layout.
* Build Start Menu (Ultima + Clear Wall modes, Power/Lock in footer, Steam `.acf` auto-import), Aqua Downloads Stack, Control Dashboard, and Ultima Welcome onboarding wizard.

### Phase 2 — Universal Notification Hub & Core Themed Apps (`ultima-shell` + `ultima-apps`)

* Implement The Hub (`org.freedesktop.Notifications` daemon) capturing all native, Flatpak, browser, and Bottles notifications with urgency ranking, time-decay into `● EARLIER`, EDS Calendar sync (`▲ FUTURE`), and 1-click `Confirm` event creation.
* Ship lightly forked `libcosmic` core apps sharing `org.ultima.AppAutomation` over D-Bus:
   * Ultima Files (`xattr` Inspector pane + xattr-preserving copy/move).
   * Ultima Clock + `ultima-alarmd` background systemd daemon.
   * Ultima Calendar (EDS + local `.ics`).
   * Ultima Music, Ultima Player, Ultima Photos, Ultima Store, and Ultima Backup & Recovery (USB encrypted backups + `bootc` rollback UI + `systemd-factory-reset`).

### Phase 3 — GrapheneOS-Benchmark Security & Windows Isolation (`ultima-security`)

* `ultima-secpakd`: Hook app installs to generate per-app Flatpak overrides stripping `home`, `host`, `~/.ssh`, and dotfiles (closing `flatpak#4654` & `#4151`); default every app to Zero Host Access with `Music`, `Media`, and custom Storage Scope presets + 1-click `--persist` compatibility reset.
* `ultima-perm-guard`: Subscribe to `cosmic-toplevel-info-unstable-v1` (cross-checking `systemd` scope liveness for `cosmic-comp#2856`) to enforce 3-state Mic & Camera (`Deny` / `While Open` / `Focused Only` with 1.5s Alt-Tab debounce) via WirePlumber ACLs, plus a live `cgroup v2` + `nftables` Network Kill Switch working on both Flatpaks and Bottles/Wine.
* `ultima-freezer`: Enforce explicit Background Access toggles and adapt `rustybattery` `cgroup.freeze` to hold unfocused idle battery apps at 0% CPU, paired with a mandatory pre-sleep thaw hook (`systemd#37590`).
* Isolated Windows Compatibility: Route desktop Windows apps to Bottles (per-app prefixes + permission hooks) and games strictly to Proton / `umu-launcher` sandboxed to `~/Games` only.

### Phase 4 — Pre-Computed Metadata & Dual-Tier Local Search (`ultima-search`)

* Build `ultima-searchd` (always-on, ~25–40 MB idle RAM, `org.ultima.Search` D-Bus API) backed by one SQLite file (`WAL` + `FTS5` + `sqlite-vec`), mirroring compact tags to Linux `xattr` (`user.ultima.*`) with an automatic SQLite fallback DB for FAT32/exFAT/NTFS and large payloads.
* Build `ultima-enrichd` (idle-only sequential worker queue, 30s save debounce + `blake3` hash check—never loading heavy models concurrently):
   * Classic Layer: EXIF/birth timestamps, hemisphere-aware `season`, offline GeoNames multilingual city lookup, and full-text document extraction.
   * Tier 1 — Ultra-Light Vision, OCR & Audio (~80–120 MB RAM, <18 MB vision+OCR weights):
      * Faces: `YuNet` (~230 KB) + `EdgeFace-XXS` (~4.9 MB) matched against local Contacts.
      * Objects: `YOLOv8n` / `YOLO11n` (~6.5 MB ONNX) covering COCO + mechanical/hardware parts (`screw`, `bolt`, `bracket`, `gear`).
      * OCR: `PP-OCRv6_tiny` (`det` 1.7 MiB + `rec` 4.3 MiB via Rust `ort` / `oar-ocr`) indexing screenshots, photos, and scanned PDFs into `image_ocr` + `user.ultima.ocr`.
      * Audio/Video ASR: Silero VAD (~2 MB) + `Parakeet TDT 0.6B v3` (INT8 via `parakeet-rs`, 18–30× real-time CPU, 25 European languages) storing timestamped transcripts.
   * Tier 2 — Optional Multimodal & Summaries (Plugged-In): `EmbeddingGemma 2` (740M modular offline / 270M text-only query core, 256d vectors) for cross-lingual & abstract media search, plus rare `LFM3-VL` doc summaries on edited text files.
* Wire live inline search results into the Start Menu matching the 4 search mockups.

### Phase 5 — Opt-In Local AI Assistant, Settings Extensions & Ecosystem Polish (`ultima-ai` + `ultima-settings`)

* `ultima-ai-dispatch` & Runtime: Probe `/sys/class/drm` and `/proc/cpuinfo` to launch sandboxed `llama.cpp` (`DynamicUser=yes`, SHA256 GGUF verification) with CUDA on NVIDIA, Vulkan on AMD & Intel Xe/Arc, and forced CPU AVX2 (`-ngl 0`) on non-Xe Intel UHD chips.
* Ultima Assistant & Narrow MCP Harness: Run `LFM3-VL` with `--reasoning off` by default + silent `<NEED_THINKING>` auto-escalation, shared Parakeet voice input (also exposed in Accessibility as system-wide push-to-talk dictation & live captions), and a strictly whitelisted Rust MCP harness (`rmcp` + `zbus`) for files, apps, media, system toggles, alarms, and EDS Calendar.
* Unified Settings & Tier A Hardware Extensions: Build the 15-category Settings UI + `org.ultima.SettingsExtension` D-Bus renderer for CUPS/airscan printers, Polkit-scoped QMK/VIA keyboards (no blanket `hidraw` rules, closing `vial-qmk#979`), Bluetooth earbuds (`GalaxyBudsClient`, `librepods-rs`, Sony), VR (`Envision`/`WiVRn`), and mice/RGB (`libratbag`, `Solaar`, `OpenRGB`).
* Everyday Continuity & Remote Help: Integrate two-way offline cloud folder sync (`rclone`/Alto backend), pre-configured KDE Connect + optional wireless `scrcpy`, local `malcontent` parental controls, and one-click unattended Wayland Remote Help (`RemoteDesktop` + `libei`).

### Phase 6 — Deferred Late-Game Roadmap (Do Not Build Until Phases 1–5 Ship)

* Deep structural theme packs (Windows XP/Aero glass bars, FruitOS/macOS X chrome) and Niri-inspired `cosmic-comp` GLSL animation shaders (Window Fire Close).
* Windows dual-boot BitLocker/NTFS pre-flight switcher, profile migrator, and `.exe` compatibility interceptor.
* Visual Computer Use (`ScreenCast` + `libei` fallback) once 2B models ground GUIs reliably within 8 GB RAM.
* Container-free Android app support via Android Translation Layer (`ATL`) once mature.

## Decisions log

- **2026-12-20: Windows apps.** Bottles stays the engine. Ultima's own per-app sandbox (`ultima-winbox`) supplies the isolation. Windows apps get the same permission page and uninstall paths as Flatpak apps. Design: `docs/windows-apps.md`.
- **2026-12-20: `.exe` handler moves from Phase 6 to Phase 3.** Installing a downloaded `.exe` or `.msi` outside the Store is built with the Windows sandbox, steps W1–W8 in `docs/windows-apps.md`. The other Phase 6 Windows items (dual-boot switcher, profile migrator) stay deferred.
- **2026-12-20: Mockup colours.** The green in the UI mockups is COSMIC's default wallpaper showing through the transparent panels. It is not a UI colour. The theme is the warm gold accent `#D4A853` on dark frosted glass.
- **2026-12-20: Image build without BlueBuild.** Phase 1 asks for a BlueBuild pipeline, but BlueBuild never compiled Ultima's Rust programs. The signed update image would have had no Ultima apps, unlike the ISO. `ultima-image/Containerfile` is now the single image definition. CI builds it with podman, signs it with cosign and pushes it to GHCR. The ISO uses the same file. `ultima-atomic-nvidia` waits for prebuilt, signed NVIDIA kernel modules.
- **2026-12-22: One image and a live USB.** The owner asked for one ISO with all drivers that "just works", and for a live desktop that installs from there. `ultima-atomic-main` now also holds the NVIDIA driver; `ultima-atomic-nvidia` is gone. The ISO starts to the live desktop and installs offline.
- **2026-12-20: Assistant online tools are offline by default, opt-in only.** Ultima Assistant stays strictly offline out of the box ("offline by default; online only when you switch it on"). Enabling `"Let Assistant use the internet"` in Settings → Local AI & Search (overridden by the Master AI switch) unlocks `web_search`, `weather`, and `currency_convert` and updates the `ultima-perm-guard` nftables kill switch on `app-ultima-assistant.scope` (while keeping loopback `lo` open for local `llama-server`). Every online lookup shows a `🌐` trace step with the exact query/URL, uses plain `UltimaAssistant/1` with zero cookies, never leaks local files/chats/clipboard/memory into outbound requests, blocks private/local IPs (SSRF), wraps fetched text in `<web_content>` untrusted markers, and forces explicit confirmation for every state-changing tool for the rest of any turn that read web content.
- **2026-12-22: No music while starting.** The owner tried many tunes on other people and nobody liked music during the start. Loading is silent. Three short sounds stay: one cello note with the logo, one chord at the login screen, one short login sound. The boot screen keeps the scrolling text and gold bar, without animations. Details: `docs/next-iso.md`.
- **2026-12-22: The system is called ProtOS, starting with v0.1.** It replaces "Ultima OS" in everything people see, from the next ISO on. Internal names (`ultima-*`, `org.ultima.*`, `user.ultima.*`) stay. Details: `docs/next-iso.md`.
- **2026-12-22: Settings looks like macOS and is organised like Android.** Broad entries such as Connections open into Wi-Fi, Bluetooth, Ethernet and so on. This replaces the 15 categories and the button rows. It is built on a fork of COSMIC Settings. Details: `docs/next-iso.md`, section 8.
- **2026-12-23: AI is built in, not a download.** The owner reversed the plan of the day before: all models are in the ISO and in every installed system, and are simply not enabled on a PC that cannot handle them (less than 8 GB of memory). A switch in Settings overrides that. Models: LFM3-VL 2B (assistant), EmbeddingGemma 2 (search by meaning), Whisper large-v3 turbo (speech to text), Supertonic 3 (reading aloud, 31 languages), YuNet and SFace (people in photos). Every licence allows shipping. EdgeFace, named in the older code, forbids commercial use and was replaced.
- **2026-12-23: The phone app is called Proto-link**, "the app that unites all of your devices". It replaces KDE Connect and is preinstalled.
- **2026-12-23: The corner panel lists connected devices**, of this PC and of the phone, with a picture of the kind of device, battery, and noise control where the maker's protocol is known.
