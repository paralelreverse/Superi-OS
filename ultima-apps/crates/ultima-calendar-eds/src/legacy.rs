//! One-time move of the shell's old private calendar file into EDS.
//!
//! Before this crate talked to EDS, The Hub and the clock popover kept events in
//! `$XDG_DATA_HOME/ultima/calendar/ultima-eds.ics`. [`import_once`] copies those
//! events into the Personal EDS calendar and leaves a marker next to the file, so
//! events deleted later are not brought back.

use std::path::PathBuf;

use crate::client::{EdsClient, Result};
use crate::SYSTEM_CALENDAR_UID;

/// `$XDG_DATA_HOME/ultima/calendar/ultima-eds.ics` (`~/.local/share/...` by default).
pub fn legacy_store_path() -> Option<PathBuf> {
    let data = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share")))?;
    Some(data.join("ultima/calendar/ultima-eds.ics"))
}

fn marker_path(store: &std::path::Path) -> PathBuf {
    store.with_extension("ics.imported-to-eds")
}

/// Import the legacy file once. Returns the number of events imported (0 when there
/// is nothing to do).
pub async fn import_once(client: &EdsClient) -> Result<usize> {
    let Some(store) = legacy_store_path() else {
        return Ok(0);
    };
    let marker = marker_path(&store);
    if marker.exists() {
        return Ok(0);
    }
    let Ok(text) = std::fs::read_to_string(&store) else {
        return Ok(0);
    };
    let count = client.import_ics(SYSTEM_CALENDAR_UID, &text).await?;
    if let Err(err) = std::fs::write(&marker, b"") {
        tracing::warn!("could not write {}: {err}", marker.display());
    }
    Ok(count)
}
