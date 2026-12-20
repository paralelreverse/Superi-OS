// SPDX-License-Identifier: GPL-3.0-only

//! `org.ultima.AppAutomation` for Ultima Clock, so Ultima Assistant can drive it without
//! pixel-clicking. Same contract as `ultima-apps/crates/ultima-app-automation` (types
//! mirrored here: that crate pins zbus 4, this fork uses zbus 5). Bus name: the app ID;
//! object path: `/org/ultima/AppAutomation`, as in the other Ultima apps.

use super::alarmd::AlarmsProxy;
use cosmic::iced::{
    Subscription,
    futures::{SinkExt, StreamExt, channel::mpsc},
    stream,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    any::TypeId,
    sync::{LazyLock, Mutex},
};

pub const OBJECT_PATH: &str = "/org/ultima/AppAutomation";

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

/// Pages of the Clock, as named over automation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PageName {
    Alarms,
    WorldClock,
    Timer,
    Stopwatch,
}

impl PageName {
    #[must_use]
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "alarms" => Some(Self::Alarms),
            "world-clock" => Some(Self::WorldClock),
            "timer" => Some(Self::Timer),
            "stopwatch" => Some(Self::Stopwatch),
            _ => None,
        }
    }

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Alarms => "alarms",
            Self::WorldClock => "world-clock",
            Self::Timer => "timer",
            Self::Stopwatch => "stopwatch",
        }
    }
}

/// Actions that change the window's own state, forwarded into `update`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command {
    ShowPage(PageName),
    StartTimer { label: String, seconds: u64 },
    StopwatchStartPause,
    StopwatchLap,
    StopwatchReset,
}

static ACTIVE_PAGE: LazyLock<Mutex<PageName>> = LazyLock::new(|| Mutex::new(PageName::Alarms));

/// Records the visible page for `GetActiveContext`.
pub fn set_active_page(page: PageName) {
    if let Ok(mut active) = ACTIVE_PAGE.lock() {
        *active = page;
    }
}

const CAPABILITIES: &[(&str, &str, bool)] = &[
    ("clock.show", "Show a page. params: {page: alarms|world-clock|timer|stopwatch}", false),
    ("alarms.list", "List alarms with their next ring time (data_json: array)", false),
    (
        "alarms.add",
        "Add an alarm. params: {hour, minute, label?, repeat_weekdays?: [1=Mon..7=Sun]}",
        false,
    ),
    ("alarms.set_enabled", "Turn an alarm on or off. params: {id, enabled}", false),
    ("alarms.remove", "Delete an alarm. params: {id}", true),
    ("alarms.snooze", "Snooze a ringing alarm. params: {id}", false),
    ("alarms.dismiss", "Stop a ringing alarm or timer. params: {id}", false),
    ("timer.start", "Start a countdown in the Timer tab. params: {seconds, label?}", false),
    ("stopwatch.start_pause", "Start or pause the stopwatch", false),
    ("stopwatch.lap", "Record a stopwatch lap", false),
    ("stopwatch.reset", "Reset the stopwatch", false),
];

#[must_use]
pub fn capabilities() -> Vec<AppCapability> {
    CAPABILITIES
        .iter()
        .map(|(action_id, description, requires_confirmation)| AppCapability {
            action_id: (*action_id).to_owned(),
            description: (*description).to_owned(),
            requires_confirmation: *requires_confirmation,
        })
        .collect()
}

fn ok(message: impl Into<String>, data: Option<String>) -> AutomationResult {
    AutomationResult {
        ok: true,
        message: message.into(),
        data_json: data,
    }
}

fn fail(message: impl Into<String>) -> AutomationResult {
    AutomationResult {
        ok: false,
        message: message.into(),
        data_json: None,
    }
}

fn str_param<'a>(params: &'a Value, key: &str) -> Option<&'a str> {
    params.get(key).and_then(Value::as_str)
}

fn u32_param(params: &Value, key: &str) -> Option<u32> {
    params
        .get(key)
        .and_then(Value::as_u64)
        .and_then(|value| u32::try_from(value).ok())
}

/// Parses a window-only action into a `Command`. `Ok(None)`: not a window action.
pub fn window_command(action_id: &str, params: &Value) -> Result<Option<Command>, String> {
    Ok(Some(match action_id {
        "clock.show" => {
            let page = str_param(params, "page").unwrap_or_default();
            Command::ShowPage(PageName::parse(page).ok_or_else(|| format!("unknown page '{page}'"))?)
        }
        "timer.start" => {
            let seconds = params
                .get("seconds")
                .and_then(Value::as_u64)
                .filter(|seconds| (1..=99 * 3600).contains(seconds))
                .ok_or("seconds must be 1..=356400")?;
            Command::StartTimer {
                label: str_param(params, "label").unwrap_or_default().to_owned(),
                seconds,
            }
        }
        "stopwatch.start_pause" => Command::StopwatchStartPause,
        "stopwatch.lap" => Command::StopwatchLap,
        "stopwatch.reset" => Command::StopwatchReset,
        _ => return Ok(None),
    }))
}

struct Automation {
    commands: mpsc::Sender<Command>,
    alarms: AlarmsProxy<'static>,
}

