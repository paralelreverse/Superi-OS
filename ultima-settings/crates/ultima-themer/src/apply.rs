//! Atomic apply/backup/restore engine writing per-user COSMIC `.ron` keys,
//! managed GTK3/GTK4 CSS blocks, and validated GLSL shader artifacts.

use crate::packs::{get_pack_spec, merge_managed_css, ThemePackId, MANAGED_COSMIC_KEYS};
use crate::shaders::{get_shader_spec, validate_glsl_source, ShaderPresetId};
use crate::ThemerError;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone)]
pub struct ThemerPaths {
    pub cosmic_dir: PathBuf,
    pub gtk3_css: PathBuf,
    pub gtk4_css: PathBuf,
    pub shaders_dir: PathBuf,
    pub state_file: PathBuf,
    pub backup_file: PathBuf,
}

impl ThemerPaths {
    pub fn from_env() -> Self {
        let config_root = std::env::var("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|_| {
                PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| "/tmp".into()))
                    .join(".config")
            });
        Self::under_config_root(config_root)
    }

    pub fn under_config_root(config_root: PathBuf) -> Self {
        Self {
            cosmic_dir: config_root.join("cosmic"),
            gtk3_css: config_root.join("gtk-3.0/gtk.css"),
            gtk4_css: config_root.join("gtk-4.0/gtk.css"),
            shaders_dir: config_root.join("ultima/shaders"),
            state_file: config_root.join("ultima/themer-state.json"),
            backup_file: config_root.join("ultima/themer-backup.json"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThemerState {
    pub active_pack: ThemePackId,
    pub active_shader: ShaderPresetId,
    pub updated_epoch_secs: u64,
}

impl Default for ThemerState {
    fn default() -> Self {
        Self {
            active_pack: ThemePackId::UltimaDefault,
            active_shader: ShaderPresetId::None,
            updated_epoch_secs: 0,
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct ActiveShaderManifest {
    id: ShaderPresetId,
    name: String,
    event_hook: String,
    duration_ms: u32,
    shader_path: Option<String>,
}

fn now_epoch_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn write_file_creating_parents(path: &Path, content: &str) -> Result<(), ThemerError> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(path, content)?;
    Ok(())
}

pub fn load_state(paths: &ThemerPaths) -> ThemerState {
    fs::read_to_string(&paths.state_file)
        .ok()
        .and_then(|s| serde_json::from_str::<ThemerState>(&s).ok())
        .unwrap_or_default()
}

fn save_state(paths: &ThemerPaths, state: &ThemerState) -> Result<(), ThemerError> {
    let json = serde_json::to_string_pretty(state)?;
    write_file_creating_parents(&paths.state_file, &json)
}

fn snapshot_backup(paths: &ThemerPaths) -> Result<(), ThemerError> {
    let prev = load_state(paths);
    let json = serde_json::to_string_pretty(&prev)?;
    write_file_creating_parents(&paths.backup_file, &json)
}

fn update_gtk_css(path: &Path, block_css: &str) -> Result<(), ThemerError> {
    let existing = fs::read_to_string(path).unwrap_or_default();
    let merged = merge_managed_css(&existing, block_css);
    if merged.is_empty() && !path.exists() {
        return Ok(());
    }
    write_file_creating_parents(path, &merged)
}

/// Applies a structural theme pack by clearing all managed per-user COSMIC keys,
/// writing the new pack's `.ron` overrides, and updating only the managed CSS
/// block inside GTK3/GTK4 `gtk.css`.
pub fn apply_pack(paths: &ThemerPaths, pack_id: ThemePackId) -> Result<ThemerState, ThemerError> {
    snapshot_backup(paths)?;
    let spec = get_pack_spec(pack_id);

    for key in MANAGED_COSMIC_KEYS {
        let p = paths.cosmic_dir.join(key);
        if p.exists() {
            fs::remove_file(&p)?;
        }
    }

    for (key, value) in &spec.cosmic_overrides {
        let p = paths.cosmic_dir.join(key);
        write_file_creating_parents(&p, value)?;
    }

    import_colours(paths, pack_id);

    update_gtk_css(&paths.gtk3_css, &spec.gtk_css)?;
    update_gtk_css(&paths.gtk4_css, &spec.gtk_css)?;

    let mut state = load_state(paths);
    state.active_pack = pack_id;
    state.updated_epoch_secs = now_epoch_secs();
    save_state(paths, &state)?;
    Ok(state)
}

/// Colours, corners and glass of a pack. COSMIC makes the finished theme from the file and every open
/// window changes at once. Does nothing in tests and on a PC without these files.
fn import_colours(paths: &ThemerPaths, pack_id: ThemePackId) {
    let file = Path::new("/usr/share/ultima/themes").join(format!("{}.ron", pack_id.id()));
    if !file.is_file() || ThemerPaths::from_env().cosmic_dir != paths.cosmic_dir {
        return;
    }
    let done = std::process::Command::new("cosmic-settings").args(["appearance", "import"]).arg(&file).status();
    if !done.as_ref().is_ok_and(|s| s.success()) {
        tracing::warn!(?done, "the colours of {} could not be used", pack_id.id());
    }
}

/// Validates and installs a Niri/Smithay/`cosmic-comp` compatible GLSL ES 3.00
/// animation shader, updating `active.json` and the compositor hook file.
pub fn apply_shader(
    paths: &ThemerPaths,
    shader_id: ShaderPresetId,
) -> Result<ThemerState, ThemerError> {
    let spec = get_shader_spec(shader_id);
    let comp_hook = paths
        .cosmic_dir
        .join("com.system76.CosmicComp/v1/ultima_animation_shader");

    let shader_path = if shader_id == ShaderPresetId::None {
        if comp_hook.exists() {
            fs::remove_file(&comp_hook)?;
        }
        None
    } else {
        validate_glsl_source(&spec.glsl_source).map_err(|reason| ThemerError::InvalidShader {
            name: spec.name.clone(),
            reason,
        })?;
        let target = paths.shaders_dir.join(&spec.filename);
        write_file_creating_parents(&target, &spec.glsl_source)?;
        write_file_creating_parents(&comp_hook, &format!("\"{}\"\n", target.display()))?;
        Some(target.display().to_string())
    };

    let manifest = ActiveShaderManifest {
        id: shader_id,
        name: spec.name,
        event_hook: spec.event_hook,
        duration_ms: spec.duration_ms,
        shader_path,
    };
    write_file_creating_parents(
        &paths.shaders_dir.join("active.json"),
        &serde_json::to_string_pretty(&manifest)?,
    )?;

    let mut state = load_state(paths);
    state.active_shader = shader_id;
    state.updated_epoch_secs = now_epoch_secs();
    save_state(paths, &state)?;
    Ok(state)
}

/// Cleanly restores Ultima Default (`#D4A853` gold, `0px` border, `48px` bottom
/// bar) and disables custom animation shaders.
pub fn restore_ultima_default(paths: &ThemerPaths) -> Result<ThemerState, ThemerError> {
    apply_pack(paths, ThemePackId::UltimaDefault)?;
    apply_shader(paths, ShaderPresetId::None)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_paths(name: &str) -> (PathBuf, ThemerPaths) {
        let root = std::env::temp_dir().join(format!(
            "ultima_themer_{name}_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let paths = ThemerPaths::under_config_root(root.clone());
        (root, paths)
    }

    #[test]
    fn apply_pack_shader_and_restore_roundtrip() {
        let (root, paths) = test_paths("roundtrip");
        write_file_creating_parents(&paths.gtk3_css, "/* keep me */\nwindow { color: red; }\n")
            .unwrap();

        let s1 = apply_pack(&paths, ThemePackId::FruitOsAqua).unwrap();
        assert_eq!(s1.active_pack, ThemePackId::FruitOsAqua);
        assert!(paths
            .cosmic_dir
            .join("com.system76.CosmicPanel.Dock/v1/anchor")
            .exists());
        assert!(paths.backup_file.exists());
        let css3 = fs::read_to_string(&paths.gtk3_css).unwrap();
        assert!(css3.contains("/* keep me */"));
        assert!(css3.contains("#FF5F56"));

        let s2 = apply_shader(&paths, ShaderPresetId::WindowFireClose).unwrap();
        assert_eq!(s2.active_shader, ShaderPresetId::WindowFireClose);
        let shader_file = paths.shaders_dir.join("window-fire-close.glsl");
        assert!(shader_file.exists());
        assert!(paths
            .cosmic_dir
            .join("com.system76.CosmicComp/v1/ultima_animation_shader")
            .exists());

        let s3 = restore_ultima_default(&paths).unwrap();
        assert_eq!(s3.active_pack, ThemePackId::UltimaDefault);
        assert_eq!(s3.active_shader, ShaderPresetId::None);
        assert!(!paths
            .cosmic_dir
            .join("com.system76.CosmicPanel.Dock/v1/anchor")
            .exists());
        assert!(!paths
            .cosmic_dir
            .join("com.system76.CosmicComp/v1/ultima_animation_shader")
            .exists());
        let restored_css = fs::read_to_string(&paths.gtk3_css).unwrap();
        assert!(restored_css.contains("/* keep me */"));
        assert!(!restored_css.contains("#FF5F56"));

        let _ = fs::remove_dir_all(&root);
    }
}
