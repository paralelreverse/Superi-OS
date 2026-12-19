//! `ultima-perm-guard` — 3-state Microphone & Camera hardware capture guard
//! (with `cosmic-comp#2856` stale toplevel defense & 1.5s Alt-Tab debounce)
//! plus live `nftables` `socket cgroupv2` per-app network kill switch.

pub mod enforcer;
pub mod mic_cam;
pub mod network_kill;
