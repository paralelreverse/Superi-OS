# Next ISO

What goes into the ISO after `8457d706` (Actions run 51053734828). Nothing here is built yet.
The next build waits for the owner's test on the weak PC below, so its findings go into the same ISO.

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

- [ ] Render the three sounds to small audio files. Nothing has to follow the loading any more, so
      the tune program and its sample pack stay out of the image.
- [ ] No password: the login sound follows the chord 2.0 seconds after it starts, as one sound.
      With a password: chord, silence, then the login sound after logging in.
- [ ] A late sound is worse than none. If the sound card is not ready within about a second of the
      logo, skip the first note.
- [ ] Never delay the start or the login for a sound.
- [ ] A switch in Settings → Sound that turns them off. Respect mute.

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
  (`ultima-enrichd` may use up to 768 MB, `ultima-searchd` 384 MB).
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

- [ ] Black screen after the boot menu: check the size of the kernel's start file (initramfs) and
      leave out drivers that are not needed that early.
- [ ] `fedora-atomic-desktop-mandb-update` (manual pages for the terminal) took 68 s of disk time at
      the first start and 24 s at the second. Turn it off, or run it when the PC is idle.
- [ ] `fedora-atomic-desktop-appstream-cache-refresh` (22 s): run it after login, when idle.
- [ ] `ultima-hibernate-setup` (39 s, first start only): run it after login, when idle.
- [ ] Black and grey screen for about 20 s between the bar and the login screen: keep the boot
      picture until the login screen is ready.

The test script with these limits is on the branch `ci/live-4gb`.

- [ ] Fix what the owner's test finds.
- [ ] Add a 4 GB virtual PC to `build-ultima-iso.yml`, so this size is tested at every build.

## 4. AI as an optional download

Decided by the owner on 2026-12-22. Today the assistant opens but cannot answer: the ISO has no
model (`models.sha256.json` holds a placeholder), no `llama-server`, and nothing that downloads
either. The model stays out of the ISO; people who want AI download it.

- [ ] Put `llama-server` in the image, but only if it is small. Fedora's `whisper-cpp` was removed
      because it pulled in 5 GB of AMD tools; check `llama-cpp` for the same. `ultima-ai-dispatch`
      wants version 1.1.0 or newer.
- [ ] Choose the model, check that its licence allows this, and put its real address, size and
      SHA256 in `models.sha256.json`. Also choose a smaller one for PCs with 4 GB.
- [ ] Settings → Local AI & Search: a "Download AI" button that shows the size first, then progress,
      with cancel, resume and "Remove". It checks free disk space and the SHA256.
- [ ] With little memory, say so before downloading and suggest the smaller model.
- [ ] The download runs outside `ultima-llama-server.service`, which is not allowed online. The
      model goes to `/var/lib/ultima-ai/models`. That service is not enabled today; start it only
      once a model is there, and stop it when it is not used.
- [ ] Without a model, the assistant says that AI is not downloaded yet and links to that button,
      instead of "Local inference service unavailable".

Voice typing and captions need their own engine and model. They are not part of this.

## 5. New name: ProtOS v0.1

Decided by the owner on 2026-12-22. The next ISO is **ProtOS v0.1**, written with that capital O
and S. "Ultima" disappears from everything a person can see.

- [ ] System name (`ultima-image/platform.sh`): `NAME="ProtOS"`, `VERSION="0.1"`,
      `PRETTY_NAME="ProtOS 0.1"`. Keep `ID=fedora` and `VERSION_ID=45`: Fedora's package and
      update tools depend on them.
