//! Wayland clipboard tool (`wl-paste` / `wl-copy`).
//!
//! Reading the clipboard ALWAYS requires explicit user confirmation every time (even when
//! global state-change confirmation is disabled in Settings). Writing passes text over
//! `stdin` so clipboard contents never appear in `/proc/<pid>/cmdline`.

use std::io::Write;
use std::process::{Command, Stdio};

pub const MAX_CLIPBOARD_READ_BYTES: usize = 16 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClipboardPlan {
    Read { program: &'static str, args: Vec<&'static str> },
    Write { program: &'static str, text: String },
}

pub fn build_clipboard_plan(action: &str, text: Option<&str>) -> Result<ClipboardPlan, String> {
    match action.trim() {
        "read" => Ok(ClipboardPlan::Read {
            program: "wl-paste",
            args: vec!["--no-newline"],
        }),
        "write" => {
            let content = text
                .filter(|s| !s.is_empty())
                .ok_or_else(|| "clipboard write requires non-empty `text`".to_string())?;
            Ok(ClipboardPlan::Write {
                program: "wl-copy",
                text: content.to_string(),
            })
        }
        other => Err(format!(
            "Unsupported clipboard action `{other}` (expected 'read' or 'write')"
        )),
    }
}

pub fn execute_clipboard_plan(plan: &ClipboardPlan) -> Result<(String, String), String> {
    match plan {
        ClipboardPlan::Read { program, args } => {
            let out = Command::new(program)
                .args(args)
                .output()
                .map_err(|e| format!("Failed running `{program}`: {e}"))?;
            if !out.status.success() {
                let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
                return Err(format!("`{program}` failed ({}): {stderr}", out.status));
            }
            let capped = &out.stdout[..out.stdout.len().min(MAX_CLIPBOARD_READ_BYTES)];
            let text = String::from_utf8_lossy(capped).into_owned();
            let truncated = out.stdout.len() > MAX_CLIPBOARD_READ_BYTES;
            Ok((
                format!("Read {} bytes from Wayland clipboard", capped.len()),
                serde_json::json!({
                    "ok": true,
                    "text": text,
                    "truncated": truncated,
                })
                .to_string(),
            ))
        }
        ClipboardPlan::Write { program, text } => {
            let mut child = Command::new(program)
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::piped())
                .spawn()
                .map_err(|e| format!("Failed spawning `{program}`: {e}"))?;
            if let Some(mut stdin) = child.stdin.take() {
                stdin
                    .write_all(text.as_bytes())
                    .map_err(|e| format!("Failed piping text to `{program}`: {e}"))?;
            }
            let out = child
                .wait_with_output()
                .map_err(|e| format!("Error waiting for `{program}`: {e}"))?;
            if !out.status.success() {
                let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
                return Err(format!("`{program}` failed ({}): {stderr}", out.status));
            }
            Ok((
                format!("Copied {} bytes to Wayland clipboard", text.len()),
                serde_json::json!({ "ok": true, "bytes": text.len() }).to_string(),
            ))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_checked_wl_paste_and_wl_copy_plans() {
        let r = build_clipboard_plan("read", None).unwrap();
        assert_eq!(
            r,
            ClipboardPlan::Read {
                program: "wl-paste",
                args: vec!["--no-newline"]
            }
        );
        let w = build_clipboard_plan("write", Some("hello")).unwrap();
        assert_eq!(
            w,
            ClipboardPlan::Write {
                program: "wl-copy",
                text: "hello".into()
            }
        );
        assert!(build_clipboard_plan("write", None).is_err());
        assert!(build_clipboard_plan("clear", None).is_err());
    }
}
