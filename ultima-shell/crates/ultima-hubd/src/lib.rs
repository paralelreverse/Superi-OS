//! Universal Semantic Notification Hub daemon (`ultima-hubd`).
//! Replaces stock notification daemon via `org.freedesktop.Notifications`, persists
//! history, ranks via `ultima-ai`'s `org.ultima.AI.RankNotification` (with instant
//! deterministic fallback), decays completed/aged alerts into `EARLIER`, bridges
//! Bottles/Wine alerts, and syncs `FUTURE` events & 1-click `Confirm` with EDS.

pub mod capture;
pub mod eds_sync;
pub mod persistence;
pub mod ranker;
pub mod service;
