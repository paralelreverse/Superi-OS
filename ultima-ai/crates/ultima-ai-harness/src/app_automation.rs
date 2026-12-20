//! Raw-`zbus` client for `org.ultima.AppAutomation` across all Ultima OS Phase 2 apps.
//!
//! Uses `conn.call_method` directly so `ultima-ai` (`zbus 4`) drives every app regardless
//! of whether the app links `zbus 4`, `zbus 5`, or `zbus 6`:
//! - Files (`org.ultima.Files`, `/org/ultima/AppAutomation`)
//! - Clock (`org.ultima.Clock`, `/org/ultima/AppAutomation`)
//! - Calendar (`org.ultima.Calendar`, `/org/ultima/AppAutomation`)
//! - Music (`org.ultima.Music`, `/org/ultima/AppAutomation` or `/org/ultima/Music`)
//! - Player (`org.ultima.Player` / `org.ultima.Player.pid*`, `/org/ultima/AppAutomation`)
//! - Photos (`org.ultima.Photos`, `/org/ultima/AppAutomation`)
//! - Store (`org.ultima.AppAutomation.Store`, `/org/ultima/AppAutomation`)
//! - Backup (`org.ultima.Backup`, `/org/ultima/AppAutomation`)

use crate::desktop_apps::{find_desktop_app, launch_desktop_app, scan_installed_apps};
use crate::mcp_tools::McpHarnessError;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::process::Command;
use std::time::Duration;

pub const APP_AUTOMATION_INTERFACE: &str = "org.ultima.AppAutomation";
pub const DEFAULT_AUTOMATION_PATH: &str = "/org/ultima/AppAutomation";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppCapability {
    pub action_id: String,
    pub description: String,
    #[serde(default)]
    pub requires_confirmation: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AutomationResult {
    pub ok: bool,
    pub message: String,
    #[serde(default)]
    pub data_json: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActiveAppContext {
    pub app_id: String,
    pub active_uri: Option<String>,
    #[serde(default)]
    pub selection: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KnownUltimaApp {
    pub slug: &'static str,
    pub display_name: &'static str,
    pub bus_names: &'static [&'static str],
    pub object_paths: &'static [&'static str],
    pub desktop_id: &'static str,
    pub fallback_bin: &'static str,
}

pub const KNOWN_ULTIMA_APPS: &[KnownUltimaApp] = &[
    KnownUltimaApp {
        slug: "files",
        display_name: "Ultima Files",
        bus_names: &["org.ultima.Files"],
        object_paths: &["/org/ultima/AppAutomation"],
        desktop_id: "org.ultima.Files",
        fallback_bin: "cosmic-files",
    },
    KnownUltimaApp {
        slug: "clock",
        display_name: "Ultima Clock",
        bus_names: &["org.ultima.Clock"],
        object_paths: &["/org/ultima/AppAutomation"],
        desktop_id: "org.ultima.Clock",
        fallback_bin: "ultima-clock",
    },
    KnownUltimaApp {
        slug: "calendar",
        display_name: "Ultima Calendar",
        bus_names: &["org.ultima.Calendar"],
        object_paths: &["/org/ultima/AppAutomation"],
        desktop_id: "org.ultima.Calendar",
        fallback_bin: "ultima-calendar",
    },
    KnownUltimaApp {
        slug: "music",
        display_name: "Ultima Music",
        bus_names: &["org.ultima.Music"],
        object_paths: &["/org/ultima/AppAutomation", "/org/ultima/Music"],
        desktop_id: "org.ultima.Music",
        fallback_bin: "ultima-music",
    },
    KnownUltimaApp {
        slug: "player",
        display_name: "Ultima Player",
        bus_names: &["org.ultima.Player"],
        object_paths: &["/org/ultima/AppAutomation"],
        desktop_id: "org.ultima.Player",
        fallback_bin: "cosmic-player",
    },
    KnownUltimaApp {
        slug: "photos",
        display_name: "Ultima Photos",
        bus_names: &["org.ultima.Photos"],
        object_paths: &["/org/ultima/AppAutomation"],
        desktop_id: "org.ultima.Photos",
        fallback_bin: "ultima-photos",
    },
    KnownUltimaApp {
        slug: "store",
        display_name: "Ultima Store",
        bus_names: &["org.ultima.AppAutomation.Store", "org.ultima.Store"],
        object_paths: &["/org/ultima/AppAutomation"],
        desktop_id: "org.ultima.Store",
        fallback_bin: "ultima-store",
    },
    KnownUltimaApp {
        slug: "backup",
        display_name: "Ultima Backup",
        bus_names: &["org.ultima.Backup"],
        object_paths: &["/org/ultima/AppAutomation"],
        desktop_id: "org.ultima.Backup",
        fallback_bin: "ultima-backup",
    },
];

/// One running Ultima app discovered on the session bus with its advertised capabilities.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiscoveredApp {
    pub slug: String,
    pub display_name: String,
    pub bus_name: String,
    pub object_path: String,
    pub capabilities: Vec<AppCapability>,
}

