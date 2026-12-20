# Ultima Music

`org.ultima.Music`, a libcosmic app (mockup 374 in `docs/ui-mockups.md`).

- **Library sidebar** (210px, gold bar on the active item): search, Now Playing, Albums,
  Artists, Playlists, Local Audio, Recent Playlists and a mini now-playing footer.
- **Now Playing card**: album art (embedded or `cover.jpg`/`folder.jpg`), title, artist ·
  album, seek bar, shuffle / previous / gold play-pause / next / repeat, volume.
- **Lyrics & Spoken Transcript** panel, synced to playback. Sources, best first: a sidecar
  `.lrc`, synced lyrics in the tags, a Phase 4 transcript in the `user.ultima.transcript`
  (or `user.ultima.lyrics`) xattr, plain lyrics in the tags. Click a line to jump there.
- **Playback**: GStreamer `playbin` (audio only).
- **MPRIS2**: published as `org.mpris.MediaPlayer2.ultima_music`, so the Control Dashboard,
  `playerctl` and media keys control it.
- **`org.ultima.AppAutomation`** on bus name `org.ultima.Music`, path `/org/ultima/Music`.
  `GetCapabilities` lists the actions (`play`, `seek`, `open_file`, `play_album`,
  `get_now_playing`, …).
- **Command line**: `ultima-music [--start-sec N] FILE`, the form
  `ultima_media_core::build_player_jump_args` emits. A second launch hands the file to the
  running window over `org.ultima.AppAutomation`.

Library roots: the XDG Music folder (Albums/Artists) plus Downloads and `~/Recordings`
(Local Audio only). Playlists: `.m3u`/`.m3u8` found there, and ones saved from the queue in
`$XDG_DATA_HOME/ultima-music/playlists/`.

Desktop file, AppStream metainfo and icon are in `data/`.

## Transcript xattr format

`ultima-enrichd`'s line format (`[00:14 - 00:26] text`), a JSON array of
`{"start": s, "end": s, "text": "…"}` (or `{"segments": [...]}`), or LRC.
