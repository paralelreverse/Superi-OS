//! User-picked file attachments via XDG Desktop Portal (`FileChooser.OpenFile`),
//! multi-format extraction (Text/Code, PDF via `pdftotext`, Office via `pandoc` /
//! LibreOffice headless, Images via base64 `data:` URI for LFM3-VL + `user.ultima.ocr`),
//! and on-demand pagination (`attachment_read {id, page}`).

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use zbus::export::futures_util::StreamExt;
use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value as ZValue};

pub const CHUNK_BYTES: usize = 4096;
pub const MAX_TEXT_BYTES: usize = 512 * 1024;
pub const MAX_IMAGE_BYTES: usize = 4 * 1024 * 1024;

static PORTAL_SEQ: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AttachmentKind {
    Text,
    Pdf,
    Office,
    Image,
    Unsupported,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LoadedAttachment {
    pub id: String,
    pub path: PathBuf,
    pub filename: String,
    pub kind: AttachmentKind,
    pub pages: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_data_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ocr_text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub warning: Option<String>,
}

/// Pure-Rust RFC 4648 standard Base64 encoder (shared by attachments and screen_context).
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

/// Decode a `file:///path/with%20spaces` URI returned by an XDG Desktop Portal into a `PathBuf`.
pub fn decode_file_uri(uri: &str) -> Option<PathBuf> {
    let rest = uri.trim().strip_prefix("file://")?;
    let path_part = rest.strip_prefix("localhost").unwrap_or(rest);
    let bytes = path_part.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).ok()?;
            if let Ok(val) = u8::from_str_radix(hex, 16) {
                out.push(val);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).ok().map(PathBuf::from)
}

#[zbus::proxy(
    interface = "org.freedesktop.portal.Request",
    default_service = "org.freedesktop.portal.Desktop"
)]
trait PortalRequest {
    #[zbus(signal)]
    fn response(&self, response: u32, results: HashMap<String, OwnedValue>) -> zbus::Result<()>;
}

/// Open the desktop portal FileChooser so Ultima Assistant only ever sees files the user picks.
pub async fn pick_files_via_portal() -> Result<Vec<PathBuf>, String> {
    let conn = zbus::Connection::session()
        .await
        .map_err(|e| format!("Session D-Bus unavailable for FileChooser portal: {e}"))?;
    let unique = conn
        .unique_name()
        .ok_or_else(|| "Missing D-Bus unique name".to_string())?
        .as_str()
        .trim_start_matches(':')
        .replace('.', "_");
    let seq = PORTAL_SEQ.fetch_add(1, Ordering::Relaxed);
    let token = format!("ultima_attach_{}_{seq}", std::process::id());
    let req_path = format!("/org/freedesktop/portal/desktop/request/{unique}/{token}");

    let req_proxy = PortalRequestProxy::builder(&conn)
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
    opts.insert("multiple", ZValue::from(true));

    let reply = conn
        .call_method(
            Some("org.freedesktop.portal.Desktop"),
            "/org/freedesktop/portal/desktop",
            Some("org.freedesktop.portal.FileChooser"),
            "OpenFile",
            &("", "Attach file to Ultima Assistant", opts),
        )
        .await
        .map_err(|e| format!("FileChooser portal OpenFile failed: {e}"))?;
    let _handle: OwnedObjectPath = reply
        .body()
        .deserialize()
        .map_err(|e| format!("Invalid portal request handle: {e}"))?;

    let sig = tokio::time::timeout(Duration::from_secs(120), stream.next())
        .await
        .map_err(|_| "Timed out waiting for file chooser selection".to_string())?
        .ok_or_else(|| "File chooser portal closed without response".to_string())?;
    let args = sig
        .args()
        .map_err(|e| format!("Invalid portal response signal: {e}"))?;
    if args.response != 0 {
        return Ok(Vec::new()); // User cancelled chooser
    }

    let mut paths = Vec::new();
    if let Some(uris_val) = args.results.get("uris") {
        if let ZValue::Array(arr) = &**uris_val {
            for item in arr.iter() {
                if let ZValue::Str(s) = item {
                    if let Some(p) = decode_file_uri(s.as_str()) {
                        paths.push(p);
                    }
                }
            }
        }
    }
    Ok(paths)
}