- [ ] Start: USB menu ("Start ProtOS"), boot menu of installed systems, boot screen.
- [ ] Installer and the live desktop's welcome question ("Install ProtOS").
- [ ] First-start wizard, including the layout that is called "Ultima" there.
- [ ] Settings, notifications, permission questions, app descriptions and help texts.
- [ ] App names: plain, without any prefix (the owner's choice). The 11 in the app menu become
      Files, Music, Photos, Player, Calendar, Clock, Store, Settings, Assistant, Backup & Recovery
      and Welcome. Same for window titles and for the hidden entries (Start Menu, Trash, Task View
      and so on), whose names show up in notifications and in the panel settings.
- [ ] No two apps with the same name in the menu. COSMIC's own Files, Store and Player are already
      hidden; check its Settings, and any Fedora app called Calendar, Clock or Photos.
- [ ] ISO file `protos-0.1-x86_64.iso`, and the USB label in `make-live-iso.sh`. The label is also
      in the start options, so change both together.
- [ ] Update address `ghcr.io/paralelreverse/ultima-atomic-main`. Rename it now, before the first
      signed image is published: installed PCs keep asking the address they were installed with.
      PCs installed from the current ISO need a new installation or one `bootc switch`.
- [ ] Checks that look for the old name: `build-iso.sh`, `test-live-iso.py`, the workflows.
- [ ] README, TESTING and the other docs.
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

- [ ] After the next build, check that the download is an `.iso` and that the test jobs find it.

## 7. Faults found on the Gigabyte GB-BACE-3160

Reported by the owner with photos on 2026-12-22, on the live desktop. The USB stick starts, the
desktop runs, and the installer sees the 250 GB hard drive.

### Start menu (`ultima-applet-start`)

- [ ] Search goes to the bottom, in one row with the power and lock buttons (as in mockup 387). It
      is at the top today.
- [ ] Remove the filter row (Home, Docs, Chat, +) for now.
- [ ] The bottom part takes up nearly half of the menu and is mostly empty. Likely cause: the
      vertical line in that row stretches it. The apps get that space.
- [ ] App names are cut off ("COSMIC Screensh", "COSMIC", "GNOME", "Install"). Show two lines, then
      "...".
- [ ] The scroll bar covers the last column.
- [ ] Only the first 30 apps are shown (`tiles.truncate(30)`), in alphabetical order. Without
      filters the rest could not be reached. Show all.

### Trash button (`ultima-applet-trash`)

- [ ] It opens the home folder. The button calls `cosmic-files trash:///`, but Files only knows
      `cosmic-files --trash`.
- [ ] The icon does not change by itself when the trash fills or is emptied.

### Corner: Control Dashboard (`ultima-applet-control-dashboard`)

- [ ] Nothing opens when it is clicked. Likely cause, to be confirmed in a virtual PC: at start and
      at every click it waits for `bluetoothctl`, `nmcli`, `wpctl` and `playerctl` on the thread
      that draws the window. `bluetoothctl` can wait forever on a PC without Bluetooth. Ask in the
      background, with a time limit, and open the panel at once.
- [ ] The panel is always 680 pixels high. Make it fit small screens.
- [ ] The Wi-Fi symbol is a fixed picture. Show the real state: cable, Wi-Fi with strength, or not
      connected, and follow changes within a few seconds.
- [ ] The volume and battery symbols are fixed pictures too. Same fix.

### Installer

- [ ] It looks stuck: "layers needed: 266 (9.4 GB)" does not change for the whole copy, which is
      most of the installation. Show real progress, or at least the time passed and "this can take
      an hour on an old PC".
- [ ] The clock jumped 8 hours ahead during installation, so a wrong time zone was set. Find out if
      the installer guessed it, and make the choice clear.

- [ ] Test all of this by clicking through it in the virtual PC at every ISO build, with a network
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

- [ ] Right-click on one: Open, Turn off, Show in Store, Remove.
- [ ] "Remove" button on the extension's own page too, for touch screens and people who do not
      right-click.
- [ ] Adding happens only in the Store (the owner's choice). Settings has no "Add" button. The Store
      has a category "Extensions for Settings" that shows what is installed (with "Remove") and what
      can be added (with "Get").
- [ ] With no extension installed, the title "Extensions" is not shown in the sidebar.
- [ ] After removing: "Earbuds removed" with "Undo" for a few seconds. The settings are deleted only
      after that.
- [ ] When such a device is connected, a notification offers its extension once and opens it in the
      Store. Never install it unasked.
- [ ] Today the four extensions are one program that always runs (`ultima-ext-tier-a`). Split it, so
      each can be installed and removed, and only runs while its page is open.
- [ ] Printers and scanners is not an extension: it goes to Devices. Cloud sync, phone link, parental
      controls and remote help are not extensions either: they go to Accounts, Connections and System.

Clickable sketch: `docs/sketches/settings.html`.

Sources for the structure: Android's own settings (AOSP `top_level_settings.xml`,
`network_provider_internet.xml`, `connected_devices.xml`) and Samsung's "Connections".

### How to build it

- [ ] Fork `cosmic-settings` (GPL-3.0, like the other forks), at the version that belongs to the
      COSMIC in the image. It already has working pages for Wi-Fi, Ethernet, VPN, Bluetooth, screens,
      sound, power, mouse, touchpad, keyboard, wallpaper, style, panel, default apps, startup apps,
      users, language, date, accessibility and system information. Do not write these again.
- [ ] New sidebar, structure, back arrow and path, as above.
- [ ] Move in our own pages: Apps, AI and search, Start menu, The Hub, the device extensions
      (see "Extensions" above).
- [ ] Write what is missing: Hotspot, Storage, Security and privacy, Updates and backup.
- [ ] One Settings app only. Hide COSMIC Settings, but keep the command `cosmic-settings <page>`
      working, because the desktop and other apps call it. It opens the matching page of ours.
- [ ] Light enough for the weak PC: opens within 3 seconds on the Gigabyte, and a page never waits
      for a slow answer before it appears.
- [ ] The current page says "gold accent", but the desktop is light blue. Likely cause: gold is only
      set in the theme's recipe (`CosmicTheme.Dark.Builder`), not in the finished theme that apps read
      (`CosmicTheme.Dark`). The glass switch `is_frosted` also has an old name; COSMIC now has
      `frosted_windows`, `frosted_panel`, `frosted_applets` and others. Fix both.

## 9. Apps: one of each, and no "COSMIC" in the names

The owner on 2026-12-22: two usage monitors are redundant, use the COSMIC one; no app keeps "COSMIC"
in its name. Checked against the list of apps inside the current ISO.

- [ ] Install `cosmic-monitor` (1.12.0 is in Fedora; it is not in the ISO today) and remove
      `gnome-system-monitor`. "System Monitor" and "GNOME System Monitor" are the same program with
      two menu entries.
- [ ] The Start menu ignores `OnlyShowIn` and `NotShowIn` in the app files, so it shows entries that
      are meant for other desktops. That caused the double entry. Obey both, in the menu and search.
- [ ] New names, in the menu, the window titles and the About pages:

| Today | New |
| --- | --- |
| COSMIC Terminal | Terminal |
| COSMIC Text Editor | Text Editor |
| COSMIC Screenshot | Screenshot |
| COSMIC System Monitor | System Monitor |
| COSMIC Settings | gone, part of Settings (section 8) |

- [ ] Search the visible texts of all apps and the first start for "COSMIC". The credits and licences
      on the About pages keep the original names and authors: the licence requires that.

Suggested, not yet decided by the owner:

- [ ] Hide "Qt6 Settings" (technical, nobody needs it).
- [ ] Show "NVIDIA X Server Settings" only on PCs with an NVIDIA card.
- [ ] "Print Settings" and "Parental Controls" leave the menu, once Settings has these pages.

## 10. One phone app instead of KDE Connect

The owner on 2026-12-22: KDE Connect is one app with three icons, does not fit in and lacks
features. Wanted: one proper app, built on the open-source one, "just like on a Mac". Working name:
**Phone**. It is what Connections > Phone link in Settings opens.

### Base

- `cosmic-ext-orbit/kdeconnect` (GPL-3.0, Rust, made for this desktop, version 0.11.1 of November
  2026). It speaks the KDE Connect language, so the normal KDE Connect app on the phone keeps
  working. It already has pairing, notifications with reply, SMS, calls, contacts, clipboard, sending
  files, browsing the phone's files, battery, media control and find my phone.
- It replaces Fedora's `kde-connect`, its three icons and its KDE background program (about 70 MB of
  memory in the 4 GB test).
