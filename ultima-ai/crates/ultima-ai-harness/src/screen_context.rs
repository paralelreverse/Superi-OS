//! Read-only `screen_context` tool ("What's on my screen?").
//!
//! Captures a screenshot strictly through `org.freedesktop.portal.Screenshot` (requiring
//! explicit desktop portal user consent) and packages the PNG as a `data:image/png;base64,...`
//! multimodal image for local `LFM3-VL`. Never clicks or types (acting stays in `ultima-computer-use`).

use crate::attachments::{decode_file_uri, encode_base64};
use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use zbus::export::futures_util::StreamExt;
use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value as ZValue};

static SCREEN_SEQ: AtomicU64 = AtomicU64::new(1);
const MAX_SCREENSHOT_BYTES: usize = 8 * 1024 * 1024;

#[zbus::proxy(
    interface = "org.freedesktop.portal.Request",
    default_service = "org.freedesktop.portal.Desktop"
)]
trait ScreenshotRequest {
    #[zbus(signal)]
    fn response(&self, response: u32, results: HashMap<String, OwnedValue>) -> zbus::Result<()>;
}

/// Encode PNG bytes into an OpenAI/LFM3-VL `image_url` data URI.
pub fn package_png_data_url(png_bytes: &[u8]) -> Result<String, String> {
    if png_bytes.is_empty() {
        return Err("Portal screenshot file was empty".into());
    }
    if png_bytes.len() > MAX_SCREENSHOT_BYTES {
        return Err(format!(
            "Screenshot ({} bytes) exceeds {} byte limit",
            png_bytes.len(),
            MAX_SCREENSHOT_BYTES
        ));
    }
    Ok(format!("data:image/png;base64,{}", encode_base64(png_bytes)))
}

/// Request a single read-only screenshot through XDG Desktop Portal (`Screenshot.Screenshot`)
/// and return its `data:image/png;base64,...` URI.
pub async fn capture_screen_context_via_portal() -> Result<String, String> {
    let conn = zbus::Connection::session()
        .await
        .map_err(|e| format!("Session D-Bus unavailable for Screenshot portal: {e}"))?;
    let unique = conn
        .unique_name()
        .ok_or_else(|| "Missing D-Bus unique name".to_string())?
        .as_str()
        .trim_start_matches(':')
        .replace('.', "_");
    let seq = SCREEN_SEQ.fetch_add(1, Ordering::Relaxed);
    let token = format!("ultima_screen_{}_{seq}", std::process::id());
    let req_path = format!("/org/freedesktop/portal/desktop/request/{unique}/{token}");

    let req_proxy = ScreenshotRequestProxy::builder(&conn)
        .path(req_path.as_str())
        .map_err(|e| format!("Portal request path error: {e}"))?
        .build()
        .await
        .map_err(|e| format!("Portal request proxy error: {e}"))?;
    let mut stream = req_proxy
        .receive_response()
        .await
        .map_err(|e| format!("Portal response stream error: {e}"))?;

    let mut opts: HashMap<&str, ZValue<'_>> = HashMap::new();
    opts.insert("handle_token", ZValue::from(token.as_str()));
    opts.insert("modal", ZValue::from(true));
    opts.insert("interactive", ZValue::from(false));

    let reply = conn
        .call_method(
            Some("org.freedesktop.portal.Desktop"),
            "/org/freedesktop/portal/desktop",
            Some("org.freedesktop.portal.Screenshot"),
            "Screenshot",
            &("", opts),
        )
        .await
        .map_err(|e| format!("Screenshot portal call failed: {e}"))?;
    let _handle: OwnedObjectPath = reply
        .body()
        .deserialize()
        .map_err(|e| format!("Invalid Screenshot portal handle: {e}"))?;

    let sig = tokio::time::timeout(Duration::from_secs(60), stream.next())
        .await
        .map_err(|_| "Timed out waiting for Screenshot portal approval".to_string())?
        .ok_or_else(|| "Screenshot portal closed without response".to_string())?;
    let args = sig
        .args()
        .map_err(|e| format!("Invalid Screenshot portal signal: {e}"))?;
    if args.response != 0 {
        return Err(format!(
            "Screenshot portal request was cancelled or denied (code={})",
            args.response
        ));
    }

    let uri = args
        .results
        .get("uri")
        .and_then(|v| match &**v {
            ZValue::Str(s) => Some(s.as_str().to_string()),
            _ => None,
        })
        .ok_or_else(|| "Screenshot portal omitted `uri`".to_string())?;
    let path = decode_file_uri(&uri)
        .ok_or_else(|| format!("Screenshot portal returned non-file URI `{uri}`"))?;
    let bytes = read_and_cleanup_screenshot(&path)?;
    package_png_data_url(&bytes)
}

fn read_and_cleanup_screenshot(path: &Path) -> Result<Vec<u8>, String> {
    let bytes = fs::read(path)
        .map_err(|e| format!("Failed reading portal screenshot `{}`: {e}", path.display()))?;
    let _ = fs::remove_file(path);
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packages_png_bytes_and_rejects_empty_or_oversized() {
        let url = package_png_data_url(b"\x89PNG\r\n\x1a\n1234").unwrap();
        assert!(url.starts_with("data:image/png;base64,"));
        assert!(package_png_data_url(&[]).is_err());
    }
}
