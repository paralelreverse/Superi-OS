//! Phase 6 structural theme packs & Niri-inspired `cosmic-comp` GLSL ES 3.00
//! animation shaders for Ultima OS.
//!
//! Writes strictly per-user overrides under `~/.config/cosmic`, managed blocks
//! inside GTK3/GTK4 `gtk.css`, and validated GLSL ES 3.00 fragment shaders so
//! restoring `UltimaDefault` cleanly reverts to the immutable `/usr/share/cosmic`
//! dark frosted-glass defaults (`#D4A853` gold accent, `0px` active border).

pub mod apply;
pub mod packs;
pub mod shaders;

use thiserror::Error;

#[derive(Debug, Error)]
pub enum ThemerError {
    #[error("Unknown theme pack id: {0}")]
    UnknownPack(String),
    #[error("Unknown shader preset id: {0}")]
    UnknownShader(String),
    #[error("Invalid GLSL shader `{name}`: {reason}")]
    InvalidShader { name: String, reason: String },
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("JSON serialization error: {0}")]
    Json(#[from] serde_json::Error),
}
