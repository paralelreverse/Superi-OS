# Settings (fork of cosmic-settings, epoch-1.12.0)

App ID `org.ultima.Settings`, display name "Settings". The binary stays `cosmic-settings`, because the
desktop and other apps call `cosmic-settings <page>`; `ultima-settings-app` is a link to it.
It looks like macOS System Settings and is organised like Android's settings: 12 sections in the
sidebar, and everything has exactly one place. The wishes behind it: `docs/next-iso.md`, section 8.

Our code lives in `cosmic-settings/src/protos/`. Upstream pages are not changed.

| What | Where |
|---|---|
| The 12 sections and which page is in which | `tree.rs` |
| Sidebar: search, person, sections, extensions with right-click menu | `sidebar.rs` |
| Which extensions a person has (`~/.config/ultima/extensions.json`, shared with the Store) | `extensions.rs` |
| Current values in the lists ("Wi-Fi: Home") | `values.rs` |
| Pages made of rows: a `load` and an `act` function each | `mod.rs`, `pages/` |
| `cosmic-settings open <page> [row] [title]` | `main.rs`, `SettingsApp::open` |

Things that need the administrator go through `/usr/libexec/ultima/ultima-settings-helper` (pkexec).
Texts say what something does for a person, never which command or service is behind it; a test checks
the page names.
