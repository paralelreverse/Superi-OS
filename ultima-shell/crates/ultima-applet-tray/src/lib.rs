//! Shared helpers for separated right-wing and left-wing Ultima panel applets.

use std::fs;
use std::path::PathBuf;

pub fn xdg_trash_files_dir() -> PathBuf {
    dirs::data_local_dir()
        .unwrap_or_else(|| dirs::home_dir().unwrap_or_default().join(".local/share"))
        .join("Trash/files")
}

pub fn count_trash_items() -> usize {
    fs::read_dir(xdg_trash_files_dir())
        .map(|rd| rd.flatten().count())
        .unwrap_or(0)
}
