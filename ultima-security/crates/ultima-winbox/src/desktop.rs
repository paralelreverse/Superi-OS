//! Manage Start Menu `.desktop` entries for sandboxed Windows apps (`ultima-winbox`).

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use ultima_security_core::windows_sandbox::{render_winapp_desktop_entry, sanitize_winapp_slug};

/// Filename used for a sandboxed Windows app's `.desktop` launcher.
pub fn winapp_desktop_filename(slug: &str) -> String {
    format!("ultima-winapp-{}.desktop", sanitize_winapp_slug(slug))
}

/// Write a `.desktop` file invoking `ultima-winbox run <slug>` with `X-Ultima-Runtime=Windows`.
pub fn write_winapp_desktop_entry(
    apps_dir: &Path,
    slug: &str,
    display_name: &str,
    icon_name: &str,
) -> io::Result<PathBuf> {
    fs::create_dir_all(apps_dir)?;
    let path = apps_dir.join(winapp_desktop_filename(slug));
    let content = render_winapp_desktop_entry(slug, display_name, icon_name);
    fs::write(&path, content)?;
    Ok(path)
}

/// Remove a sandboxed Windows app's `.desktop` file. Returns `true` if a file was removed.
pub fn remove_winapp_desktop_entry(apps_dir: &Path, slug: &str) -> io::Result<bool> {
    let path = apps_dir.join(winapp_desktop_filename(slug));
    if path.exists() {
        fs::remove_file(&path)?;
        Ok(true)
    } else {
        Ok(false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_and_removes_winapp_desktop_entry() {
        let dir = std::env::temp_dir().join(format!("ultima_winbox_desktop_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let path = write_winapp_desktop_entry(&dir, "My App", "My App", "wine").unwrap();
        assert_eq!(path.file_name().unwrap(), "ultima-winapp-my-app.desktop");
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains("X-Ultima-AppId=bottle:my-app"));
        assert!(text.contains("X-Ultima-Runtime=Windows"));
        assert!(remove_winapp_desktop_entry(&dir, "My App").unwrap());
        assert!(!remove_winapp_desktop_entry(&dir, "My App").unwrap());
        let _ = fs::remove_dir_all(&dir);
    }
}
