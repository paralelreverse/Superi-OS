//! "Import Photos": copies the images of a chosen folder (a camera card, a USB stick) into
//! `<library>/Imported/<YYYY-MM-DD>/`, keeping their `user.ultima.*` attributes.

use crate::metadata::XATTR_PREFIX;
use crate::scan::find_images;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ImportReport {
    pub destination: PathBuf,
    pub copied: usize,
    /// Already present with the same name and size.
    pub skipped: usize,
    pub failed: usize,
}

pub fn import_destination(library_root: &Path, date: chrono::NaiveDate) -> PathBuf {
    library_root
        .join("Imported")
        .join(date.format("%Y-%m-%d").to_string())
}

/// Copies every image under `source` into `destination` (flat). A file with the same name
/// and size is skipped; a different file with the same name gets a ` (2)` suffix.
pub fn import_folder(source: &Path, destination: &Path) -> std::io::Result<ImportReport> {
    std::fs::create_dir_all(destination)?;
    let mut report = ImportReport {
        destination: destination.to_path_buf(),
        ..Default::default()
    };
    for src in find_images(source) {
        if src.starts_with(destination) {
            continue;
        }
        let Some(name) = src.file_name() else {
            continue;
        };
        let size = std::fs::metadata(&src).map(|m| m.len()).unwrap_or(0);
        let mut target = destination.join(name);
        let mut n = 2;
        let mut duplicate = false;
        while target.exists() {
            if std::fs::metadata(&target).map(|m| m.len()).unwrap_or(u64::MAX) == size {
                duplicate = true;
                break;
            }
            let stem = Path::new(name).file_stem().unwrap_or_default().to_string_lossy();
            let ext = Path::new(name)
                .extension()
                .map(|e| format!(".{}", e.to_string_lossy()))
                .unwrap_or_default();
            target = destination.join(format!("{stem} ({n}){ext}"));
            n += 1;
        }
        if duplicate {
            report.skipped += 1;
            continue;
        }
        match std::fs::copy(&src, &target) {
            Ok(_) => {
                copy_ultima_xattrs(&src, &target);
                report.copied += 1;
            }
            Err(e) => {
                tracing::warn!(?src, error = %e, "import copy failed");
                report.failed += 1;
            }
        }
    }
    Ok(report)
}

#[cfg(unix)]
fn copy_ultima_xattrs(src: &Path, dst: &Path) {
    let Ok(names) = xattr::list(src) else {
        return;
    };
    for name in names {
        let key = name.to_string_lossy();
        if key.starts_with(XATTR_PREFIX) {
            if let Ok(Some(value)) = xattr::get(src, &name) {
                let _ = xattr::set(dst, &name, &value);
            }
        }
    }
}

#[cfg(not(unix))]
fn copy_ultima_xattrs(_src: &Path, _dst: &Path) {
    let _ = XATTR_PREFIX;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn imports_images_once_and_renames_clashes() {
        let src = tempfile::tempdir().unwrap();
        let lib = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(src.path().join("DCIM/100CANON")).unwrap();
        std::fs::write(src.path().join("DCIM/100CANON/IMG_0001.JPG"), b"one").unwrap();
        std::fs::write(src.path().join("DCIM/IMG_0002.JPG"), b"two").unwrap();
        std::fs::write(src.path().join("readme.txt"), b"no").unwrap();

        let dest = import_destination(lib.path(), chrono::NaiveDate::from_ymd_opt(2026, 7, 12).unwrap());
        assert!(dest.ends_with("Imported/2026-07-12"));

        let first = import_folder(src.path(), &dest).unwrap();
        assert_eq!((first.copied, first.skipped, first.failed), (2, 0, 0));
        let again = import_folder(src.path(), &dest).unwrap();
        assert_eq!((again.copied, again.skipped), (0, 2));

        // Same name, different content: kept under a new name.
        std::fs::write(src.path().join("DCIM/IMG_0002.JPG"), b"changed!").unwrap();
        let clash = import_folder(src.path(), &dest).unwrap();
        assert_eq!(clash.copied, 1);
        assert!(dest.join("IMG_0002 (2).JPG").exists());
    }
}
