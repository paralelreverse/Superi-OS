//! The assistant: downloading its model, what it may do, and what it remembers.

use crate::protos::tools::*;
use crate::protos::{Control, Group, Value, group, item};
use serde_json::{Value as Json, json};
use std::path::PathBuf;

pub struct Model {
    pub id: &'static str,
    pub name: &'static str,
    pub detail: &'static str,
    pub bytes: u64,
    /// Memory the PC should have, in GB.
    pub memory: f32,
}

/// The addresses and checksums are in `/usr/share/ultima/ai/models.json`, used by the download service.
pub const MODELS: [Model; 2] = [
    Model { id: "small", name: "Small", detail: "Quick, for PCs with 4 GB of memory. Fine for short questions, makes more mistakes.", bytes: 563_036_064, memory: 3.5 },
    Model { id: "standard", name: "Standard", detail: "Better answers, and understands pictures. For PCs with 8 GB of memory or more.", bytes: 1_302_659_680, memory: 7.0 },
];

const STATE: &str = "/run/ultima-ai/download.json";
const ACTIVE: &str = "/var/lib/ultima-ai/models/active";

pub fn installed_model() -> Option<&'static Model> {
    let id = std::fs::read_to_string(ACTIVE).ok()?;
    MODELS.iter().find(|m| m.id == id.trim())
}

fn memory_gb() -> f32 {
    let info = std::fs::read_to_string("/proc/meminfo").unwrap_or_default();
    let kb: f32 = info.lines().next().and_then(|l| l.split_whitespace().nth(1)).and_then(|n| n.parse().ok()).unwrap_or(0.0);
    kb / 1_048_576.0
}

async fn free_bytes(path: &str) -> u64 {
    let t = out("df", &["--output=avail", "-B1", path]).await.unwrap_or_default();
    t.lines().nth(1).and_then(|n| n.trim().parse().ok()).unwrap_or(0)
}

pub async fn download(_: String) -> Vec<Group> {
    let state: Json = std::fs::read_to_string(STATE).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
    let here = installed_model();
    let mut groups = Vec::new();
    if state["state"] == "loading" || state["state"] == "checking" {
        let (done, total) = (state["bytes"].as_u64().unwrap_or(0), state["total"].as_u64().unwrap_or(1).max(1));
        let part = done as f32 / total as f32;
        let text = if state["state"] == "checking" {
            "Checking that everything arrived…".to_string()
        } else {
            format!("{:.0} % · {} of {}", part * 100.0, size(done), size(total))
        };
        groups.push(group("", vec![
            item("", "Downloading AI", "You can go on using the PC, and close this window", Control::Progress { part, text }),
            item("cancel", "Stop", "What has arrived is kept. The next download continues from there.", Control::Button("Stop".into())),
        ]));
        return groups;
    }
    if state["state"] == "failed" {
        groups.push(group("", vec![note("The download stopped", state["message"].as_str().unwrap_or("Check the internet connection and try again."))]));
    }
    if let Some(m) = here {
        groups.push(group("On this PC", vec![
            item("", m.name, m.detail, Control::Info(size(m.bytes))),
            item("remove", "Remove", "Frees the space. The assistant stops answering.", Control::Danger { button: "Remove".into(), question: "Remove the AI from this PC?".into() }),
        ]));
    } else {
        groups.push(group("", vec![note("Not downloaded yet", "The assistant needs this to answer. It then works on this PC, without the internet, and nothing you write leaves it.")]));
    }
    let memory = memory_gb();
    let free = free_bytes("/var").await;
    let mut others = Vec::new();
    for m in MODELS.iter().filter(|m| here.is_none_or(|h| h.id != m.id)) {
        let control = if free < m.bytes + 2_000_000_000 {
            Control::Info(format!("Needs {} free space", size(m.bytes + 2_000_000_000)))
        } else if memory < m.memory {
            Control::Danger {
                button: format!("Download ({})", size(m.bytes)),
                question: format!("This PC has {memory:.0} GB of memory. {} will be very slow on it, and other apps may be closed. Download it anyway?", m.name),
            }
        } else {
            Control::Button(format!("Download ({})", size(m.bytes)))
        };
        others.push(item(m.id, m.name, m.detail, control));
    }
    groups.push(group(if here.is_some() { "Replace it with" } else { "Choose one" }, others));
    groups
}

