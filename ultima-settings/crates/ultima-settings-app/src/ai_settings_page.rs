//! `Local AI & Search` category page in Unified Settings:
//! - Master AI switch, Tier 2 multimodal search, `"Let Assistant use the internet"` (off by
//!   default, synced with `org.ultima.PermGuard.SetNetworkEnabled` for `app-ultima-assistant.scope`)
//! - Web search provider (`searxng`, `brave`, `kagi`, `mullvad_leta`), SearXNG URL, `libsecret`
//!   keyring API key management (keys are NEVER written to `settings.json`), and default weather city
//! - Sandboxed Python (`run_code`) opt-in + per-run confirmation toggles
//! - `"What Assistant remembers"` viewer, inline editor, add, delete, and clear backed by
//!   `~/.local/share/ultima/assistant/memory.json`.

use cosmic::app::Task;
use cosmic::iced::{Alignment, Length};
use cosmic::widget::{button, container, divider, scrollable, text, text_input, toggler, Column, Row};
use cosmic::Element;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub const ASSISTANT_APP_ID: &str = "org.ultima.Assistant";
pub const ASSISTANT_SCOPE_UNIT: &str = "app-ultima-assistant.scope";
pub const SEARCH_PROVIDERS: &[(&str, &str)] = &[
    ("searxng", "SearXNG (No Key)"),
    ("brave", "Brave Search API"),
    ("kagi", "Kagi Search API"),
    ("mullvad_leta", "Mullvad Leta"),
];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MemoryEntry {
    pub id: String,
    pub fact: String,
    pub created_at: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub embedding: Vec<f32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AiSettingsData {
    pub ai_master_enabled: bool,
    pub tier2_multimodal_search: bool,
    pub assistant_internet_enabled: bool,
    pub assistant_confirm_state_changes: bool,
    pub assistant_code_execution_enabled: bool,
    pub assistant_code_confirm_each_run: bool,
    pub assistant_search_provider: String,
    pub assistant_searxng_url: String,
    pub assistant_weather_city: String,
}

impl Default for AiSettingsData {
    fn default() -> Self {
        Self {
            ai_master_enabled: true,
            tier2_multimodal_search: false,
            assistant_internet_enabled: false,
            assistant_confirm_state_changes: true,
            assistant_code_execution_enabled: false,
            assistant_code_confirm_each_run: true,
            assistant_search_provider: "searxng".into(),
            assistant_searxng_url: String::new(),
            assistant_weather_city: String::new(),
        }
    }
}

pub fn settings_json_path() -> Result<PathBuf, String> {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
        .ok_or_else(|| {
            "Could not determine user config directory (XDG_CONFIG_HOME/HOME unset)".to_string()
        })?;
    Ok(base.join("ultima/settings.json"))
}

pub fn memory_json_path() -> Result<PathBuf, String> {
    let base = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
        .ok_or_else(|| {
            "Could not determine user data directory (XDG_DATA_HOME/HOME unset)".to_string()
        })?;
    Ok(base.join("ultima/assistant/memory.json"))
}

pub fn current_uid() -> u32 {
    if let Ok(raw) = fs::read_to_string("/proc/self/status") {
        for line in raw.lines() {
            if let Some(rest) = line.strip_prefix("Uid:") {
                if let Some(first) = rest.split_whitespace().next() {
                    if let Ok(uid) = first.parse::<u32>() {
                        return uid;
                    }
                }
            }
        }
    }
    1000
}

pub fn assistant_cgroup_rel_path() -> String {
    let uid = current_uid();
    format!("user.slice/user-{uid}.slice/user@{uid}.service/app.slice/{ASSISTANT_SCOPE_UNIT}")
}

pub fn load_ai_settings_from(path: &Path) -> AiSettingsData {
    let Ok(raw) = fs::read_to_string(path) else {
        return AiSettingsData::default();
    };
    let Ok(val) = serde_json::from_str::<Value>(&raw) else {
        return AiSettingsData::default();
    };
    let mut data = AiSettingsData::default();
    if let Some(b) = val.get("ai_master_enabled").and_then(Value::as_bool) {
        data.ai_master_enabled = b;
    }
    if let Some(b) = val.get("tier2_multimodal_search").and_then(Value::as_bool) {
        data.tier2_multimodal_search = b;
    }
    if let Some(b) = val.get("assistant_internet_enabled").and_then(Value::as_bool) {
        data.assistant_internet_enabled = b;
    }
    if let Some(b) = val
        .get("assistant_confirm_state_changes")
        .and_then(Value::as_bool)
    {
        data.assistant_confirm_state_changes = b;
    }
    if let Some(b) = val
        .get("assistant_code_execution_enabled")
        .and_then(Value::as_bool)
    {
        data.assistant_code_execution_enabled = b;
    }
    if let Some(b) = val
        .get("assistant_code_confirm_each_run")
        .and_then(Value::as_bool)
    {
        data.assistant_code_confirm_each_run = b;
    }
    if let Some(s) = val.get("assistant_search_provider").and_then(Value::as_str) {
        let trimmed = s.trim().to_ascii_lowercase();
        if SEARCH_PROVIDERS.iter().any(|(id, _)| *id == trimmed) {
            data.assistant_search_provider = trimmed;
        }
    }
    if let Some(s) = val.get("assistant_searxng_url").and_then(Value::as_str) {
        data.assistant_searxng_url = s.trim().to_string();
    }
    if let Some(s) = val.get("assistant_weather_city").and_then(Value::as_str) {
        data.assistant_weather_city = s.trim().to_string();
    }
    data
}

/// Persist ONLY non-secret AI settings into `settings.json` atomically (preserving unrelated keys).
/// API keys are strictly forbidden here and go exclusively into `libsecret` (`secret-tool`).
pub fn save_ai_settings_to(path: &Path, data: &AiSettingsData) -> std::io::Result<()> {
    let mut root = fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .unwrap_or_else(|| json!({}));
    if !root.is_object() {
        root = json!({});
    }
    if let Some(obj) = root.as_object_mut() {
        obj.insert("ai_master_enabled".into(), json!(data.ai_master_enabled));
        obj.insert(
            "tier2_multimodal_search".into(),
            json!(data.tier2_multimodal_search),
        );
        obj.insert(
            "assistant_internet_enabled".into(),
            json!(data.assistant_internet_enabled),
        );
        obj.insert(
            "assistant_confirm_state_changes".into(),
            json!(data.assistant_confirm_state_changes),
        );
        obj.insert(
            "assistant_code_execution_enabled".into(),
            json!(data.assistant_code_execution_enabled),
        );
        obj.insert(
            "assistant_code_confirm_each_run".into(),
            json!(data.assistant_code_confirm_each_run),
        );
        obj.insert(
            "assistant_search_provider".into(),
            json!(data.assistant_search_provider),
        );
        obj.insert(
            "assistant_searxng_url".into(),
            json!(data.assistant_searxng_url.trim()),
        );
        obj.insert(
            "assistant_weather_city".into(),
            json!(data.assistant_weather_city.trim()),
        );
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, serde_json::to_string_pretty(&root).unwrap_or_default())?;
    fs::rename(&tmp, path)?;
    Ok(())
}

pub fn load_memories_from(path: &Path) -> Vec<MemoryEntry> {
    fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

pub fn save_memories_to(path: &Path, entries: &[MemoryEntry]) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(parent, fs::Permissions::from_mode(0o700));
        }
    }
    let tmp = path.with_extension("json.tmp");
    let json = serde_json::to_string_pretty(entries).unwrap_or_else(|_| "[]".into());
    let mut opts = fs::OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut file = opts.open(&tmp)?;
    file.write_all(json.as_bytes())?;
    drop(file);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600))?;
    }
    fs::rename(&tmp, path)?;
    Ok(())
}

