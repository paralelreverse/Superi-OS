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

- [ ] Fix what the test finds.
- [ ] Add a 4 GB virtual PC to `build-ultima-iso.yml`, so this size is tested at every build.
