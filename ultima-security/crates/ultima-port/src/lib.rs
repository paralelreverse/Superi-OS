//! Moving from Windows to ProtOS: what is installed on a Windows partition, whose files are where,
//! and how to go on using both. See `docs/port-app.md`. Nothing here writes to the Windows partition.

pub mod attach;
pub mod awake;
pub mod carry;
pub mod delete;
pub mod files;
pub mod hive;
pub mod link;
pub mod lnk;
pub mod moving;
pub mod programs;
pub mod verdict;
pub mod windows;

use serde::{Deserialize, Serialize};

/// Everything the scan found.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Found {
    pub windows: windows::About,
    pub people: Vec<files::Person>,
    pub elsewhere: Vec<files::Place>,
    pub programs: Vec<programs::Program>,
}

pub fn scan(win: &windows::Windows) -> Found {
    let people = files::people(win);
    let programs = programs::find(win, &people);
    // Some programs live directly on the disk. A folder with a program and other things in it stays in the list.
    let mut elsewhere = files::elsewhere(win);
    elsewhere.retain(|e| !programs.iter().any(|p| windows::is_in(&e.windows_path, &p.folder)));
    Found { windows: win.about(), people, elsewhere, programs }
}
