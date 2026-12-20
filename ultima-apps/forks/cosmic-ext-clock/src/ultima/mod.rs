// SPDX-License-Identifier: GPL-3.0-only

//! Ultima additions to the Clock: the `ultima-alarmd` client and the
//! `org.ultima.AppAutomation` server. Upstream files only call into this module.

pub mod alarmd;
pub mod automation;

/// Ultima Clock's app ID (desktop file, D-Bus name, cosmic-config).
pub const APP_ID: &str = "org.ultima.Clock";
