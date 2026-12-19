//! Minimal Evolution Data Server client over D-Bus, for The Hub's `▲ FUTURE`
//! timeline and 1-click event creation.
//!
//! Uses raw `zbus::Proxy` calls so small signature differences between EDS
//! releases (for example `CreateObjects` with or without `opflags`) are handled
//! at runtime instead of failing the whole sync. Every call has a timeout; when
//! EDS does not answer, the caller falls back to the local outbox.

use crate::eds_sync::{parse_vevents, CalendarEvent};
use chrono::{DateTime, Local, Utc};
use std::collections::HashMap;
use std::time::Duration;
use zbus::zvariant::{OwnedValue, Value};

pub const SOURCES_SERVICE: &str = "org.gnome.evolution.dataserver.Sources5";
pub const SOURCES_PATH: &str = "/org/gnome/evolution/dataserver/SourceManager";
pub const SOURCE_IFACE: &str = "org.gnome.evolution.dataserver.Source";
pub const CALENDAR_SERVICE: &str = "org.gnome.evolution.dataserver.Calendar8";
pub const CALENDAR_FACTORY_PATH: &str = "/org/gnome/evolution/dataserver/CalendarFactory";
pub const CALENDAR_FACTORY_IFACE: &str = "org.gnome.evolution.dataserver.CalendarFactory";
pub const CALENDAR_IFACE: &str = "org.gnome.evolution.dataserver.Calendar";
/// EDS's built-in local "Personal" calendar; new Hub events go here.
pub const DEFAULT_WRITE_CALENDAR: &str = "system-calendar";

/// EDS is D-Bus activated; the first call may have to start it.
const CALL_TIMEOUT: Duration = Duration::from_secs(10);

type ManagedObjects = HashMap<zbus::zvariant::OwnedObjectPath, HashMap<String, HashMap<String, OwnedValue>>>;

pub struct EdsClient {
    conn: zbus::Connection,
    calendars: HashMap<String, zbus::Proxy<'static>>,
}

async fn timed<T>(fut: impl std::future::Future<Output = zbus::Result<T>>) -> zbus::Result<T> {
    tokio::time::timeout(CALL_TIMEOUT, fut)
        .await
        .unwrap_or_else(|_| Err(zbus::Error::Failure("EDS call timed out".into())))
}

fn value_str(v: &OwnedValue) -> Option<String> {
    match &**v {
        Value::Str(s) => Some(s.as_str().to_string()),
        _ => None,
    }
}

/// Whether an EDS source keyfile describes an enabled, selected calendar.
pub fn is_visible_calendar(data: &str) -> bool {
    let mut group = String::new();
    let mut has_calendar = false;
    let mut enabled = true;
    let mut selected = true;
    for line in data.lines().map(str::trim) {
        if line.starts_with('[') && line.ends_with(']') {
            group = line[1..line.len() - 1].to_string();
            if group == "Calendar" {
                has_calendar = true;
            }
            continue;
        }
        let Some((k, v)) = line.split_once('=') else { continue };
        let off = v.trim().eq_ignore_ascii_case("false");
        match (group.as_str(), k.trim()) {
            ("Data Source", "Enabled") if off => enabled = false,
            ("Calendar", "Selected") if off => selected = false,
            _ => {}
        }
    }
    has_calendar && enabled && selected
}

/// `(occur-in-time-range? …)` query for `GetObjectList`.
pub fn time_range_query(from: DateTime<Utc>, to: DateTime<Utc>) -> String {
    let f = |d: DateTime<Utc>| d.format("%Y%m%dT%H%M%SZ").to_string();
    format!("(occur-in-time-range? (make-time \"{}\") (make-time \"{}\"))", f(from), f(to))
}

impl EdsClient {
    pub fn new(conn: zbus::Connection) -> Self {
        Self { conn, calendars: HashMap::new() }
    }

    /// UIDs of the calendars the user has enabled; `system-calendar` if the
    /// registry cannot be read.
    pub async fn calendar_uids(&self) -> Vec<String> {
        let read = async {
            let proxy = zbus::Proxy::new(&self.conn, SOURCES_SERVICE, SOURCES_PATH, "org.freedesktop.DBus.ObjectManager").await?;
            let objects: ManagedObjects = proxy.call("GetManagedObjects", &()).await?;
            let mut uids = Vec::new();
            for ifaces in objects.values() {
                let Some(props) = ifaces.get(SOURCE_IFACE) else { continue };
                let uid = props.get("UID").and_then(value_str);
                let data = props.get("Data").and_then(value_str).unwrap_or_default();
                if let Some(uid) = uid {
                    if is_visible_calendar(&data) {
                        uids.push(uid);
                    }
                }
            }
            Ok::<_, zbus::Error>(uids)
        };
        match timed(read).await {
            Ok(mut uids) if !uids.is_empty() => {
                uids.sort();
                uids
            }
            Ok(_) => vec![DEFAULT_WRITE_CALENDAR.to_string()],
            Err(e) => {
                tracing::debug!(error = %e, "EDS source registry unavailable");
                vec![DEFAULT_WRITE_CALENDAR.to_string()]
            }
        }
    }

