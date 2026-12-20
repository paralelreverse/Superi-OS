//! Real COSMIC compositor focus reader via `zcosmic_toplevel_info_v1` (version 1).
//!
//! Fails closed (`Err(ComputerUseError::ProtectedSurface(...))`) whenever Wayland is
//! unavailable, `cosmic-comp` does not advertise `zcosmic_toplevel_info_v1`, or no
//! activated toplevel window can be confirmed.

use crate::ComputerUseError;
use cosmic_protocols::toplevel_info::v1::client::{
    zcosmic_toplevel_handle_v1::{self, ZcosmicToplevelHandleV1},
    zcosmic_toplevel_info_v1::{self, ZcosmicToplevelInfoV1},
};
use std::collections::HashMap;
use wayland_client::{
    event_created_child,
    globals::{registry_queue_init, GlobalListContents},
    protocol::wl_registry::WlRegistry,
    Connection, Dispatch, Proxy, QueueHandle,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FocusedWindow {
    pub app_id: String,
    pub title: String,
}

#[derive(Default)]
struct HandleState {
    app_id: String,
    title: String,
    activated: bool,
}

#[derive(Default)]
struct ToplevelCollector {
    handles: HashMap<wayland_client::backend::ObjectId, HandleState>,
    finished: bool,
}

/// Checks whether a little-endian `u32` array from `zcosmic_toplevel_handle_v1::state`
/// contains `state::activated` (`2`).
pub fn parse_toplevel_states_activated(raw: &[u8]) -> bool {
    raw.chunks_exact(4).any(|chunk| {
        u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]) == 2
    })
}

impl Dispatch<WlRegistry, GlobalListContents> for ToplevelCollector {
    fn event(
        _state: &mut Self,
        _proxy: &WlRegistry,
        _event: wayland_client::protocol::wl_registry::Event,
        _data: &GlobalListContents,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ZcosmicToplevelInfoV1, ()> for ToplevelCollector {
    fn event(
        state: &mut Self,
        _proxy: &ZcosmicToplevelInfoV1,
        event: zcosmic_toplevel_info_v1::Event,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        match event {
            zcosmic_toplevel_info_v1::Event::Toplevel { toplevel } => {
                state.handles.entry(toplevel.id()).or_default();
            }
            zcosmic_toplevel_info_v1::Event::Finished => {
                state.finished = true;
            }
            _ => {}
        }
    }

    event_created_child!(ToplevelCollector, ZcosmicToplevelInfoV1, [
        zcosmic_toplevel_info_v1::EVT_TOPLEVEL_OPCODE => (ZcosmicToplevelHandleV1, ()),
    ]);
}

impl Dispatch<ZcosmicToplevelHandleV1, ()> for ToplevelCollector {
    fn event(
        state: &mut Self,
        proxy: &ZcosmicToplevelHandleV1,
        event: zcosmic_toplevel_handle_v1::Event,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        let entry = state.handles.entry(proxy.id()).or_default();
        match event {
            zcosmic_toplevel_handle_v1::Event::AppId { app_id } => {
                entry.app_id = app_id;
            }
            zcosmic_toplevel_handle_v1::Event::Title { title } => {
                entry.title = title;
            }
            zcosmic_toplevel_handle_v1::Event::State { state: raw } => {
                entry.activated = parse_toplevel_states_activated(&raw);
            }
            zcosmic_toplevel_handle_v1::Event::Closed => {
                state.handles.remove(&proxy.id());
            }
            _ => {}
        }
    }
}

/// Queries `cosmic-comp` directly for the currently activated window.
/// Never falls back to empty or caller-supplied strings.
pub fn query_focused_window() -> Result<FocusedWindow, ComputerUseError> {
    let conn = Connection::connect_to_env().map_err(|e| {
        ComputerUseError::ProtectedSurface(format!("Cannot connect to Wayland to verify focus: {e}"))
    })?;
    let (globals, mut queue) = registry_queue_init::<ToplevelCollector>(&conn).map_err(|e| {
        ComputerUseError::ProtectedSurface(format!("Cannot enumerate Wayland globals: {e}"))
    })?;
    let qh = queue.handle();
    let info: ZcosmicToplevelInfoV1 = globals.bind(&qh, 1..=1, ()).map_err(|e| {
        ComputerUseError::ProtectedSurface(format!(
            "cosmic-comp zcosmic_toplevel_info_v1 unavailable to verify focus: {e}"
        ))
    })?;

    let mut collector = ToplevelCollector::default();
    // First roundtrip receives Toplevel creation events; second receives Title/AppId/State.
    let _ = queue.roundtrip(&mut collector);
    let _ = queue.roundtrip(&mut collector);
    info.stop();
    let _ = queue.flush();

    collector
        .handles
        .into_values()
        .find(|h| h.activated)
        .map(|h| FocusedWindow {
            app_id: h.app_id,
            title: h.title,
        })
        .ok_or_else(|| {
            ComputerUseError::ProtectedSurface(
                "No activated window reported by cosmic-comp; refusing blind action".into(),
            )
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_activated_state_in_le_u32_array() {
        let mut raw = Vec::new();
        raw.extend_from_slice(&0u32.to_le_bytes()); // maximized
        raw.extend_from_slice(&2u32.to_le_bytes()); // activated
        assert!(parse_toplevel_states_activated(&raw));

        let inactive = 1u32.to_le_bytes(); // minimized only
        assert!(!parse_toplevel_states_activated(&inactive));
        assert!(!parse_toplevel_states_activated(&[]));
    }
}
