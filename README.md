# ProtOS

ProtOS is an opinionated, privacy-first, modular Linux desktop distribution built on **Fedora COSMIC Atomic 45 (`bootc`)** made for PCs that Windows 11 no longer supports: it runs from 4 GB of memory and a hard drive; the AI features switch themselves on where the PC is strong enough for them.

## Core Design & Visual Defaults
- **Restrained Frosted-Glass Aesthetic:** frosted glass, dark warm-charcoal translucency, warm muted gold accent (`#D4A853`), and **`0px` active window borders** (`active_hint: 0` / compositor `active_hint: false`).
- **48px Edge-to-Edge Bottom Panel (`entries = ["Panel"]`):**
  - **Left Wing:** ProtOS Start button (`org.ultima.Shell.StartMenu`), Task View (`org.ultima.Shell.TaskView`), Pinned/Running App List (`com.system76.CosmicAppList`). No persistent taskbar search bar.
  - **Right Wing (Strictly Separated Click Zones):** Downloads Stack (`org.ultima.Shell.DownloadsStack`), Trash (`org.ultima.Shell.Trash`), **`[Wi-Fi | Vol | Battery]`** → **Control Dashboard** (`org.ultima.Shell.ControlDashboard`), **`[00:43]`** → standalone Calendar Popover (`org.ultima.Shell.Clock`), **`[Bell]`** → **The Hub** (`org.ultima.Shell.Hub`).
- **Power & Lock in Start Menu Footer:** Zero power/shutdown buttons on the taskbar; circular Power + Lock controls live strictly inside the bottom-left Start Menu footer.

## Workspace Topology (7 Decoupled Modules — Phases 1–5 Complete)

| Module | Stack | Responsibility | Status |
| :--- | :--- | :--- | :--- |
| **`ultima-image`** | `Containerfile`, `bootc`, `.ron`, `systemd` | Signed `protos` OCI image (AMD, Intel and NVIDIA) and the live USB, base packages, `.ron` theme & panel configs, desktop manifests, Polkit/udev, pre-sleep hook, and hardened systemd units. | **Phase 1 — Complete** |
| **`ultima-shell`** | Rust (`libcosmic`, `zbus`, `notify`) | Corner Start Menu (ProtOS + Clear Wall modes, inline search, Steam `.acf` import, Power/Lock footer), bottom-up Control Dashboard, Downloads Stack, Trash, Clock/Calendar popover, Task View, and **The Hub** (`ultima-hubd` + `ultima-applet-hub` + EDS sync + AI urgency ranker). | **Phases 1 & 2 — Complete** |
| **`ultima-security`** | Rust (`zbus`, `nftables`, `cgroup v2`) | Unified Flatpak + Bottles/Wine permission matrix: `ultima-secpakd` (`flatpak#4654`/`#4151` per-app subpath negation), `ultima-perm-guard` (3-state Mic/Cam + `cosmic-comp#2856` + live `nftables` `socket cgroupv2` kill switch), `ultima-freezer` (0% CPU + `systemd#37590` pre-sleep thaw), Bottles v67+ & `~/Games`-only UMU sandboxing. | **Phase 3 — Complete** |
| **`ultima-search`** | Rust (`rusqlite`, `FTS5`, `sqlite-vec`, `blake3`, `xattr`, `notify`) | 2-layer pre-computed metadata (`ultima-enrichd` sequential idle queue + `ultima-searchd` `org.ultima.Search` D-Bus daemon, `xattr` + `metadata_store.db`, GeoNames, slot parser, RRF `k=60`). | **Phase 4 — Complete** |
| **`ultima-ai`** | Rust (`zbus`, `reqwest`, `sha2`, `libcosmic`) + `llama.cpp` | `ultima-ai-dispatch` (CUDA/Vulkan/forced CPU `-ngl 0` on non-Xe `i915`, `>=1.1.0`), `<NEED_THINKING>` router, Whisper voice typing, locked-down Siri-class MCP harness, `org.ultima.AI.RankNotification`, and Assistant GUI. | **Phase 5 — Complete** |
| **`ultima-apps`** | Rust (`zbus`, `chrono`, `xattr`) | Shared `org.ultima.AppAutomation` contract, `ultima-alarmd`, `ultima-files-xattr`, `ultima-calendar-eds` (EDS/RFC 5545 `.ics`), `ultima-media-core`, `ultima-store-catalog`. | **Phase 5 — Complete** |
| **`ultima-settings`** | Rust (`libcosmic`, `zbus`) | Helpers for Settings: theme packs, Windows on the same PC, remote help, Polkit `ultima-hid-helper` (`0xFF60` interface `01`). Settings itself is a fork of COSMIC Settings in `ultima-apps/forks/cosmic-settings`. | **Phase 5 — Complete** |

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

## Not part of ProtOS
- WinBoat / Windows KVM virtualization
- Visual Computer Use (an AI that clicks on the screen)

Android apps (`.apk` files) open in windows of their own, without a virtual machine and without Google's services: open the file in Files, press Install, and the app is in the start menu. They cannot use the camera, the microphone or Bluetooth, and not every app works. Windows programs run in a closed box with the Wine that is part of the system, and ProtOS can be installed next to Windows.

