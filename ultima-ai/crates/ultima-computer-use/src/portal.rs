//! XDG Desktop Portal (`ScreenCast` + `RemoteDesktop` + `Request`/`Response` handshake)
//! D-Bus proxies, keysym table, screenshot capture helper, and pure-Rust Base64 encoder.

use crate::guard::{GuiAction, MonitorGeometry};
use crate::ComputerUseError;
use futures_util::StreamExt;
use std::collections::HashMap;
use std::path::Path;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use zbus::zvariant::{OwnedFd, OwnedObjectPath, OwnedValue, Value};

static TOKEN_SEQ: AtomicU64 = AtomicU64::new(1);

#[zbus::proxy(
    interface = "org.freedesktop.portal.Request",
    default_service = "org.freedesktop.portal.Desktop"
)]
pub trait RequestPortal {
    #[zbus(signal)]
    fn response(&self, response: u32, results: HashMap<String, OwnedValue>) -> zbus::Result<()>;
}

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

/// Active verified XDG RemoteDesktop + ScreenCast portal session.
pub struct ActivePortalSession {
    pub connection: zbus::Connection,
    pub session_handle: OwnedObjectPath,
    pub stream_node_id: u32,
    pub monitor: MonitorGeometry,
}

fn next_handle_token(prefix: &str) -> String {
    let seq = TOKEN_SEQ.fetch_add(1, Ordering::Relaxed);
    format!("ultima_cu_{prefix}_{}_{seq}", std::process::id())
}

fn expected_request_path(conn: &zbus::Connection, token: &str) -> Result<String, ComputerUseError> {
    let unique = conn
        .unique_name()
        .ok_or_else(|| ComputerUseError::Portal("Missing D-Bus unique name".into()))?
        .as_str()
        .trim_start_matches(':')
        .replace('.', "_");
    Ok(format!("/org/freedesktop/portal/desktop/request/{unique}/{token}"))
}

async fn await_portal_response(
    conn: &zbus::Connection,
    request_path: &str,
) -> Result<HashMap<String, OwnedValue>, ComputerUseError> {
    let proxy = RequestPortalProxy::builder(conn)
        .path(request_path)
        .map_err(|e| ComputerUseError::Portal(e.to_string()))?
        .build()
        .await
        .map_err(|e| ComputerUseError::Portal(e.to_string()))?;
    let mut stream = proxy
        .receive_response()
        .await
        .map_err(|e| ComputerUseError::Portal(e.to_string()))?;
    let sig = tokio::time::timeout(std::time::Duration::from_secs(60), stream.next())
        .await
        .map_err(|_| ComputerUseError::Portal("Timed out waiting for portal user response".into()))?
        .ok_or_else(|| ComputerUseError::Portal("Portal request closed without response".into()))?;
    let args = sig
        .args()
        .map_err(|e| ComputerUseError::Portal(e.to_string()))?;
    if args.response != 0 {
        return Err(ComputerUseError::Portal(format!(
            "Portal request denied or cancelled (code={})",
            args.response
        )));
    }
    Ok(args.results)
}

