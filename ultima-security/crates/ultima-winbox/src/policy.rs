//! What a Windows program may do, as `ultima-secpakd` has saved it.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use ultima_security_core::policy::AppPermissionPolicy;
use ultima_security_core::windows_sandbox::sanitize_winapp_slug;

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
    fn missing_policy_defaults_to_offline_unknown_installer() {
        let missing = std::env::temp_dir().join("ultima_winbox_nonexistent_policies.json");
        let pol = load_policy_for_slug(&missing, "My Setup");
        assert_eq!(pol.app_id, "bottle:my-setup");
        assert!(pol.network_never);
        assert!(!pol.network_enabled);
    }
}
