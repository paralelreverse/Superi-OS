# Windows apps in Ultima: design

Status: agreed 2026-12-20, scheduled for Phase 3 (after the Phase 2 apps). The `.exe` handler moved up from Phase 6. The work lands in `ultima-security`, `ultima-settings`, `ultima-shell` and the Store and Files forks.

## Goal

A Windows program should install and run like any other Ultima app: one click in the Store, or a
double-click on a downloaded `.exe`. No Wine settings, no Bottles knowledge needed.

Each Windows app gets the same per-app permission controls as Flatpak apps, with a deny-by-default
starting point, in the spirit of GrapheneOS. An app sees none of your files, no camera and no other
app's data until you allow it. You can cut its network at any time.

## What exists today

| Piece | State |
|---|---|
| Bottles | Installed as the Fedora RPM (`ultima-image/Containerfile`, package list), so `bottles-cli` runs directly on the host. |
| Permission model | `AppPermissionPolicy` in `ultima-security-core/src/policy.rs` already covers Flatpak and Bottles apps: network, storage presets, mic, camera, background. Its default for `bottle:` apps is no files. |
| Bottle spec | `windows_sandbox.rs` turns a policy into a `BottleIsolationSpec` (no home, no `Z:` drive, folder binds, network flag, scope `app-ultima-bottle-<name>.scope`). |
| Launcher | `build_bottle_scoped_launch_args` runs `systemd-run --user --scope … bottles-cli run`. **It ignores the spec.** The spec is written to a JSON file that nothing reads. |
| Network kill switch, freezer, mic | `perm-guard` and `freezer` already act on `app-ultima-bottle-*.scope` cgroups. |
| Games | The `ultima-umu-run` wrapper calls `org.ultima.UmuRunner`, a Flatpak that does not exist. |

**So today a Windows app launched through Ultima has your full user access.** Wine is not a
sandbox. A Windows program can read `Z:\home\you\.ssh` and can make Linux system calls directly.
Do not call Windows apps sandboxed until step W1 below has landed.

## What Bottles' own containment gives (checked in source)

Checked against Bottles `fa1f6e0` (2026-12-15) and the Flathub manifest `7d04e03` (2026-12-13).

- **Bottles Flatpak.** All bottles run in one shared sandbox. It has `--device=all` (every device,
  including webcams), network, sound and display. It does not see your home folder, except
  `~/Games/umu`. Bottles' prefixes can read and change each other, so a malware installer in one
  bottle can tamper with your other Windows apps.
- **Bottles' per-bottle sandbox** (`Parameters.sandbox`) is off by default.
  - Inside the Flatpak it uses `flatpak-spawn --sandbox`, which is decent. It still exposes
    everything the Bottles Flatpak sees, read-only, including the other bottles.
  - On a host install, which is what Ultima ships, it runs `bwrap --ro-bind / /`. That makes your
    whole disk readable, including `~/.ssh`, browser profiles and documents. Its "share display"
    option binds `/dev/video0`, which is usually the webcam.

So Bottles is the right **engine**: prefixes, runners, DXVK, dependency installs and installer
recipes. But Ultima must supply the **isolation** itself, and keep Bottles' own sandbox switched off
so the two don't nest.

## Design

### 1. `ultima-winbox`: one sandbox per Windows app

This is a small launcher, either a new crate in `ultima-security` or a `secpakd` subcommand. It turns
an app's `AppPermissionPolicy` into a bubblewrap profile and runs `bottles-cli run` inside it:

```
systemd-run --user --scope --unit=app-ultima-bottle-<slug>.scope \
  bwrap <profile from policy> -- bottles-cli run -b <bottle> -p <program>
```

The fixed scope name keeps today's `perm-guard` network rules, mic muting and the `freezer` working
unchanged.

Profile, deny by default:

| Area | Default | When granted |
|---|---|---|
| System | `/usr` and `/etc` read-only, private `/proc`, minimal `/dev`, empty `/tmp` | — |
| Home folder | Empty (tmpfs). Only this app's own folder (section 4) is mounted read-write. Bottles' runners and components are read-only. Other apps' folders are not mounted. | Each granted folder is bound in and shows up in the app as a drive letter (`D:`, `E:` …). The presets match Flatpak's: Music, Pictures and Videos, a custom folder, or the full home folder with a warning badge. |
| Network | On for Store-recipe installs that need it; **off for unknown installers** | Live toggle through the existing nftables cgroup rule. "Never" uses `--unshare-net`. |
| Camera | No `/dev/video*` | Bind the camera device nodes |
| Microphone | PipeWire socket present (sound needs it); capture muted by `perm-guard` per scope, as for Flatpaks | Unmuted per the 3-state policy (deny, while open, focused only) |
| GPU, display | `/dev/dri`, the Wayland socket and XWayland if needed | — |
| USB, controllers, HID | None | `/dev/input`, `/dev/hidraw*`, `/dev/bus/usb` |
| Other apps | Separate PID, IPC and UTS namespaces, `--die-with-parent`, all capabilities dropped | — |
| Session D-Bus | None | — |

