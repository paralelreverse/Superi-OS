//! `ultima-freezer` — 0% CPU `cgroup v2` background app freezer adapted from
//! `rustybattery`'s `app.slice` design, with smart audio/download exemptions and
//! mandatory pre-sleep thaw defending against `systemd#37590`.

pub mod cgroup;
pub mod focus;
pub mod monitor;
pub mod sound;
