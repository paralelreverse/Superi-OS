// SPDX-License-Identifier: GPL-3.0-only
//! Ultima Files additions that do not need the `App` state: `user.ultima.*` helpers,
//! tag search, Windows drive detection, and the `org.ultima.AppAutomation` service.
//! UI wiring lives in `src/app/ultima.rs`.

// TODO(next session): `pub mod automation;` (org.ultima.AppAutomation over zbus 6), then
// declare `pub mod ultima;` in src/lib.rs. This module is not compiled until then.

use std::path::{Path, PathBuf};
use std::time::SystemTime;

pub use ultima_files_xattr as xattrs;
use ultima_files_xattr::{Hemisphere, Season};

/// Search terms starting with this match files by `user.ultima.tags` instead of by name.
pub const TAG_QUERY_PREFIX: &str = "tag:";

/// The tag in a `tag:<name>` search term.
pub fn parse_tag_query(term: &str) -> Option<&str> {
    let rest = term.trim().strip_prefix(TAG_QUERY_PREFIX)?.trim();
    (!rest.is_empty()).then_some(rest)
}

pub fn tag_query(tag: &str) -> String {
    format!("{TAG_QUERY_PREFIX}{tag}")
}

pub fn path_has_tag(path: &Path, tag: &str) -> bool {
    xattrs::tags::has_tag(path, tag)
}

/// Copy `user.ultima.*` attributes after a file or folder copy. Failures are logged:
/// the destination filesystem may not support xattrs (FAT32, exFAT, some NTFS drivers).
pub fn preserve_ultima_xattrs(from: &Path, to: &Path) {
    match xattrs::copy_ultima_xattrs(from, to) {
        Ok(0) => {}
        Ok(n) => log::debug!(
            "copied {n} user.ultima.* xattrs from {} to {}",
            from.display(),
            to.display()
        ),
        Err(err) => log::info!(
            "could not copy user.ultima.* xattrs from {} to {}: {err}",
            from.display(),
            to.display()
        ),
    }
}

/// Where the sidebar's tag list is kept.
pub fn tag_registry_path() -> PathBuf {
    dirs::data_dir()
        .unwrap_or_else(|| crate::home_dir().join(".local/share"))
        .join("ultima/files/tags.json")
}

/// Hemisphere of this machine, guessed from the system time zone.
pub fn local_hemisphere() -> Hemisphere {
    jiff::tz::TimeZone::system()
        .iana_name()
        .map(Hemisphere::from_timezone)
        .unwrap_or_default()
}

/// Season of `time` in the local time zone.
pub fn season_of(time: SystemTime, hemisphere: Hemisphere) -> Option<Season> {
    let ts = jiff::Timestamp::try_from(time).ok()?;
    let month = ts.to_zoned(jiff::tz::TimeZone::system()).month();
    Season::from_month(u32::try_from(month).ok()?, hemisphere)
}

/// A mounted filesystem as listed in `/proc/self/mounts`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MountInfo {
    pub fs_type: String,
    pub read_only: bool,
}

/// Mount entry whose mount point is exactly `path`.
pub fn mount_info(path: &Path) -> Option<MountInfo> {
    let mounts = std::fs::read_to_string("/proc/self/mounts").ok()?;
    parse_mount_info(&mounts, path)
}

fn parse_mount_info(mounts: &str, path: &Path) -> Option<MountInfo> {
    // Later entries shadow earlier ones on the same mount point.
    mounts.lines().rev().find_map(|line| {
        let mut fields = line.split_whitespace();
        let _source = fields.next()?;
        let mount_point = unescape_mount_field(fields.next()?);
        let fs_type = fields.next()?;
        let options = fields.next()?;
        (Path::new(&mount_point) == path).then(|| MountInfo {
            fs_type: fs_type.to_string(),
            read_only: options.split(',').any(|o| o == "ro"),
        })
    })
}

/// `/proc/mounts` escapes space, tab, newline and backslash as `\ooo` octal.
fn unescape_mount_field(field: &str) -> String {
    let bytes = field.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\\'
            && i + 3 < bytes.len()
            && bytes[i + 1..i + 4].iter().all(|b| (b'0'..=b'7').contains(b))
            && let Ok(v) = u8::try_from(
                u32::from(bytes[i + 1] - b'0') * 64
                    + u32::from(bytes[i + 2] - b'0') * 8
                    + u32::from(bytes[i + 3] - b'0'),
            )
        {
            out.push(v);
            i += 4;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// What the Devices section shows for a drive that holds a Windows installation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WindowsDrive {
    /// Mounted read-only (verified from the mount table).
    pub read_only: bool,
}

/// Detect a Windows system drive: a mounted volume with `Windows/System32`, or an
/// unmounted volume whose label names Windows.
pub fn windows_drive(name: &str, mounted_path: Option<&Path>) -> Option<WindowsDrive> {
    match mounted_path {
        Some(path) => {
            let has_windows = ["Windows/System32", "WINDOWS/system32", "windows/system32"]
                .iter()
                .any(|p| path.join(p).is_dir());
            has_windows.then(|| WindowsDrive {
                read_only: mount_info(path).is_some_and(|m| m.read_only),
            })
        }
        None => label_looks_like_windows(name).then_some(WindowsDrive { read_only: false }),
    }
}

fn label_looks_like_windows(name: &str) -> bool {
    let lower = name.trim().to_lowercase();
    lower.contains("windows") || lower == "os" || lower == "bootcamp" || lower == "local disk"
}

/// A round 16 px dot in `color` (`#RRGGBB`) for tag entries.
pub fn dot_icon(color: &str) -> cosmic::widget::icon::Handle {
    let color = if color.len() == 7
        && color.starts_with('#')
        && color[1..].chars().all(|c| c.is_ascii_hexdigit())
    {
        color
    } else {
        "#D4A853"
    };
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16"><circle cx="8" cy="8" r="5" fill="{color}"/></svg>"#
    );
    cosmic::widget::icon::from_svg_bytes(svg.into_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tag_query_round_trip() {
        assert_eq!(parse_tag_query(&tag_query("cad")), Some("cad"));
        assert_eq!(parse_tag_query("  tag: Work Stuff "), Some("Work Stuff"));
        assert_eq!(parse_tag_query("tag:"), None);
        assert_eq!(parse_tag_query("report.pdf"), None);
    }

    #[test]
    fn parses_mount_table() {
        let mounts = "/dev/nvme0n1p3 / btrfs rw,relatime 0 0\n\
                      /dev/nvme0n1p4 /run/media/alex/Windows\\040C ntfs3 ro,nosuid,uid=1000 0 0\n";
        assert_eq!(
            parse_mount_info(mounts, Path::new("/run/media/alex/Windows C")),
            Some(MountInfo {
                fs_type: "ntfs3".into(),
                read_only: true
            })
        );
        assert_eq!(
            parse_mount_info(mounts, Path::new("/")).map(|m| m.read_only),
            Some(false)
        );
        assert_eq!(parse_mount_info(mounts, Path::new("/home")), None);
    }

    #[test]
    fn windows_labels() {
        assert!(label_looks_like_windows("Windows"));
        assert!(label_looks_like_windows("OS"));
        assert!(!label_looks_like_windows("Data Drive"));
        assert_eq!(
            windows_drive("Backup", None),
            None,
            "unmounted non-Windows label"
        );
    }
}