/// Pure D-Bus call specification for `org.ultima.AppAutomation.ExecuteAction` (unit-testable).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppAutomationCallSpec {
    pub bus_name: String,
    pub object_path: String,
    pub interface: &'static str,
    pub method: &'static str,
    pub signature: &'static str,
    pub action_id: String,
    pub params_json: String,
}

/// Whether a session bus name is a candidate Ultima app (excluding background daemons).
pub fn is_candidate_app_bus_name(name: &str) -> bool {
    if !name.starts_with("org.ultima.") {
        return false;
    }
    const EXCLUDED_EXACT: &[&str] = &[
        "org.ultima.Search",
        "org.ultima.Hub",
        "org.ultima.Alarms",
        "org.ultima.Secpak",
        "org.ultima.Freezer",
        "org.ultima.Assistant",
        "org.ultima.HidHelper",
        "org.ultima.BootNextHelper",
    ];
    if EXCLUDED_EXACT.contains(&name) {
        return false;
    }
    const EXCLUDED_PREFIXES: &[&str] = &[
        "org.ultima.AI.",
        "org.ultima.Accessibility.",
        "org.ultima.SettingsExtension.",
        "org.ultima.Shell.",
    ];
    !EXCLUDED_PREFIXES.iter().any(|p| name.starts_with(p))
}

/// Resolve an app slug, display name, or bus name to a `KnownUltimaApp`.
pub fn resolve_known_app(name: &str) -> Option<&'static KnownUltimaApp> {
    let q = name.trim().to_lowercase();
    KNOWN_ULTIMA_APPS.iter().find(|app| {
        app.slug == q
            || app.display_name.to_lowercase() == q
            || app.desktop_id.eq_ignore_ascii_case(&q)
            || app.bus_names.iter().any(|b| b.eq_ignore_ascii_case(&q))
            || app
                .bus_names
                .iter()
                .any(|b| q.starts_with(&format!("{}.pid", b.to_lowercase())))
    })
}

/// Derive a clean slug from an arbitrary `org.ultima.<Name>` bus name.
pub fn slug_from_bus_name(bus_name: &str) -> String {
    if let Some(known) = resolve_known_app(bus_name) {
        return known.slug.to_string();
    }
    let tail = bus_name
        .strip_prefix("org.ultima.AppAutomation.")
        .or_else(|| bus_name.strip_prefix("org.ultima."))
        .unwrap_or(bus_name);
    let base = tail.split('.').next().unwrap_or(tail);
    base.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '_'
            }
        })
        .collect()
}

