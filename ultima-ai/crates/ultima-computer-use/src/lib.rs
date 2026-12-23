//! Phase 6 opt-in Visual Computer Use (`ScreenCast` + `libei` fallback).
//!
//! Safety & 8 GB RAM invariants:
//! - OFF by default (`computer_use_enabled = false`).
//! - Strictly 100% local loopback VLM endpoint (`127.0.0.1`/`localhost`/`[::1]`).
//! - Queries the REAL focused window from `cosmic-comp` (`zcosmic_toplevel_info_v1`),
//!   failing closed if focus cannot be verified.
//! - Blocks password managers, Polkit/auth prompts, lock screens, and security settings.
//! - Obtains confirmation via a daemon-owned `libcosmic` dialog subprocess (exit 0 = approved),
//!   never trusting caller-supplied D-Bus booleans.
//! - Executes approved steps through a real XDG Desktop Portal `Request`/`Response` session.

pub mod compositor;
pub mod confirm_ui;
pub mod grounding;
pub mod guard;
pub mod portal;
pub mod readiness;

use thiserror::Error;

#[derive(Debug, Error)]
pub enum ComputerUseError {
    #[error("Visual Computer Use is disabled in Settings")]
    Disabled,
    #[error("Endpoint `{0}` rejected: only local loopback endpoints are allowed")]
    NonLoopbackEndpoint(String),
    #[error("Protected surface blocked ({0}): visual automation refuses to interact with credentials or auth dialogs")]
    ProtectedSurface(String),
    #[error("Explicit user confirmation required before executing step {0}")]
    ConfirmationRequired(u32),
    #[error("Step budget exceeded ({0} > max {1})")]
    StepBudgetExceeded(u32, u32),
    #[error("Coordinate out of normalized [0..1000] range: ({0}, {1})")]
    InvalidCoordinate(u32, u32),
    #[error("Invalid or unparseable VLM action response: {0}")]
    InvalidVlmResponse(String),
    #[error("Unknown key name `{0}`")]
    UnknownKey(String),
    #[error("Confidence {0:.2} below minimum threshold {1:.2}")]
    LowConfidence(f32, f32),
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("JSON error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("HTTP error: {0}")]
    Http(String),
    #[error("Portal/D-Bus error: {0}")]
    Portal(String),
}
