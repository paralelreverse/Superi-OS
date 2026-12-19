//! Canonical `org.ultima.SettingsExtension` declarative D-Bus UI protocol.
//! Out-of-process hardware extensions serve declarative widget schemas rendered
//! natively in `libcosmic` by `ultima-settings-app` (zero `.so` ABI breakage,
//! crash-isolated, automatically themed).

use serde::{Deserialize, Serialize};

pub const SETTINGS_EXTENSION_INTERFACE: &str = "org.ultima.SettingsExtension";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExtensionMetadata {
    pub id: String,
    pub title: String,
    pub icon_name: String,
    pub subtitle: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum WidgetValue {
    Bool(bool),
    Float(f32),
    String(String),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum DeclarativeWidget {
    Toggle {
        id: String,
        label: String,
        description: Option<String>,
        value: bool,
    },
    Slider {
        id: String,
        label: String,
        min: f32,
        max: f32,
        value: f32,
    },
    Dropdown {
        id: String,
        label: String,
        options: Vec<String>,
        selected: String,
    },
    ActionButton {
        id: String,
        label: String,
    },
    StatusBanner {
        title: String,
        detail: String,
    },
    KeymapPreview {
        id: String,
        layer: u8,
        summary: String,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExtensionSection {
    pub title: String,
    pub widgets: Vec<DeclarativeWidget>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExtensionPageSchema {
    pub meta: ExtensionMetadata,
    pub sections: Vec<ExtensionSection>,
}

#[zbus::proxy(interface = "org.ultima.SettingsExtension")]
pub trait SettingsExtension {
    fn get_page_schema(&self) -> zbus::Result<String>;
    fn set_widget_value(&self, widget_id: &str, value_json: &str) -> zbus::Result<bool>;
    fn trigger_action(&self, action_id: &str) -> zbus::Result<String>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrips_declarative_extension_schema() {
        let schema = ExtensionPageSchema {
            meta: ExtensionMetadata {
                id: "bt-audio".into(),
                title: "Bluetooth Audio".into(),
                icon_name: "audio-headphones-symbolic".into(),
                subtitle: "Galaxy Buds, AirPods (librepods), Sony XM5+".into(),
            },
            sections: vec![ExtensionSection {
                title: "Noise Control".into(),
                widgets: vec![DeclarativeWidget::Dropdown {
                    id: "anc_mode".into(),
                    label: "Active Noise Cancellation".into(),
                    options: vec!["ANC".into(), "Transparency".into(), "Ambient".into(), "Off".into()],
                    selected: "ANC".into(),
                }],
            }],
        };
        let json = serde_json::to_string(&schema).unwrap();
        let decoded: ExtensionPageSchema = serde_json::from_str(&json).unwrap();
        assert_eq!(decoded, schema);
    }
}
