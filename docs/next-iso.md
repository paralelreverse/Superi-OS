# Next ISO

What goes into the ISO after `8457d706` (Actions run 51053734828): **ProtOS v0.1**, branch `protos-0.1`.
Ticked = in the ISO. Not ticked = still open, with the reason next to it.

## 1. Sound: no music while starting

Decided by the owner on 2026-12-22, after playing the ideas to other people: nobody liked music
during the start. The loading music is dropped. What stays is three short sounds:

| When | Sound | Name in the mixer |
| --- | --- | --- |
| The logo appears | One long cello note | `cello` |
| Loading | **Silence** | `none` |
| Login screen appears | One soft synth chord | `breath` |
| After login | Three soft electric piano notes | `steps` |

Mix code: `cello night none none none none none none none breath steps 1`. The mixer is on the
owner's PC (`output/protos-boot-mixer/program`, not in git).

- [x] Render the three sounds to small audio files. Nothing has to follow the loading any more, so
      the tune program and its sample pack stay out of the image.
- [x] No password: the login sound follows the chord 2.0 seconds after it starts, as one sound.
      With a password: chord, silence, then the login sound after logging in.
- [x] A late sound is worse than none. If the sound card is not ready within about a second of the
      logo, skip the first note.
- [x] Never delay the start or the login for a sound.
- [x] A switch in Settings → Sound that turns them off. Respect mute.

## 2. Boot screen

Stays as it is: scrolling text with the gold bar. No animations.
"Logo and a thin line" and "Just the logo" exist in the mixer page only; the owner has not chosen either.

## 3. Weak PC test

The owner tests the current ISO on a Gigabyte GB-BACE-3160: Celeron J3160 (4 slow cores), one 4 GB
DDR3L module, a 2.5" hard drive. Until now the ISO has only run in virtual PCs with 8 GB, 4 fast
cores and fast storage.

| Measure | Result |
| --- | --- |
| USB stick → live desktop usable | |
| Installer sees the hard drive | Yes, 250 GB |
| Installation time | |
| Switch on → login screen (second start or later) | |
| Login → desktop usable | |
| Memory used, nothing open, 5 minutes after login | |
| Opening Files, Settings, Store, Firefox (first time) | |
| Video in Firefox: smooth or not | |
| Wi-Fi, sound, Bluetooth, sleep and wake | |

Look at first if it is slow or fails:

- Memory while installing. The live desktop keeps its changes in memory; `ultima-live-install-space`
  moves the installer's unpacking to the disk, but only on Btrfs.
- Background services. 12 user services start at every login, whether used or not. Candidates to
  start on demand or later: voice typing, computer use, notification ranking, search indexing
  (`ultima-enrichd` may use up to 2 GB while it looks at new files and photos, `ultima-searchd` 384 MB).
- Hard drive. Everything above reads the disk at the same moment, right after login.
- An owner of the same model reported trouble with Fedora and Ubuntu when a 2.5" drive was attached
  (AnandTech forum). Cause not known. If it hangs, try the live USB with the drive unplugged.

### Virtual PC with 4 GB, 2026-12-22 (Actions run 51162283681)

Same ISO, 3.9 GB of memory, fast processor. "Hard drive" is a disk held to 90 MB/s and 150
requests a second, with a USB stick at 40 MB/s. Real hard drives handle long reads better than
that limit allows, so the black screen below is probably shorter on a real one. A Celeron J3160
is much slower than this processor, so other steps will take longer.

| | Fast disk | Hard drive |
| --- | --- | --- |
| Installation | 7 to 11 min | 23 min |
| First start → login screen | | 2 min 23 s |
| Second start → login screen | | 1 min 30 s |
| ... of which black, only "Booting" | | about 35 s |
| Login → desktop with panel | | about 25 s |
| Memory used, nothing open | 1.3 GB | 1.3 GB |
| Least memory free while installing | 1.1 GB | 1.2 GB |

4 GB is enough: nothing was closed for lack of memory. The waiting is the disk.

- [x] Black screen after the boot menu: check the size of the kernel's start file (initramfs) and
      leave out drivers that are not needed that early.
- [x] `fedora-atomic-desktop-mandb-update` (manual pages for the terminal) took 68 s of disk time at
      the first start and 24 s at the second. Turn it off, or run it when the PC is idle.
