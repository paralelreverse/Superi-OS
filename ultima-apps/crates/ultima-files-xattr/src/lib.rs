//! `xattr` Inspector side-pane data model & xattr-preserving copy/move helper
//! for the Ultima `cosmic-files` fork.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

pub const ULTIMA_XATTR_PREFIX: &str = "user.ultima.";

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct XattrInspectorPane {
    pub path: String,
    pub attributes: BTreeMap<String, String>,
}

#[cfg(unix)]
pub fn inspect_ultima_xattrs(path: &Path) -> std::io::Result<XattrInspectorPane> {
    let mut attributes = BTreeMap::new();
    for name in xattr::list(path)? {
        let key = name.to_string_lossy().to_string();
        if key.starts_with(ULTIMA_XATTR_PREFIX) {
            if let Ok(Some(val)) = xattr::get(path, &key) {
                attributes.insert(key, String::from_utf8_lossy(&val).to_string());
            }
        }
    }
    Ok(XattrInspectorPane {
        path: path.to_string_lossy().to_string(),
        attributes,
    })
}

#[cfg(not(unix))]
pub fn inspect_ultima_xattrs(path: &Path) -> std::io::Result<XattrInspectorPane> {
    Ok(XattrInspectorPane {
        path: path.to_string_lossy().to_string(),
        attributes: BTreeMap::new(),
    })
}

/// Copy a file while preserving all `user.ultima.*` extended attributes.
pub fn copy_with_ultima_xattrs(src: &Path, dst: &Path) -> std::io::Result<u64> {
    let bytes = fs::copy(src, dst)?;
    #[cfg(unix)]
    {
        if let Ok(pane) = inspect_ultima_xattrs(src) {
            for (k, v) in pane.attributes {
                let _ = xattr::set(dst, &k, v.as_bytes());
            }
        }
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inspector_serializes_cleanly_for_ui_pane() {
        let mut pane = XattrInspectorPane {
            path: "/home/alex/Downloads/chassis_bracket_v2.fcstd".into(),
            attributes: BTreeMap::new(),
        };
        pane.attributes
            .insert("user.ultima.tags".into(), "engineering, cad, draft".into());
        let json = serde_json::to_string(&pane).unwrap();
        assert!(json.contains("user.ultima.tags"));
    }
}
