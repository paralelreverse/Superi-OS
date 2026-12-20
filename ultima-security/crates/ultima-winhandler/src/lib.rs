//! `ultima-winhandler`: 3-step `.exe`/`.msi` handler (W5):
//! 1. Prefer native Linux alternative (Zorin `zorin-exec-guard-app-db` compatible DB, GPL-2.0+).
//! 2. Verified catalog recipe match (SHA-256 or filename pattern).
//! 3. Unknown Windows installer / portable app launched strictly offline via `ultima-winbox`.

pub mod catalog;
pub mod classifier;
pub mod sha256;
pub mod zorin_db;