pub fn classify_attachment_kind(path: &Path) -> AttachmentKind {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    match ext.as_str() {
        "txt" | "md" | "markdown" | "rs" | "py" | "js" | "ts" | "jsx" | "tsx" | "json" | "toml"
        | "yaml" | "yml" | "csv" | "tsv" | "html" | "htm" | "xml" | "css" | "c" | "h" | "cpp"
        | "hpp" | "go" | "java" | "sh" | "bash" | "zsh" | "sql" | "ini" | "conf" | "cfg" | "log"
        | "ron" | "ftl" | "env" => AttachmentKind::Text,
        "pdf" => AttachmentKind::Pdf,
        "docx" | "doc" | "odt" | "rtf" | "epub" | "xlsx" | "ods" | "pptx" | "odp" => {
            AttachmentKind::Office
        }
        "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp" => AttachmentKind::Image,
        _ => AttachmentKind::Unsupported,
    }
}

fn image_mime_for_path(path: &Path) -> &'static str {
    match path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
        .as_str()
    {
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "gif" => "image/gif",
        "bmp" => "image/bmp",
        _ => "image/png",
    }
}

/// Split UTF-8 text into chunks of at most `chunk_bytes` without breaking multibyte chars.
pub fn chunk_text_pages(text: &str, chunk_bytes: usize) -> Vec<String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    let limit = chunk_bytes.max(128);
    let mut pages = Vec::new();
    let mut start = 0usize;
    while start < trimmed.len() {
        let mut end = (start + limit).min(trimmed.len());
        while end < trimmed.len() && !trimmed.is_char_boundary(end) {
            end -= 1;
        }
        if end < trimmed.len() {
            // Prefer splitting on a newline or space near the boundary
            if let Some(nl) = trimmed[start..end].rfind('\n') {
                if nl > limit / 2 {
                    end = start + nl + 1;
                }
            }
        }
        if end <= start {
            // Fallback for single char > limit
            end = start + trimmed[start..].chars().next().map_or(1, char::len_utf8);
        }
        pages.push(trimmed[start..end].trim().to_string());
        start = end;
    }
    pages
}

fn read_ultima_ocr_xattr(path: &Path) -> Option<String> {
    let out = Command::new("getfattr")
        .args(["--only-values", "-n", "user.ultima.ocr"])
        .arg(path)
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let txt = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (!txt.is_empty()).then_some(txt)
}

fn extract_office_text(path: &Path) -> Result<String, String> {
    if let Ok(out) = Command::new("pandoc").arg(path).args(["-t", "plain"]).output() {
        if out.status.success() {
            let txt = String::from_utf8_lossy(&out.stdout).into_owned();
            if !txt.trim().is_empty() {
                return Ok(txt);
            }
        }
    }
    let rt_dir = crate::code_sandbox::assistant_runtime_dir()?;
    let tmp_dir = rt_dir.join(format!(
        "office_{}_{}",
        std::process::id(),
        chrono::Utc::now().timestamp_nanos_opt().unwrap_or(0)
    ));
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        fs::DirBuilder::new()
            .mode(0o700)
            .create(&tmp_dir)
            .map_err(|e| format!("Failed creating private Office temp dir: {e}"))?;
    }
    #[cfg(not(unix))]
    {
        fs::create_dir(&tmp_dir)
            .map_err(|e| format!("Failed creating private Office temp dir: {e}"))?;
    }
    let lo = Command::new("libreoffice")
        .args(["--headless", "--convert-to", "txt:Text", "--outdir"])
        .arg(&tmp_dir)
        .arg(path)
        .output();
    if let Ok(out) = lo {
        if out.status.success() {
            if let Some(stem) = path.file_stem() {
                let txt_path = tmp_dir.join(format!("{}.txt", stem.to_string_lossy()));
                if let Ok(content) = fs::read_to_string(&txt_path) {
                    let _ = fs::remove_dir_all(&tmp_dir);
                    return Ok(content);
                }
            }
        }
    }
    let _ = fs::remove_dir_all(&tmp_dir);
    Err(
        "Office documents are not supported because neither `pandoc` nor LibreOffice headless is installed."
            .into(),
    )
}