<img width="1344" height="756" alt="1000116370" src="https://github.com/user-attachments/assets/e8cfa76f-fa77-42d6-906c-f4944e586ddf" /><img width="1344" height="756" alt="1000116392" src="https://github.com/user-attachments/assets/a08d452f-654d-4adb-8cd0-888074c2ad85" />
<img width="1344" height="756" alt="1000116391" src="https://github.com/user-attachments/assets/16b8a1f7-26ac-4131-a7b5-fc4cf79ea7db" />
<img width="1344" height="756" alt="1000116390" src="https://github.com/user-attachments/assets/a378f4f9-2a7f-4a62-92dd-d3a262d4e8c0" />
<img width="1344" height="756" alt="1000116389" src="https://github.com/user-attachments/assets/e3d8c6a0-17b8-49ee-8da1-4407d58c2834" />
<img width="1344" height="756" alt="1000116388" src="https://github.com/user-attachments/assets/0d145c7f-24e4-483b-9c03-c208c99d034b" />
<img width="1344" height="756" alt="1000116387" src="https://github.com/user-attachments/assets/f6145ba2-9c8a-4628-b140-b0f7b8771639" />
<img width="1344" height="756" alt="1000116386" src="https://github.com/user-attachments/assets/a47b62dd-4290-4ec2-929c-d100ca43ebc5" />
<img width="1344" height="756" alt="1000116385" src="https://github.com/user-attachments/assets/06605cb3-de24-4e01-a24b-2680144899d9" />
<img width="1344" height="756" alt="1000116384" src="https://github.com/user-attachments/assets/bddbefcd-53f8-4de9-844e-d135c343832f" />
<img width="1344" height="756" alt="1000116383" src="https://github.com/user-attachments/assets/d97b615b-ffe3-45cc-a678-981e040f756b" />
<img width="1344" height="756" alt="1000116382" src="https://github.com/user-attachments/assets/6f900453-d2a3-4e63-92a6-6aa9b54d468d" />
<img width="1344" height="756" alt="1000116381" src="https://github.com/user-attachments/assets/65305f23-450c-4187-aedc-fd02947c3e87" />
<img width="1344" height="756" alt="1000116380" src="https://github.com/user-attachments/assets/61c078c0-ffa4-4938-a83f-cfbe6b0fce58" />
<img width="1344" height="756" alt="1000116379" src="https://github.com/user-attachments/assets/539f69b3-6e62-43c7-aed7-b5e53bfbfa5e" />
<img width="1344" height="756" alt="1000116378" src="https://github.com/user-attachments/assets/a0faf543-a18e-43b6-9525-55b35ec3468e" />
<img width="1344" height="756" alt="1000116377" src="https://github.com/user-attachments/assets/66f5b33e-713a-4ad5-91ec-8c37f76e651e" />
<img width="1344" height="756" alt="1000116376" src="https://github.com/user-attachments/assets/b925df7a-a86b-4cba-8b29-5aa67541880f" />
<img width="1344" height="756" alt="1000116375" src="https://github.com/user-attachments/assets/b83c201c-2b97-4ecb-9c41-730fb9764625" />
<img width="1344" height="756" alt="1000116374" src="https://github.com/user-attachments/assets/8ff419e8-008a-4113-a6e2-757294e4baf0" />
<img width="1344" height="756" alt="1000116373" src="https://github.com/user-attachments/assets/37b2f8d6-ffbd-4e58-a123-1973367993ef" />
<img width="1344" height="756" alt="1000116372" src="https://github.com/user-attachments/assets/d8d69b7d-e235-4c9b-a97a-f3ab48ca9f76" />
<img width="1344" height="756" alt="1000116371" src="https://github.com/user-attachments/assets/52dc83f1-3a8b-47a4-b7d5-6fdca40fdb87" />
![Uploading 1000116370.png…]()
<img width="1344" height="756" alt="1000116369" src="https://github.com/user-attachments/assets/1c7498a3-4921-4343-947c-13b5f6fdefbc" />
<img width="1344" height="756" alt="1000116368" src="https://github.com/user-attachments/assets/736434a3-fa3c-4d63-b0cc-56b7367ec438" />
<img width="2720" height="1530" alt="1000116367" src="https://github.com/user-attachments/assets/909a6573-c10b-477f-86e7-bb40317a34e4" />
<img width="2720" height="1530" alt="1000116366" src="https://github.com/user-attachments/assets/e8aa68b3-2c69-45b1-bdda-a4a5ec1f4f6d" />
<img width="2720" height="1530" alt="1000116365" src="https://github.com/user-attachments/assets/3147c76f-9aad-4941-a137-0b3b26a77163" />
<img width="2720" height="1530" alt="1000116364" src="https://github.com/user-attachments/assets/934da7b5-a660-49b0-9b3d-50167797dd7e" />
<img width="2720" height="1530" alt="1000116363" src="https://github.com/user-attachments/assets/7c369332-5ce3-4d12-9d9e-e47ad3136fa5" />
<img width="2720" height="1530" alt="1000116362" src="https://github.com/user-attachments/assets/4a075680-e033-4e02-a6ba-17fbcda4489d" />
<img width="2720" height="1530" alt="1000116361" src="https://github.com/user-attachments/assets/6f7b4f59-7d84-49ff-83d8-a962cd01bcfa" />
