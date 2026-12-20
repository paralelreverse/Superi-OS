//! Verified Windows app catalog index (matched by SHA-256 hash or normalized installer pattern).

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CatalogRecipe {
    pub slug: String,
    pub display_name: String,
    #[serde(default)]
    pub sha256: Option<String>,
    #[serde(default)]
    pub installer_patterns: Vec<String>,
    #[serde(default)]
    pub bottle_template: String,
    #[serde(default)]
    pub network_enabled: bool,
    #[serde(default)]
    pub notes: String,
}

/// Match a catalog recipe by exact SHA-256 first, then by case-insensitive filename substring.
pub fn find_catalog_recipe<'a>(
    catalog: &'a [CatalogRecipe],
    filename: &str,
    sha256_hex: Option<&str>,
) -> Option<&'a CatalogRecipe> {
    if let Some(hash) = sha256_hex {
        if let Some(by_hash) = catalog.iter().find(|r| {
            r.sha256
                .as_deref()
                .is_some_and(|expected| expected.eq_ignore_ascii_case(hash))
        }) {
            return Some(by_hash);
        }
    }
    let lower = filename.to_ascii_lowercase();
    catalog.iter().find(|r| {
        r.installer_patterns
            .iter()
            .any(|p| !p.is_empty() && lower.contains(&p.to_ascii_lowercase()))
    })
}

/// Load catalog recipes from JSON; returns empty list if parsing fails.
pub fn parse_catalog_json(json: &str) -> Result<Vec<CatalogRecipe>, serde_json::Error> {
    serde_json::from_str(json)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefers_exact_sha256_match_over_filename_pattern() {
        let catalog = vec![
            CatalogRecipe {
                slug: "by-name".into(),
                display_name: "Name Match".into(),
                sha256: None,
                installer_patterns: vec!["setup".into()],
                bottle_template: "application".into(),
                network_enabled: true,
                notes: String::new(),
            },
            CatalogRecipe {
                slug: "by-hash".into(),
                display_name: "Hash Match".into(),
                sha256: Some("deadbeef".into()),
                installer_patterns: vec!["other".into()],
                bottle_template: "application".into(),
                network_enabled: false,
                notes: "verified".into(),
            },
        ];
        let matched = find_catalog_recipe(&catalog, "setup.exe", Some("DEADBEEF")).unwrap();
        assert_eq!(matched.slug, "by-hash");
    }
}