pub fn next_memory_id(entries: &[MemoryEntry]) -> String {
    let max_n = entries
        .iter()
        .filter_map(|e| e.id.strip_prefix("mem-")?.parse::<u64>().ok())
        .max()
        .unwrap_or(0);
    format!("mem-{}", max_n + 1)
}

pub fn update_memory_fact(path: &Path, id: &str, new_fact: &str) -> Result<Vec<MemoryEntry>, String> {
    let clean = new_fact.trim();
    if clean.is_empty() {
        return Err("Memory fact cannot be empty".into());
    }
    let mut entries = load_memories_from(path);
    if let Some(item) = entries.iter_mut().find(|e| e.id == id) {
        item.fact = clean.to_string();
        item.embedding.clear(); // Force re-index on next embedding pass
        save_memories_to(path, &entries).map_err(|e| format!("Failed saving memory.json: {e}"))?;
        Ok(entries)
    } else {
        Err(format!("Memory `{id}` not found"))
    }
}

pub fn delete_memory_by_id(path: &Path, id: &str) -> Result<Vec<MemoryEntry>, String> {
    let mut entries = load_memories_from(path);
    entries.retain(|e| e.id != id);
    save_memories_to(path, &entries).map_err(|e| format!("Failed saving memory.json: {e}"))?;
    Ok(entries)
}

