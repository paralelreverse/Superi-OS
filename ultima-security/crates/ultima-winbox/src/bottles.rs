//! Bottles configuration helpers and policy loading for `ultima-winbox`.

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use ultima_security_core::policy::AppPermissionPolicy;
use ultima_security_core::windows_sandbox::sanitize_winapp_slug;

/// Path to a specific bottle's `bottle.yml` inside an app's isolated `XDG_DATA_HOME`.
pub fn bottle_yml_path(app_root: &Path, bottle_name: &str) -> PathBuf {
    app_root
        .join("bottles/bottles")
        .join(bottle_name)
        .join("bottle.yml")
}

/// Inner command creating a new application bottle inside the same sandbox & `XDG_DATA_HOME`.
pub fn build_bottle_create_inner_args(bottle_name: &str) -> Vec<String> {
    vec![
        "bottles-cli".into(),
        "new".into(),
        "--bottle-name".into(),
        bottle_name.to_string(),
        "--environment".into(),
        "application".into(),
    ]
}

/// Disable Bottles' own per-bottle sandbox (`Parameters:\n  sandbox: false`) in `bottle.yml`
/// so `ultima-winbox`'s outer `bwrap` sandbox owns isolation without nested-namespace conflicts.
pub fn patch_bottle_yml_sandbox_disabled(input: &str) -> String {
    let mut out_lines: Vec<String> = Vec::new();
    let mut in_parameters = false;
    let mut saw_parameters = false;
    let mut patched_sandbox = false;
    let mut params_insert_idx: Option<usize> = None;

    for line in input.lines() {
        let trimmed_start = line.trim_start();
        let is_indented = line.len() > trimmed_start.len();

        if !is_indented && !trimmed_start.is_empty() && !trimmed_start.starts_with('#') {
            if in_parameters && !patched_sandbox {
                if let Some(idx) = params_insert_idx.take() {
                    out_lines.insert(idx, "  sandbox: false".to_string());
                    patched_sandbox = true;
                }
            }
            if trimmed_start == "Parameters:" || trimmed_start.starts_with("Parameters: ") {
                in_parameters = true;
                saw_parameters = true;
                out_lines.push("Parameters:".to_string());
                params_insert_idx = Some(out_lines.len());
                continue;
            }
            in_parameters = false;
        } else if in_parameters && is_indented && trimmed_start.starts_with("sandbox:") {
            let indent = &line[..line.len() - trimmed_start.len()];
            out_lines.push(format!("{indent}sandbox: false"));
            patched_sandbox = true;
            continue;
        }

        out_lines.push(line.to_string());
    }

    if in_parameters && !patched_sandbox {
        if let Some(idx) = params_insert_idx.take() {
            out_lines.insert(idx, "  sandbox: false".to_string());
            patched_sandbox = true;
        }
    }

    if !saw_parameters {
        out_lines.push("Parameters:".to_string());
        out_lines.push("  sandbox: false".to_string());
    } else if !patched_sandbox {
        out_lines.push("  sandbox: false".to_string());
    }

    let mut result = out_lines.join("\n");
    result.push('\n');
    result
}

/// Ensure `<bottle_yml_path>` disables `Parameters.sandbox`.
/// Never creates a fake empty `bottle.yml` if the bottle does not exist yet.
pub fn ensure_bottles_internal_sandbox_disabled(bottle_yml_path: &Path) -> io::Result<()> {
    if !bottle_yml_path.is_file() {
        return Ok(());
    }
    let current = fs::read_to_string(bottle_yml_path)?;
    let patched = patch_bottle_yml_sandbox_disabled(&current);
    if patched != current {
        fs::write(bottle_yml_path, patched)?;
    }
    Ok(())
}

/// Default path to `ultima-secpakd`'s persisted `policies.json`.
pub fn default_policy_store_path() -> PathBuf {
    dirs::data_local_dir()
        .unwrap_or_else(|| PathBuf::from("/tmp"))
        .join("ultima/security/policies.json")
}

/// Load the `AppPermissionPolicy` for a Windows app slug (`bottle:<slug>`).
/// Falls back to the strict offline-first `default_unknown_windows_installer` posture if missing.
pub fn load_policy_for_slug(policies_path: &Path, slug: &str) -> AppPermissionPolicy {
    let safe_slug = sanitize_winapp_slug(slug);
    let app_id = format!("bottle:{safe_slug}");
    fs::read_to_string(policies_path)
        .ok()
        .and_then(|s| serde_json::from_str::<BTreeMap<String, AppPermissionPolicy>>(&s).ok())
        .and_then(|map| map.get(&app_id).cloned())
        .unwrap_or_else(|| AppPermissionPolicy::default_unknown_windows_installer(app_id))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patches_parameters_sandbox_in_bottle_yml() {
        let with_true = "Name: Demo\nParameters:\n  dxvk: true\n  sandbox: true\nRunner: sys-wine\n";
        assert_eq!(
            patch_bottle_yml_sandbox_disabled(with_true),
            "Name: Demo\nParameters:\n  dxvk: true\n  sandbox: false\nRunner: sys-wine\n"
        );

        let params_without_sandbox = "Name: Demo\nParameters:\n  dxvk: true\nRunner: sys-wine\n";
        assert_eq!(
            patch_bottle_yml_sandbox_disabled(params_without_sandbox),
            "Name: Demo\nParameters:\n  sandbox: false\n  dxvk: true\nRunner: sys-wine\n"
        );

        let no_params = "Name: Demo\nRunner: sys-wine\n";
        assert_eq!(
            patch_bottle_yml_sandbox_disabled(no_params),
            "Name: Demo\nRunner: sys-wine\nParameters:\n  sandbox: false\n"
        );
    }

    #[test]
    fn builds_bottle_creation_command_for_application_env() {
        assert_eq!(
            build_bottle_create_inner_args("notepadpp"),
            vec![
                "bottles-cli",
                "new",
                "--bottle-name",
                "notepadpp",
                "--environment",
                "application"
            ]
        );
        assert_eq!(
            bottle_yml_path(Path::new("/data/winapps/demo"), "demo"),
            PathBuf::from("/data/winapps/demo/bottles/bottles/demo/bottle.yml")
        );
    }

    #[test]
    fn missing_policy_defaults_to_offline_unknown_installer() {
        let missing = std::env::temp_dir().join("ultima_winbox_nonexistent_policies.json");
        let pol = load_policy_for_slug(&missing, "My Setup");
        assert_eq!(pol.app_id, "bottle:my-setup");
        assert!(pol.network_never);
        assert!(!pol.network_enabled);
    }
}
