//! The model that was downloaded in Settings. `active` holds its name; the files are named after it.

use std::path::{Path, PathBuf};

pub const FOLDER: &str = "/var/lib/ultima-ai/models";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Installed {
    pub model: PathBuf,
    /// Lets the model understand pictures.
    pub pictures: Option<PathBuf>,
}

pub fn installed(folder: &Path) -> Option<Installed> {
    let name = std::fs::read_to_string(folder.join("active")).ok()?;
    let name = name.trim();
    if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric()) {
        return None;
    }
    let model = folder.join(format!("{name}.gguf"));
    let pictures = folder.join(format!("{name}-pictures.gguf"));
    model.is_file().then(|| Installed { model, pictures: pictures.is_file().then_some(pictures) })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_active_model() {
        let dir = std::env::temp_dir().join(format!("ultima-ai-installed-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(installed(&dir), None);
        std::fs::write(dir.join("active"), "standard\n").unwrap();
        assert_eq!(installed(&dir), None);
        std::fs::write(dir.join("standard.gguf"), "").unwrap();
        assert_eq!(installed(&dir).unwrap().pictures, None);
        std::fs::write(dir.join("standard-pictures.gguf"), "").unwrap();
        assert!(installed(&dir).unwrap().pictures.is_some());
        std::fs::write(dir.join("active"), "../../etc/passwd").unwrap();
        assert_eq!(installed(&dir), None);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
