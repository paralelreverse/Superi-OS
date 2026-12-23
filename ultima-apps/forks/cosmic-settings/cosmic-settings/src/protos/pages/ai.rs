//! The assistant: whether this PC runs the AI, what it may do, and what it remembers.

use crate::protos::tools::*;
use crate::protos::{Control, Group, Value, group, item};
use serde_json::{Value as Json, json};
use std::path::PathBuf;

/// Memory in GB from which the AI is on without asking. The same as in `ultima-ai.socket`.
const ENOUGH: f32 = 6.5;

fn memory_gb() -> f32 {
    let info = std::fs::read_to_string("/proc/meminfo").unwrap_or_default();
    let kb: f32 = info.lines().next().and_then(|l| l.split_whitespace().nth(1)).and_then(|n| n.parse().ok()).unwrap_or(0.0);
    kb / 1_048_576.0
}

/// Whether the AI runs on this PC: what a person chose, or else what the PC can handle.
pub fn is_on() -> bool {
    let chosen = |file: &str| std::path::Path::new("/var/lib/ultima").join(file).exists();
    chosen_or_able(chosen("ai-off"), chosen("ai-on"), memory_gb()) && shared::flag("ai_master_enabled", true)
}

fn chosen_or_able(off: bool, on: bool, memory: f32) -> bool {
    !off && (on || memory >= ENOUGH)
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
    let memory = memory_gb();
    let detail = if memory >= ENOUGH {
        "It works on this PC and without the internet. Nothing you write leaves it.".to_string()
    } else {
        format!("This PC has {:.0} GB of memory, and the AI needs 8 GB to work well. You can switch it on anyway, but it will be very slow and other apps may be closed.", memory.ceil())
    };
    let first = vec![item("ai", "AI on this PC", detail, Control::Toggle(is_on()))];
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
        "ai" => {
            helper(&["ai", if on(&value) { "on" } else { "off" }]).await?;
            shared::write("ai_master_enabled", json!(on(&value)))?;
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn on_where_the_pc_can_handle_it_unless_somebody_chose() {
        assert!(chosen_or_able(false, false, 7.6));
        assert!(!chosen_or_able(false, false, 3.7));
        assert!(chosen_or_able(false, true, 3.7));
        assert!(!chosen_or_able(true, false, 15.5));
    }
}
