//! The model that is part of the system.

use std::path::{Path, PathBuf};

pub const FOLDER: &str = "/usr/share/ultima/ai/model";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Installed {
    pub model: PathBuf,
    /// Lets the model understand pictures.
    pub pictures: Option<PathBuf>,
}

pub fn installed(folder: &Path) -> Option<Installed> {
    let (model, pictures) = (folder.join("model.gguf"), folder.join("pictures.gguf"));
    model.is_file().then(|| Installed { model, pictures: pictures.is_file().then_some(pictures) })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_model() {
        let dir = std::env::temp_dir().join(format!("ultima-ai-installed-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(installed(&dir), None);
        std::fs::write(dir.join("model.gguf"), "").unwrap();
        assert_eq!(installed(&dir).unwrap().pictures, None);
        std::fs::write(dir.join("pictures.gguf"), "").unwrap();
        assert!(installed(&dir).unwrap().pictures.is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