impl Automation {
    async fn alarm_action(&self, action_id: &str, params: &Value) -> AutomationResult {
        let id = str_param(params, "id").unwrap_or_default();
        let result = match action_id {
            "alarms.list" => self
                .alarms
                .list_alarms()
                .await
                .map(|json| ok("alarms listed", Some(json))),
            "alarms.add" => {
                let (Some(hour), Some(minute)) =
                    (u32_param(params, "hour"), u32_param(params, "minute"))
                else {
                    return fail("hour and minute are required");
                };
                let weekdays: Vec<u32> = params
                    .get("repeat_weekdays")
                    .and_then(Value::as_array)
                    .map(|days| {
                        days.iter()
                            .filter_map(Value::as_u64)
                            .filter_map(|day| u32::try_from(day).ok())
                            .collect()
                    })
                    .unwrap_or_default();
                let label = str_param(params, "label").unwrap_or_default();
                self.alarms
                    .set_alarm(label, hour, minute, &weekdays)
                    .await
                    .map(|id| ok("alarm added", Some(json!({ "id": id }).to_string())))
            }
            "alarms.set_enabled" => {
                let enabled = params.get("enabled").and_then(Value::as_bool).unwrap_or(true);
                self.alarms.set_enabled(id, enabled).await.map(|found| {
                    if found { ok("alarm updated", None) } else { fail("no such alarm") }
                })
            }
            "alarms.remove" => self.alarms.remove_alarm(id).await.map(|found| {
                if found { ok("alarm removed", None) } else { fail("no such alarm") }
            }),
            "alarms.snooze" => self.alarms.snooze(id).await.map(|done| {
                if done { ok("alarm snoozed", None) } else { fail("that alarm is not ringing") }
            }),
            "alarms.dismiss" => self.alarms.dismiss(id).await.map(|done| {
                if done { ok("dismissed", None) } else { fail("nothing to dismiss") }
            }),
            _ => return fail(format!("unknown action '{action_id}'")),
        };
        result.unwrap_or_else(|error| fail(format!("ultima-alarmd: {error}")))
    }
}

#[zbus::interface(name = "org.ultima.AppAutomation")]
impl Automation {
    fn get_capabilities(&self) -> String {
        serde_json::to_string(&capabilities()).unwrap_or_else(|_| "[]".to_owned())
    }

    async fn execute_action(&self, action_id: String, params_json: String) -> String {
        let params: Value = if params_json.trim().is_empty() {
            Value::Null
        } else {
            match serde_json::from_str(&params_json) {
                Ok(params) => params,
                Err(error) => {
                    return to_json(&fail(format!("params_json is not JSON: {error}")));
                }
            }
        };
        let result = match window_command(&action_id, &params) {
            Ok(Some(command)) => {
                let mut commands = self.commands.clone();
                if commands.send(command).await.is_ok() {
                    ok("done", None)
                } else {
                    fail("the Clock window is closing")
                }
            }
            Ok(None) => self.alarm_action(&action_id, &params).await,
            Err(message) => fail(message),
        };
        to_json(&result)
    }

    fn get_active_context(&self) -> String {
        let page = ACTIVE_PAGE.lock().map_or(PageName::Alarms, |page| *page);
        to_json(&ActiveAppContext {
            app_id: super::APP_ID.to_owned(),
            active_uri: Some(format!("clock://{}", page.as_str())),
            selection: Vec::new(),
        })
    }
}

fn to_json<T: Serialize>(value: &T) -> String {
    serde_json::to_string(value).unwrap_or_else(|_| "null".to_owned())
}

async fn serve(commands: mpsc::Sender<Command>) -> zbus::Result<zbus::Connection> {
    let conn = zbus::Connection::session().await?;
    let alarms = AlarmsProxy::new(&conn).await?;
    conn.object_server()
        .at(OBJECT_PATH, Automation { commands, alarms })
        .await?;
    if let Err(error) = conn.request_name(super::APP_ID).await {
        // A second window: keep serving under a unique name only.
        tracing::warn!(%error, "{} is taken; automation served on the unique name", super::APP_ID);
    }
    Ok(conn)
}

/// Serves `org.ultima.AppAutomation` for the life of the window and forwards window
/// actions into the app.
pub fn subscription() -> Subscription<Command> {
    struct AutomationSubscription;

    Subscription::run_with(TypeId::of::<AutomationSubscription>(), |_| {
        stream::channel(8, |mut output: mpsc::Sender<Command>| async move {
            let (sender, mut receiver) = mpsc::channel(8);
            let _conn = match serve(sender).await {
                Ok(conn) => Some(conn),
                Err(error) => {
                    tracing::warn!(%error, "org.ultima.AppAutomation unavailable");
                    None
                }
            };
            while let Some(command) = receiver.next().await {
                if output.send(command).await.is_err() {
                    break;
                }
            }
            std::future::pending::<()>().await;
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capabilities_have_unique_ids_and_removal_needs_confirmation() {
        let caps = capabilities();
        let mut ids: Vec<_> = caps.iter().map(|cap| cap.action_id.clone()).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), caps.len());
        assert!(caps.iter().any(|cap| cap.action_id == "alarms.remove" && cap.requires_confirmation));
    }

    #[test]
    fn window_actions_parse_their_parameters() {
        assert_eq!(
            window_command("clock.show", &json!({"page": "stopwatch"})),
            Ok(Some(Command::ShowPage(PageName::Stopwatch)))
        );
        assert!(window_command("clock.show", &json!({"page": "moon"})).is_err());
        assert_eq!(
            window_command("timer.start", &json!({"seconds": 90, "label": "Tea"})),
            Ok(Some(Command::StartTimer { label: "Tea".into(), seconds: 90 }))
        );
        assert!(window_command("timer.start", &json!({"seconds": 0})).is_err());
        assert_eq!(window_command("alarms.list", &Value::Null), Ok(None));
    }

    #[test]
    fn results_use_the_shared_contract_field_names() {
        let value: Value = serde_json::from_str(&to_json(&ok("x", None))).unwrap();
        assert_eq!(value["ok"], true);
        assert!(value.get("data_json").is_some());
    }
}
