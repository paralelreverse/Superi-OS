//! Out-of-process Tier A Settings Extensions served over D-Bus
//! (`org.ultima.SettingsExtension.TierA`, 9 declarative pages):
//! Hardware: Printers & Scanners, QMK / VIA Keyboards, Bluetooth Audio, VR & Peripherals
//! Continuity & Accessibility: Cloud Sync, Phone Link, Parental Controls, Remote Help, Accessibility & Voice.

mod continuity;
mod hardware;
mod state;

use continuity::{
    accessibility_voice_schema, cloud_sync_schema, handle_continuity_action,
    handle_continuity_widget, parental_controls_schema, phone_link_schema, remote_help_schema,
};
use hardware::{
    bluetooth_audio_schema, handle_hardware_action, handle_hardware_widget, printers_schema,
    qmk_via_schema, vr_peripherals_schema,
};
use state::{
    apply_widget_value_to_schema, default_extensions_state_path, hydrate_schema_from_state,
    load_state_map, save_state_map, ExtensionStateMap,
};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use ultima_settings_ext_protocol::ExtensionPageSchema;
use zbus::{interface, ConnectionBuilder};

struct TierAExtensionService {
    schema: Arc<Mutex<ExtensionPageSchema>>,
    state_map: Arc<Mutex<ExtensionStateMap>>,
    state_path: PathBuf,
}

impl TierAExtensionService {
    fn new(
        mut schema: ExtensionPageSchema,
        state_map: Arc<Mutex<ExtensionStateMap>>,
        state_path: PathBuf,
    ) -> Self {
        {
            let guard = state_map.lock().expect("ext state lock");
            hydrate_schema_from_state(&mut schema, &guard);
        }
        Self {
            schema: Arc::new(Mutex::new(schema)),
            state_map,
            state_path,
        }
    }

    fn apply_and_persist(&self, widget_id: &str, value_json: &str) -> bool {
        let (ext_id, updated) = {
            let mut schema = self.schema.lock().expect("ext schema lock");
            let ok = apply_widget_value_to_schema(&mut schema, widget_id, value_json);
            (schema.meta.id.clone(), ok)
        };
        if updated {
            {
                let mut map = self.state_map.lock().expect("ext state lock");
                map.entry(ext_id.clone())
                    .or_default()
                    .insert(widget_id.to_string(), value_json.trim().trim_matches('"').to_string());
                let _ = save_state_map(&self.state_path, &map);
            }
            handle_hardware_widget(&ext_id, widget_id, value_json);
            handle_continuity_widget(&ext_id, widget_id, value_json);
        }
        updated
    }
}

#[interface(name = "org.ultima.SettingsExtension")]
impl TierAExtensionService {
    fn get_page_schema(&self) -> String {
        let guard = self.schema.lock().expect("ext schema lock");
        serde_json::to_string(&*guard).unwrap_or_else(|_| "{}".into())
    }

    fn set_widget_value(&self, widget_id: &str, value_json: &str) -> bool {
        let ok = self.apply_and_persist(widget_id, value_json);
        tracing::info!(%widget_id, %value_json, ok, "Extension widget value updated");
        ok
    }

    fn trigger_action(&self, action_id: &str) -> String {
        // Support interactive dropdown selection dispatched via `__set_widget__:<id>:<val>`
        if let Some(rest) = action_id.strip_prefix("__set_widget__:") {
            if let Some((wid, val)) = rest.split_once(':') {
                let ok = self.apply_and_persist(wid, val);
                return if ok {
                    format!("Updated {wid} = {val}")
                } else {
                    format!("Rejected value `{val}` for {wid}")
                };
            }
        }
        if let Some(res) = handle_hardware_action(action_id) {
            return res;
        }
        if let Some(res) = handle_continuity_action(action_id) {
            return res;
        }
        format!("ok:{action_id}")
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt()
        .with_env_filter("ultima_ext_tier_a=info")
        .init();

    let state_path = default_extensions_state_path();
    let state_map = Arc::new(Mutex::new(load_state_map(&state_path)));

    let make = |schema| TierAExtensionService::new(schema, state_map.clone(), state_path.clone());

    let _conn = ConnectionBuilder::session()?
        .name("org.ultima.SettingsExtension.TierA")?
        .serve_at("/org/ultima/SettingsExtension/Printers", make(printers_schema()))?
        .serve_at("/org/ultima/SettingsExtension/QmkVia", make(qmk_via_schema()))?
        .serve_at("/org/ultima/SettingsExtension/BluetoothAudio", make(bluetooth_audio_schema()))?
        .serve_at("/org/ultima/SettingsExtension/VrPeripherals", make(vr_peripherals_schema()))?
        .serve_at("/org/ultima/SettingsExtension/CloudSync", make(cloud_sync_schema()))?
        .serve_at("/org/ultima/SettingsExtension/PhoneLink", make(phone_link_schema()))?
        .serve_at("/org/ultima/SettingsExtension/ParentalControls", make(parental_controls_schema()))?
        .serve_at("/org/ultima/SettingsExtension/RemoteHelp", make(remote_help_schema()))?
        .serve_at("/org/ultima/SettingsExtension/AccessibilityVoice", make(accessibility_voice_schema()))?
        .build()
        .await?;

    tracing::info!("ultima-ext-tier-a serving 9 Tier A Settings Extensions over D-Bus");
    std::future::pending::<()>().await;
    Ok(())
}
