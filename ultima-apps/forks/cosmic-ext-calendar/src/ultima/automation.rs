// SPDX-License-Identifier: GPL-3.0-only

//! The `org.ultima.AppAutomation` D-Bus service, so Ultima Assistant can drive the
//! calendar without screen scraping.
//!
//! Bus name `org.ultima.Calendar`, object `/org/ultima/AppAutomation` (the convention
//! Ultima Files uses). The contract matches `ultima-apps/crates/ultima-app-automation`;
//! the structs are mirrored here because that crate pins zbus 4 and libcosmic uses
//! zbus 6.
//!
//! Data actions go straight to Evolution Data Server, the calendar store every app
//! shares; view actions are sent to the window.

use std::sync::Mutex;

use cosmic::iced::futures::{channel::mpsc, stream, Stream, StreamExt};
use cosmic::iced::Subscription;
use serde::Serialize;
use serde_json::{json, Value};
use ultima_calendar_eds::{query, CalendarEvent, EdsClient, SYSTEM_CALENDAR_UID};

use super::{UltimaMessage, APP_ID};
use crate::app::Message;

pub const OBJECT_PATH: &str = "/org/ultima/AppAutomation";

/// A request for the window.
#[derive(Debug, Clone)]
pub enum Command {
    ShowDate(time::Date),
    /// `month`, `week`, `day` or `agenda`.
    SetView(String),
    NewEvent,
    /// Something was changed past the window: read the calendars again.
    Reload,
}

#[derive(Serialize)]
struct AppCapability {
    action_id: &'static str,
    description: &'static str,
    requires_confirmation: bool,
}

#[derive(Serialize)]
struct AutomationResult {
    ok: bool,
    message: String,
    data_json: Option<String>,
}

#[derive(Serialize)]
struct ActiveAppContext {
    app_id: &'static str,
    active_uri: Option<String>,
    selection: Vec<String>,
}

const CAPABILITIES: &[AppCapability] = &[
    AppCapability {
        action_id: "list_calendars",
        description: "List the calendars in Evolution Data Server.",
        requires_confirmation: false,
    },
    AppCapability {
        action_id: "list_events",
        description: "List events between {\"start\":\"YYYY-MM-DD\",\"end\":\"YYYY-MM-DD\"} (default: the next 7 days).",
        requires_confirmation: false,
    },
    AppCapability {
        action_id: "create_event",
        description: "Create an event: {\"summary\",\"start\",\"end\"} as RFC 3339 times or YYYY-MM-DD for all-day, optional \"location\", \"description\", \"calendar\" (source UID).",
        requires_confirmation: true,
    },
    AppCapability {
        action_id: "delete_event",
        description: "Delete an event: {\"uid\", optional \"calendar\"}.",
        requires_confirmation: true,
    },
    AppCapability {
        action_id: "import_ics",
        description: "Import an .ics file: {\"path\", optional \"calendar\"}.",
        requires_confirmation: true,
    },
    AppCapability {
        action_id: "export_ics",
        description: "Export a calendar to an .ics file: {\"path\", optional \"calendar\"}.",
        requires_confirmation: true,
    },
    AppCapability {
        action_id: "show_date",
        description: "Show a date in the window: {\"date\":\"YYYY-MM-DD\", optional \"view\"}.",
        requires_confirmation: false,
    },
    AppCapability {
        action_id: "set_view",
        description: "Switch the view: {\"view\":\"month|week|day|agenda\"}.",
        requires_confirmation: false,
    },
    AppCapability {
        action_id: "new_event",
        description: "Open the new-event editor in the window.",
        requires_confirmation: false,
    },
];

/// What the window shows, for `GetActiveContext`; updated by the app.
static CONTEXT: Mutex<Option<(String, Vec<String>)>> = Mutex::new(None);

pub fn set_context(active_uri: String, selection: Vec<String>) {
    if let Ok(mut context) = CONTEXT.lock() {
        *context = Some((active_uri, selection));
    }
}

fn parse_date(text: &str) -> Option<time::Date> {
    let mut parts = text.trim().splitn(3, '-');
    let year = parts.next()?.parse().ok()?;
    let month = time::Month::try_from(parts.next()?.parse::<u8>().ok()?).ok()?;
    let day = parts.next()?.get(..2)?.parse().ok()?;
    time::Date::from_calendar_date(year, month, day).ok()
}

fn chrono_date(text: &str) -> Option<chrono::NaiveDate> {
    chrono::NaiveDate::parse_from_str(text.trim(), "%Y-%m-%d").ok()
}

