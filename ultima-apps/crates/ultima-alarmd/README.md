# ultima-alarmd

The systemd user daemon that stores and rings Ultima Clock's alarms, so they ring even
when the Clock window is closed. Ultima Clock (`ultima-apps/forks/cosmic-ext-clock`) is a
client of it, and so is Ultima Assistant's `alarm_timer` tool.

- Bus name `org.ultima.Alarms`, object `/org/ultima/Alarms`, interface `org.ultima.Alarms`, on the session bus.
- Store: `~/.local/share/ultima/alarms.json` (written atomically; the older bare-array format still loads).
- When something rings, the daemon plays a sound in a loop (`pw-play`, `paplay` or `aplay`), shows a critical notification with Snooze and Dismiss buttons, and emits `RingingChanged`. An alarm nobody answers stops after 10 minutes.
- An alarm missed by up to 15 minutes still rings. This covers a daemon restart, or a PC that resumed late. One-shot alarms (no weekdays) turn themselves off after ringing.

## Waking the PC from suspend

**This works without root.** The daemon arms an absolute `timerfd` on `CLOCK_REALTIME_ALARM` for the next alarm. The kernel programs the RTC from it, so the PC resumes when the alarm is due. That clock needs `CAP_WAKE_ALARM`. Since systemd 254, `pam_systemd` puts `CAP_WAKE_ALARM` in the ambient capability set of the user manager (`user@.service`) for regular users with a local seat. The unit takes it with `AmbientCapabilities=CAP_WAKE_ALARM`. Fedora 45 ships a newer systemd.

A systemd user timer with `WakeSystem=true` was the other option. It does not help, because `systemd.timer(5)` documents that `WakeSystem=` only works in the system manager.

Limits:

- If the user manager lacks the capability, the unit fails with status 218 (`CAPABILITIES`). This happens for accounts whose UID systemd does not count as a regular user, such as some SSSD/AD accounts with very high UIDs. Fix it by removing the `AmbientCapabilities=` line with a drop-in. When the daemon runs without the capability, it falls back to `CLOCK_REALTIME`: alarms still ring on time while the PC is awake, and right after it resumes, but they cannot wake it. The `WakeSupported` property reports which case applies.
- The hardware must support RTC wake. Almost all PCs do.
- Waking works from suspend (S3 or s2idle). Hibernate and power-off depend on firmware support for RTC wake from S4/S5, which is not tested.
- Each alarm has `wake_system` (default `true`). Alarms with `wake_system: false`, and ring timeouts, use a separate plain `CLOCK_REALTIME` timer and never wake the PC. Timers started with `StartTimer` do wake it.

## D-Bus interface

Data crosses the bus as JSON strings, so fields can be added without changing signatures.

| Member | Signature | Notes |
|---|---|---|
| `ListAlarms()` | `→ s` | JSON array of alarm objects (below), each with `next_fire` and `snoozed_until` (Unix seconds or `null`). |
| `AddAlarm(alarm_json)` | `s → s` | Creates an alarm. `id` is ignored. Returns the new id. Invalid input returns `InvalidArgs`. |
| `SetAlarm(label, hour, minute, repeat_weekdays)` | `suuau → s` | Short form of `AddAlarm` for scripts and the Assistant. |
| `UpdateAlarm(alarm_json)` | `s → b` | Replaces the alarm with the same `id`. Clears its snooze and stops it ringing. |
| `RemoveAlarm(id)` | `s → b` | |
| `SetEnabled(id, enabled)` | `sb → b` | |
| `Snooze(id)` | `s → b` | Silences a ringing alarm. It rings again after `snooze_minutes`. |
| `Dismiss(id)` | `s → b` | Stops a ringing alarm or timer and cancels a pending snooze. |
| `ListRinging()` | `→ s` | JSON array of ringing items: `{kind: "alarm"\|"timer", id, label, time, since, snooze_minutes, ringtone}`. |
| `NextAlarm()` | `→ s` | `{id, label, at, in_seconds}` or `null`. |
| `StartTimer(label, seconds)` | `su → s` | Countdown held by the daemon, up to 7 days. Returns its id. |
| `CancelTimer(id)` | `s → b` | |
| `ListTimers()` | `→ s` | `[{id, label, duration_secs, ends_at}]`. |
| `WakeSupported` | property `b` | `true` when alarms can wake the PC. |
| `Version` | property `s` | |
| `AlarmsChanged` | signal | The alarm list or a snooze changed. Re-read `ListAlarms`. |
| `TimersChanged` | signal | |
| `RingingChanged(ringing_json)` | signal `s` | Same JSON as `ListRinging`. |

Alarm object:

```json
{
  "id": "alarm-3",
  "label": "Morning run",
  "hour": 6, "minute": 30,
  "repeat_weekdays": [1, 2, 3, 4, 5],
  "enabled": true,
  "snooze_enabled": true, "snooze_minutes": 5,
  "ringtone": "",
  "wake_system": true
}
```

`hour` and `minute` are local wall-clock time. `repeat_weekdays` holds ISO weekdays, 1 = Monday to 7 = Sunday. An empty list means a one-shot alarm. An empty `ringtone` plays the built-in sound.

Try it:

```sh
busctl --user call org.ultima.Alarms /org/ultima/Alarms org.ultima.Alarms SetAlarm suuau "Tea" 16 0 0
busctl --user call org.ultima.Alarms /org/ultima/Alarms org.ultima.Alarms ListAlarms
```

## Files to install

| File | Destination |
|---|---|
| `target/release/ultima-alarmd` | `/usr/bin/ultima-alarmd` |
| `data/ultima-alarmd.service` | `/usr/lib/systemd/user/ultima-alarmd.service` (enable globally: `systemctl --global enable ultima-alarmd.service`) |
| `data/org.ultima.Alarms.service` | `/usr/share/dbus-1/services/org.ultima.Alarms.service` (starts the daemon on first use) |
