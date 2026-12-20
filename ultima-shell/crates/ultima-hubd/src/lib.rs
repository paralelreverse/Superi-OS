//! The Hub's notification daemon (`ultima-hubd`).
//!
//! Owns `org.freedesktop.Notifications` in place of `cosmic-notifications`
//! (see `README.md` in this crate), keeps a persistent history, ranks every
//! notification instantly with hint-aware rules and refines it with `ultima-ai`'s
//! `org.ultima.AI.RankNotification` when that answers in time, decays completed
//! and aged items into `EARLIER`, bridges Bottles/Wine toasts, and keeps the
//! `FUTURE` timeline and 1-click `Confirm` in sync with Evolution Data Server.

pub mod capture;
pub mod eds_client;
pub mod eds_sync;
pub mod persistence;
pub mod ranker;
pub mod service;