pub async fn download_act(_: String, id: String, _: Value) -> Result<String, String> {
    match id.as_str() {
        "cancel" => helper(&["ai-cancel"]).await,
        "remove" => helper(&["ai-remove"]).await.map(|_| "Removed.".into()),
        model => helper(&["ai-download", model]).await,
    }
}

// --------------------------------------------------------------------------- assistant

fn memory_file() -> PathBuf {
    dirs::data_dir().unwrap_or_default().join("ultima/assistant/memory.json")
}

fn memories() -> Vec<Json> {
    std::fs::read_to_string(memory_file()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

fn save_memories(all: &[Json]) -> Result<String, String> {
    use std::os::unix::fs::PermissionsExt;
    shared::save(&memory_file(), &json!(all))?;
    let _ = std::fs::set_permissions(memory_file(), std::fs::Permissions::from_mode(0o600));
    Ok(String::new())
}

pub async fn assistant(arg: String) -> Vec<Group> {
    if arg == "memory" {
        let mut items: Vec<_> = memories()
            .iter()
            .map(|m| item(format!("forget {}", m["id"].as_str().unwrap_or("")), m["fact"].as_str().unwrap_or(""), "", Control::Button("Forget".into())))
            .collect();
        if items.is_empty() {
            items.push(note("Nothing", "It only remembers what you ask it to, or what you add here."));
        }
        let add = item("remember", "Add something", "", Control::Text { value: String::new(), hint: "I am a teacher".into(), secret: false });
        return vec![group("", vec![add]), group("It remembers", items)];
    }
    let flag = |k: &str, o: bool| Control::Toggle(shared::flag(k, o));
    let mut first = vec![item("ai_master_enabled", "Use AI", "Off: the assistant and all AI functions stop", flag("ai_master_enabled", true))];
    if installed_model().is_none() {
        first.push(item("get", "AI is not downloaded yet", "", Control::Go("ai-download")));
    }
    vec![
        group("", first),
        group("Before it changes something", vec![
            item("assistant_confirm_state_changes", "Ask me first", "Before it sends, moves or changes anything. Deleting always asks.", flag("assistant_confirm_state_changes", true)),
        ]),
        group("Calculating with small programs", vec![
            item("assistant_code_execution_enabled", "Let it write and run small programs", "They run in a closed box without internet and without your files", flag("assistant_code_execution_enabled", false)),
            item("assistant_code_confirm_each_run", "Show me each program first", "", flag("assistant_code_confirm_each_run", true)),
        ]),
        group("", vec![
            item("memory", "What it remembers about you", "", Control::Enter(match memories().len() { 0 => "Nothing".into(), n => n.to_string() })),
            item("assistant_weather_city", "Your town for the weather", "", Control::Text { value: shared::text("assistant_weather_city"), hint: "Town".into(), secret: false }),
        ]),
    ]
}

pub async fn assistant_act(_: String, id: String, value: Value) -> Result<String, String> {
    if let Some(which) = id.strip_prefix("forget ") {
        let mut all = memories();
        all.retain(|m| m["id"] != which);
        return save_memories(&all);
    }
    match id.as_str() {
        "remember" => {
            let fact = typed(value);
            if fact.is_empty() {
                return Err("Write something first.".into());
            }
            let mut all = memories();
            let last = all.iter().filter_map(|m| m["id"].as_str()?.strip_prefix("mem-")?.parse::<u64>().ok()).max().unwrap_or(0);
            all.push(json!({"id": format!("mem-{}", last + 1), "fact": fact, "created_at": "saved-in-settings"}));
            save_memories(&all)
        }
        "assistant_weather_city" => shared::write(&id, json!(typed(value))),
        "ai_master_enabled" => {
            shared::write(&id, json!(on(&value)))?;
            allow_internet(on(&value) && shared::flag("assistant_internet_enabled", false)).await
        }
        _ => shared::write(&id, json!(on(&value))),
    }
}

// ------------------------------------------------------------------------ internet use

const PROVIDERS: [(&str, &str); 4] = [("searxng", "SearXNG (own server, no key)"), ("brave", "Brave Search"), ("kagi", "Kagi"), ("mullvad_leta", "Mullvad Leta")];

/// The switch is also kept by the permission guard, which cuts the assistant's connection itself.
async fn allow_internet(allowed: bool) -> Result<String, String> {
    let uid = rustix::process::getuid().as_raw();
    let place = format!("user.slice/user-{uid}.slice/user@{uid}.service/app.slice/app-ultima-assistant.scope");
    let service = "org.ultima.PermGuard";
    call::<_, bool>(service, "/org/ultima/PermGuard", "SetNetworkEnabled", &("org.ultima.Assistant", place.as_str(), allowed))
        .await
        .map(|_| String::new())
}

fn provider() -> usize {
    let now = shared::text("assistant_search_provider");
    PROVIDERS.iter().position(|(id, _)| *id == now).unwrap_or(0)
}

pub async fn internet(_: String) -> Vec<Group> {
    let on = shared::flag("assistant_internet_enabled", false);
    let mut groups = vec![group("", vec![item("on", "Let the assistant use the internet", "Off: it only knows what is on this PC", Control::Toggle(on))])];
    if on {
        let mut items = vec![item("provider", "Search with", "", Control::Choice {
            options: PROVIDERS.iter().map(|(_, n)| (*n).to_string()).collect(),
            selected: Some(provider()),
        })];
        if provider() == 0 {
            items.push(item("url", "Address of the server", "", Control::Text { value: shared::text("assistant_searxng_url"), hint: "https://".into(), secret: false }));
        } else {
            let known = out("secret-tool", &["lookup", "service", "ultima-assistant", "provider", PROVIDERS[provider()].0]).await.is_some_and(|k| !k.trim().is_empty());
            let detail = if known { "A key is saved. Save an empty one to delete it." } else { "From the provider's website. It is kept in your password store." };
            items.push(item("key", "Key", detail, Control::Text { value: String::new(), hint: "Key".into(), secret: true }));
        }
        groups.push(group("Search", items));
    }
    groups
}

pub async fn internet_act(_: String, id: String, value: Value) -> Result<String, String> {
    match id.as_str() {
        "on" => {
            shared::write("assistant_internet_enabled", json!(on(&value)))?;
            allow_internet(on(&value) && shared::flag("ai_master_enabled", true)).await
        }
        "provider" => shared::write("assistant_search_provider", json!(PROVIDERS[index(&value).min(3)].0)),
        "url" => {
            let url = typed(value);
            if !url.is_empty() && !url.starts_with("http") {
                return Err("The address starts with https://".into());
            }
            shared::write("assistant_searxng_url", json!(url))
        }
        _ => store_key(PROVIDERS[provider()].0, &typed(value)).await,
    }
}

/// Never written to a settings file, only to the password store.
async fn store_key(provider: &str, key: &str) -> Result<String, String> {
    use tokio::io::AsyncWriteExt;
    let place = ["service", "ultima-assistant", "provider", provider];
    if key.is_empty() {
        let mut args = vec!["clear"];
        args.extend(place);
        return run("secret-tool", &args).await.map(|_| "The key was deleted.".into());
    }
    let mut child = tokio::process::Command::new("secret-tool")
        .args(["store", "--label=Assistant search key"])
        .args(place)
        .stdin(std::process::Stdio::piped())
        .spawn()
        .map_err(|_| "The password store is missing.".to_string())?;
    if let Some(mut input) = child.stdin.take() {
        input.write_all(key.as_bytes()).await.map_err(|e| e.to_string())?;
    }
    match child.wait().await {
        Ok(s) if s.success() => Ok("Saved.".into()),
        _ => Err("The password store did not take the key.".into()),
    }
}

// ------------------------------------------------------------------------- file search

pub async fn file_search(_: String) -> Vec<Group> {
    vec![group("", vec![
        note("Names and texts", "Always on. Files are found by their name and by the words in them."),
        item("tier2_multimodal_search", "Also what is in pictures, music and videos", "Reads them slowly while you don't use the PC, and needs much space and memory. Not for PCs with 4 GB.", Control::Toggle(shared::flag("tier2_multimodal_search", false))),
    ])]
}

pub async fn file_search_act(_: String, id: String, value: Value) -> Result<String, String> {
    shared::write(&id, json!(on(&value)))?;
    let what = if on(&value) { "start" } else { "stop" };
    run("systemctl", &["--user", what, "ultima-enrichd.service"]).await
}
