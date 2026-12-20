//! Wine `dosdevices/` management: always strip `Z:` (host root) and map only the drives
//! explicitly granted by `AppPermissionPolicy::storage_preset` (`D:`, `E:`, ...) plus an
//! optional read-only installer mount (`R:`).

use std::fs;
use std::io;
use std::path::Path;
use ultima_security_core::windows_sandbox::{DriveMapping, DRIVES_MOUNT_ROOT, INSTALLER_MOUNT_ROOT};

/// Desired Wine drive symlink entries as `(lowercase_name_with_colon, target_path)`.
pub fn desired_drive_links(
    drives: &[DriveMapping],
    include_installer_drive: bool,
) -> Vec<(String, String)> {
    let mut links: Vec<(String, String)> = drives
        .iter()
        .map(|d| {
            (
                format!("{}:", d.letter.to_ascii_lowercase()),
                d.mount_path.to_string_lossy().to_string(),
            )
        })
        .collect();
    if include_installer_drive {
        links.push(("r:".into(), INSTALLER_MOUNT_ROOT.into()));
    }
    links
}

/// True if `target` was managed by `ultima-winbox` (points under `/mnt/ultima-drives` or
/// `/mnt/ultima-installer`).
pub fn is_managed_drive_target(target: &Path) -> bool {
    let s = target.to_string_lossy();
    s.starts_with(DRIVES_MOUNT_ROOT) || s.starts_with(INSTALLER_MOUNT_ROOT)
}

/// Synchronize a Wine prefix's `dosdevices/` directory:
/// - Always removes `z:` and `Z:` so Windows apps can never traverse the host filesystem root.
/// - Removes stale symlinks previously created by `ultima-winbox`.
/// - Creates symlinks for every `DriveMapping` and (optionally) `r:` -> `/mnt/ultima-installer`.
pub fn sync_wine_dosdevices(
    dosdevices_dir: &Path,
    drives: &[DriveMapping],
    include_installer_drive: bool,
) -> io::Result<()> {
    fs::create_dir_all(dosdevices_dir)?;

    // Never expose host root via Z:
    for z in ["z:", "Z:"] {
        let p = dosdevices_dir.join(z);
        if p.symlink_metadata().is_ok() {
            let _ = fs::remove_file(&p);
        }
    }

    // Prune stale Ultima-managed drive symlinks (`d:`..`y:`).
    if let Ok(entries) = fs::read_dir(dosdevices_dir) {
        for entry in entries.flatten() {
            let name = entry.file_name();
            let Some(name_str) = name.to_str() else {
                continue;
            };
            if name_str.len() == 2 && name_str.ends_with(':') {
                let path = entry.path();
                if let Ok(target) = fs::read_link(&path) {
                    if is_managed_drive_target(&target) {
                        let _ = fs::remove_file(&path);
                    }
                }
            }
        }
    }

    #[cfg(unix)]
    {
        for (name, target) in desired_drive_links(drives, include_installer_drive) {
            let link_path = dosdevices_dir.join(name);
            if link_path.symlink_metadata().is_ok() {
                let _ = fs::remove_file(&link_path);
            }
            std::os::unix::fs::symlink(target, link_path)?;
        }
    }

    #[cfg(not(unix))]
    {
        let _ = (drives, include_installer_drive);
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn builds_lowercase_drive_links_without_z_drive() {
        let drives = vec![
            DriveMapping {
                letter: 'D',
                host_path: PathBuf::from("/home/alex/Music"),
                mount_path: PathBuf::from("/mnt/ultima-drives/D"),
                readonly: true,
            },
            DriveMapping {
                letter: 'E',
                host_path: PathBuf::from("/home/alex/Projects"),
                mount_path: PathBuf::from("/mnt/ultima-drives/E"),
                readonly: false,
            },
        ];
        let links = desired_drive_links(&drives, true);
        assert_eq!(
            links,
            vec![
                ("d:".into(), "/mnt/ultima-drives/D".into()),
                ("e:".into(), "/mnt/ultima-drives/E".into()),
                ("r:".into(), "/mnt/ultima-installer".into()),
            ]
        );
        assert!(!links.iter().any(|(k, _)| k.eq_ignore_ascii_case("z:")));
    }

    #[cfg(unix)]
    #[test]
    fn strips_z_and_prunes_stale_managed_links() {
        let root = std::env::temp_dir().join(format!("ultima_winbox_dosdev_{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        std::os::unix::fs::symlink("/", root.join("z:")).unwrap();
        std::os::unix::fs::symlink("/mnt/ultima-drives/F", root.join("f:")).unwrap();
        std::os::unix::fs::symlink("../drive_c", root.join("c:")).unwrap();

        let drives = vec![DriveMapping {
            letter: 'D',
            host_path: PathBuf::from("/home/alex/Games"),
            mount_path: PathBuf::from("/mnt/ultima-drives/D"),
            readonly: false,
        }];
        sync_wine_dosdevices(&root, &drives, false).unwrap();

        assert!(root.join("z:").symlink_metadata().is_err(), "z: must be removed");
        assert!(root.join("f:").symlink_metadata().is_err(), "stale f: must be pruned");
        assert_eq!(fs::read_link(root.join("c:")).unwrap(), PathBuf::from("../drive_c"));
        assert_eq!(
            fs::read_link(root.join("d:")).unwrap(),
            PathBuf::from("/mnt/ultima-drives/D")
        );
        let _ = fs::remove_dir_all(&root);
    }
}
