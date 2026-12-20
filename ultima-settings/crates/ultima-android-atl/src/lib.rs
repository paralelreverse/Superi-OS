//! Phase 6 container-free Android app support via Android Translation Layer (`ATL`).
//!
//! No Waydroid/LXC container is ever created. APKs are parsed in pure Rust
//! (ZIP central directory + Android Binary XML `AXML`), classified by ABI and
//! permission buckets, and launched inside a deny-by-default `bubblewrap`
//! sandbox under a per-app `systemd` user scope (`app-ultima-atl-*`).

pub mod axml;
pub mod launcher;
pub mod permissions;
pub mod registry;
pub mod zip_reader;

use thiserror::Error;

#[derive(Debug, Error)]
pub enum AtlError {
    #[error("Invalid APK archive: {0}")]
    InvalidZip(String),
    #[error("Entry `{0}` not found inside APK")]
    EntryNotFound(String),
    #[error("Invalid Android Binary XML (AXML): {0}")]
    InvalidAxml(String),
    #[error("Invalid Android package id `{0}`")]
    InvalidPackageId(String),
    #[error("Android Translation Layer runtime is not ready: {0}")]
    RuntimeUnavailable(String),
    #[error("App `{0}` is not installed")]
    AppNotInstalled(String),
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("JSON error: {0}")]
    Json(#[from] serde_json::Error),
}