- No `scrcpy`: it needs Android's debugging mode, which the owner does not want (2026-12-23). Take it
  out of the image, and the "Wireless scrcpy" switch out of `ultima-ext-tier-a`.

### Wanted

- [ ] One app, one icon, one window with: Overview, Messages, Calls, Notifications, Photos, Files,
      Backup. Plus the battery and quick actions in the corner panel.
- [ ] Setup with a QR code and plain steps. No terminal, no developer settings on the phone.
- [ ] Everything works while the phone is locked and in a pocket: see and answer notifications (also
      from chat apps), text messages, silence a call, photos and files, media control, battery, find
      my phone, send text and files to the phone.
- [ ] **Chats**: at setup, offer the PC versions of the chat apps the person uses (WhatsApp,
      Telegram, Signal) from the Store. They work with the phone locked.
- [ ] **Files**: the phone appears under Devices in Files, also over Wi-Fi.
- [ ] **Backup** to this PC or a USB drive, by itself when the phone is at home and charging. New
      files only. See the table.
- [ ] From outside the home: only through the user's own VPN. No server of ours.
- [ ] The firewall must let the phone in on the home network, and only there.
- [ ] Light: the background part under 30 MB, and not running until a phone is paired.

### Not possible: the screens of phone apps while the phone is locked

Without debugging mode, Android gives this only to apps built into the phone. The permission
(`COMPANION_DEVICE_APP_STREAMING`) is marked `systemOnly` in Android's code. Normal screen sharing
asks on the phone every time and, since Android 15 QPR1, stops when the phone locks. So the app does
not promise it.

### What a backup can hold

| | Backup | Putting it back |
| --- | --- | --- |
| Photos, videos, music, documents, downloads | Yes | Yes |
| WhatsApp photos and its own encrypted chat backup file | Yes, to be tested | Through WhatsApp itself |
| Contacts | Yes | Yes |
| Text messages (SMS, MMS) | Yes | Needs our own phone app |
| Encrypted chat messages in Google Messages (RCS) | Partly; Android 17 hides many | No |
| Call list, calendar, list of installed apps | Needs our own phone app | Needs our own phone app |
| Data inside apps, game progress, logins, bank apps, codes for signing in | No | No |

For the last row, the app says so plainly and points to the phone's own Google backup.

The first version works with the normal KDE Connect app on the phone. An own phone app comes later,
if at all: from 2027 Google wants every developer of Android apps to register.

iPhones: files, clipboard and links only. Apple does not allow the rest.

This is a project of its own, not a small fix. Order: (1) one app and one icon with what the base can
do, (2) Files, (3) Backup of files, contacts and text messages, (4) the rest of the table.