/// Encode `(app_slug, action_id)` into an OpenAI-safe function name (`^[a-zA-Z0-9_-]{1,64}$`).
/// Example: `("clock", "alarms.add")` -> `"app__clock__alarms_add"`.
pub fn encode_dynamic_app_tool_name(app_slug: &str, action_id: &str) -> String {
    let clean_action: String = action_id
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let full = format!("app__{app_slug}__{clean_action}");
    full.chars().take(64).collect()
}

/// Decode a dynamic OpenAI tool name back to `(DiscoveredApp, AppCapability)` preserving
/// original dotted `action_id`s like `alarms.add`.
pub fn resolve_dynamic_app_tool<'a>(
    tool_name: &str,
    discovered: &'a [DiscoveredApp],
) -> Option<(&'a DiscoveredApp, &'a AppCapability)> {
    for app in discovered {
        for cap in &app.capabilities {
            if encode_dynamic_app_tool_name(&app.slug, &cap.action_id) == tool_name {
                return Some((app, cap));
            }
        }
    }
    None
}

/// Convert discovered live app capabilities into OpenAI `/v1/chat/completions` `tools` entries,
/// shortlisted by keyword overlap with `query` so the 2B model context stays compact.
pub fn select_dynamic_app_tools_for_query(
    query: &str,
    discovered: &[DiscoveredApp],
    max_tools: usize,
) -> Vec<Value> {
    let lower = query.to_lowercase();
    let words: Vec<&str> = lower
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.len() >= 3)
        .collect();

    let mut scored: Vec<(usize, Value)> = Vec::new();
    for app in discovered {
        let app_hit = lower.contains(&app.slug)
            || lower.contains(&app.display_name.to_lowercase());
        for cap in &app.capabilities {
            let haystack = format!("{} {} {}", app.slug, cap.action_id, cap.description).to_lowercase();
            let mut score = words.iter().filter(|w| haystack.contains(**w)).count();
            if app_hit {
                score += 2;
            }
            if score > 0 {
                let fn_name = encode_dynamic_app_tool_name(&app.slug, &cap.action_id);
                let confirm_note = if cap.requires_confirmation {
                    " [requires confirmation]"
                } else {
                    ""
                };
                scored.push((
                    score,
                    json!({
                        "type": "function",
                        "function": {
                            "name": fn_name,
                            "description": format!("[{}] {}{}", app.display_name, cap.description, confirm_note),
                            "parameters": {
                                "type": "object",
                                "additionalProperties": true
                            }
                        }
                    }),
                ));
            }
        }
    }

    scored.sort_by(|a, b| b.0.cmp(&a.0));
    scored.into_iter().take(max_tools).map(|(_, v)| v).collect()
}

/// Build the exact D-Bus call specification for `ExecuteAction(action_id, params_json)`.
pub fn build_execute_action_call(
    bus_name: &str,
    object_path: &str,
    action_id: &str,
    params: &Value,
) -> AppAutomationCallSpec {
    let params_json = if params.is_null() {
        "{}".to_string()
    } else {
        params.to_string()
    };
    AppAutomationCallSpec {
        bus_name: bus_name.to_string(),
        object_path: object_path.to_string(),
        interface: APP_AUTOMATION_INTERFACE,
        method: "ExecuteAction",
        signature: "ss",
        action_id: action_id.to_string(),
        params_json,
    }
}

async fn probe_capabilities_on(
    conn: &zbus::Connection,
    bus_name: &str,
    object_path: &str,
) -> Option<Vec<AppCapability>> {
    let reply = tokio::time::timeout(
        Duration::from_secs(2),
        conn.call_method(
            Some(bus_name),
            object_path,
            Some(APP_AUTOMATION_INTERFACE),
            "GetCapabilities",
            &(),
        ),
    )
    .await
    .ok()?
    .ok()?;
    let json_str = reply.body().deserialize::<String>().ok()?;
    serde_json::from_str::<Vec<AppCapability>>(&json_str).ok()
}