Known limit: apps that run through XWayland can see other XWayland apps' windows and keystrokes
(this is how X11 works), but not native Wayland apps. Prefer Wine's Wayland driver where the app
works with it, and record that per recipe.

### 2. Same permission page as secpak apps

`bottle:<id>` apps appear in Settings → Apps with the same controls as Flatpak apps.

| Control | GrapheneOS counterpart | Flatpak (secpak) | Windows app (winbox) |
|---|---|---|---|
| Network | Network permission | nftables + Flatpak override | nftables on the scope; `--unshare-net` for "never" |
| Files | Storage Scopes | Flatpak filesystem override | Only bound folders exist, shown as drive letters |
| Camera | Camera | Portal permission store | Device nodes bound only when allowed |
| Microphone | Microphone | WirePlumber muting per scope | Same |
| Background running | Background restrictions | cgroup freezer | Same |
| USB and controllers | Nearby devices | Flatpak device override | Device nodes bound only when allowed |
| Sensors and location | Sensors permission | — | No sensor devices; location only through the network |

The policy store in `secpakd` stays the single source of truth for both kinds of app.

### 3. Invisible install flows

**From the Store.** Windows apps from the catalog show a "Windows app · Sandboxed" badge, from
`ultima-store-catalog`. One click:

1. Creates a new bottle with the recipe's runner and environment.
2. Installs dependencies with Bottles.
3. Downloads the installer **outside** the sandbox and checks its SHA-256. Licensed software asks
   for your own installer file instead.
4. Binds the installer read-only into the sandbox and runs it there, with network only if the recipe
   says so.
5. Writes a desktop entry that starts the app through `ultima-winbox`.

**Double-clicking an `.exe` or `.msi` in Files** opens the Windows Apps handler:

1. Checks the Zorin redirect database (section 4). If there is a native, Flatpak or web version, it
   offers that first, with "Install the Windows version anyway" underneath.
2. If the file matches a catalog recipe, by hash or by name, it follows the Store flow.
3. Otherwise it installs into a new private sandbox with the strictest defaults: no files, network
   off. You can loosen these later on the app's permission page.

**Portable `.exe`** (no installer): "Run once" in a throwaway sandbox, or "Keep as app".

The same handler is the default opener for `.exe` and `.msi` files everywhere: in Files, from
browser downloads, and in the Downloads applet.

### 4. Menu entries, Bottles and uninstall

**One folder per app.** Each Windows app gets its own data root,
`~/.local/share/ultima/winapps/<id>/`. Winbox sets `XDG_DATA_HOME` to that folder inside the
sandbox, and Bottles keeps all its data under `XDG_DATA_HOME` (`bottles/backend/globals.py`).
So the app's bottle, prefix and logs all live in that one folder. Wine runners are shared,
read-only.

This has three effects:
- An app never sees another app's prefix.
- Uninstalling removes one folder, with no leftovers.
- Ultima-managed apps don't show up in the Bottles window. Launching one from Bottles would skip
  Ultima's sandbox. Bottles itself stays available as an advanced tool for bottles you build by hand.

**Start menu.** At install, winbox writes a normal desktop entry to
`~/.local/share/applications/ultima-winapp-<id>.desktop`:
- the icon comes from the `.exe`, extracted by Bottles' `extract_icon`
- `Exec=ultima-winbox run <id>`
- `X-Ultima-AppId=bottle:<id>`

The Start menu already reads that folder (`ultima-shell-common/src/desktop_entries.rs`), so the app
appears next to Flatpak apps, with a small Windows badge. Installers can't add their own menu
entries: Bottles disables Wine's `winemenubuilder`, and the sandbox's home folder is empty anyway.

**Uninstall: one service, three buttons.** `secpakd` gets an `Uninstall(app_id, keep_data)` D-Bus
method that handles both kinds of app:

| App kind | What it removes |
|---|---|
| Flatpak (`org.x.App`) | `flatpak uninstall`; app data in `~/.var/app/<id>` too unless "Keep app data" is ticked |
| Windows (`bottle:<id>`) | Stops the app's scope, then deletes its folder, desktop entry and icon |
| Both | The permission policy, nftables rule and freezer state |

Files in folders you granted to an app are your files and are never deleted.

