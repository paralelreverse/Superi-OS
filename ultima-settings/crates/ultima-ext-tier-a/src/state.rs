//! Persistent key-value state store (`~/.config/ultima/extensions-state.json`) and
//! in-place declarative schema updater for `ultima-ext-tier-a`.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use ultima_settings_ext_protocol::{DeclarativeWidget, ExtensionPageSchema};

pub fn config_root() -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
        .unwrap_or_else(|| PathBuf::from("/tmp"))
}

pub fn home_root() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| PathBuf::from("/tmp"))
}

pub fn default_extensions_state_path() -> PathBuf {
    config_root().join("ultima/extensions-state.json")
}

pub fn settings_json_path() -> PathBuf {
    config_root().join("ultima/settings.json")
}

pub fn read_settings_bool(key: &str, default_val: bool) -> bool {
    fs::read_to_string(settings_json_path())
        .ok()
        .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
        .and_then(|v| v.get(key)?.as_bool())
        .unwrap_or(default_val)
}

pub fn write_settings_bool(key: &str, val: bool) -> std::io::Result<()> {
    let path = settings_json_path();
    let mut root = fs::read_to_string(&path)
        .ok()
        .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
        .unwrap_or_else(|| serde_json::json!({}));
    if let Some(obj) = root.as_object_mut() {
        obj.insert(key.to_string(), serde_json::json!(val));
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, serde_json::to_string_pretty(&root).unwrap_or_else(|_| "{}".into()))?;
    fs::rename(&tmp, &path)?;
    Ok(())
}

pub fn read_cloud_providers_from_settings() -> Vec<String> {
    fs::read_to_string(settings_json_path())
        .ok()
        .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
        .and_then(|v| v.get("cloud_providers")?.as_array().cloned())
        .map(|arr| {
            arr.into_iter()
                .filter_map(|i| i.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

pub type ExtensionStateMap = BTreeMap<String, BTreeMap<String, String>>;

pub fn load_state_map(path: &Path) -> ExtensionStateMap {
    fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

pub fn save_state_map(path: &Path, map: &ExtensionStateMap) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("json.tmp");
    let json = serde_json::to_string_pretty(map).unwrap_or_else(|_| "{}".into());
    fs::write(&tmp, json)?;
    fs::rename(&tmp, path)?;
    Ok(())
}

/// Apply a raw string/JSON widget value onto a schema widget in place.
pub fn apply_widget_value_to_schema(
    schema: &mut ExtensionPageSchema,
    widget_id: &str,
    raw_value: &str,
) -> bool {
    let trimmed = raw_value.trim().trim_matches('"');
    for sec in &mut schema.sections {
        for widget in &mut sec.widgets {
            match widget {
                DeclarativeWidget::Toggle { id, value, .. } if id == widget_id => {
                    if let Ok(b) = trimmed.parse::<bool>() {
                        *value = b;
                        return true;
                    }
                    return false;
                }
                DeclarativeWidget::Slider { id, min, max, value, .. } if id == widget_id => {
                    if let Ok(v) = trimmed.parse::<f32>() {
                        *value = v.clamp(*min, *max);
                        return true;
                    }
                    return false;
                }
                DeclarativeWidget::Dropdown { id, options, selected, .. } if id == widget_id => {
                    if options.iter().any(|o| o == trimmed) {
                        *selected = trimmed.to_string();
                        return true;
                    }
                    return false;
                }
                _ => {}
            }
        }
    }
    false
}

/// Hydrate a freshly built schema with previously persisted widget values.
pub fn hydrate_schema_from_state(schema: &mut ExtensionPageSchema, map: &ExtensionStateMap) {
    if let Some(entries) = map.get(&schema.meta.id) {
        for (k, v) in entries {
            let _ = apply_widget_value_to_schema(schema, k, v);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ultima_settings_ext_protocol::{ExtensionMetadata, ExtensionSection};

    #[test]
    fn mutates_and_persists_extension_widget_state() {
        let mut schema = ExtensionPageSchema {
            meta: ExtensionMetadata {
                id: "test-ext".into(),
                title: "Test".into(),
                icon_name: "icon".into(),
                subtitle: "sub".into(),
            },
            sections: vec![ExtensionSection {
                title: "Main".into(),
                widgets: vec![
                    DeclarativeWidget::Toggle {
                        id: "flag".into(),
                        label: "Flag".into(),
                        description: None,
                        value: false,
                    },
                    DeclarativeWidget::Dropdown {
                        id: "mode".into(),
                        label: "Mode".into(),
                        options: vec!["A".into(), "B".into()],
                        selected: "A".into(),
                    },
                    DeclarativeWidget::Slider {
                        id: "gain".into(),
                        label: "Gain".into(),
                        min: 0.0,
                        max: 10.0,
                        value: 5.0,
                    },
                ],
            }],
        };

        assert!(apply_widget_value_to_schema(&mut schema, "flag", "true"));
        assert!(apply_widget_value_to_schema(&mut schema, "mode", "\"B\""));
        assert!(!apply_widget_value_to_schema(&mut schema, "mode", "Z"));
        assert!(apply_widget_value_to_schema(&mut schema, "gain", "99.0"));

        let path = std::env::temp_dir().join(format!("ultima_ext_state_{}.json", std::process::id()));
        let mut map = ExtensionStateMap::new();
        map.entry("test-ext".into())
            .or_default()
            .insert("mode".into(), "B".into());
        save_state_map(&path, &map).unwrap();
        let reloaded = load_state_map(&path);
        assert_eq!(reloaded["test-ext"]["mode"], "B");
        let _ = fs::remove_file(&path);
    }
}