/// Load a user-selected attachment from disk into a paginated `LoadedAttachment`.
pub fn load_attachment(id: impl Into<String>, path: &Path) -> Result<LoadedAttachment, String> {
    let id = id.into();
    let filename = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("attachment")
        .to_string();
    let kind = classify_attachment_kind(path);

    match kind {
        AttachmentKind::Text => {
            let raw = fs::read(path)
                .map_err(|e| format!("Could not read `{filename}`: {e}"))?;
            let capped = &raw[..raw.len().min(MAX_TEXT_BYTES)];
            let warning = (raw.len() > MAX_TEXT_BYTES)
                .then(|| format!("Truncated to first {} KB", MAX_TEXT_BYTES / 1024));
            let text = String::from_utf8_lossy(capped);
            Ok(LoadedAttachment {
                id,
                path: path.to_path_buf(),
                filename,
                kind,
                pages: chunk_text_pages(&text, CHUNK_BYTES),
                image_data_url: None,
                ocr_text: None,
                warning,
            })
        }
        AttachmentKind::Pdf => {
            let out = Command::new("pdftotext")
                .args(["-q"])
                .arg(path)
                .arg("-")
                .output()
                .map_err(|e| format!("`pdftotext` unavailable for `{filename}`: {e}"))?;
            if !out.status.success() {
                return Err(format!(
                    "pdftotext failed on `{filename}`: {}",
                    String::from_utf8_lossy(&out.stderr).trim()
                ));
            }
            let text = String::from_utf8_lossy(&out.stdout);
            let capped: String = text.chars().take(MAX_TEXT_BYTES).collect();
            Ok(LoadedAttachment {
                id,
                path: path.to_path_buf(),
                filename,
                kind,
                pages: chunk_text_pages(&capped, CHUNK_BYTES),
                image_data_url: None,
                ocr_text: None,
                warning: None,
            })
        }
        AttachmentKind::Office => match extract_office_text(path) {
            Ok(text) => {
                let capped: String = text.chars().take(MAX_TEXT_BYTES).collect();
                Ok(LoadedAttachment {
                    id,
                    path: path.to_path_buf(),
                    filename,
                    kind,
                    pages: chunk_text_pages(&capped, CHUNK_BYTES),
                    image_data_url: None,
                    ocr_text: None,
                    warning: None,
                })
            }
            Err(notice) => Ok(LoadedAttachment {
                id,
                path: path.to_path_buf(),
                filename,
                kind,
                pages: Vec::new(),
                image_data_url: None,
                ocr_text: None,
                warning: Some(notice),
            }),
        },
        AttachmentKind::Image => {
            let bytes = fs::read(path)
                .map_err(|e| format!("Could not read image `{filename}`: {e}"))?;
            let warning = (bytes.len() > MAX_IMAGE_BYTES).then(|| {
                format!(
                    "Image `{filename}` exceeds {} MB cap and was omitted from vision input",
                    MAX_IMAGE_BYTES / (1024 * 1024)
                )
            });
            let data_url = if bytes.len() <= MAX_IMAGE_BYTES {
                let mime = image_mime_for_path(path);
                Some(format!("data:{mime};base64,{}", encode_base64(&bytes)))
            } else {
                None
            };
            let ocr_text = read_ultima_ocr_xattr(path);
            let pages = ocr_text
                .as_deref()
                .map(|o| chunk_text_pages(o, CHUNK_BYTES))
                .unwrap_or_default();
            Ok(LoadedAttachment {
                id,
                path: path.to_path_buf(),
                filename,
                kind,
                pages,
                image_data_url: data_url,
                ocr_text,
                warning,
            })
        }
        AttachmentKind::Unsupported => Ok(LoadedAttachment {
            id,
            path: path.to_path_buf(),
            filename: filename.clone(),
            kind,
            pages: Vec::new(),
            image_data_url: None,
            ocr_text: None,
            warning: Some(format!("File type `{filename}` is not supported for text extraction")),
        }),
    }
}