- [x] `fedora-atomic-desktop-appstream-cache-refresh` (22 s): run it after login, when idle.
- [x] `ultima-hibernate-setup` (39 s, first start only): run it after login, when idle.
- [x] Black and grey screen for about 20 s between the bar and the login screen: keep the boot
      picture until the login screen is ready.

The test script with these limits is on the branch `ci/live-4gb`.

- [x] Found by this test: an idle PC goes to sleep after 30 minutes (15 on battery), also in the middle of an
      installation. The live system now never sleeps. Without the fix one installation ended with a sleeping PC,
      with it two of two were complete (Actions run 51318780958).
- [ ] Fix what the owner's test finds.
- [x] Add a 4 GB virtual PC to `build-ultima-iso.yml`, so this size is tested at every build.

## 4. AI, built in

Decided by the owner on 2026-12-23, replacing "optional download": the models are always part of the ISO
and the system, "and just not enabled if someone's pc can't handle it".

| Model | For | Size | Licence |
| --- | --- | --- | --- |
| LFM3-VL 2B (Q4_K_M, with pictures) | Assistant | 1.30 GB | LFM Open License 1.0 |
| EmbeddingGemma 2 (Q8_0, text) | Search by meaning, the assistant's memory | 0.31 GB | Apache-2.0 |
| Whisper medium (q4_0, made in our build) | Voice typing, words in videos and recordings | 0.44 GB | MIT |
| Supertonic 3 | Reading aloud, 31 languages | 0.40 GB | OpenRAIL-M |
| YuNet and SFace | People in photos | 0.04 GB | MIT, Apache-2.0 |

- List with addresses and SHA256: `ultima-image/build/models.sha256`. Programs: stage `llama` of the Containerfile
  (llama.cpp, whisper.cpp), `ultima-speak`, `ultima-transcribe`, `ultima-vision-worker`.
- On or off: `ultima-ai.socket` and `ultima-ai-allowed`. On from 6.5 GB of usable memory, or as chosen in
  Settings > AI and search > Assistant. Nothing is loaded until it is used, and the assistant's model leaves the
  memory ten minutes after the last question.
- LFM's licence does not cover commercial use by companies with 10 million dollars of revenue a year or more.
  EdgeFace, the face model in the older code, forbids all commercial use and was replaced by SFace.

## 5. New name: ProtOS v0.1

Decided by the owner on 2026-12-22. The next ISO is **ProtOS v0.1**, written with that capital O
and S. "Ultima" disappears from everything a person can see.

- [x] System name (`ultima-image/platform.sh`): `NAME="ProtOS"`, `VERSION="0.1"`,
      `PRETTY_NAME="ProtOS 0.1"`. Keep `ID=fedora` and `VERSION_ID=45`: Fedora's package and
      update tools depend on them.