    async fn calendar(&mut self, uid: &str) -> zbus::Result<zbus::Proxy<'static>> {
        if let Some(p) = self.calendars.get(uid) {
            return Ok(p.clone());
        }
        let conn = self.conn.clone();
        let uid_owned = uid.to_string();
        let proxy = timed(async move {
            let factory = zbus::Proxy::new(&conn, CALENDAR_SERVICE, CALENDAR_FACTORY_PATH, CALENDAR_FACTORY_IFACE).await?;
            let (path, bus): (String, String) = factory.call("OpenCalendar", &(uid_owned.as_str(),)).await?;
            let cal = zbus::Proxy::new(&conn, bus, path, CALENDAR_IFACE).await?;
            // `Open` returns properties on current EDS and nothing on older ones.
            cal.call_method("Open", &()).await?;
            Ok(cal)
        })
        .await?;
        self.calendars.insert(uid.to_string(), proxy.clone());
        Ok(proxy)
    }

    /// Events in `[from, to)` across the enabled calendars. `None` when EDS
    /// could not be reached at all.
    pub async fn fetch_events(&mut self, from: DateTime<Local>, to: DateTime<Local>) -> Option<Vec<CalendarEvent>> {
        let query = time_range_query(from.with_timezone(&Utc), to.with_timezone(&Utc));
        let mut events = Vec::new();
        let mut reached = false;
        for uid in self.calendar_uids().await {
            let cal = match self.calendar(&uid).await {
                Ok(c) => c,
                Err(e) => {
                    tracing::debug!(calendar = %uid, error = %e, "cannot open EDS calendar");
                    continue;
                }
            };
            let listed: zbus::Result<Vec<String>> = timed(cal.call("GetObjectList", &(query.as_str(),))).await;
            match listed {
                Ok(objects) => {
                    reached = true;
                    for obj in objects {
                        events.extend(parse_vevents(&obj, from, to, true));
                    }
                }
                Err(e) => {
                    tracing::debug!(calendar = %uid, error = %e, "EDS GetObjectList failed");
                    self.calendars.remove(&uid);
                }
            }
        }
        reached.then_some(events)
    }

    /// Write one VEVENT into the default calendar. True when EDS accepted it.
    pub async fn create_event(&mut self, vevent: &str) -> bool {
        let cal = match self.calendar(DEFAULT_WRITE_CALENDAR).await {
            Ok(c) => c,
            Err(e) => {
                tracing::info!(error = %e, "EDS unavailable; keeping event in the local outbox");
                return false;
            }
        };
        let objects = vec![vevent.to_string()];
        let with_flags = timed(cal.call_method("CreateObjects", &(objects.clone(), 0u32))).await;
        let result = match with_flags {
            Ok(_) => Ok(()),
            // EDS releases before opflags take only the object list.
            Err(_) => timed(cal.call_method("CreateObjects", &(objects,))).await.map(|_| ()),
        };
        match result {
            Ok(()) => true,
            Err(e) => {
                let msg = e.to_string();
                // Already there (retried outbox entry): treat as delivered.
                if msg.contains("ObjectIdAlreadyExists") || msg.contains("already exists") {
                    return true;
                }
                tracing::warn!(error = %msg, "EDS CreateObjects failed");
                self.calendars.remove(DEFAULT_WRITE_CALENDAR);
                false
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_source_keyfiles() {
        let personal = "[Data Source]\nDisplayName=Personal\nEnabled=true\nParent=local-stub\n\n[Calendar]\nBackendName=local\nSelected=true\n";
        assert!(is_visible_calendar(personal));
        let hidden = "[Data Source]\nEnabled=true\n[Calendar]\nSelected=false\n";
        assert!(!is_visible_calendar(hidden));
        let disabled = "[Data Source]\nEnabled=false\n[Calendar]\nSelected=true\n";
        assert!(!is_visible_calendar(disabled));
        let contacts = "[Data Source]\nEnabled=true\n[Address Book]\nBackendName=local\n";
        assert!(!is_visible_calendar(contacts));
    }

    #[test]
    fn builds_time_range_query() {
        let from = DateTime::from_timestamp(1_797_768_000, 0).unwrap();
        let to = DateTime::from_timestamp(1_797_854_400, 0).unwrap();
        let q = time_range_query(from, to);
        assert!(q.starts_with("(occur-in-time-range? (make-time \""));
        assert!(q.contains("Z\") (make-time \""));
    }
}
