// SPDX-License-Identifier: GPL-3.0-only

//! Ultima: Evolution Data Server as the calendar store.
//!
//! EDS calendar sources become the app's calendars, and their iCalendar objects become
//! [`Event`]s through the app's own `.ics` importer. Edits are written back per UID
//! through the exporter. See `LocalStorage` in `shared/storage/repo.rs` for where this
//! replaces the upstream JSON files.

use std::collections::{BTreeSet, HashMap};
use std::time::Duration;

use ultima_calendar_eds::{ical, keyfile::KeyFile, CalendarSnapshot, CalendarSource, EdsHandle};
use uuid::Uuid;

use crate::features::calendar_management::model::{CalendarKey, LocalCalendarMeta};
use crate::features::event::model::Event;
use crate::features::ics;
use crate::shared::ids::{CalendarId, EventId};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const CALL_TIMEOUT: Duration = Duration::from_secs(15);
const LOAD_TIMEOUT: Duration = Duration::from_secs(60);
/// Namespace for ids derived from EDS UIDs that are not UUIDs.
const NAMESPACE: Uuid = Uuid::from_u128(0x2f6c_5a1e_9d3b_4c8a_b7e2_d4a8_5300_0ed5);

/// The app's id for an EDS source: the UID itself when it is a UUID (calendars made in
/// Ultima Calendar), otherwise a name-based UUID.
pub fn calendar_id(source_uid: &str) -> CalendarId {
    CalendarId(
        Uuid::parse_str(source_uid)
            .unwrap_or_else(|_| Uuid::new_v5(&NAMESPACE, source_uid.as_bytes())),
    )
}

/// One EDS calendar source as the app sees it.
#[derive(Debug, Clone)]
pub struct Source {
    pub uid: String,
    pub data: String,
    pub meta: LocalCalendarMeta,
}

/// The content of one calendar, fetched because its revision changed.
#[derive(Debug, Clone)]
pub struct Fetched {
    pub id: CalendarId,
    pub revision: String,
    pub events: Vec<Event>,
    /// UIDs stored in EDS, so edits know whether to replace or create.
    pub uids: BTreeSet<String>,
}

#[derive(Debug, Clone)]
pub struct Load {
    pub sources: Vec<Source>,
    pub fetched: Vec<Fetched>,
}

/// A cloneable handle to the EDS worker thread.
#[derive(Clone)]
pub struct EdsBackend {
    handle: EdsHandle,
}

impl std::fmt::Debug for EdsBackend {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("EdsBackend")
    }
}

fn source_meta(source: &CalendarSource) -> LocalCalendarMeta {
    let file = KeyFile::parse(&source.data);
    LocalCalendarMeta {
        id: calendar_id(&source.uid),
        name: source.display_name.clone(),
        description: file.get("Ultima", "Description").map(str::to_string),
        color: source.color.clone(),
        visible: source.selected,
        archived: !source.enabled,
    }
}

fn fetched(snapshot: CalendarSnapshot) -> Fetched {
    let id = calendar_id(&snapshot.source_uid);
    let uids = snapshot
        .objects
        .iter()
        .flat_map(|object| ical::components(object))
        .filter_map(|component| component.uid())
        .collect();
    let events = match ics::parse_import(&snapshot.to_ics(), CalendarKey::Local(id)) {
        Ok(parsed) => parsed.events,
        Err(err) => {
            tracing::warn!("could not read EDS calendar {}: {err}", snapshot.source_uid);
            Vec::new()
        }
    };
    Fetched {
        id,
        revision: snapshot.revision,
        events,
        uids,
    }
}

/// Give re-read events the ids they had before, so open popups and selections survive
/// a reload. New events get an id derived from their UID and RECURRENCE-ID.
pub fn stabilize_ids(
    events: &mut [Event],
    calendar: CalendarId,
    previous: &HashMap<(CalendarId, String, Option<i64>), EventId>,
) {
    let mut remap = HashMap::new();
    for event in events.iter_mut() {
        let uid = event.ics_uid.clone().unwrap_or_default();
        let rid = event.recurrence_id.map(|time| time.unix_timestamp());
        let id = previous
            .get(&(calendar, uid.clone(), rid))
            .copied()
            .unwrap_or_else(|| match (rid, Uuid::parse_str(&uid)) {
                (None, Ok(uuid)) => EventId(uuid),
                _ => EventId(Uuid::new_v5(
                    &NAMESPACE,
                    format!("{}/{uid}/{rid:?}", calendar.0).as_bytes(),
                )),
            });
        remap.insert(event.id, id);
        event.id = id;
    }
    for event in events.iter_mut() {
        if let Some(series) = event.series_id.and_then(|series| remap.get(&series)) {
            event.series_id = Some(*series);
        }
    }
}