/// An iCalendar time value from RFC 3339 (`Some(false)`) or a date (`Some(true)`).
fn ical_time(text: &str) -> Option<(String, bool)> {
    if let Ok(time) = chrono::DateTime::parse_from_rfc3339(text.trim()) {
        return Some((query::ical_utc(time.with_timezone(&chrono::Utc)), false));
    }
    chrono_date(text).map(|date| (date.format("%Y%m%d").to_string(), true))
}

fn str_param<'a>(params: &'a Value, name: &str) -> Option<&'a str> {
    params.get(name).and_then(Value::as_str)
}

struct Service {
    commands: Mutex<mpsc::Sender<Command>>,
    eds: tokio::sync::Mutex<Option<EdsClient>>,
}

impl Service {
    async fn client(&self) -> Result<EdsClient, String> {
        let mut slot = self.eds.lock().await;
        if let Some(client) = slot.as_ref() {
            return Ok(client.clone());
        }
        let client = EdsClient::connect().await.map_err(|err| err.to_string())?;
        *slot = Some(client.clone());
        Ok(client)
    }

    fn send(&self, command: Command) -> Result<(String, Option<Value>), String> {
        self.commands
            .lock()
            .map_err(|_| "the calendar window is not responding".to_string())?
            .try_send(command)
            .map_err(|_| "the calendar window is not responding".to_string())?;
        Ok(("done".into(), None))
    }

    async fn run(&self, action: &str, params: &Value) -> Result<(String, Option<Value>), String> {
        let calendar = str_param(params, "calendar").unwrap_or(SYSTEM_CALENDAR_UID);
        let err = |err: ultima_calendar_eds::Error| err.to_string();
        match action {
            "list_calendars" => {
                let calendars = self.client().await?.list_calendars().await.map_err(err)?;
                let data = calendars
                    .iter()
                    .map(|source| {
                        json!({
                            "uid": source.uid,
                            "name": source.display_name,
                            "color": source.color,
                            "backend": source.backend,
                            "enabled": source.enabled,
                            "selected": source.selected,
                        })
                    })
                    .collect::<Vec<_>>();
                Ok((format!("{} calendars", data.len()), Some(Value::Array(data))))
            }
            "list_events" => {
                let today = chrono::Local::now().date_naive();
                let start = str_param(params, "start").and_then(chrono_date).unwrap_or(today);
                let end = str_param(params, "end")
                    .and_then(chrono_date)
                    .unwrap_or(start + chrono::Days::new(7));
                let utc = |date: chrono::NaiveDate| {
                    date.and_hms_opt(0, 0, 0).expect("midnight exists").and_utc()
                };
                let events = self
                    .client()
                    .await?
                    .events_between(utc(start), utc(end))
                    .await
                    .map_err(err)?;
                let data = events
                    .into_iter()
                    .map(|(calendar, event)| json!({ "calendar": calendar, "event": event }))
                    .collect::<Vec<_>>();
                Ok((format!("{} events", data.len()), Some(Value::Array(data))))
            }
            "create_event" => {
                let summary = str_param(params, "summary").ok_or("missing \"summary\"")?;
                let (start, all_day) = str_param(params, "start")
                    .and_then(ical_time)
                    .ok_or("\"start\" must be RFC 3339 or YYYY-MM-DD")?;
                let end = match str_param(params, "end").and_then(ical_time) {
                    Some((end, end_all_day)) if end_all_day == all_day => end,
                    Some(_) => return Err("\"start\" and \"end\" must be the same kind".into()),
                    None if all_day => chrono::NaiveDate::parse_from_str(&start, "%Y%m%d")
                        .map(|date| (date + chrono::Days::new(1)).format("%Y%m%d").to_string())
                        .map_err(|err| err.to_string())?,
                    None => String::new(),
                };
                let mut event = CalendarEvent::new(
                    format!("{}@ultima.local", uuid::Uuid::new_v4()),
                    summary,
                    &start,
                    &end,
                );
                event.all_day = all_day;
                event.location = str_param(params, "location").map(str::to_string);
                event.description = str_param(params, "description").map(str::to_string);
                self.client()
                    .await?
                    .add_event(Some(calendar), &event)
                    .await
                    .map_err(err)?;
                Ok((format!("created \"{summary}\""), Some(json!({ "uid": event.uid }))))
            }
            "delete_event" => {
                let uid = str_param(params, "uid").ok_or("missing \"uid\"")?;
                self.client()
                    .await?
                    .remove_uid(calendar, uid)
                    .await
                    .map_err(err)?;
                Ok((format!("deleted {uid}"), None))
            }
            "import_ics" => {
                let path = str_param(params, "path").ok_or("missing \"path\"")?;
                let text = std::fs::read_to_string(path).map_err(|err| err.to_string())?;
                let count = self
                    .client()
                    .await?
                    .import_ics(calendar, &text)
                    .await
                    .map_err(err)?;
                Ok((format!("imported {count} items"), None))
            }
            "export_ics" => {
                let path = str_param(params, "path").ok_or("missing \"path\"")?;
                let text = self.client().await?.export_ics(calendar).await.map_err(err)?;
                std::fs::write(path, text).map_err(|err| err.to_string())?;
                Ok((format!("exported to {path}"), None))
            }
            "show_date" => {
                let date = str_param(params, "date")
                    .and_then(parse_date)
                    .ok_or("\"date\" must be YYYY-MM-DD")?;
                if let Some(view) = str_param(params, "view") {
                    self.send(Command::SetView(view.to_string()))?;
                }
                self.send(Command::ShowDate(date))
            }
            "set_view" => {
                let view = str_param(params, "view").ok_or("missing \"view\"")?;
                if !matches!(view, "month" | "week" | "day" | "agenda") {
                    return Err("\"view\" must be month, week, day or agenda".into());
                }
                self.send(Command::SetView(view.to_string()))
            }
            "new_event" => self.send(Command::NewEvent),
            other => Err(format!("unknown action {other:?}")),
        }
    }
}

