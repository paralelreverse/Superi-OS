//! Ultima Store's `org.ultima.AppAutomation` actions, kept free of UI code so they are tested
//! here and the Store only forwards requests.
//!
//! D-Bus convention used by the Store: bus name [`AUTOMATION_BUS_NAME`], object path
//! [`AUTOMATION_OBJECT_PATH`], interface `org.ultima.AppAutomation`.

use serde::{Deserialize, Serialize};
use ultima_app_automation::{ActiveAppContext, AppCapability, AutomationResult};

pub const STORE_APP_ID: &str = "org.ultima.Store";
/// Well-known bus name. Apps share the `org.ultima.AppAutomation.` prefix so the Assistant can
/// find every automatable app with `ListNames`.
pub const AUTOMATION_BUS_NAME: &str = "org.ultima.AppAutomation.Store";
pub const AUTOMATION_OBJECT_PATH: &str = "/org/ultima/AppAutomation";

/// Store pages, as in the sidebar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum StorePage {
    Explore,
    Installed,
    Updates,
    Productivity,
    CreativeAndDesign,
    Development,
    Games,
    SecurityAndUtilities,
    Android,
    SystemExtensions,
}

impl StorePage {
    pub const ALL: &'static [StorePage] = &[
        Self::Explore,
        Self::Installed,
        Self::Updates,
        Self::Productivity,
        Self::CreativeAndDesign,
        Self::Development,
        Self::Games,
        Self::SecurityAndUtilities,
        Self::Android,
        Self::SystemExtensions,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Self::Explore => "explore",
            Self::Installed => "installed",
            Self::Updates => "updates",
            Self::Productivity => "productivity",
            Self::CreativeAndDesign => "creative-and-design",
            Self::Development => "development",
            Self::Games => "games",
            Self::SecurityAndUtilities => "security-and-utilities",
            Self::Android => "android",
            Self::SystemExtensions => "system-extensions",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|p| p.id() == id)
    }
}

/// Requests that change what the Store shows or does; the UI carries them out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StoreCommand {
    OpenPage(StorePage),
    Search(String),
    /// Open an app's page. Installing stays a click on that page.
    ShowApp(String),
    CheckUpdates,
    UpdateAll,
}

/// Requests answered from the Store's current state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StoreQuery {
    ListInstalled,
    ListUpdates,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StoreRequest {
    Command(StoreCommand),
    Query(StoreQuery),
}

/// One app, as reported to the Assistant.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppSummary {
    pub app_id: String,
    pub name: String,
    pub verified: bool,
    /// Main permission pill, e.g. "Sandboxed", when known.
    pub sandbox: Option<String>,
}

/// What the Store shares with the automation service.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StoreSnapshot {
    pub installed: Vec<AppSummary>,
    pub updates: Vec<AppSummary>,
    pub page: Option<StorePage>,
    pub search: Option<String>,
    pub selected_app: Option<String>,
}

fn cap(action_id: &str, description: &str, requires_confirmation: bool) -> AppCapability {
    AppCapability {
        action_id: action_id.into(),
        description: description.into(),
        requires_confirmation,
    }
}

pub fn capabilities() -> Vec<AppCapability> {
    let pages = StorePage::ALL.iter().map(|p| p.id()).collect::<Vec<_>>().join(", ");
    vec![
        cap("store.open_page", &format!("Show a Store page. Params: {{\"page\": one of {pages}}}"), false),
        cap("store.search", "Search the Store. Params: {\"query\": text}", false),
        cap(
            "store.show_app",
            "Open an app's page, where the user can install it. Params: {\"app_id\": Flatpak app ID, or android:<package>}",
            false,
        ),
        cap("store.list_installed", "List installed apps with their sandbox pill", false),
        cap("store.list_updates", "List apps with updates available", false),
        cap("store.check_updates", "Check for updates now", false),
        cap("store.update_all", "Install all available updates", true),
    ]
}

pub fn capabilities_json() -> String {
    serde_json::to_string(&capabilities()).unwrap_or_else(|_| "[]".into())
}

fn param(params: &serde_json::Value, key: &str) -> Result<String, String> {
    params
        .get(key)
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(str::to_string)
        .ok_or_else(|| format!("missing string parameter \"{key}\""))
}

