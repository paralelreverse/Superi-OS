# Ultima Player (fork of cosmic-player)

App ID `org.ultima.Player`, display name "Ultima Player". The binary stays `cosmic-player`, as
`ultima-media-core::build_player_jump_args` expects. Ultima code lives in `src/ultima/`;
upstream files only call into it, which keeps `git subtree pull` easy.

| Feature | Where |
|---|---|
| VA-API decoders get a rank above software ones (`GST_PLUGIN_FEATURE_RANK`, `ULTIMA_PLAYER_SOFTWARE_DECODE=1` opts out) | `src/ultima/media_info.rs` |
| Title `filename — 1080p · 24fps · Hardware Accelerated VA-API` | `media_info.rs`, `App::update_title` |
| Live ASR caption overlay, `Subtitles/ASR ON/OFF` toggle | `mod.rs`, `timeline.rs` |
| Clickable event markers above the seek bar, Prev Chapter | `mod.rs` |
| "TIMELINE EVENTS & CHAPTERS" thumbnail strip (wide window) or event chips (compact window) | `mod.rs` |
| Tag Video (writes `user.ultima.tags`, tells `org.ultima.Search.SetTags`) | `sources.rs` |
| Export Clip (current chapter → WebM, VP8 + Opus) | `clip.rs` |
| `org.ultima.AppAutomation` on `org.ultima.Player`, path `/org/ultima/AppAutomation` | `automation.rs` |
| `--start-sec N` | `src/argparse.rs` |

## Where captions and events come from
1. xattrs `user.ultima.transcript` (lines like `[00:14 - 00:26] text`, or JSON `[{"start","end","text"}]`),
   then `user.ultima.events` or `user.ultima.chapters` (lines like `0:12 Singing`, or JSON `[{"start","label"}]`).
2. Otherwise the indexer's `$XDG_DATA_HOME/ultima/search/search.db`, opened read-only:
   `audio_transcript` chunks become captions, and `video_scene` chunks become events.
   Only chunks that have a `start_sec` are used.

If neither source has anything, the player shows no captions, markers or strip.

## Packaging
Install `res/org.ultima.Player.{desktop,metainfo.xml,thumbnailer}` and
`res/icons/hicolor/scalable/apps/org.ultima.Player.svg` (`just install` does this).
The upstream `com.system76.CosmicPlayer.*` files stay untouched for subtree merges.