#[zbus::interface(name = "org.ultima.AppAutomation")]
impl Service {
    async fn get_capabilities(&self) -> String {
        serde_json::to_string(CAPABILITIES).unwrap_or_else(|_| "[]".into())
    }

    async fn execute_action(&self, action_id: String, params_json: String) -> String {
        let params = if params_json.trim().is_empty() {
            Ok(Value::Null)
        } else {
            serde_json::from_str::<Value>(&params_json).map_err(|err| err.to_string())
        };
        let result = match params {
            Ok(params) => self.run(&action_id, &params).await,
            Err(err) => Err(format!("invalid params_json: {err}")),
        };
        if result.is_ok() && ["create_event", "delete_event", "import_ics"].contains(&action_id.as_str()) {
            let _ = self.send(Command::Reload);
        }
        let result = match result {
            Ok((message, data)) => AutomationResult {
                ok: true,
                message,
                data_json: data.map(|data| data.to_string()),
            },
            Err(message) => AutomationResult {
                ok: false,
                message,
                data_json: None,
            },
        };
        serde_json::to_string(&result).unwrap_or_default()
    }

    async fn get_active_context(&self) -> String {
        let (active_uri, selection) = CONTEXT
            .lock()
            .ok()
            .and_then(|context| context.clone())
            .map_or((None, Vec::new()), |(uri, selection)| (Some(uri), selection));
        serde_json::to_string(&ActiveAppContext {
            app_id: APP_ID,
            active_uri,
            selection,
        })
        .unwrap_or_default()
    }
}

enum State {
    Start,
    Running(zbus::Connection, mpsc::Receiver<Command>),
}

fn commands() -> impl Stream<Item = Message> {
    stream::unfold(State::Start, |state| async move {
        let (connection, mut receiver) = match state {
            State::Start => {
                let (sender, receiver) = mpsc::channel(16);
                let service = Service {
                    commands: Mutex::new(sender),
                    eds: tokio::sync::Mutex::new(None),
                };
                let built = zbus::connection::Builder::session()
                    .name(APP_ID)
                    .serve_at(OBJECT_PATH, service)
                    .build()
                    .await;
                match built {
                    Ok(connection) => (connection, receiver),
                    Err(err) => {
                        // A second instance, or no session bus: the app still runs.
                        tracing::warn!("org.ultima.AppAutomation not available: {err}");
                        return None;
                    }
                }
            }
            State::Running(connection, receiver) => (connection, receiver),
        };
        let command = receiver.next().await?;
        Some((
            Message::Ultima(UltimaMessage::Automation(command)),
            State::Running(connection, receiver),
        ))
    })
}

/// Serves the interface for as long as the app runs.
pub fn subscription() -> Subscription<Message> {
    Subscription::run_with(OBJECT_PATH, |_| commands())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_times() {
        assert_eq!(
            ical_time("2026-12-21T10:00:00+01:00"),
            Some(("20261221T090000Z".into(), false))
        );
        assert_eq!(ical_time("2026-12-24"), Some(("20261224".into(), true)));
        assert_eq!(
            parse_date("2026-12-21"),
            time::Date::from_calendar_date(2026, time::Month::December, 21).ok()
        );
        assert!(serde_json::to_string(CAPABILITIES).unwrap().contains("create_event"));
    }
}
