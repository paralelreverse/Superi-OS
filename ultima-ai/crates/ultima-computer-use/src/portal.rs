//! XDG Desktop Portal (`ScreenCast` + `RemoteDesktop` + `ConnectToEIS`) D-Bus
//! proxies, keysym table, screenshot capture helper, and pure-Rust Base64 encoder.

use crate::guard::{GuiAction, MonitorGeometry};
use crate::ComputerUseError;
use std::collections::HashMap;
use std::path::Path;
use std::process::Command;
use zbus::zvariant::{OwnedFd, OwnedObjectPath, Value};

#[zbus::proxy(
    interface = "org.freedesktop.portal.ScreenCast",
    default_service = "org.freedesktop.portal.Desktop",
    default_path = "/org/freedesktop/portal/desktop"
)]
pub trait ScreenCastPortal {
    fn create_session(&self, options: HashMap<&str, Value<'_>>) -> zbus::Result<OwnedObjectPath>;
    fn select_sources(
        &self,
        session_handle: &OwnedObjectPath,
        options: HashMap<&str, Value<'_>>,
    ) -> zbus::Result<OwnedObjectPath>;
    fn start(
        &self,
        session_handle: &OwnedObjectPath,
        parent_window: &str,
        options: HashMap<&str, Value<'_>>,
    ) -> zbus::Result<OwnedObjectPath>;
}

#[zbus::proxy(
    interface = "org.freedesktop.portal.RemoteDesktop",
    default_service = "org.freedesktop.portal.Desktop",
    default_path = "/org/freedesktop/portal/desktop"
)]
pub trait RemoteDesktopPortal {
    fn create_session(&self, options: HashMap<&str, Value<'_>>) -> zbus::Result<OwnedObjectPath>;
    fn select_devices(
        &self,
        session_handle: &OwnedObjectPath,
        options: HashMap<&str, Value<'_>>,
    ) -> zbus::Result<OwnedObjectPath>;
    fn start(
        &self,
        session_handle: &OwnedObjectPath,
        parent_window: &str,
        options: HashMap<&str, Value<'_>>,
    ) -> zbus::Result<OwnedObjectPath>;
    #[zbus(name = "ConnectToEIS")]
    fn connect_to_eis(
        &self,
        session_handle: &OwnedObjectPath,
        options: HashMap<&str, Value<'_>>,
    ) -> zbus::Result<OwnedFd>;
    fn notify_pointer_motion_absolute(
        &self,
        session_handle: &OwnedObjectPath,
        options: HashMap<&str, Value<'_>>,
        stream: u32,
        x: f64,
        y: f64,
    ) -> zbus::Result<()>;
    fn notify_pointer_button(
        &self,
        session_handle: &OwnedObjectPath,
        options: HashMap<&str, Value<'_>>,
        button: i32,
        state: u32,
    ) -> zbus::Result<()>;
    fn notify_pointer_axis_discrete(
        &self,
        session_handle: &OwnedObjectPath,
        options: HashMap<&str, Value<'_>>,
        axis: u32,
        steps: i32,
    ) -> zbus::Result<()>;
    fn notify_keyboard_keysym(
        &self,
        session_handle: &OwnedObjectPath,
        options: HashMap<&str, Value<'_>>,
        keysym: i32,
        state: u32,
    ) -> zbus::Result<()>;
}

/// Maps common key names (or single printable ASCII chars) to X11/Wayland keysyms.
pub fn keysym_for_name(name: &str) -> Option<i32> {
    match name.trim() {
        "Return" | "Enter" => Some(0xff0d),
        "Escape" | "Esc" => Some(0xff1b),
        "Tab" => Some(0xff09),
        "BackSpace" | "Backspace" => Some(0xff08),
        "Delete" | "Del" => Some(0xffff),
        "Space" | " " => Some(0x0020),
        "Up" => Some(0xff52),
        "Down" => Some(0xff54),
        "Left" => Some(0xff51),
        "Right" => Some(0xff53),
        "Home" => Some(0xff50),
        "End" => Some(0xff57),
        "Page_Up" | "PageUp" => Some(0xff55),
        "Page_Down" | "PageDown" => Some(0xff56),
        s if s.len() == 1 => {
            let b = s.as_bytes()[0];
            if (0x20..=0x7e).contains(&b) {
                Some(b as i32)
            } else {
                None
            }
        }
        _ => None,
    }
}

/// Pure-Rust RFC 4648 standard Base64 encoder (zero extra crate dependency).
pub fn encode_base64(input: &[u8]) -> String {
    const TABLE: &[u8; 64] =
        b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(((input.len() + 2) / 3) * 4);
    let mut i = 0;
    while i < input.len() {
        let b0 = input[i] as u32;
        let b1 = if i + 1 < input.len() { input[i + 1] as u32 } else { 0 };
        let b2 = if i + 2 < input.len() { input[i + 2] as u32 } else { 0 };
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((triple >> 18) & 0x3f) as usize] as char);
        out.push(TABLE[((triple >> 12) & 0x3f) as usize] as char);
        if i + 1 < input.len() {
            out.push(TABLE[((triple >> 6) & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
        if i + 2 < input.len() {
            out.push(TABLE[(triple & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
        i += 3;
    }
    out
}

/// Captures a Wayland screenshot using `cosmic-screenshot` or `grim` fallback.
pub fn capture_wayland_screenshot(dest: &Path) -> Result<(), ComputerUseError> {
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let out = Command::new("grim").arg(dest).output();
    if let Ok(o) = out {
        if o.status.success() && dest.exists() {
            return Ok(());
        }
    }
    let fallback = Command::new("cosmic-screenshot")
        .args(["--interactive=false", "--notify=false"])
        .arg("--save-dir")
        .arg(dest.parent().unwrap_or_else(|| Path::new("/tmp")))
        .output()
        .map_err(|e| ComputerUseError::Portal(format!("No Wayland screenshot tool available: {e}")))?;
    if !fallback.status.success() {
        return Err(ComputerUseError::Portal(
            String::from_utf8_lossy(&fallback.stderr).trim().to_string(),
        ));
    }
    Ok(())
}

/// Dispatches an approved `GuiAction` through an active XDG RemoteDesktop portal session.
pub async fn dispatch_portal_action(
    proxy: &RemoteDesktopPortalProxy<'_>,
    session_handle: &OwnedObjectPath,
    stream_node_id: u32,
    monitor: &MonitorGeometry,
    action: &GuiAction,
) -> Result<(), ComputerUseError> {
    let empty: HashMap<&str, Value<'_>> = HashMap::new();
    match action {
        GuiAction::MovePointer { point } => {
            let (x, y) = point.to_monitor_coords(monitor)?;
            proxy
                .notify_pointer_motion_absolute(session_handle, empty, stream_node_id, x, y)
                .await
                .map_err(|e| ComputerUseError::Portal(e.to_string()))?;
        }
        GuiAction::Click { point, button } => {
            let (x, y) = point.to_monitor_coords(monitor)?;
            proxy
                .notify_pointer_motion_absolute(session_handle, empty.clone(), stream_node_id, x, y)
                .await
                .map_err(|e| ComputerUseError::Portal(e.to_string()))?;
            let code = button.linux_code();
            proxy
                .notify_pointer_button(session_handle, empty.clone(), code, 1)
                .await
                .map_err(|e| ComputerUseError::Portal(e.to_string()))?;
            proxy
                .notify_pointer_button(session_handle, empty, code, 0)
                .await
                .map_err(|e| ComputerUseError::Portal(e.to_string()))?;
        }
        GuiAction::DoubleClick { point } => {
            let (x, y) = point.to_monitor_coords(monitor)?;
            proxy
                .notify_pointer_motion_absolute(session_handle, empty.clone(), stream_node_id, x, y)
                .await
                .map_err(|e| ComputerUseError::Portal(e.to_string()))?;
            for _ in 0..2 {
                proxy
                    .notify_pointer_button(session_handle, empty.clone(), 0x110, 1)
                    .await
                    .map_err(|e| ComputerUseError::Portal(e.to_string()))?;
                proxy
                    .notify_pointer_button(session_handle, empty.clone(), 0x110, 0)
                    .await
                    .map_err(|e| ComputerUseError::Portal(e.to_string()))?;
            }
        }
        GuiAction::RightClick { point } => {
            let (x, y) = point.to_monitor_coords(monitor)?;
            proxy
                .notify_pointer_motion_absolute(session_handle, empty.clone(), stream_node_id, x, y)
                .await
                .map_err(|e| ComputerUseError::Portal(e.to_string()))?;
            proxy
                .notify_pointer_button(session_handle, empty.clone(), 0x111, 1)
                .await
                .map_err(|e| ComputerUseError::Portal(e.to_string()))?;
            proxy
                .notify_pointer_button(session_handle, empty, 0x111, 0)
                .await
                .map_err(|e| ComputerUseError::Portal(e.to_string()))?;
        }
        GuiAction::Scroll { point, delta_x, delta_y } => {
            let (x, y) = point.to_monitor_coords(monitor)?;
            proxy
                .notify_pointer_motion_absolute(session_handle, empty.clone(), stream_node_id, x, y)
                .await
                .map_err(|e| ComputerUseError::Portal(e.to_string()))?;
            if *delta_y != 0 {
                proxy
                    .notify_pointer_axis_discrete(session_handle, empty.clone(), 0, *delta_y)
                    .await
                    .map_err(|e| ComputerUseError::Portal(e.to_string()))?;
            }
            if *delta_x != 0 {
                proxy
                    .notify_pointer_axis_discrete(session_handle, empty, 1, *delta_x)
                    .await
                    .map_err(|e| ComputerUseError::Portal(e.to_string()))?;
            }
        }
        GuiAction::PressKey { key } => {
            let sym = keysym_for_name(key)
                .ok_or_else(|| ComputerUseError::UnknownKey(key.clone()))?;
            proxy
                .notify_keyboard_keysym(session_handle, empty.clone(), sym, 1)
                .await
                .map_err(|e| ComputerUseError::Portal(e.to_string()))?;
            proxy
                .notify_keyboard_keysym(session_handle, empty, sym, 0)
                .await
                .map_err(|e| ComputerUseError::Portal(e.to_string()))?;
        }
        GuiAction::TypeText { text } => {
            for ch in crate::guard::sanitize_type_text(text).chars() {
                let name = match ch {
                    '\n' => "Return".to_string(),
                    '\t' => "Tab".to_string(),
                    c => c.to_string(),
                };
                if let Some(sym) = keysym_for_name(&name) {
                    proxy
                        .notify_keyboard_keysym(session_handle, empty.clone(), sym, 1)
                        .await
                        .map_err(|e| ComputerUseError::Portal(e.to_string()))?;
                    proxy
                        .notify_keyboard_keysym(session_handle, empty.clone(), sym, 0)
                        .await
                        .map_err(|e| ComputerUseError::Portal(e.to_string()))?;
                }
            }
        }
        GuiAction::Wait { duration_ms } => {
            tokio::time::sleep(std::time::Duration::from_millis((*duration_ms).min(5000) as u64)).await;
        }
        GuiAction::Screenshot | GuiAction::Done { .. } | GuiAction::Abort { .. } => {}
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_rfc4648_base64_vectors() {
        assert_eq!(encode_base64(b""), "");
        assert_eq!(encode_base64(b"f"), "Zg==");
        assert_eq!(encode_base64(b"fo"), "Zm8=");
        assert_eq!(encode_base64(b"foo"), "Zm9v");
        assert_eq!(encode_base64(b"foobar"), "Zm9vYmFy");
    }

    #[test]
    fn maps_common_keysyms() {
        assert_eq!(keysym_for_name("Return"), Some(0xff0d));
        assert_eq!(keysym_for_name("Escape"), Some(0xff1b));
        assert_eq!(keysym_for_name("a"), Some(0x61));
        assert_eq!(keysym_for_name("NonExistentKey"), None);
    }
}
