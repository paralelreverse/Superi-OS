# Ultima Clock (fork of cosmic-ext-clock)

Upstream: <https://github.com/cosmic-utils/cosmic-ext-clock> (GPL-3.0-only, see `../LICENSE.md`).
Vendored with `git subtree`; Ultima changes stay small and live in new files where possible:

| Change | Where |
|---|---|
| App ID `org.ultima.Clock`, name "Ultima Clock", binary `ultima-clock` | `src/ultima/mod.rs`, `Cargo.toml` (`[[bin]]`), `src/app.rs`, `src/alerts.rs`, `i18n/en/clock.ftl` |
| Alarms stored and rung by `ultima-alarmd` (`org.ultima.Alarms`); the window mirrors them and rings itself only when the daemon is unavailable | `src/ultima/alarmd.rs`, `src/app/ultima_view.rs` |
| Top pill tabs (Alarms, World Clock, Timer, Stopwatch) instead of the sidebar | `src/app/ultima_view.rs` (`ultima_frame`), `src/app.rs` |
| Mockup 372 details: "Daemon Active · ultima-alarmd", "Fires via background daemon in …", ringtone, next alarm, world-clock chips | `src/app/ultima_view.rs` |
| `org.ultima.AppAutomation` at `/org/ultima/AppAutomation` on bus name `org.ultima.Clock` | `src/ultima/automation.rs` |
| Desktop file, AppStream metainfo, icon | this folder |

Install (into an image root): `just rootdir=/path install-ultima`.

Automation actions (`GetCapabilities` lists them): `clock.show`, `alarms.list`, `alarms.add`,
`alarms.set_enabled`, `alarms.remove` (needs confirmation), `alarms.snooze`, `alarms.dismiss`,
`timer.start`, `stopwatch.start_pause`, `stopwatch.lap`, `stopwatch.reset`.