pub fn add_memory_fact(path: &Path, fact: &str) -> Result<Vec<MemoryEntry>, String> {
    let clean = fact.trim();
    if clean.is_empty() {
        return Err("Enter a fact before adding".into());
    }
    let mut entries = load_memories_from(path);
    let id = next_memory_id(&entries);
    entries.push(MemoryEntry {
        id,
        fact: clean.to_string(),
        created_at: "saved-in-settings".into(),
        embedding: Vec::new(),
    });
    save_memories_to(path, &entries).map_err(|e| format!("Failed saving memory.json: {e}"))?;
    Ok(entries)
}

fn has_secret_key(provider: &str) -> bool {
    Command::new("secret-tool")
        .args([
            "lookup",
            "service",
            "ultima-assistant",
            "provider",
            provider,
        ])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| !String::from_utf8_lossy(&o.stdout).trim().is_empty())
        .unwrap_or(false)
}

fn store_secret_key(provider: &str, api_key: &str) -> Result<(), String> {
    let trimmed = api_key.trim();
    if trimmed.is_empty() {
        return Err("Enter a non-empty API key before saving to keyring.".into());
    }
    let mut child = Command::new("secret-tool")
        .args([
            "store",
            "--label=Ultima Assistant Search API Key",
            "service",
            "ultima-assistant",
            "provider",
            provider,
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("Could not run secret-tool (libsecret): {e}"))?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin
            .write_all(trimmed.as_bytes())
            .map_err(|e| format!("Failed piping API key to secret-tool: {e}"))?;
    }
    let out = child
        .wait_with_output()
        .map_err(|e| format!("secret-tool failed: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "secret-tool store failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    Ok(())
}

fn clear_secret_key(provider: &str) -> Result<(), String> {
    let status = Command::new("secret-tool")
        .args([
            "clear",
            "service",
            "ultima-assistant",
            "provider",
            provider,
        ])
        .status()
        .map_err(|e| format!("Could not run secret-tool: {e}"))?;
    if !status.success() {
        return Err(format!("secret-tool clear exited with {status}"));
    }
    Ok(())
}

async fn sync_assistant_network_kill_switch(online: bool) -> String {
    let scope = assistant_cgroup_rel_path();
    let Ok(conn) = zbus::Connection::session().await else {
        return format!(
            "Saved setting (Assistant internet {}). Session D-Bus unavailable to sync ultima-perm-guard.",
            if online { "ON" } else { "OFF" }
        );
    };
    match conn
        .call_method(
            Some("org.ultima.PermGuard"),
            "/org/ultima/PermGuard",
            Some("org.ultima.PermGuard"),
            "SetNetworkEnabled",
            &(ASSISTANT_APP_ID, scope.as_str(), online),
        )
        .await
    {
        Ok(_) => format!(
            "Assistant internet is {} (synced app-ultima-assistant.scope firewall rule; loopback 127.0.0.1 kept open).",
            if online { "ON" } else { "OFF" }
        ),
        Err(e) => format!(
            "Saved setting (Assistant internet {}), but ultima-perm-guard did not reply: {e}",
            if online { "ON" } else { "OFF" }
        ),
    }
}

#[derive(Debug, Clone)]
pub enum AiSettingsMessage {
    ToggleMasterAi(bool),
    ToggleTier2Search(bool),
    ToggleAssistantInternet(bool),
    ToggleConfirmStateChanges(bool),
    ToggleCodeExecution(bool),
    ToggleCodeConfirmEachRun(bool),
    SelectSearchProvider(String),
    SearxngUrlChanged(String),
    SaveSearxngUrl,
    ApiKeyDraftChanged(String),
    SaveApiKeyToKeyring,
    ClearApiKeyFromKeyring,
    WeatherCityChanged(String),
    SaveWeatherCity,
    ProbeHardware,
    RefreshMemories,
    NewMemoryDraftChanged(String),
    AddMemory,
    MemoryDraftChanged(String, String),
    SaveMemory(String),
    DeleteMemory(String),
    ClearAllMemories,
    KeyringActionCompleted(bool, String),
    StatusMessage(String),
}

pub struct AiSettingsPageState {
    pub data: AiSettingsData,
    pub api_key_draft: String,
    pub provider_key_configured: bool,
    pub memories: Vec<MemoryEntry>,
    pub memory_drafts: BTreeMap<String, String>,
    pub new_memory_draft: String,
    pub status: String,
}

impl Default for AiSettingsPageState {
    fn default() -> Self {
        let mut s = Self {
            data: AiSettingsData::default(),
            api_key_draft: String::new(),
            provider_key_configured: false,
            memories: Vec::new(),
            memory_drafts: BTreeMap::new(),
            new_memory_draft: String::new(),
            status: String::new(),
        };
        s.reload();
        s
    }
}

impl AiSettingsPageState {
    pub fn is_web_search_ready(&self) -> bool {
        if self.data.assistant_search_provider == "searxng" {
            !self.data.assistant_searxng_url.trim().is_empty()
        } else {
            self.provider_key_configured
        }
    }

    pub fn reload(&mut self) {
        if let Ok(path) = settings_json_path() {
            self.data = load_ai_settings_from(&path);
        }
        self.provider_key_configured = if self.data.assistant_search_provider == "searxng" {
            false
        } else {
            has_secret_key(&self.data.assistant_search_provider)
        };
        self.reload_memories();
    }

    pub fn reload_memories(&mut self) {
        if let Ok(path) = memory_json_path() {
            self.memories = load_memories_from(&path);
        } else {
            self.memories.clear();
        }
        self.memory_drafts = self
            .memories
            .iter()
            .map(|m| (m.id.clone(), m.fact.clone()))
            .collect();
    }

    fn persist_settings(&mut self) {
        match settings_json_path() {
            Ok(path) => {
                if let Err(e) = save_ai_settings_to(&path, &self.data) {
                    self.status = format!("Failed saving settings.json: {e}");
                }
            }
            Err(e) => self.status = e,
        }
    }

    pub fn update(&mut self, msg: AiSettingsMessage) -> Task<crate::Message> {
        match msg {
            AiSettingsMessage::ToggleMasterAi(v) => {
                self.data.ai_master_enabled = v;
                self.persist_settings();
                let effective_online =
                    self.data.ai_master_enabled && self.data.assistant_internet_enabled;
                Task::perform(
                    async move { sync_assistant_network_kill_switch(effective_online).await },
                    |s| cosmic::Action::App(crate::Message::AiSettings(AiSettingsMessage::StatusMessage(s))),
                )
            }
            AiSettingsMessage::ToggleTier2Search(v) => {
                self.data.tier2_multimodal_search = v;
                self.persist_settings();
                self.status = format!(
                    "Tier 2 multimodal search is now {}.",
                    if v { "ON" } else { "OFF" }
                );
                Task::none()
            }
            AiSettingsMessage::ToggleAssistantInternet(v) => {
                self.data.assistant_internet_enabled = v;
                self.persist_settings();
                let effective_online =
                    self.data.ai_master_enabled && self.data.assistant_internet_enabled;
                Task::perform(
                    async move { sync_assistant_network_kill_switch(effective_online).await },
                    |s| cosmic::Action::App(crate::Message::AiSettings(AiSettingsMessage::StatusMessage(s))),
                )
            }
            AiSettingsMessage::ToggleConfirmStateChanges(v) => {
                self.data.assistant_confirm_state_changes = v;
                self.persist_settings();
                self.status = format!(
                    "State-change confirmation is now {}.",
                    if v { "ON" } else { "OFF" }
                );
                Task::none()
            }
            AiSettingsMessage::ToggleCodeExecution(v) => {
                self.data.assistant_code_execution_enabled = v;
                self.persist_settings();
                self.status = format!(
                    "Sandboxed Python (`run_code`) is now {}.",
                    if v { "ON" } else { "OFF" }
                );
                Task::none()
            }
            AiSettingsMessage::ToggleCodeConfirmEachRun(v) => {
                self.data.assistant_code_confirm_each_run = v;
                self.persist_settings();
                self.status = format!(
                    "Confirm every Python run is now {}.",
                    if v { "ON" } else { "OFF" }
                );
                Task::none()
            }
            AiSettingsMessage::SelectSearchProvider(provider) => {
                self.data.assistant_search_provider = provider.clone();
                self.api_key_draft.clear();
                self.provider_key_configured =
                    provider != "searxng" && has_secret_key(&provider);
                self.persist_settings();
                self.status = format!("Web search provider set to `{provider}`.");
                Task::none()
            }
            AiSettingsMessage::SearxngUrlChanged(v) => {
                self.data.assistant_searxng_url = v;
                Task::none()
            }
            AiSettingsMessage::SaveSearxngUrl => {
                self.persist_settings();
                self.status = format!(
                    "Saved SearXNG URL: {}",
                    if self.data.assistant_searxng_url.trim().is_empty() {
                        "(cleared)"
                    } else {
                        self.data.assistant_searxng_url.trim()
                    }
                );
                Task::none()
            }
            AiSettingsMessage::ApiKeyDraftChanged(v) => {
                self.api_key_draft = v;
                Task::none()
            }
            AiSettingsMessage::SaveApiKeyToKeyring => {
                let provider = self.data.assistant_search_provider.clone();
                let secret = std::mem::take(&mut self.api_key_draft);
                Task::perform(
                    async move {
                        match store_secret_key(&provider, &secret) {
                            Ok(()) => (
                                true,
                                format!(
                                    "Stored `{provider}` API key in system keyring (libsecret). Not written to settings.json."
                                ),
                            ),
                            Err(e) => (false, e),
                        }
                    },
                    |(ok, s)| {
                        cosmic::Action::App(crate::Message::AiSettings(
                            AiSettingsMessage::KeyringActionCompleted(ok, s),
                        ))
                    },
                )
            }
            AiSettingsMessage::ClearApiKeyFromKeyring => {
                let provider = self.data.assistant_search_provider.clone();
                self.api_key_draft.clear();
                Task::perform(
                    async move {
                        match clear_secret_key(&provider) {
                            Ok(()) => (
                                false,
                                format!("Removed `{provider}` API key from system keyring."),
                            ),
                            Err(e) => (false, e),
                        }
                    },
                    |(ok, s)| {
                        cosmic::Action::App(crate::Message::AiSettings(
                            AiSettingsMessage::KeyringActionCompleted(ok, s),
                        ))
                    },
                )
            }
            AiSettingsMessage::KeyringActionCompleted(configured, msg) => {
                self.provider_key_configured = configured;
                self.status = msg;
                Task::none()
            }
            AiSettingsMessage::WeatherCityChanged(v) => {
                self.data.assistant_weather_city = v;
                Task::none()
            }
            AiSettingsMessage::SaveWeatherCity => {
                self.persist_settings();
                self.status = format!(
                    "Saved default weather city: {}",
                    if self.data.assistant_weather_city.trim().is_empty() {
                        "(none — Assistant will ask)"
                    } else {
                        self.data.assistant_weather_city.trim()
                    }
                );
                Task::none()
            }
            AiSettingsMessage::ProbeHardware => Task::perform(
                async move {
                    Command::new("ultima-ai-dispatch")
                        .arg("--probe")
                        .output()
                        .ok()
                        .filter(|o| o.status.success())
                        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
                        .filter(|s| !s.is_empty())
                        .unwrap_or_else(|| "ultima-ai-dispatch unavailable in current session".into())
                },
                |s| cosmic::Action::App(crate::Message::AiSettings(AiSettingsMessage::StatusMessage(s))),
            ),
            AiSettingsMessage::RefreshMemories => {
                self.reload_memories();
                self.status = format!("Loaded {} remembered fact(s).", self.memories.len());
                Task::none()
            }
            AiSettingsMessage::NewMemoryDraftChanged(v) => {
                self.new_memory_draft = v;
                Task::none()
            }
            AiSettingsMessage::AddMemory => {
                let fact = std::mem::take(&mut self.new_memory_draft);
                match memory_json_path().and_then(|p| add_memory_fact(&p, &fact)) {
                    Ok(entries) => {
                        self.memories = entries;
                        self.memory_drafts = self
                            .memories
                            .iter()
                            .map(|m| (m.id.clone(), m.fact.clone()))
                            .collect();
                        self.status = "Added fact to Assistant memory.".into();
                    }
                    Err(e) => self.status = e,
                }
                Task::none()
            }
            AiSettingsMessage::MemoryDraftChanged(id, val) => {
                self.memory_drafts.insert(id, val);
                Task::none()
            }
            AiSettingsMessage::SaveMemory(id) => {
                let updated = self.memory_drafts.get(&id).cloned().unwrap_or_default();
                match memory_json_path().and_then(|p| update_memory_fact(&p, &id, &updated)) {
                    Ok(entries) => {
                        self.memories = entries;
                        self.status = format!("Updated memory `{id}`.");
                    }
                    Err(e) => self.status = e,
                }
                Task::none()
            }
            AiSettingsMessage::DeleteMemory(id) => {
                match memory_json_path().and_then(|p| delete_memory_by_id(&p, &id)) {
                    Ok(entries) => {
                        self.memories = entries;
                        self.memory_drafts.remove(&id);
                        self.status = format!("Deleted memory `{id}`.");
                    }
                    Err(e) => self.status = e,
                }
                Task::none()
            }
            AiSettingsMessage::ClearAllMemories => {
                match memory_json_path()
                    .and_then(|p| save_memories_to(&p, &[]).map_err(|e| format!("Failed clearing memory.json: {e}")))
                {
                    Ok(()) => {
                        self.memories.clear();
                        self.memory_drafts.clear();
                        self.status = "Cleared all Assistant memories.".into();
                    }
                    Err(e) => self.status = e,
                }
                Task::none()
            }
            AiSettingsMessage::StatusMessage(s) => {
                self.status = s;
                Task::none()
            }
        }
    }

    pub fn view(&self) -> Element<'_, AiSettingsMessage> {
        let effective_online =
            self.data.ai_master_enabled && self.data.assistant_internet_enabled;

        let mut col = Column::new()
            .spacing(12)
            .width(Length::Fill)
            .push(text("Local AI Engine: LFM3-VL 2B (sandboxed llama-server, --jinja, loopback 127.0.0.1:11435)").size(13))
            .push(
                Row::new()
                    .spacing(12)
                    .align_y(Alignment::Center)
                    .push(
                        Column::new()
                            .width(Length::Fill)
                            .push(text("Master Local AI Switch").size(13))
                            .push(text("Off disables local models, search enrichment, voice ASR, and Assistant internet.").size(11)),
                    )
                    .push(toggler(self.data.ai_master_enabled).on_toggle(AiSettingsMessage::ToggleMasterAi)),
            )
            .push(
                Row::new()
                    .spacing(12)
                    .align_y(Alignment::Center)
                    .push(
                        Column::new()
                            .width(Length::Fill)
                            .push(text("Tier 2 Multimodal Search").size(13))
                            .push(text("EmbeddingGemma 2 + rare document summaries on AC power.").size(11)),
                    )
                    .push(toggler(self.data.tier2_multimodal_search).on_toggle(AiSettingsMessage::ToggleTier2Search)),
            )
            .push(
                Row::new()
                    .spacing(12)
                    .align_y(Alignment::Center)
                    .push(
                        Column::new()
                            .width(Length::Fill)
                            .push(text("Confirm Assistant State Changes").size(13))
                            .push(text("Ask before deleting files, toggling hardware, editing calendar/alarms, or running mutations. Always enforced after reading web content.").size(11)),
                    )
                    .push(
                        toggler(self.data.assistant_confirm_state_changes)
                            .on_toggle(AiSettingsMessage::ToggleConfirmStateChanges),
                    ),
            )
            .push(button::standard("Probe AI Hardware Backend").on_press(AiSettingsMessage::ProbeHardware))
            .push(divider::horizontal::default())
            .push(text("Online Tools (Offline by Default)").size(15))
            .push(
                Row::new()
                    .spacing(12)
                    .align_y(Alignment::Center)
                    .push(
                        Column::new()
                            .width(Length::Fill)
                            .push(text("Let Assistant use the internet").size(13))
                            .push(text(if effective_online {
                                "ON: Web search, Open-Meteo weather, and ECB currency rates are enabled. Personal files/chats stay local; every web lookup shows 🌐 in the trace."
                            } else {
                                "OFF (default): app-ultima-assistant.scope is blocked from the internet by ultima-perm-guard while loopback 127.0.0.1 stays open."
                            }).size(11)),
                    )
                    .push(
                        toggler(self.data.assistant_internet_enabled)
                            .on_toggle(AiSettingsMessage::ToggleAssistantInternet),
                    ),
            );

        // Search provider picker
        let mut prov_row = Row::new().spacing(8).align_y(Alignment::Center);
        for &(id, label) in SEARCH_PROVIDERS {
            if self.data.assistant_search_provider == id {
                prov_row = prov_row
                    .push(button::suggested(label).on_press(AiSettingsMessage::SelectSearchProvider(id.into())));
            } else {
                prov_row = prov_row
                    .push(button::standard(label).on_press(AiSettingsMessage::SelectSearchProvider(id.into())));
            }
        }
        col = col
            .push(text("Web Search Provider (plain UltimaAssistant/1 UA, zero cookies)").size(12))
            .push(prov_row);

        if effective_online && !self.is_web_search_ready() {
            let prompt = if self.data.assistant_search_provider == "searxng" {
                "Web search isn't set up yet — enter your SearXNG instance URL below (localhost, LAN, or public) and click Save URL."
            } else {
                "Web search isn't set up yet — enter your API key below and click Save to Keyring."
            };
            col = col.push(
                container(text(prompt).size(12))
                    .padding(8)
                    .width(Length::Fill)
                    .class(cosmic::theme::Container::Card),
            );
        }

        if self.data.assistant_search_provider == "searxng" {
            col = col.push(
                Row::new()
                    .spacing(8)
                    .align_y(Alignment::Center)
                    .push(
                        text_input(
                            "SearXNG instance URL (e.g. https://search.example.org)",
                            &self.data.assistant_searxng_url,
                        )
                        .on_input(AiSettingsMessage::SearxngUrlChanged)
                        .on_submit(|_| AiSettingsMessage::SaveSearxngUrl)
                        .width(Length::Fill),
                    )
                    .push(button::standard("Save URL").on_press(AiSettingsMessage::SaveSearxngUrl)),
            );
        } else {
            col = col.push(
                Row::new()
                    .spacing(8)
                    .align_y(Alignment::Center)
                    .push(
                        text_input(
                            "Enter API key (stored in libsecret keyring, never settings.json)",
                            &self.api_key_draft,
                        )
                        .password()
                        .on_input(AiSettingsMessage::ApiKeyDraftChanged)
                        .on_submit(|_| AiSettingsMessage::SaveApiKeyToKeyring)
                        .width(Length::Fill),
                    )
                    .push(
                        button::suggested("Save to Keyring")
                            .on_press(AiSettingsMessage::SaveApiKeyToKeyring),
                    )
                    .push(
                        button::destructive("Clear Key")
                            .on_press(AiSettingsMessage::ClearApiKeyFromKeyring),
                    ),
            );
        }

        // Default weather city (zero GPS / IP geolocation)
        col = col.push(
            Row::new()
                .spacing(8)
                .align_y(Alignment::Center)
                .push(
                    text_input(
                        "Default Weather City (optional — never uses GPS or IP geolocation)",
                        &self.data.assistant_weather_city,
                    )
                    .on_input(AiSettingsMessage::WeatherCityChanged)
                    .on_submit(|_| AiSettingsMessage::SaveWeatherCity)
                    .width(Length::Fill),
                )
                .push(button::standard("Save City").on_press(AiSettingsMessage::SaveWeatherCity)),
        );

        // Sandboxed Python (run_code)
        col = col
            .push(divider::horizontal::default())
            .push(text("Sandboxed Code Execution").size(15))
            .push(
                Row::new()
                    .spacing(12)
                    .align_y(Alignment::Center)
                    .push(
                        Column::new()
                            .width(Length::Fill)
                            .push(text("Allow Sandboxed Python (`run_code`)").size(13))
                            .push(text("Runs Python 3 inside Bubblewrap (`bwrap --unshare-all`): no network, no /home, 10s CPU, 256 MB RAM, read-only attachments.").size(11)),
                    )
                    .push(
                        toggler(self.data.assistant_code_execution_enabled)
                            .on_toggle(AiSettingsMessage::ToggleCodeExecution),
                    ),
            )
            .push(
                Row::new()
                    .spacing(12)
                    .align_y(Alignment::Center)
                    .push(text("Confirm every Python script before running").width(Length::Fill))
                    .push(
                        toggler(self.data.assistant_code_confirm_each_run)
                            .on_toggle(AiSettingsMessage::ToggleCodeConfirmEachRun),
                    ),
            );

        // "What Assistant remembers"
        col = col
            .push(divider::horizontal::default())
            .push(
                Row::new()
                    .spacing(8)
                    .align_y(Alignment::Center)
                    .push(text("What Assistant remembers").size(15).width(Length::Fill))
                    .push(button::standard("Refresh").on_press(AiSettingsMessage::RefreshMemories))
                    .push(button::destructive("Clear All").on_press(AiSettingsMessage::ClearAllMemories)),
            )
            .push(text("Stored locally in ~/.local/share/ultima/assistant/memory.json. Edit or delete any fact anytime.").size(11))
            .push(
                Row::new()
                    .spacing(8)
                    .align_y(Alignment::Center)
                    .push(
                        text_input("Add a fact or preference...", &self.new_memory_draft)
                            .on_input(AiSettingsMessage::NewMemoryDraftChanged)
                            .on_submit(|_| AiSettingsMessage::AddMemory)
                            .width(Length::Fill),
                    )
                    .push(button::suggested("Add").on_press(AiSettingsMessage::AddMemory)),
            );

        if self.memories.is_empty() {
            col = col.push(text("Assistant has no saved memories yet.").size(12));
        } else {
            for mem in &self.memories {
                let id = mem.id.clone();
                let id_for_change = id.clone();
                let id_for_save = id.clone();
                let id_for_delete = id.clone();
                let draft = self
                    .memory_drafts
                    .get(&mem.id)
                    .map(String::as_str)
                    .unwrap_or(&mem.fact);
                col = col.push(
                    container(
                        Row::new()
                            .spacing(8)
                            .align_y(Alignment::Center)
                            .push(text(format!("[{}]", mem.id)).size(11))
                            .push(
                                text_input("Remembered fact", draft)
                                    .on_input(move |v| {
                                        AiSettingsMessage::MemoryDraftChanged(
                                            id_for_change.clone(),
                                            v,
                                        )
                                    })
                                    .width(Length::Fill),
                            )
                            .push(
                                button::standard("Save")
                                    .on_press(AiSettingsMessage::SaveMemory(id_for_save)),
                            )
                            .push(
                                button::destructive("Delete")
                                    .on_press(AiSettingsMessage::DeleteMemory(id_for_delete)),
                            ),
                    )
                    .padding(6)
                    .class(cosmic::theme::Container::Card),
                );
            }
        }

        if !self.status.is_empty() {
            col = col
                .push(divider::horizontal::default())
                .push(text(&self.status).size(12));
        }

        scrollable(col).height(Length::Fill).into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_roundtrip_preserves_unrelated_keys_and_never_stores_api_keys() {
        let path = std::env::temp_dir().join(format!(
            "ultima_ai_settings_test_{}.json",
            std::process::id()
        ));
        let _ = fs::remove_file(&path);
        fs::write(&path, r#"{"clear_wall_start_menu": true}"#).unwrap();

        let mut data = load_ai_settings_from(&path);
        assert!(!data.assistant_internet_enabled);
        assert!(!data.assistant_code_execution_enabled);
        assert!(data.assistant_code_confirm_each_run);

        data.assistant_internet_enabled = true;
        data.assistant_search_provider = "brave".into();
        data.assistant_weather_city = "Prague".into();
        save_ai_settings_to(&path, &data).unwrap();

        let raw = fs::read_to_string(&path).unwrap();
        assert!(raw.contains("\"clear_wall_start_menu\": true"));
        assert!(!raw.contains("api_key"));

        let reloaded = load_ai_settings_from(&path);
        assert_eq!(reloaded, data);
        let _ = fs::remove_file(&path);
    }

    #[test]
    fn memories_add_edit_and_delete_roundtrip() {
        let path = std::env::temp_dir().join(format!(
            "ultima_settings_memory_test_{}.json",
            std::process::id()
        ));
        let _ = fs::remove_file(&path);

        let after_add = add_memory_fact(&path, "User prefers metric units").unwrap();
        assert_eq!(after_add.len(), 1);
        assert_eq!(after_add[0].id, "mem-1");

        let after_edit = update_memory_fact(&path, "mem-1", "User prefers Celsius and km").unwrap();
        assert_eq!(after_edit[0].fact, "User prefers Celsius and km");

        let after_del = delete_memory_by_id(&path, "mem-1").unwrap();
        assert!(after_del.is_empty());

        let _ = fs::remove_file(&path);
    }
}
