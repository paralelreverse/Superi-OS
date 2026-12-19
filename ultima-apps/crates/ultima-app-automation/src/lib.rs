//! Canonical `org.ultima.AppAutomation` D-Bus/MCP contract shared by all core
//! Ultima system apps (Files, Clock, Calendar, Media, Store) so Ultima Assistant
//! controls them deterministically without AT-SPI2 or pixel-clicking hacks.

use serde::{Deserialize, Serialize};

pub const APP_AUTOMATION_INTERFACE: &str = "org.ultima.AppAutomation";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppCapability {
    pub action_id: String,
    pub description: String,
    pub requires_confirmation: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AutomationResult {
    pub ok: bool,
    pub message: String,
    pub data_json: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActiveAppContext {
    pub app_id: String,
    pub active_uri: Option<String>,
    pub selection: Vec<String>,
}

#[zbus::proxy(interface = "org.ultima.AppAutomation")]
pub trait AppAutomation {
    fn get_capabilities(&self) -> zbus::Result<String>;
    fn execute_action(&self, action_id: &str, params_json: &str) -> zbus::Result<String>;
    fn get_active_context(&self) -> zbus::Result<String>;
}
