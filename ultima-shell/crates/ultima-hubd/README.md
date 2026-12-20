# ultima-hubd: The Hub's notification daemon

`ultima-hubd` serves two D-Bus interfaces on the session bus:

- `org.freedesktop.Notifications` (spec 1.2) at `/org/freedesktop/Notifications`. It
  captures every notification sent this way: desktop apps, Flatpak apps (directly or
  through the notification portal), browsers, and Windows apps in Bottles.
- `org.ultima.Hub` at `/org/ultima/Hub`, for the panel applet (`ultima-applet-hub`) and
  the Control Dashboard's DND toggle.

## Coexisting with cosmic-notifications

Only one program can own `org.freedesktop.Notifications`. COSMIC's own daemon,
`cosmic-notifications`, is started by `cosmic-session`. The session restarts it every
time it exits, with no limit, and has no setting to turn it off. If both daemons try
to own the name, one of them restarts forever.

Ultima takes the session's slot instead of fighting for the name:

1. **Image build (in `ultima-image`).** Move `/usr/bin/cosmic-notifications` to
   `/usr/libexec/ultima/cosmic-notifications.upstream`. Install
   [`data/cosmic-notifications-launcher`](data/cosmic-notifications-launcher) as
   `/usr/bin/cosmic-notifications`.
2. **At login,** cosmic-session runs the launcher. The launcher runs `ultima-hubd`, so
   the session starts and supervises The Hub at the moment it would have started
   COSMIC's daemon. There is no start-up race.
3. **Fallbacks.** The launcher runs COSMIC's original daemon instead when any of these
   is true:
   - The user opted out by creating `~/.config/ultima/hub/use-cosmic-notifications`.
   - `ultima-hubd` is missing.
   - `ultima-hubd` was started 5 times within 2 minutes, which means it keeps exiting.
     A marker in `$XDG_RUNTIME_DIR` keeps COSMIC's daemon for the rest of that login.
4. **In the daemon,** `ultima-hubd` asks for both bus names with `ReplaceExisting` and
   without `DoNotQueue`. If another program holds a name, The Hub waits in the bus
   queue and takes over when that program exits. It neither fails nor restarts. The
   snapshot reports `capture_active`, and the drawer says so while The Hub is waiting.
   If The Hub takes over `org.ultima.Hub` from another instance, it reloads the history
   from disk.

`data/ultima-hubd.service` is for non-COSMIC sessions only. Do not enable it globally
on COSMIC (`systemctl --global enable`), or two copies compete for the names.

The panel must not include `com.system76.CosmicAppletNotifications`. That applet talks
to `cosmic-notifications` over a private socket. Ultima's panel layouts already use
`org.ultima.Shell.Hub` instead.

## What a notification goes through

1. `Notify` reads the hints: `urgency`, `category`, `desktop-entry`, `image-path`,
   `sender-pid`, `resident`, `transient` and `x-kde-reply-placeholder-text`. It also
   reads the actions; `inline-reply` turns on Reply. Body markup becomes plain text.
2. It works out where the notification came from, using the sender's cgroup
   (`app-flatpak-<id>`), its process name (`*.exe`, `wine`) and the installed Flatpak
   exports. The result is native, Flatpak, browser or Bottles/Wine.
3. It ranks the notification at once with rules that use those hints. Calls are Live,
   chat and mail are Messages, device and network notices are System, and everything
   else is a Passive alert. Critical urgency puts the item in NOW. The id goes back to
   the app straight away.
4. It asks `org.ultima.AI.RankNotification`, with a 1.5-second timeout. A reply refines
   the score in the background. Hints the app set explicitly keep their class.
5. `NOW · TODAY` versus `EARLIER` depends on the decayed score, not on the clock alone.
   Replied, confirmed and acted-on items move to EARLIER. Nothing from a previous day
   stays in NOW.

## The FUTURE timeline and Confirm

- **Reading.** Every 60 seconds, and right after each Confirm, the daemon reads every
  enabled and selected calendar from Evolution Data Server: the `Sources5` registry,
  then `Calendar8`'s `OpenCalendar` and `GetObjectList`. It shows the next 30 days.
  Repeating events with simple daily, weekly, monthly or yearly rules are included.
- **Confirm** turns the proposal ("let's meet at 8", "call tomorrow at 9:30am",
  "lunch on friday at 12:15") into a one-hour event. It goes to EDS's `system-calendar`
  through `CreateObjects`. If EDS does not answer, the event goes to
  `~/.local/share/ultima/hub/future-outbox.ics` and still shows in FUTURE. The next
  sync moves it into EDS.
- **Limitations.** `TZID=` times are read as local time. `BYDAY` and `EXDATE` are not
  expanded.

## `org.ultima.Hub` methods

| Method | Purpose |
|---|---|
| `GetSnapshot() → s` | JSON `HubSnapshot` (counts, future, now_today, earlier, revision, capture_active, eds_online) |
| `GetRevision() → t` | Changes whenever the snapshot would; the applet polls this cheaply |
| `ReplyNotification(u id, s text) → b` | Emits `NotificationReplied`; only for apps that offered `inline-reply` |
| `InvokeAction(u id, s key) → b` | Emits `ActionInvoked`; `default` is the card itself |
| `ConfirmCalendarEvent(u id) → b` | Writes the proposal to EDS, or to the outbox |
| `DismissNotification(u id) → b` | Emits `NotificationClosed(id, 2)` |
| `ClearEarlier() → u` | Dismisses everything in EARLIER |
| `SetDnd(b)`, `GetDnd() → b` | Do Not Disturb: banners only for critical items |
| `NotifyBottlesBridge(s bottle, s app, s summary, s body) → u` | For Windows apps that cannot reach D-Bus |

Windows apps can also drop JSON files (`{bottle, app_name, summary, body}`, at most
64 KiB) into `~/.local/share/ultima/hub/bridge-inbox/`.

## Files

- `~/.local/share/ultima/hub/notifications.json`: the history. Writes are atomic. It
  keeps at most 400 items, and dismissed items are deleted after 7 days.
- `~/.local/share/ultima/hub/future-outbox.ics`: confirmed events waiting for EDS.
- `data/`: the launcher and the systemd unit. The applet's `.desktop` file, metainfo
  and icon are in `../ultima-applet-hub/data/`.