impl EdsBackend {
    /// Connect to EDS, or `None` when it is not running (or `ULTIMA_CALENDAR_NO_EDS` is
    /// set), in which case the app keeps the upstream file store.
    pub fn connect() -> Option<Self> {
        if std::env::var_os("ULTIMA_CALENDAR_NO_EDS").is_some() {
            return None;
        }
        let handle = match EdsHandle::spawn() {
            Ok(handle) => handle,
            Err(err) => {
                tracing::warn!("could not start the EDS thread: {err}");
                return None;
            }
        };
        let probe = handle.call(CONNECT_TIMEOUT, |client| async move {
            client.list_calendars().await?;
            // Events the shell kept in its own file before EDS.
            match ultima_calendar_eds::legacy::import_once(&client).await {
                Ok(0) => {}
                Ok(count) => tracing::info!("moved {count} events from the old shell calendar into EDS"),
                Err(err) => tracing::warn!("could not import the old shell calendar: {err}"),
            }
            Ok(())
        });
        match probe {
            Ok(()) => Some(Self { handle }),
            Err(err) => {
                tracing::warn!("Evolution Data Server unavailable, using local files: {err}");
                None
            }
        }
    }

    /// List the sources and fetch every enabled calendar whose revision differs from
    /// `known`.
    pub fn load(&self, known: HashMap<CalendarId, String>) -> Result<Load, String> {
        let (sources, snapshots) = self
            .handle
            .call(LOAD_TIMEOUT, move |client| async move {
                let sources = client.list_calendars().await?;
                let mut snapshots = Vec::new();
                for source in sources.iter().filter(|source| source.enabled) {
                    let id = calendar_id(&source.uid);
                    if let Ok(revision) = client.revision(&source.uid).await {
                        if !revision.is_empty() && known.get(&id) == Some(&revision) {
                            continue;
                        }
                    }
                    match client.fetch(&source.uid).await {
                        Ok(snapshot) => snapshots.push(snapshot),
                        Err(err) => {
                            tracing::warn!("could not read EDS calendar {}: {err}", source.uid);
                            client.forget(&source.uid);
                        }
                    }
                }
                Ok((sources, snapshots))
            })
            .map_err(|err| err.to_string())?;
        Ok(Load {
            sources: sources
                .iter()
                .map(|source| Source {
                    uid: source.uid.clone(),
                    data: source.data.clone(),
                    meta: source_meta(source),
                })
                .collect(),
            fetched: snapshots.into_iter().map(fetched).collect(),
        })
    }

    /// Store `events` (everything in the app under one UID) as that UID in EDS.
    /// Returns whether the UID is stored afterwards.
    pub fn write_group(
        &self,
        source_uid: &str,
        uid: &str,
        events: &[Event],
        existed: bool,
    ) -> Result<bool, String> {
        let text = if events.is_empty() {
            String::new()
        } else {
            ics::export_events(events)
        };
        let components = ical::components(&text);
        let timezones: Vec<String> = components
            .iter()
            .filter(|component| component.kind == "VTIMEZONE")
            .map(|component| component.text.clone())
            .collect();
        let objects: Vec<String> = components
            .iter()
            .filter(|component| component.kind != "VTIMEZONE")
            .filter(|component| component.uid().as_deref() == Some(uid))
            .map(|component| component.text.clone())
            .collect();
        let (source_uid, uid) = (source_uid.to_string(), uid.to_string());
        if objects.is_empty() {
            if existed {
                self.handle
                    .call(CALL_TIMEOUT, move |client| async move {
                        client.remove_uid(&source_uid, &uid).await
                    })
                    .map_err(|err| err.to_string())?;
            }
            return Ok(false);
        }
        self.handle
            .call(CALL_TIMEOUT, move |client| async move {
                client
                    .replace_uid(&source_uid, &uid, &objects, &timezones, existed)
                    .await
            })
            .map_err(|err| err.to_string())?;
        Ok(true)
    }

    /// Create a calendar (source UID = the app's calendar UUID) or write a changed one.
    pub fn save_calendar(
        &self,
        meta: &LocalCalendarMeta,
        existing: Option<&Source>,
    ) -> Result<Source, String> {
        let meta = meta.clone();
        let uid = existing.map_or_else(|| meta.id.0.to_string(), |source| source.uid.clone());
        let mut file = KeyFile::parse(existing.map_or("", |source| source.data.as_str()));
        if existing.is_none() {
            file.set("Data Source", "Parent", "local-stub");
            file.set("Calendar", "BackendName", "local");
        }
        file.set("Data Source", "DisplayName", &meta.name);
        file.set_bool("Data Source", "Enabled", !meta.archived);
        file.set_bool("Calendar", "Selected", meta.visible);
        if let Some(color) = &meta.color {
            file.set("Calendar", "Color", color);
        }
        if let Some(description) = &meta.description {
            file.set("Ultima", "Description", description);
        }
        let data = file.to_string();
        let create = existing.is_none();
        let (call_uid, call_data, name, color) =
            (uid.clone(), data.clone(), meta.name.clone(), meta.color.clone());
        self.handle
            .call(CALL_TIMEOUT, move |client| async move {
                if create {
                    // The new source object appears asynchronously, so do not write
                    // it again right away; create_calendar sets name and color.
                    client
                        .create_calendar(Some(&call_uid), &name, color.as_deref())
                        .await
                        .map(|_| ())
                } else {
                    client.write_source(&call_uid, &call_data).await
                }
            })
            .map_err(|err| err.to_string())?;
        Ok(Source { uid, data, meta })
    }
}
