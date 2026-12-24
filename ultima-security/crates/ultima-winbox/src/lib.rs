//! `ultima-winbox` runs Windows programs with Wine, each closed into a `bwrap` box of its own that
//! sees neither the person's files nor the internet unless Settings allow it.

pub mod dosdevices;
pub mod policy;
pub mod programs;