- [x] Start: USB menu ("Start ProtOS"), boot menu of installed systems, boot screen.
- [x] Installer and the live desktop's welcome question ("Install ProtOS").
- [x] First-start wizard, including the layout that is called "Ultima" there.
- [x] Settings, notifications, permission questions, app descriptions and help texts.
- [x] App names: plain, without any prefix (the owner's choice). The 11 in the app menu become
      Files, Music, Photos, Player, Calendar, Clock, Store, Settings, Assistant, Backup & Recovery
      and Welcome. Same for window titles and for the hidden entries (Start Menu, Trash, Task View
      and so on), whose names show up in notifications and in the panel settings.
- [x] No two apps with the same name in the menu. COSMIC's own Files, Store and Player are already
      hidden; check its Settings, and any Fedora app called Calendar, Clock or Photos.
- [x] ISO file `protos-0.1-x86_64.iso`, and the USB label in `make-live-iso.sh`. The label is also
      in the start options, so change both together.
- [x] Update address `ghcr.io/paralelreverse/ultima-atomic-main`. Rename it now, before the first
      signed image is published: installed PCs keep asking the address they were installed with.
      PCs installed from the current ISO need a new installation or one `bootc switch`.
- [x] Checks that look for the old name: `build-iso.sh`, `test-live-iso.py`, the workflows.
- [x] README, TESTING and the other docs.
- [ ] Before a public release, check that the name is free. A quick search found no system called
      exactly ProtOS, but there is a "Proton OS" (Debian based).

Stays as it is, because nobody sees it and changing it breaks things: program and service names
(`ultima-*`), app ids (`org.ultima.*`), and the photo and music tags stored in people's files
(`user.ultima.*`). The logo stays until the new one is ready. The GitHub repository keeps its name
unless the owner renames it.

Done when a search for "Ultima" in the screenshots and visible texts of a full start, installation
and first login finds nothing.

## 6. Download: a plain .iso, no zip

The owner needs 20 minutes to unpack the zip GitHub makes. `build-ultima-iso.yml` now uploads the
.iso as it is. Not tried yet; the next build is the first to use it.

- [x] After the next build, check that the download is an `.iso` and that the test jobs find it.

## 7. Faults found on the Gigabyte GB-BACE-3160

Reported by the owner with photos on 2026-12-22, on the live desktop. The USB stick starts, the
desktop runs, and the installer sees the 250 GB hard drive.

### Start menu (`ultima-applet-start`)

- [x] Search goes to the bottom, in one row with the power and lock buttons (as in mockup 387). It
      is at the top today.
- [x] Remove the filter row (Home, Docs, Chat, +) for now.
- [x] The bottom part takes up nearly half of the menu and is mostly empty. Likely cause: the
      vertical line in that row stretches it. The apps get that space.
- [x] App names are cut off ("COSMIC Screensh", "COSMIC", "GNOME", "Install"). Show two lines, then
      "...".
- [x] The scroll bar covers the last column.
- [x] Only the first 30 apps are shown (`tiles.truncate(30)`), in alphabetical order. Without
      filters the rest could not be reached. Show all.

### Trash button (`ultima-applet-trash`)

- [x] It opens the home folder. The button calls `cosmic-files trash:///`, but Files only knows
      `cosmic-files --trash`.
- [x] The icon does not change by itself when the trash fills or is emptied.

### Corner: Control Dashboard (`ultima-applet-control-dashboard`)

- [x] Nothing opens when it is clicked. Likely cause, to be confirmed in a virtual PC: at start and
      at every click it waits for `bluetoothctl`, `nmcli`, `wpctl` and `playerctl` on the thread
      that draws the window. `bluetoothctl` can wait forever on a PC without Bluetooth. Ask in the
      background, with a time limit, and open the panel at once.
- [x] The panel is always 680 pixels high. Make it fit small screens.
- [x] The Wi-Fi symbol is a fixed picture. Show the real state: cable, Wi-Fi with strength, or not
      connected, and follow changes within a few seconds.
- [x] The volume and battery symbols are fixed pictures too. Same fix.

### Installer

- [x] It looks stuck: "layers needed: 266 (9.4 GB)" does not change for the whole copy, which is
      most of the installation. Show real progress, or at least the time passed and "this can take
      an hour on an old PC".
- [x] The clock jumped 8 hours ahead during installation, so a wrong time zone was set. Find out if
      the installer guessed it, and make the choice clear.

- [x] Test all of this by clicking through it in the virtual PC at every ISO build, with a network
      cable and without Bluetooth.

## 8. Settings: new design

The owner on 2026-12-22, about the current app: "It is ass." The wish: **it looks like macOS System
Settings, and it is organised like Android settings.** This replaces the 15 categories and the
rows of buttons at the top of each page ("switchboards") in the older plans.

State today: 11 of the 15 pages are a placeholder with one or two technical buttons ("Refresh Network Devices
(nmcli)", "Inspect Disk Usage (df -h)") that print the answer of a terminal command. Only Apps and
Local AI & Search are real pages. The desktop's own COSMIC Settings, which is also in the menu, has
working pages for nearly all of it.

### Look (macOS)

- Sidebar: search field on top, then the user's picture and name, then the entries in small groups
  with a gap between them. Each entry has a coloured square icon. The chosen one gets a quiet grey
  or gold background, not a bright pill.
- Right side: a title, then boxes with rounded corners. Each row has the name on the left and its
  control or current value on the right.
- White text. Colour only for icons, switches and the chosen entry.
- Glass, like the rest of the desktop: the blurred wallpaper shows through the sidebar, the page and
  the boxes. No solid grey areas.

### Structure (Android)

- A few broad entries. A click shows its list on the right; a row with an arrow opens the next
  page, with a back arrow and the path on top ("Connections > Wi-Fi").
- Rows show their current value without a click ("Wi-Fi: Home", "Ethernet: connected").
- Things the PC does not have are not shown (battery, NFC, mobile network, touchpad).
- Search finds every row on every page and jumps to it.
- Nothing on any page names a terminal command or a program behind it.

The owner's rule: **everything about connectivity is in Connections, and Wi-Fi is one page among
equals.** The same goes for every section:

- Every setting has exactly one place. No setting in two sections, no two sections with nearly the
  same name.
- The parts of a section are equal rows in one list on the right. None gets its own place in the
  sidebar.
- 12 sections, all visible without scrolling.

| Section | Pages inside |
| --- | --- |
| **Connections** | Wi-Fi, Bluetooth, Ethernet, Mobile network, Hotspot, VPN, NFC, Phone link, Proxy and private DNS, Airplane mode |
| **Devices** | Mouse, Touchpad, Keyboard, Printers and scanners, Game controllers, Drawing tablets, special devices (QMK keyboards, VR) |
| **Display** | Brightness, Night light, Resolution, Text and icon size, Several screens |
| **Sound** | Volume, Output, Input, Volume per app, System sounds |
| **Notifications** | Do not disturb, Per app, The Hub |
| **Personalisation** | Wallpaper, Light or dark, Accent colour, Glass, Icons and fonts, Start menu, Panel, Corner panel, Windows and workspaces |
| **Apps** | All apps, Default apps, Start with the PC, Run in the background, Windows apps |
| **Security and privacy** | App permissions, Camera and microphone, Location, Lock screen, Firewall |
| **Accounts** | Your account, Other people, Parental controls, Cloud accounts |
| **AI and search** | Assistant, Download AI, Internet use, File search |
| **Accessibility** | Magnifier, High contrast, Screen keyboard, Hearing, Voice typing |
| **System** | Power and sleep, Storage, Language and region, Date and time, Software update, Backup, Go back to an earlier version, Reset, About this PC |

### Extensions

Extensions add pages for special devices (earbuds, custom keyboards, gaming mice, VR headsets). They
have their own part at the bottom of the sidebar, under the title "Extensions".

- [x] Right-click on one: Open, Turn off, Show in Store, Remove.
- [x] "Remove" button on the extension's own page too, for touch screens and people who do not
      right-click.
- [x] Adding happens only in the Store (the owner's choice). Settings has no "Add" button. The Store
      has a category "Extensions for Settings" that shows what is installed (with "Remove") and what
      can be added (with "Get").
- [x] With no extension installed, the title "Extensions" is not shown in the sidebar.
- [x] After removing: "Earbuds removed" with "Undo" for a few seconds. The settings are deleted only
      after that.
- [x] When such a device is connected, a notification offers its extension once and opens it in the
      Store. Never install it unasked.
- [x] Today the four extensions are one program that always runs (`ultima-ext-tier-a`). Split it, so
      each can be installed and removed, and only runs while its page is open.
- [x] Printers and scanners is not an extension: it goes to Devices. Cloud sync, phone link, parental
      controls and remote help are not extensions either: they go to Accounts, Connections and System.

Clickable sketch: `docs/sketches/settings.html`.

Sources for the structure: Android's own settings (AOSP `top_level_settings.xml`,
`network_provider_internet.xml`, `connected_devices.xml`) and Samsung's "Connections".

### How to build it

- [x] Fork `cosmic-settings` (GPL-3.0, like the other forks), at the version that belongs to the
      COSMIC in the image. It already has working pages for Wi-Fi, Ethernet, VPN, Bluetooth, screens,
      sound, power, mouse, touchpad, keyboard, wallpaper, style, panel, default apps, startup apps,
      users, language, date, accessibility and system information. Do not write these again.
- [x] New sidebar, structure, back arrow and path, as above.
- [x] Move in our own pages: Apps, AI and search, Start menu, The Hub, the device extensions
      (see "Extensions" above).
- [x] Write what is missing: Hotspot, Storage, Security and privacy, Updates and backup.
- [x] One Settings app only. Hide COSMIC Settings, but keep the command `cosmic-settings <page>`
      working, because the desktop and other apps call it. It opens the matching page of ours.
- [ ] (Needs the Gigabyte.) Light enough for the weak PC: opens within 3 seconds on the Gigabyte, and a page never waits
      for a slow answer before it appears.
- [x] The current page says "gold accent", but the desktop is light blue. Likely cause: gold is only
      set in the theme's recipe (`CosmicTheme.Dark.Builder`), not in the finished theme that apps read
      (`CosmicTheme.Dark`). The glass switch `is_frosted` also has an old name; COSMIC now has
      `frosted_windows`, `frosted_panel`, `frosted_applets` and others. Fix both.

## 9. Apps: one of each, and no "COSMIC" in the names

The owner on 2026-12-22: two usage monitors are redundant, use the COSMIC one; no app keeps "COSMIC"
in its name. Checked against the list of apps inside the current ISO.

- [x] Install `cosmic-monitor` (1.12.0 is in Fedora; it is not in the ISO today) and remove
      `gnome-system-monitor`. "System Monitor" and "GNOME System Monitor" are the same program with
      two menu entries.
- [x] The Start menu ignores `OnlyShowIn` and `NotShowIn` in the app files, so it shows entries that
      are meant for other desktops. That caused the double entry. Obey both, in the menu and search.
- [x] New names, in the menu, the window titles and the About pages:

| Today | New |
| --- | --- |
| COSMIC Terminal | Terminal |
| COSMIC Text Editor | Text Editor |
| COSMIC Screenshot | Screenshot |
| COSMIC System Monitor | System Monitor |
| COSMIC Settings | gone, part of Settings (section 8) |

- [x] Search the visible texts of all apps and the first start for "COSMIC". The credits and licences
      on the About pages keep the original names and authors: the licence requires that.

Suggested, not yet decided by the owner:

- [x] Hide "Qt6 Settings" (technical, nobody needs it).
- [x] Show "NVIDIA X Server Settings" only on PCs with an NVIDIA card.
- [x] "Print Settings" and "Parental Controls" leave the menu, once Settings has these pages.

## 10. Proto-link: one phone app instead of KDE Connect

The owner already had a phone app: **Homebound** (repository `paralelreverse/homebound`, public since
2026-12-23), an Android app and a Flatpak that back a phone up to the PC. Decided on 2026-12-23: it gets the
KDE Connect features, is now called **Proto-link** ("the app that unites all of your devices"), and is part of the system. The ids stay
`io.github.homebound.Homebound` (Flatpak) and `io.github.homebound` (Android).

Version 1.2.0 (pull request 3 there) has: text messages, notifications with replies, calls, files both ways,
clipboard, links, music, battery, find my phone, automatic backup and restore. One pairing, one icon. It works
while the phone is locked and needs no debugging mode.

### To do for the image, when the app is finished

- [x] Take the Flatpak from Homebound's Releases page, with a fixed version and its SHA256. Install it into the
      image, so it is there without internet and the first start does not wait for it.
- [x] Its base (`org.gnome.Platform` 50) is large. Measure what it adds to the ISO and to the installed system.
      Bottles is installed as a normal package today; if it moves to a Flatpak too, both share that base.
- [x] Remove `kde-connect` (three icons, about 70 MB of memory) and `scrcpy` from the Containerfile, and the
      phone parts of `ultima-ext-tier-a`.
- [ ] (The firewall is done; the hint is still in the app.) Open TCP 47800 and UDP 47801 in the firewall for home networks only. The app must not tell people to type
      `sudo ufw` commands; hide that hint on ProtOS.
- [ ] (Settings is done; the QR code waits for the first public release of the phone app.) Settings > Connections > Phone link opens the app. A small QR code in the first-start wizard leads to the
      phone app.
- [ ] (Needs a real phone.) It starts at login only after a phone is paired. Measure its memory on the 4 GB PC.
- [ ] (Needs a real phone.) Check on COSMIC: pop-ups through The Hub (with buttons), the clipboard, the glass look.
- [ ] Later: the phone as a drive in Files; the phone as touchpad and remote.

### Limits, told in the app

- The screens of phone apps cannot be used while the phone is locked. Android gives that only to apps built into
  the phone (`COMPANION_DEVICE_APP_STREAMING` is `systemOnly`).
- A backup holds files, photos, messages, contacts, calls, calendar and app files. Not the data inside apps,
  logins or bank apps.
- Encrypted chat messages (RCS) and one-time codes can be missing: Android hides them.
- No iPhone app.

### Later idea: watches and bands

The owner's idea: bring smart watches and equipment to the PC through Gadgetbridge. It is AGPL-3.0 and very
large, so start by reading its exported data next to it instead of merging the code.
