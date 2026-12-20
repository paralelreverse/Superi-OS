// SPDX-License-Identifier: GPL-3.0-only

//! Ultima OS additions to the upstream calendar, kept apart from upstream code so
//! `git subtree pull` stays easy:
//!
//! - [`eds`]: Evolution Data Server as the store (used by `shared/storage/repo.rs`).
//! - [`schedule`]: the "Today & Tomorrow" panel and the Agenda view.
//! - [`automation`]: the `org.ultima.AppAutomation` D-Bus service.

pub mod automation;
pub mod eds;
pub mod schedule;

use std::sync::Arc;

pub const APP_ID: &str = "org.ultima.Calendar";

/// How often EDS is checked for changes made by other apps (The Hub, the clock
/// popover, the Assistant, Evolution, online accounts).
pub const EDS_RELOAD_INTERVAL: std::time::Duration = std::time::Duration::from_secs(15);

#[derive(Debug, Clone)]
pub enum UltimaMessage {
    EdsTick,
    EdsLoaded(u64, Result<Arc<eds::Load>, String>),
    Automation(automation::Command),
}