The service is reachable from three places, all asking the same question ("Uninstall *App*? □ Keep
app data"):
1. **Start menu**: right-click an app → Uninstall, App settings, Pin.
2. **Settings → Apps & Handlers**: one page per app with its permissions and an Uninstall button.
3. **Store**: the Installed tab lists Windows apps too, through a new `bottle` backend in the Store
   fork.

Apps that ship with the system image (RPMs in `/usr/share/applications`) show no Uninstall button.

### 5. Catalogs and hosting

Two data sources, both served with the Store and verified before use:

- **Redirect database.** This is [ZorinOS/zorin-exec-guard-app-db](https://github.com/ZorinOS/zorin-exec-guard-app-db),
  GPL-2.0-or-later, about 430 entries. Each maps an installer filename to a Flatpak ID, a native
  alternative, a web link or an apt package. Use it as-is with attribution, and sync it from upstream.
  The `apt` entries need a Fedora mapping or are dropped.
- **Ultima Windows Apps catalog**, a new public repository. It holds one YAML recipe per app:
  - name, Store metadata and grade
  - runner and environment
  - dependencies
  - installer URL plus SHA-256, or "bring your own installer"
  - install steps
  - default permissions
  - whether it needs the network and whether it works with Wine's Wayland driver

  Bottles' recipe format in [bottlesdevs/programs](https://github.com/bottlesdevs/programs) is a
  good model. That repository has no license file, so write our own recipes, or ask the Bottles team
  before copying theirs.

Publishing works like this:

1. CI checks the recipes and that each installer URL still matches its checksum (a weekly run marks
   broken ones).
2. CI builds one index file, signs it, and publishes it on GitHub Pages or as a public GHCR artifact.
3. The Store checks the signature with a public key baked into the image.

Don't mirror proprietary installers. Recipes point at vendor downloads, and that avoids
redistribution licensing. Only freeware whose license allows redistribution may be mirrored.

### 6. Games

Bottles now has its own UMU support (the `bottles-cli umu` command). Games can use the same
winbox profile with `~/Games` bound in. That replaces the missing `org.ultima.UmuRunner` and keeps
one engine for apps and games.

## What a sandbox does and doesn't protect

It does:
- An installer or app can't read files you didn't grant, can't see other apps' data and can't use
  the camera.
- It can't reach the network when that's off, and the installer runs offline unless the recipe needs
  the network.

It doesn't:
- It doesn't stop damage to what the app can see: its own prefix and the folders you granted.
- It doesn't stop misuse of the network while that's allowed.
- It doesn't protect against kernel exploits. As on GrapheneOS, the kernel is the last line.

## Steps

| Step | Work | Where |
|---|---|---|
| W1 | `ultima-winbox`: build the bwrap profile from the policy (with unit tests on the generated arguments), give each app its own data root, write its desktop entry, make secpakd's launchers use it, keep Bottles' own sandbox off | `ultima-security` |
| W2 | `secpakd` `Uninstall(app_id, keep_data)` for Flatpak and Windows apps | `ultima-security` |
| W3 | Settings → Apps: per-app page with permissions and Uninstall, for both kinds of app | `ultima-settings` |
| W4 | Start menu right-click menu: Uninstall, App settings, Pin; Windows badge | `ultima-shell` |
| W5 | `.exe`/`.msi` handler (default opener) with the Zorin redirect, the catalog match and the strict unknown-installer path | new small app, Files fork |
| W6 | Catalog repository, recipe schema, signed index, the first ~20 recipes | new public repository |
| W7 | Store "Windows apps" section, one-click install, `bottle` backend for the Installed tab and Uninstall, updates when a recipe's version changes | Store fork |
| W8 | Games on Bottles UMU inside winbox; remove `org.ultima.UmuRunner` | `ultima-security` |

## Open decisions

1. **Bottles RPM or Bottles Flatpak.** The recommendation is the RPM, which the image already ships.
   Host bubblewrap gives Ultima full control and stable scope names. The catch: Bottles upstream only
   supports its Flatpak, so RPM bugs go to Fedora's packager.

   With the Flatpak instead, each app's prefix would live outside Bottles' data folder and be granted
   per launch with `flatpak run --filesystem=…`. The shared `--device=all` would have to be narrowed
   on every launch, and perm-guard would have to follow Flatpak's own per-instance scopes.
2. **Catalog hosting.** The recommendation is a public catalog repository with a signed index on
   GitHub Pages (free, cached, no server to run). The main Ultima repository is private, so the
   Store can't fetch from it without credentials.
3. **Unknown installers default to network off.** The recommendation is yes. It's the main defence
   against installers that download extra payloads.