/// Format an initial compact attachment summary (Page 1 preview + page count) to prepend
/// to the user turn so long documents stay within the 2B model's context window.
pub fn build_attachment_prompt_context(attachments: &[LoadedAttachment]) -> (String, Vec<String>) {
    let mut text = String::new();
    let mut image_urls = Vec::new();
    for att in attachments {
        text.push_str(&format!(
            "\n[Attachment id={} name=\"{}\" kind={:?} pages={}]\n",
            att.id,
            att.filename,
            att.kind,
            att.pages.len()
        ));
        if let Some(w) = &att.warning {
            text.push_str(&format!("Note: {w}\n"));
        }
        if let Some(ocr) = &att.ocr_text {
            let preview: String = ocr.chars().take(1200).collect();
            text.push_str(&format!("user.ultima.ocr: {preview}\n"));
        } else if let Some(first_page) = att.pages.first() {
            let preview: String = first_page.chars().take(2400).collect();
            text.push_str(&preview);
            text.push('\n');
            if att.pages.len() > 1 {
                text.push_str(&format!(
                    "(Showing page 1 of {}. Use `attachment_read` with id=\"{}\" and page=2..{} for more.)\n",
                    att.pages.len(),
                    att.id,
                    att.pages.len()
                ));
            }
        }
        if let Some(url) = &att.image_data_url {
            image_urls.push(url.clone());
        }
    }
    (text, image_urls)
}

/// Fetch a 1-based page from an already-attached document (`attachment_read {id, page}`).
pub fn read_attachment_page(
    attachments: &[LoadedAttachment],
    id: &str,
    page_1_based: usize,
) -> Result<(String, String), String> {
    let att = attachments
        .iter()
        .find(|a| a.id == id || a.filename.eq_ignore_ascii_case(id))
        .ok_or_else(|| format!("No attachment with id `{id}` in this conversation"))?;
    if att.pages.is_empty() {
        return Err(att
            .warning
            .clone()
            .unwrap_or_else(|| format!("Attachment `{}` has no extractable text pages", att.filename)));
    }
    let idx = page_1_based.saturating_sub(1);
    let Some(content) = att.pages.get(idx) else {
        return Err(format!(
            "Page {page_1_based} is out of range for `{}` (1..={})",
            att.filename,
            att.pages.len()
        ));
    };
    let trace = format!(
        "Read page {page_1_based}/{} of `{}`",
        att.pages.len(),
        att.filename
    );
    let obs = serde_json::json!({
        "ok": true,
        "id": att.id,
        "filename": att.filename,
        "page": page_1_based,
        "total_pages": att.pages.len(),
        "content": content,
    })
    .to_string();
    Ok((trace, obs))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_percent_encoded_portal_file_uris() {
        let p = decode_file_uri("file:///home/alex/My%20Docs/spec%232.pdf").unwrap();
        assert_eq!(p, PathBuf::from("/home/alex/My Docs/spec#2.pdf"));
        assert!(decode_file_uri("https://example.com/a.pdf").is_none());
    }

    #[test]
    fn loads_long_markdown_in_pages_and_encodes_png_for_vlm() {
        let dir = std::env::temp_dir().join(format!("ultima_att_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let md_path = dir.join("design.md");
        let long_text = format!("{}\n{}", "Section A line.\n".repeat(300), "Section B end.");
        fs::write(&md_path, &long_text).unwrap();

        let att = load_attachment("att-1", &md_path).unwrap();
        assert_eq!(att.kind, AttachmentKind::Text);
        assert!(att.pages.len() >= 2);
        let (trace, page2_json) = read_attachment_page(&[att.clone()], "att-1", 2).unwrap();
        assert!(trace.contains("page 2/"));
        assert!(page2_json.contains("\"page\":2"));
        assert!(read_attachment_page(&[att], "att-1", 99).is_err());

        let img_path = dir.join("chart.png");
        fs::write(&img_path, b"\x89PNG\r\n\x1a\nfake").unwrap();
        let img = load_attachment("att-2", &img_path).unwrap();
        assert_eq!(img.kind, AttachmentKind::Image);
        assert!(img
            .image_data_url
            .as_deref()
            .unwrap()
            .starts_with("data:image/png;base64,"));

        let _ = fs::remove_dir_all(&dir);
    }
}