/// Performs the full XDG Desktop Portal `Request`/`Response` handshake:
/// `RemoteDesktop.CreateSession` → `SelectDevices` → `ScreenCast.SelectSources` → `Start`.
pub async fn open_remote_desktop_session(
    conn: &zbus::Connection,
) -> Result<ActivePortalSession, ComputerUseError> {
    let rd = RemoteDesktopPortalProxy::new(conn)
        .await
        .map_err(|e| ComputerUseError::Portal(e.to_string()))?;
    let sc = ScreenCastPortalProxy::new(conn)
        .await
        .map_err(|e| ComputerUseError::Portal(e.to_string()))?;

    // 1. CreateSession
    let req_tok = next_handle_token("create");
    let sess_tok = next_handle_token("sess");
    let req_path = expected_request_path(conn, &req_tok)?;
    let mut opts: HashMap<&str, Value<'_>> = HashMap::new();
    opts.insert("handle_token", Value::from(req_tok.as_str()));
    opts.insert("session_handle_token", Value::from(sess_tok.as_str()));
    let resp_fut = await_portal_response(conn, &req_path);
    let create_fut = rd.create_session(opts);
    let (create_res, results) = tokio::join!(create_fut, resp_fut);
    create_res.map_err(|e| ComputerUseError::Portal(e.to_string()))?;
    let results = results?;
    let session_str: String = results
        .get("session_handle")
        .and_then(|v| match &**v {
            Value::Str(s) => Some(s.as_str().to_string()),
            Value::ObjectPath(p) => Some(p.as_str().to_string()),
            _ => None,
        })
        .ok_or_else(|| ComputerUseError::Portal("Portal CreateSession omitted session_handle".into()))?;
    let session_handle = OwnedObjectPath::try_from(session_str)
        .map_err(|e| ComputerUseError::Portal(e.to_string()))?;

    // 2. SelectDevices (1 = keyboard, 2 = pointer -> 3 = both)
    let dev_tok = next_handle_token("dev");
    let dev_path = expected_request_path(conn, &dev_tok)?;
    let mut dev_opts: HashMap<&str, Value<'_>> = HashMap::new();
    dev_opts.insert("handle_token", Value::from(dev_tok.as_str()));
    dev_opts.insert("types", Value::from(3u32));
    let dev_resp_fut = await_portal_response(conn, &dev_path);
    let dev_call_fut = rd.select_devices(&session_handle, dev_opts);
    let (dev_res, dev_resp) = tokio::join!(dev_call_fut, dev_resp_fut);
    dev_res.map_err(|e| ComputerUseError::Portal(e.to_string()))?;
    dev_resp?;

    // 3. ScreenCast.SelectSources (1 = monitor)
    let src_tok = next_handle_token("src");
    let src_path = expected_request_path(conn, &src_tok)?;
    let mut src_opts: HashMap<&str, Value<'_>> = HashMap::new();
    src_opts.insert("handle_token", Value::from(src_tok.as_str()));
    src_opts.insert("types", Value::from(1u32));
    let src_resp_fut = await_portal_response(conn, &src_path);
    let src_call_fut = sc.select_sources(&session_handle, src_opts);
    let (src_res, src_resp) = tokio::join!(src_call_fut, src_resp_fut);
    src_res.map_err(|e| ComputerUseError::Portal(e.to_string()))?;
    src_resp?;

    // 4. RemoteDesktop.Start (interactive user consent)
    let start_tok = next_handle_token("start");
    let start_path = expected_request_path(conn, &start_tok)?;
    let mut start_opts: HashMap<&str, Value<'_>> = HashMap::new();
    start_opts.insert("handle_token", Value::from(start_tok.as_str()));
    let start_resp_fut = await_portal_response(conn, &start_path);
    let start_call_fut = rd.start(&session_handle, "", start_opts);
    let (start_res, start_results) = tokio::join!(start_call_fut, start_resp_fut);
    start_res.map_err(|e| ComputerUseError::Portal(e.to_string()))?;
    let mut start_results = start_results?;

    let (stream_node_id, (width, height)) = start_results
        .remove("streams")
        .and_then(|v| {
            let mut arr: Vec<(u32, HashMap<String, OwnedValue>)> = v.try_into().ok()?;
            let (id, mut props) = arr.drain(..).next()?;
            let size = props
                .remove("size")
                .and_then(|sv| {
                    let (w, h): (i32, i32) = sv.try_into().ok()?;
                    Some((w.max(1) as u32, h.max(1) as u32))
                })
                .unwrap_or((1920, 1080));
            Some((id, size))
        })
        .unwrap_or((0, (1920, 1080)));

    Ok(ActivePortalSession {
        connection: conn.clone(),
        session_handle,
        stream_node_id,
        monitor: MonitorGeometry {
            x: 0,
            y: 0,
            width,
            height,
            scale: 1.0,
        },
    })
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
    match action {
        GuiAction::MovePointer { point } => {
            let (x, y) = point.to_monitor_coords(monitor)?;
            proxy
                .notify_pointer_motion_absolute(session_handle, HashMap::new(), stream_node_id, x, y)
                .await
                .map_err(|e| ComputerUseError::Portal(e.to_string()))?;
        }
        GuiAction::Click { point, button } => {
            let (x, y) = point.to_monitor_coords(monitor)?;
            proxy
                .notify_pointer_motion_absolute(session_handle, HashMap::new(), stream_node_id, x, y)
                .await
                .map_err(|e| ComputerUseError::Portal(e.to_string()))?;
            let code = button.linux_code();
            proxy
                .notify_pointer_button(session_handle, HashMap::new(), code, 1)
                .await
                .map_err(|e| ComputerUseError::Portal(e.to_string()))?;
            proxy
                .notify_pointer_button(session_handle, HashMap::new(), code, 0)
                .await
                .map_err(|e| ComputerUseError::Portal(e.to_string()))?;
        }
        GuiAction::DoubleClick { point } => {
            let (x, y) = point.to_monitor_coords(monitor)?;
            proxy
                .notify_pointer_motion_absolute(session_handle, HashMap::new(), stream_node_id, x, y)
                .await
                .map_err(|e| ComputerUseError::Portal(e.to_string()))?;
            for _ in 0..2 {
                proxy
                    .notify_pointer_button(session_handle, HashMap::new(), 0x110, 1)
                    .await
                    .map_err(|e| ComputerUseError::Portal(e.to_string()))?;
                proxy
                    .notify_pointer_button(session_handle, HashMap::new(), 0x110, 0)
                    .await
                    .map_err(|e| ComputerUseError::Portal(e.to_string()))?;
            }
        }
        GuiAction::RightClick { point } => {
            let (x, y) = point.to_monitor_coords(monitor)?;
            proxy
                .notify_pointer_motion_absolute(session_handle, HashMap::new(), stream_node_id, x, y)
                .await
                .map_err(|e| ComputerUseError::Portal(e.to_string()))?;
            proxy
                .notify_pointer_button(session_handle, HashMap::new(), 0x111, 1)
                .await
                .map_err(|e| ComputerUseError::Portal(e.to_string()))?;
            proxy
                .notify_pointer_button(session_handle, HashMap::new(), 0x111, 0)
                .await
                .map_err(|e| ComputerUseError::Portal(e.to_string()))?;
        }
        GuiAction::Scroll { point, delta_x, delta_y } => {
            let (x, y) = point.to_monitor_coords(monitor)?;
            proxy
                .notify_pointer_motion_absolute(session_handle, HashMap::new(), stream_node_id, x, y)
                .await
                .map_err(|e| ComputerUseError::Portal(e.to_string()))?;
            if *delta_y != 0 {
                proxy
                    .notify_pointer_axis_discrete(session_handle, HashMap::new(), 0, *delta_y)
                    .await
                    .map_err(|e| ComputerUseError::Portal(e.to_string()))?;
            }
            if *delta_x != 0 {
                proxy
                    .notify_pointer_axis_discrete(session_handle, HashMap::new(), 1, *delta_x)
                    .await
                    .map_err(|e| ComputerUseError::Portal(e.to_string()))?;
            }
        }
        GuiAction::PressKey { key } => {
            let sym = keysym_for_name(key)
                .ok_or_else(|| ComputerUseError::UnknownKey(key.clone()))?;
            proxy
                .notify_keyboard_keysym(session_handle, HashMap::new(), sym, 1)
                .await
                .map_err(|e| ComputerUseError::Portal(e.to_string()))?;
            proxy
                .notify_keyboard_keysym(session_handle, HashMap::new(), sym, 0)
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
                        .notify_keyboard_keysym(session_handle, HashMap::new(), sym, 1)
                        .await
                        .map_err(|e| ComputerUseError::Portal(e.to_string()))?;
                    proxy
                        .notify_keyboard_keysym(session_handle, HashMap::new(), sym, 0)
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