fn candidate_paths_for_bus(bus_name: &str) -> Vec<String> {
    let mut paths = vec![DEFAULT_AUTOMATION_PATH.to_string()];
    if let Some(known) = resolve_known_app(bus_name) {
        for &p in known.object_paths {
            if !paths.iter().any(|existing| existing == p) {
                paths.push(p.to_string());
            }
        }
    }
    if let Some(tail) = bus_name.strip_prefix("org.ultima.") {
        let short = tail.split('.').next().unwrap_or(tail);
        let alt = format!("/org/ultima/{short}");
        if !paths.iter().any(|existing| existing == &alt) {
            paths.push(alt);
        }
    }
    paths
}

/// Discover all currently running Ultima apps on the session bus that implement
/// `org.ultima.AppAutomation`.
pub async fn discover_running_ultima_apps(conn: &zbus::Connection) -> Vec<DiscoveredApp> {
    let Ok(reply) = conn
        .call_method(
            Some("org.freedesktop.DBus"),
            "/org/freedesktop/DBus",
            Some("org.freedesktop.DBus"),
            "ListNames",
            &(),
        )
        .await
    else {
        return Vec::new();
    };
    let Ok(names) = reply.body().deserialize::<Vec<String>>() else {
        return Vec::new();
    };

    let mut found = Vec::new();
    for bus_name in names {
        if !is_candidate_app_bus_name(&bus_name) {
            continue;
        }
        for path in candidate_paths_for_bus(&bus_name) {
            if let Some(caps) = probe_capabilities_on(conn, &bus_name, &path).await {
                let known = resolve_known_app(&bus_name);
                let slug = slug_from_bus_name(&bus_name);
                let display_name = known
                    .map(|k| k.display_name.to_string())
                    .unwrap_or_else(|| bus_name.clone());
                found.push(DiscoveredApp {
                    slug,
                    display_name,
                    bus_name: bus_name.clone(),
                    object_path: path,
                    capabilities: caps,
                });
                break;
            }
        }
    }
    found
}

/// Find a running bus name & object path for `app_query`, starting the app via D-Bus
/// activation or its desktop entry if it is not yet running.
async fn ensure_app_running(
    conn: &zbus::Connection,
    app_query: &str,
) -> Result<DiscoveredApp, String> {
    let live = discover_running_ultima_apps(conn).await;
    let q_low = app_query.trim().to_lowercase();
    if let Some(found) = live.into_iter().find(|a| {
        a.slug == q_low
            || a.bus_name.eq_ignore_ascii_case(&q_low)
            || a.display_name.eq_ignore_ascii_case(&q_low)
    }) {
        return Ok(found);
    }

    let known = resolve_known_app(app_query)
        .ok_or_else(|| format!("Unknown Ultima app `{app_query}` for org.ultima.AppAutomation"))?;

    // 1. Try D-Bus activation first
    let mut started = false;
    for &bus in known.bus_names {
        if conn
            .call_method(
                Some("org.freedesktop.DBus"),
                "/org/freedesktop/DBus",
                Some("org.freedesktop.DBus"),
                "StartServiceByName",
                &(bus, 0u32),
            )
            .await
            .is_ok()
        {
            started = true;
            break;
        }
    }

    // 2. Fall back to desktop entry launch (or direct binary without a shell)
    if !started {
        let installed = scan_installed_apps();
        if let Some(entry) = find_desktop_app(known.desktop_id, &installed)
            .or_else(|| find_desktop_app(known.display_name, &installed))
        {
            launch_desktop_app(entry, None)?;
        } else {
            Command::new(known.fallback_bin)
                .spawn()
                .map_err(|e| {
                    format!(
                        "Could not start {} (`{}`): {e}",
                        known.display_name, known.fallback_bin
                    )
                })?;
        }
    }

    // Poll briefly for the app to acquire its session bus name and register AppAutomation.
    for _ in 0..20 {
        tokio::time::sleep(Duration::from_millis(150)).await;
        let running = discover_running_ultima_apps(conn).await;
        if let Some(found) = running.into_iter().find(|a| a.slug == known.slug) {
            return Ok(found);
        }
    }

    Err(format!(
        "{} started but did not expose org.ultima.AppAutomation within 3 seconds",
        known.display_name
    ))
}

