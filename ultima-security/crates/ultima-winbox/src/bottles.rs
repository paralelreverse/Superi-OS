//! Bottles configuration helpers and policy loading for `ultima-winbox`.

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use ultima_security_core::policy::AppPermissionPolicy;
use ultima_security_core::windows_sandbox::sanitize_winapp_slug;

/// Disable Bottles' own internal sandbox (`sandbox: false`) so `ultima-winbox`'s outer `bwrap`
/// sandbox owns isolation without nested-namespace conflicts.
pub fn patch_bottles_sandbox_yaml(input: &str) -> String {
    let mut found = false;
    let mut out_lines = Vec::new();
    for line in input.lines() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("sandbox:") {
            let indent = &line[..line.len() - trimmed.len()];
            out_lines.push(format!("{indent}sandbox: false"));
            found = true;
        } else {
            out_lines.push(line.to_string());
        }
    }
    if !found {
        out_lines.push("sandbox: false".to_string());
    }
    let mut result = out_lines.join("\n");
    result.push('\n');
    result
}

/// Ensure `<data_yml_path>` contains `sandbox: false`.
pub fn ensure_bottles_internal_sandbox_disabled(data_yml_path: &Path) -> io::Result<()> {
    let current = fs::read_to_string(data_yml_path).unwrap_or_default();
    let patched = patch_bottles_sandbox_yaml(&current);
    if patched != current {
        if let Some(parent) = data_yml_path.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(data_yml_path, patched)?;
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
    fn patches_existing_sandbox_key_and_appends_when_missing() {
        let with_true = "auto_update: true\nsandbox: true\ntheme: dark\n";
        assert_eq!(
            patch_bottles_sandbox_yaml(with_true),
            "auto_update: true\nsandbox: false\ntheme: dark\n"
        );

        let without = "auto_update: true\n";
        assert_eq!(
            patch_bottles_sandbox_yaml(without),
            "auto_update: true\nsandbox: false\n"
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
