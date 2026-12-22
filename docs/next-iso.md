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
| Installer sees the hard drive | |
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