/// Parse an `(app, action_id)` pair where callers may supply either `app: "music", action_id: "play"`
/// or a dotted `action_id: "music.play"`.
pub fn normalize_app_and_action(app: &str, action_id: &str) -> (String, String) {
    let app_trim = app.trim();
    let act_trim = action_id.trim();
    if app_trim.is_empty() {
        if let Some((prefix, rest)) = act_trim.split_once('.') {
            if resolve_known_app(prefix).is_some() {
                return (prefix.to_lowercase(), rest.to_string());
            }
        }
    }
    if let Some((prefix, rest)) = act_trim.split_once('.') {
        if prefix.eq_ignore_ascii_case(app_trim) && resolve_known_app(prefix).is_some() {
            return (prefix.to_lowercase(), rest.to_string());
        }
    }
    (app_trim.to_lowercase(), act_trim.to_string())
}

/// Invoke an `org.ultima.AppAutomation` action on `app`, enforcing the app's own
/// `requires_confirmation` flag from `GetCapabilities()`.
pub async fn invoke_app_automation(
    app: &str,
    action_id: &str,
    params: &Value,
    confirm_setting_enabled: bool,
    user_confirmed: bool,
) -> Result<Result<(String, AutomationResult), String>, McpHarnessError> {
    let (norm_app, norm_action) = normalize_app_and_action(app, action_id);
    if norm_app.is_empty() || norm_action.is_empty() {
        return Ok(Err(
            "app_action requires non-empty `app` and `action_id`".into(),
        ));
    }

    let conn = match zbus::Connection::session().await {
        Ok(c) => c,
        Err(e) => {
            return Ok(Err(format!(
                "Cannot connect to session D-Bus for org.ultima.AppAutomation: {e}"
            )));
        }
    };

    let target = match ensure_app_running(&conn, &norm_app).await {
        Ok(t) => t,
        Err(e) => return Ok(Err(e)),
    };

    if let Some(cap) = target
        .capabilities
        .iter()
        .find(|c| c.action_id == norm_action)
    {
        if cap.requires_confirmation && confirm_setting_enabled && !user_confirmed {
            return Err(McpHarnessError::ConfirmationRequired(format!(
                "{}.{}",
                target.slug, norm_action
            )));
        }
    } else {
        let available: Vec<&str> = target
            .capabilities
            .iter()
            .map(|c| c.action_id.as_str())
            .collect();
        return Ok(Err(format!(
            "{} does not advertise action `{norm_action}` (available: {})",
            target.display_name,
            available.join(", ")
        )));
    }

    let spec = build_execute_action_call(&target.bus_name, &target.object_path, &norm_action, params);
    let reply = match tokio::time::timeout(
        Duration::from_secs(10),
        conn.call_method(
            Some(spec.bus_name.as_str()),
            spec.object_path.as_str(),
            Some(spec.interface),
            spec.method,
            &(spec.action_id.as_str(), spec.params_json.as_str()),
        ),
    )
    .await
    {
        Ok(Ok(r)) => r,
        Ok(Err(e)) => {
            return Ok(Err(format!(
                "D-Bus ExecuteAction({}.{}) failed: {e}",
                target.slug, norm_action
            )));
        }
        Err(_) => {
            return Ok(Err(format!(
                "Timed out waiting for {}.{}",
                target.slug, norm_action
            )));
        }
    };

    let raw_json = match reply.body().deserialize::<String>() {
        Ok(s) => s,
        Err(e) => {
            return Ok(Err(format!(
                "Invalid D-Bus return type from {}.{}: {e}",
                target.slug, norm_action
            )));
        }
    };

    match serde_json::from_str::<AutomationResult>(&raw_json) {
        Ok(parsed) => Ok(Ok((target.display_name, parsed))),
        Err(e) => Ok(Err(format!(
            "Malformed AutomationResult JSON from {}.{}: {e} (raw: {raw_json})",
            target.slug, norm_action
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_app_bus_names_from_system_daemons() {
        assert!(is_candidate_app_bus_name("org.ultima.Files"));
        assert!(is_candidate_app_bus_name("org.ultima.Music"));
        assert!(is_candidate_app_bus_name("org.ultima.Player.pid1234"));
        assert!(is_candidate_app_bus_name("org.ultima.AppAutomation.Store"));
        assert!(!is_candidate_app_bus_name("org.ultima.Search"));
        assert!(!is_candidate_app_bus_name("org.ultima.Alarms"));
        assert!(!is_candidate_app_bus_name("org.ultima.Hub"));
        assert!(!is_candidate_app_bus_name("org.ultima.AI.ComputerUse"));
        assert!(!is_candidate_app_bus_name("org.ultima.Assistant"));
        assert!(!is_candidate_app_bus_name("org.freedesktop.DBus"));
    }

    #[test]
    fn encodes_and_decodes_dynamic_app_tools_including_dotted_ids() {
        let clock = DiscoveredApp {
            slug: "clock".into(),
            display_name: "Ultima Clock".into(),
            bus_name: "org.ultima.Clock".into(),
            object_path: "/org/ultima/AppAutomation".into(),
            capabilities: vec![
                AppCapability {
                    action_id: "alarms.add".into(),
                    description: "Add an alarm".into(),
                    requires_confirmation: false,
                },
                AppCapability {
                    action_id: "alarms.remove".into(),
                    description: "Delete an alarm".into(),
                    requires_confirmation: true,
                },
            ],
        };

        let encoded = encode_dynamic_app_tool_name("clock", "alarms.add");
        assert_eq!(encoded, "app__clock__alarms_add");
        assert!(encoded
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-'));

        let discovered = vec![clock];
        let (app, cap) = resolve_dynamic_app_tool("app__clock__alarms_remove", &discovered)
            .expect("should resolve back to dotted action_id");
        assert_eq!(app.bus_name, "org.ultima.Clock");
        assert_eq!(cap.action_id, "alarms.remove");
        assert!(cap.requires_confirmation);

        let selected = select_dynamic_app_tools_for_query("delete my clock alarm", &discovered, 4);
        assert!(!selected.is_empty());
        assert_eq!(selected[0]["type"], "function");
    }

    #[test]
    fn builds_exact_execute_action_dbus_spec_and_music_fallback_path() {
        let spec = build_execute_action_call(
            "org.ultima.Files",
            "/org/ultima/AppAutomation",
            "show_tag",
            &json!({"tag": "engineering"}),
        );
        assert_eq!(spec.bus_name, "org.ultima.Files");
        assert_eq!(spec.object_path, "/org/ultima/AppAutomation");
        assert_eq!(spec.interface, "org.ultima.AppAutomation");
        assert_eq!(spec.method, "ExecuteAction");
        assert_eq!(spec.signature, "ss");
        assert_eq!(spec.action_id, "show_tag");
        assert_eq!(spec.params_json, r#"{"tag":"engineering"}"#);

        let music_paths = candidate_paths_for_bus("org.ultima.Music");
        assert!(music_paths.contains(&"/org/ultima/AppAutomation".to_string()));
        assert!(music_paths.contains(&"/org/ultima/Music".to_string()));
    }

    #[test]
    fn normalizes_dotted_app_action_shorthand() {
        assert_eq!(
            normalize_app_and_action("", "music.play"),
            ("music".into(), "play".into())
        );
        assert_eq!(
            normalize_app_and_action("clock", "clock.alarms.add"),
            ("clock".into(), "alarms.add".into())
        );
    }
}
