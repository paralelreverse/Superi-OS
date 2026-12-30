//! Android apps on ProtOS: each one has a folder, a box and a window of its own.
//!
//! What is inside the box is `ultima-android`; this program stands outside, builds the box, and does
//! the few things that the app may not do itself: play sound, show a notification, open a web page.

pub mod apps;
pub mod catalog;
pub mod sandbox;