pub fn parse_request(action_id: &str, params_json: &str) -> Result<StoreRequest, String> {
    let params: serde_json::Value = if params_json.trim().is_empty() {
        serde_json::Value::Null
    } else {
        serde_json::from_str(params_json).map_err(|e| format!("invalid params JSON: {e}"))?
    };
    Ok(match action_id {
        "store.open_page" => {
            let page = param(&params, "page")?;
            StoreRequest::Command(StoreCommand::OpenPage(
                StorePage::from_id(&page).ok_or_else(|| format!("unknown page \"{page}\""))?,
            ))
        }
        "store.search" => StoreRequest::Command(StoreCommand::Search(param(&params, "query")?)),
        "store.show_app" => StoreRequest::Command(StoreCommand::ShowApp(param(&params, "app_id")?)),
        "store.check_updates" => StoreRequest::Command(StoreCommand::CheckUpdates),
        "store.update_all" => StoreRequest::Command(StoreCommand::UpdateAll),
        "store.list_installed" => StoreRequest::Query(StoreQuery::ListInstalled),
        "store.list_updates" => StoreRequest::Query(StoreQuery::ListUpdates),
        other => return Err(format!("unknown action \"{other}\"")),
    })
}

pub fn result(ok: bool, message: impl Into<String>, data_json: Option<String>) -> AutomationResult {
    AutomationResult {
        ok,
        message: message.into(),
        data_json,
    }
}

pub fn result_json(result: &AutomationResult) -> String {
    serde_json::to_string(result).unwrap_or_else(|_| "{\"ok\":false,\"message\":\"\"}".into())
}

/// Answer a query from the snapshot.
pub fn answer_query(query: StoreQuery, snapshot: &StoreSnapshot) -> AutomationResult {
    let (list, what) = match query {
        StoreQuery::ListInstalled => (&snapshot.installed, "installed apps"),
        StoreQuery::ListUpdates => (&snapshot.updates, "updates"),
    };
    result(
        true,
        format!("{} {what}", list.len()),
        serde_json::to_string(list).ok(),
    )
}

pub fn active_context(snapshot: &StoreSnapshot) -> ActiveAppContext {
    let active_uri = if let Some(app) = &snapshot.selected_app {
        Some(format!("appstream://{app}"))
    } else if let Some(query) = &snapshot.search {
        Some(format!("store://search/{query}"))
    } else {
        snapshot.page.map(|p| format!("store://{}", p.id()))
    };
    ActiveAppContext {
        app_id: STORE_APP_ID.into(),
        active_uri,
        selection: snapshot.selected_app.iter().cloned().collect(),
    }
}

pub fn active_context_json(snapshot: &StoreSnapshot) -> String {
    serde_json::to_string(&active_context(snapshot)).unwrap_or_else(|_| "{}".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_store_actions() {
        assert_eq!(
            parse_request("store.open_page", r#"{"page":"system-extensions"}"#),
            Ok(StoreRequest::Command(StoreCommand::OpenPage(StorePage::SystemExtensions)))
        );
        assert_eq!(
            parse_request("store.search", r#"{"query":" gimp "}"#),
            Ok(StoreRequest::Command(StoreCommand::Search("gimp".into())))
        );
        assert_eq!(
            parse_request("store.list_installed", ""),
            Ok(StoreRequest::Query(StoreQuery::ListInstalled))
        );
        assert!(parse_request("store.open_page", r#"{"page":"nope"}"#).is_err());
        assert!(parse_request("store.show_app", "{}").is_err());
        assert!(parse_request("store.install_everything", "{}").is_err());
        assert!(parse_request("store.search", "not json").is_err());
    }

    #[test]
    fn update_all_needs_confirmation_and_every_action_parses() {
        let caps = capabilities();
        assert!(caps.iter().find(|c| c.action_id == "store.update_all").unwrap().requires_confirmation);
        for c in &caps {
            let params = r#"{"page":"explore","query":"x","app_id":"org.example.App"}"#;
            assert!(parse_request(&c.action_id, params).is_ok(), "{}", c.action_id);
        }
        assert!(capabilities_json().contains("store.show_app"));
    }

    #[test]
    fn reports_state() {
        let snapshot = StoreSnapshot {
            installed: vec![AppSummary {
                app_id: "org.mozilla.firefox".into(),
                name: "Firefox".into(),
                verified: true,
                sandbox: Some("Scoped: ~/Downloads only".into()),
            }],
            page: Some(StorePage::Installed),
            ..Default::default()
        };
        let res = answer_query(StoreQuery::ListInstalled, &snapshot);
        assert!(res.ok);
        assert!(res.data_json.unwrap().contains("org.mozilla.firefox"));

        let ctx = active_context(&snapshot);
        assert_eq!(ctx.app_id, STORE_APP_ID);
        assert_eq!(ctx.active_uri.as_deref(), Some("store://installed"));

        let selected = StoreSnapshot { selected_app: Some("org.gimp.GIMP".into()), ..snapshot };
        assert_eq!(active_context(&selected).active_uri.as_deref(), Some("appstream://org.gimp.GIMP"));
        assert_eq!(active_context(&selected).selection, vec!["org.gimp.GIMP".to_string()]);
    }
}
