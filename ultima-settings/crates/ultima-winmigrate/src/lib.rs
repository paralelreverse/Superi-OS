//! Phase 6 Windows dual-boot BitLocker/NTFS pre-flight switcher and
//! non-destructive (copy-only) Windows profile & bookmark migrator.
//!
//! Safety guarantees:
//! - Never shrinks, reformats, or modifies NTFS/EFI partitions.
//! - Never writes to Windows volumes; mounts strictly read-only (`ro`).
//! - Uses one-shot `efibootmgr --bootnext <id>` so Linux remains default boot.
//! - Migration is strictly copy-only with non-clobbering conflict renaming.

pub mod dualboot;
pub mod migrator;
pub mod preflight;

use thiserror::Error;

#[derive(Debug, Error)]
pub enum WinMigrateError {
    #[error("No Windows EFI boot entry found in efibootmgr output")]
    NoWindowsBootEntry,
    #[error("Operation refused: explicit user confirmation is required")]
    ConfirmationRequired,
    #[error("Windows profile `{0}` not found")]
    ProfileNotFound(String),
    #[error("Invalid path or unsafe profile name: {0}")]
    InvalidPath(String),
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("JSON parse/serialize error: {0}")]
    Json(#[from] serde_json::Error),
}
