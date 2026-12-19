//! `ultima-alarmd`: the persistent systemd user daemon (`org.ultima.Alarms`) that stores
//! and rings Ultima Clock's alarms, so they fire even when the Clock window is closed,
//! and wakes the PC from suspend for them when it can. See `README.md` for the D-Bus
//! interface.

pub mod engine;
pub mod model;
pub mod ringer;
pub mod wake;

pub const BUS_NAME: &str = "org.ultima.Alarms";
pub const OBJECT_PATH: &str = "/org/ultima/Alarms";
pub const INTERFACE: &str = "org.ultima.Alarms";
/// Desktop ID of the Clock app, used for notification hints.
pub const CLOCK_APP_ID: &str = "org.ultima.Clock";
