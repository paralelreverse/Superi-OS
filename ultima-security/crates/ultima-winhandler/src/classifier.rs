//! 3-step classification engine for `.exe` and `.msi` files (W5).

use crate::catalog::{find_catalog_recipe, CatalogRecipe};
use crate::zorin_db::{find_native_alternative, NativeAlternative};
use serde::{Deserialize, Serialize};
use std::path::Path;
use ultima_security_core::policy::{AppPermissionPolicy, AppRuntimeKind};
use ultima_security_core::windows_sandbox::sanitize_winapp_slug;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ClassificationKind {
    PreferNativeAlternative,
    CatalogRecipe,
    UnknownInstaller,
    PortableOrInstaller,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClassificationDecision {
    pub kind: ClassificationKind,
    pub file_name: String,
    pub sha256: Option<String>,
    pub slug: String,
    pub native_alternative: Option<NativeAlternative>,
    pub catalog_recipe: Option<CatalogRecipe>,
    /// Default security policy to apply if launched in `ultima-winbox`.
    pub recommended_policy: Option<AppPermissionPolicy>,
    pub force_windows: bool,
}

/// Derive a readable app slug from a Windows installer or portable filename.
pub fn slug_from_filename(filename: &str) -> String {
    let stem = Path::new(filename)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(filename);
    // "npp.8.7.5.Installer.x64" is "npp" in every version, so a newer one updates the older.
    let extra = ["setup", "installer", "install", "portable", "x64", "x86", "amd64", "win", "win32", "win64", "windows", "64bit", "32bit", "64", "32", "latest", "full", "release", "stable"];
    let parts: Vec<&str> = stem
        .split(|c: char| !c.is_alphanumeric())
        .filter(|p| !p.is_empty() && !extra.contains(&p.to_ascii_lowercase().as_str()))
        .filter(|p| !p.trim_start_matches(['v', 'V']).chars().all(|c| c.is_ascii_digit()))
        .collect();
    sanitize_winapp_slug(&if parts.is_empty() { stem.to_string() } else { parts.join("-") })
}

/// Run the 3-step `.exe`/`.msi` classifier:
/// 1. Native alternative (unless `force_windows == true`).
/// 2. Catalog recipe match (SHA-256 first, then filename).
/// 3. Unknown installer / portable app with network **OFF** (`network_never: true`).
pub fn classify_executable(
    path: &Path,
    sha256_hex: Option<String>,
    native_db: &[NativeAlternative],
    catalog: &[CatalogRecipe],
    force_windows: bool,
) -> ClassificationDecision {
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("app.exe")
        .to_string();
    let lower = file_name.to_ascii_lowercase();
    let base_slug = slug_from_filename(&file_name);

    // Step 1: Native Linux alternative
    if !force_windows {
        if let Some(alt) = find_native_alternative(native_db, &file_name) {
            return ClassificationDecision {
                kind: ClassificationKind::PreferNativeAlternative,
                file_name,
                sha256: sha256_hex,
                slug: base_slug,
                native_alternative: Some(alt.clone()),
                catalog_recipe: None,
                recommended_policy: None,
                force_windows,
            };
        }
    }

    // Step 2: Verified catalog recipe
    if let Some(recipe) = find_catalog_recipe(catalog, &file_name, sha256_hex.as_deref()) {
        let mut pol = AppPermissionPolicy::default_hardened(
            format!("bottle:{}", recipe.slug),
            AppRuntimeKind::BottlesWine,
        );
        pol.network_enabled = recipe.network_enabled;
        pol.network_never = !recipe.network_enabled;
        pol.display_name = Some(recipe.display_name.clone());
        pol.bottle_name = Some(recipe.slug.clone());
        return ClassificationDecision {
            kind: ClassificationKind::CatalogRecipe,
            file_name,
            sha256: sha256_hex,
            slug: recipe.slug.clone(),
            native_alternative: None,
            catalog_recipe: Some(recipe.clone()),
            recommended_policy: Some(pol),
            force_windows,
        };
    }

    // Step 3: Unknown installer / portable app — strictly offline by default
    let looks_like_installer = lower.ends_with(".msi")
        || lower.contains("setup")
        || lower.contains("install")
        || lower.contains("updater");
    let kind = if looks_like_installer {
        ClassificationKind::UnknownInstaller
    } else {
        ClassificationKind::PortableOrInstaller
    };
    let mut pol = AppPermissionPolicy::default_unknown_windows_installer(format!("bottle:{base_slug}"));
    pol.bottle_name = Some(base_slug.clone());

    ClassificationDecision {
        kind,
        file_name,
        sha256: sha256_hex,
        slug: base_slug,
        native_alternative: None,
        catalog_recipe: None,
        recommended_policy: Some(pol),
        force_windows,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::zorin_db::builtin_native_alternatives;

    #[test]
    fn versions_of_a_program_have_one_name() {
        assert_eq!(slug_from_filename("npp.8.7.5.Installer.x64.exe"), "npp");
        assert_eq!(slug_from_filename("Paint_Net-v5-setup.exe"), "paint-net");
        assert_eq!(slug_from_filename("7z2409.exe"), "7z2409");
        assert_eq!(slug_from_filename("setup.exe"), "setup");
    }

    #[test]
    fn step1_prefers_native_unless_force_windows_is_set() {
        let db = builtin_native_alternatives();
        let d = classify_executable(Path::new("/tmp/VLC-3.0.21-win64.exe"), None, &db, &[], false);
        assert_eq!(d.kind, ClassificationKind::PreferNativeAlternative);
        assert_eq!(
            d.native_alternative.unwrap().flatpak_id.as_deref(),
            Some("org.videolan.VLC")
        );

        let forced = classify_executable(Path::new("/tmp/VLC-3.0.21-win64.exe"), None, &db, &[], true);
        assert_eq!(forced.kind, ClassificationKind::PortableOrInstaller);
        let pol = forced.recommended_policy.unwrap();
        assert!(!pol.network_enabled);
        assert!(pol.network_never);
    }

    #[test]
    fn step2_uses_catalog_recipe_and_step3_defaults_offline() {
        let catalog = vec![CatalogRecipe {
            slug: "ltspice".into(),
            display_name: "LTspice".into(),
            sha256: Some("abc123".into()),
            installer_patterns: vec!["ltspice".into()],
            bottle_template: "application".into(),
            network_enabled: false,
            notes: String::new(),
        }];
        let hit = classify_executable(Path::new("/tmp/LTspice64.msi"), Some("abc123".into()), &[], &catalog, false);
        assert_eq!(hit.kind, ClassificationKind::CatalogRecipe);
        assert_eq!(hit.slug, "ltspice");

        let unknown = classify_executable(Path::new("/tmp/VendorSetup.exe"), None, &[], &catalog, false);
        assert_eq!(unknown.kind, ClassificationKind::UnknownInstaller);
        let pol = unknown.recommended_policy.unwrap();
        assert!(!pol.network_enabled);
        assert!(pol.network_never);
        assert_eq!(pol.app_id, "bottle:vendorsetup");
    }
}
