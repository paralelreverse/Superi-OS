//! Async D-Bus client for Evolution Data Server calendars.
//!
//! - The source registry (`org.gnome.evolution.dataserver.Sources*`) lists calendars.
//!   Each source is an object under `/org/gnome/evolution/dataserver/SourceManager`
//!   with a `UID` and a key-file `Data` property.
//! - The calendar factory (`org.gnome.evolution.dataserver.Calendar*`) opens a source
//!   and returns the bus name and object path of the backend serving it.
//! - The backend's `org.gnome.evolution.dataserver.Calendar` interface reads and
//!   writes iCalendar components.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex};

use chrono::{DateTime, Utc};

use crate::keyfile::KeyFile;
use crate::{ical, query, CalendarEvent, SYSTEM_CALENDAR_UID};

const SOURCES_PREFIX: &str = "org.gnome.evolution.dataserver.Sources";
const CALENDAR_PREFIX: &str = "org.gnome.evolution.dataserver.Calendar";
const SOURCE_MANAGER_PATH: &str = "/org/gnome/evolution/dataserver/SourceManager";
const CALENDAR_FACTORY_PATH: &str = "/org/gnome/evolution/dataserver/CalendarFactory";
/// Used when neither name is running or activatable yet (EDS 3.36 through 3.58).
const DEFAULT_SOURCES_BUS: &str = "org.gnome.evolution.dataserver.Sources5";
const DEFAULT_CALENDAR_BUS: &str = "org.gnome.evolution.dataserver.Calendar8";

/// `ECalObjModType` nicks used by `ModifyObjects` / `RemoveObjects`.
pub mod mod_type {
    pub const THIS: &str = "this";
    pub const ALL: &str = "all";
}

#[zbus::proxy(
    interface = "org.freedesktop.DBus",
    default_service = "org.freedesktop.DBus",
    default_path = "/org/freedesktop/DBus"
)]
trait Bus {
    fn list_names(&self) -> zbus::Result<Vec<String>>;
    fn list_activatable_names(&self) -> zbus::Result<Vec<String>>;
}

#[zbus::proxy(interface = "org.freedesktop.DBus.Introspectable")]
trait Introspectable {
    fn introspect(&self) -> zbus::Result<String>;
}

#[zbus::proxy(interface = "org.gnome.evolution.dataserver.Source")]
trait Source {
    #[zbus(property, name = "UID")]
    fn uid(&self) -> zbus::Result<String>;
    #[zbus(property)]
    fn data(&self) -> zbus::Result<String>;
}

#[zbus::proxy(interface = "org.gnome.evolution.dataserver.Source.Writable")]
trait SourceWritable {
    fn write(&self, data: &str) -> zbus::Result<()>;
}

#[zbus::proxy(interface = "org.gnome.evolution.dataserver.SourceManager")]
trait SourceManager {
    fn create_sources(&self, array: HashMap<&str, &str>) -> zbus::Result<()>;
}

#[zbus::proxy(interface = "org.gnome.evolution.dataserver.CalendarFactory")]
trait CalendarFactory {
    fn open_calendar(&self, source_uid: &str) -> zbus::Result<(String, String)>;
}

#[zbus::proxy(interface = "org.gnome.evolution.dataserver.Calendar")]
trait Calendar {
    fn open(&self) -> zbus::Result<Vec<String>>;
    fn get_object_list(&self, query: &str) -> zbus::Result<Vec<String>>;
    fn get_timezone(&self, tzid: &str) -> zbus::Result<String>;
    fn add_timezone(&self, tzobject: &str) -> zbus::Result<()>;
    fn create_objects(&self, ics_objects: &[&str], opflags: u32) -> zbus::Result<Vec<String>>;
    fn modify_objects(&self, ics_objects: &[&str], mod_type: &str, opflags: u32)
        -> zbus::Result<()>;
    fn remove_objects(
        &self,
        uid_rid_array: &[(&str, &str)],
        mod_type: &str,
        opflags: u32,
    ) -> zbus::Result<()>;
    #[zbus(property)]
    fn revision(&self) -> zbus::Result<String>;
    #[zbus(property)]
    fn writable(&self) -> zbus::Result<bool>;
}

#[derive(Debug)]
pub enum Error {
    Bus(zbus::Error),
    /// No calendar source with this UID.
    NoSource(String),
    /// A worker call timed out or the worker thread is gone.
    Unavailable(String),
    Invalid(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Bus(err) => write!(f, "Evolution Data Server: {err}"),
            Self::NoSource(uid) => write!(f, "no calendar with UID {uid}"),
            Self::Unavailable(why) => write!(f, "Evolution Data Server unavailable: {why}"),
            Self::Invalid(why) => write!(f, "invalid calendar data: {why}"),
        }
    }
}

impl std::error::Error for Error {}

impl From<zbus::Error> for Error {
    fn from(err: zbus::Error) -> Self {
        Self::Bus(err)
    }
}

pub type Result<T> = std::result::Result<T, Error>;

/// One calendar source from the EDS registry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CalendarSource {
    pub uid: String,
    pub object_path: String,
    pub display_name: String,
    /// `#rrggbb`, if set.
    pub color: Option<String>,
    /// EDS backend, e.g. `local`, `caldav`, `contacts`, `webcal`.
    pub backend: Option<String>,
    /// `[Data Source] Enabled`: disabled sources are hidden everywhere.
    pub enabled: bool,
    /// `[Calendar] Selected`: shown in calendar views.
    pub selected: bool,
    pub parent: Option<String>,
    /// The raw key file, for writing changes back.
    pub data: String,
}

impl CalendarSource {
    fn from_data(uid: String, object_path: String, data: String) -> Option<Self> {
        let file = KeyFile::parse(&data);
        if !file.has_group("Calendar") {
            return None;
        }
        Some(Self {
            display_name: file
                .get("Data Source", "DisplayName")
                .unwrap_or(&uid)
                .to_string(),
            color: file.get("Calendar", "Color").map(str::to_string),
            backend: file.get("Calendar", "BackendName").map(str::to_string),
            enabled: file.get_bool("Data Source", "Enabled", true),
            selected: file.get_bool("Calendar", "Selected", true),
            parent: file.get("Data Source", "Parent").map(str::to_string),
            uid,
            object_path,
            data,
        })
    }
}

/// Everything in one calendar, ready to parse.
#[derive(Debug, Clone, Default)]
pub struct CalendarSnapshot {
    pub source_uid: String,
    /// Changes whenever the calendar's content changes.
    pub revision: String,
    pub writable: bool,
    /// Bare `VEVENT`/`VTODO` components as EDS stores them.
    pub objects: Vec<String>,
    /// `VTIMEZONE` components the objects reference.
    pub timezones: Vec<String>,
}

impl CalendarSnapshot {
    /// The whole calendar as one `.ics` document.
    pub fn to_ics(&self) -> String {
        ical::wrap_calendar(self.timezones.iter().chain(&self.objects).map(String::as_str))
    }
}

struct Inner {
    conn: zbus::Connection,
    sources_bus: String,
    calendar_bus: String,
    calendars: Mutex<HashMap<String, CalendarProxy<'static>>>,
}

/// A connection to EDS on the session bus. Cheap to clone.
#[derive(Clone)]
pub struct EdsClient {
    inner: Arc<Inner>,
}

fn pick_bus(names: &[String], prefix: &str, fallback: &str) -> String {
    names
        .iter()
        .filter_map(|name| {
            let version: u32 = name.strip_prefix(prefix)?.parse().ok()?;
            Some((version, name))
        })
        .max()
        .map_or_else(|| fallback.to_string(), |(_, name)| name.clone())
}

/// Child node names from introspection XML (`<node name="Source_3"/>`).
fn child_nodes(xml: &str) -> Vec<String> {
    xml.match_indices("<node")
        .filter_map(|(at, _)| {
            let rest = &xml[at + 5..];
            let tag = &rest[..rest.find('>')?];
            let start = tag.find("name=\"")? + 6;
            let len = tag[start..].find('"')?;
            Some(tag[start..start + len].to_string())
        })
        .filter(|name| !name.is_empty() && !name.starts_with('/'))
        .collect()
}

fn new_source_uid() -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or_default();
    format!("ultima-{nanos:x}-{:x}", std::process::id())
}

impl EdsClient {
    pub async fn connect() -> Result<Self> {
        let conn = zbus::Connection::session().await?;
        let bus = BusProxy::new(&conn).await?;
        let mut names = bus.list_names().await.unwrap_or_default();
        names.extend(bus.list_activatable_names().await.unwrap_or_default());
        Ok(Self {
            inner: Arc::new(Inner {
                sources_bus: pick_bus(&names, SOURCES_PREFIX, DEFAULT_SOURCES_BUS),
                calendar_bus: pick_bus(&names, CALENDAR_PREFIX, DEFAULT_CALENDAR_BUS),
                conn,
                calendars: Mutex::new(HashMap::new()),
            }),
        })
    }

    pub fn connection(&self) -> &zbus::Connection {
        &self.inner.conn
    }

    /// Every calendar source, enabled or not.
    pub async fn list_calendars(&self) -> Result<Vec<CalendarSource>> {
        let inner = &self.inner;
        let introspect = IntrospectableProxy::builder(&inner.conn)
            .destination(inner.sources_bus.clone())
            .path(SOURCE_MANAGER_PATH)
            .build()
            .await?;
        let xml = introspect.introspect().await?;
        let mut sources = Vec::new();
        for node in child_nodes(&xml) {
            let path = format!("{SOURCE_MANAGER_PATH}/{node}");
            let source = SourceProxy::builder(&inner.conn)
                .destination(inner.sources_bus.clone())
                .path(path.clone())
                .cache_properties(zbus::proxy::CacheProperties::No)
                .build()
                .await?;
            let (Ok(uid), Ok(data)) = (source.uid().await, source.data().await) else {
                continue;
            };
            if let Some(source) = CalendarSource::from_data(uid, path, data) {
                sources.push(source);
            }
        }
        sources.sort_by(|a, b| (&a.display_name, &a.uid).cmp(&(&b.display_name, &b.uid)));
        Ok(sources)
    }

    async fn source(&self, uid: &str) -> Result<CalendarSource> {
        self.list_calendars()
            .await?
            .into_iter()
            .find(|source| source.uid == uid)
            .ok_or_else(|| Error::NoSource(uid.to_string()))
    }

    /// Open (once) the backend serving `source_uid`.
    async fn calendar(&self, source_uid: &str) -> Result<CalendarProxy<'static>> {
        let cached = self.inner.calendars.lock().unwrap().get(source_uid).cloned();
        if let Some(proxy) = cached {
            return Ok(proxy);
        }
        let inner = &self.inner;
        let factory = CalendarFactoryProxy::builder(&inner.conn)
            .destination(inner.calendar_bus.clone())
            .path(CALENDAR_FACTORY_PATH)
            .build()
            .await?;
        let (first, second) = factory.open_calendar(source_uid).await?;
        let (path, bus) = if first.starts_with('/') {
            (first, second)
        } else {
            (second, first)
        };
        let proxy = CalendarProxy::builder(&inner.conn)
            .destination(bus)
            .path(path)
            .cache_properties(zbus::proxy::CacheProperties::No)
            .build()
            .await?;
        if let Err(err) = proxy.open().await {
            // Some EDS versions reply without the property list; the backend is
            // open either way, and real failures show up on the next call.
            tracing::debug!("EDS Open on {source_uid}: {err}");
        }
        inner
            .calendars
            .lock()
            .unwrap()
            .insert(source_uid.to_string(), proxy.clone());
        Ok(proxy)
    }

    /// Forget an opened backend (e.g. after it went away), so the next call reopens it.
    pub fn forget(&self, source_uid: &str) {
        self.inner.calendars.lock().unwrap().remove(source_uid);
    }

    pub async fn revision(&self, source_uid: &str) -> Result<String> {
        Ok(self.calendar(source_uid).await?.revision().await?)
    }

    /// Objects matching `sexp` (see [`crate::query`]).
    pub async fn objects(&self, source_uid: &str, sexp: &str) -> Result<Vec<String>> {
        Ok(self.calendar(source_uid).await?.get_object_list(sexp).await?)
    }

    /// The whole calendar with the time zones its objects use.
    pub async fn fetch(&self, source_uid: &str) -> Result<CalendarSnapshot> {
        let calendar = self.calendar(source_uid).await?;
        let revision = calendar.revision().await.unwrap_or_default();
        let writable = calendar.writable().await.unwrap_or(true);
        let objects = calendar.get_object_list(query::ALL).await?;
        let mut tzids = std::collections::BTreeSet::new();
        for object in &objects {
            tzids.extend(ical::tzids(object));
        }
        let mut timezones = Vec::new();
        for tzid in tzids {
            match calendar.get_timezone(&tzid).await {
                Ok(zone) if !zone.trim().is_empty() => timezones.push(zone),
                _ => {}
            }
        }
        Ok(CalendarSnapshot {
            source_uid: source_uid.to_string(),
            revision,
            writable,
            objects,
            timezones,
        })
    }

    /// Replace everything stored under `uid` with `components` (a master and/or detached
    /// instances, all with that UID). `timezones` are `VTIMEZONE`s they reference.
    /// `existed` says whether the UID may already be in the calendar.
    pub async fn replace_uid(
        &self,
        source_uid: &str,
        uid: &str,
        components: &[String],
        timezones: &[String],
        existed: bool,
    ) -> Result<()> {
        let calendar = self.calendar(source_uid).await?;
        for zone in timezones {
            if let Err(err) = calendar.add_timezone(zone).await {
                tracing::debug!("EDS AddTimezone: {err}");
            }
        }
        if existed {
            if let Err(err) = calendar.remove_objects(&[(uid, "")], mod_type::ALL, 0).await {
                tracing::debug!("EDS RemoveObjects {uid}: {err}");
            }
        }
        let (masters, detached): (Vec<&String>, Vec<&String>) = components.iter().partition(|text| {
            ical::components(text)
                .first()
                .is_none_or(|component| component.recurrence_id().is_none())
        });
        let mut detached = detached.into_iter();
        let first: Vec<&str> = if masters.is_empty() {
            detached.next().map(String::as_str).into_iter().collect()
        } else {
            masters.iter().map(|text| text.as_str()).collect()
        };
        if !first.is_empty() {
            calendar.create_objects(&first, 0).await?;
        }
        for instance in detached {
            calendar
                .modify_objects(&[instance.as_str()], mod_type::THIS, 0)
                .await?;
        }
        Ok(())
    }

    /// Remove the object(s) with `uid`, all instances included.
    pub async fn remove_uid(&self, source_uid: &str, uid: &str) -> Result<()> {
        let calendar = self.calendar(source_uid).await?;
        calendar.remove_objects(&[(uid, "")], mod_type::ALL, 0).await?;
        Ok(())
    }

    /// Import an `.ics` document into a calendar. Objects whose UID is already there
    /// are replaced. Returns the number of UIDs written.
    pub async fn import_ics(&self, source_uid: &str, ics: &str) -> Result<usize> {
        let existing: std::collections::HashSet<String> = self
            .objects(source_uid, query::ALL)
            .await?
            .iter()
            .flat_map(|object| ical::components(object))
            .filter_map(|component| component.uid())
            .collect();
        let mut timezones = Vec::new();
        let mut by_uid: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for component in ical::components(ics) {
            match component.kind.as_str() {
                "VTIMEZONE" => timezones.push(component.text),
                "VEVENT" | "VTODO" | "VJOURNAL" => {
                    let uid = component.uid().ok_or_else(|| {
                        Error::Invalid(format!("{} without UID", component.kind))
                    })?;
                    by_uid.entry(uid).or_default().push(component.text);
                }
                _ => {}
            }
        }
        for (uid, components) in &by_uid {
            self.replace_uid(source_uid, uid, components, &timezones, existing.contains(uid))
                .await?;
        }
        Ok(by_uid.len())
    }

    /// Export a calendar as an `.ics` document.
    pub async fn export_ics(&self, source_uid: &str) -> Result<String> {
        Ok(self.fetch(source_uid).await?.to_ics())
    }

    /// Create a local calendar and return its source UID. `uid` may be chosen by the
    /// caller (Ultima Calendar uses its calendar UUID); `None` generates one.
    pub async fn create_calendar(
        &self,
        uid: Option<&str>,
        display_name: &str,
        color: Option<&str>,
    ) -> Result<String> {
        let uid = uid.map_or_else(new_source_uid, str::to_string);
        let mut file = KeyFile::default();
        file.set("Data Source", "DisplayName", display_name);
        file.set_bool("Data Source", "Enabled", true);
        file.set("Data Source", "Parent", "local-stub");
        file.set("Calendar", "BackendName", "local");
        if let Some(color) = color {
            file.set("Calendar", "Color", color);
        }
        file.set_bool("Calendar", "Selected", true);
        let data = file.to_string();
        let manager = SourceManagerProxy::builder(&self.inner.conn)
            .destination(self.inner.sources_bus.clone())
            .path(SOURCE_MANAGER_PATH)
            .build()
            .await?;
        manager
            .create_sources(HashMap::from([(uid.as_str(), data.as_str())]))
            .await?;
        Ok(uid)
    }

    /// Write a source's key file back (rename, recolor, enable, select).
    pub async fn write_source(&self, source_uid: &str, data: &str) -> Result<()> {
        let source = self.source(source_uid).await?;
        let writable = SourceWritableProxy::builder(&self.inner.conn)
            .destination(self.inner.sources_bus.clone())
            .path(source.object_path)
            .build()
            .await?;
        writable.write(data).await?;
        Ok(())
    }

    /// Change selected key-file values of a source.
    pub async fn update_source(
        &self,
        source_uid: &str,
        edit: impl FnOnce(&mut KeyFile),
    ) -> Result<()> {
        let source = self.source(source_uid).await?;
        let mut file = KeyFile::parse(&source.data);
        edit(&mut file);
        self.write_source(source_uid, &file.to_string()).await
    }

    /// Events of all enabled, selected calendars with an occurrence in
    /// `[start, end)`, as (source UID, event). Recurring events are returned once,
    /// as their series; expanding them is up to the caller.
    pub async fn events_between(
        &self,
        start: DateTime<Utc>,
        end: DateTime<Utc>,
    ) -> Result<Vec<(String, CalendarEvent)>> {
        let sexp = query::occur_in_time_range(start, end);
        let mut out = Vec::new();
        for source in self.list_calendars().await? {
            if !source.enabled || !source.selected {
                continue;
            }
            match self.objects(&source.uid, &sexp).await {
                Ok(objects) => out.extend(
                    objects
                        .iter()
                        .flat_map(|object| crate::parse_ics_events(object))
                        .map(|event| (source.uid.clone(), event)),
                ),
                Err(err) => tracing::warn!("reading calendar {}: {err}", source.uid),
            }
        }
        Ok(out)
    }

    /// Add one event (to the Personal calendar when `source_uid` is `None`).
    pub async fn add_event(&self, source_uid: Option<&str>, event: &CalendarEvent) -> Result<()> {
        let source_uid = source_uid.unwrap_or(SYSTEM_CALENDAR_UID);
        let calendar = self.calendar(source_uid).await?;
        calendar
            .create_objects(&[crate::serialize_vevent(event).as_str()], 0)
            .await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_the_newest_service_version() {
        let names = [
            "org.gnome.evolution.dataserver.Calendar7".to_string(),
            "org.gnome.evolution.dataserver.Calendar8".to_string(),
            "org.gnome.evolution.dataserver.Sources5".to_string(),
            ":1.42".to_string(),
        ];
        assert_eq!(
            pick_bus(&names, CALENDAR_PREFIX, DEFAULT_CALENDAR_BUS),
            "org.gnome.evolution.dataserver.Calendar8"
        );
        assert_eq!(pick_bus(&[], SOURCES_PREFIX, DEFAULT_SOURCES_BUS), DEFAULT_SOURCES_BUS);
    }

    #[test]
    fn lists_child_nodes() {
        let xml = r#"<node><interface name="x"/><node name="Source_0"/><node name="Source_12"></node></node>"#;
        assert_eq!(child_nodes(xml), ["Source_0", "Source_12"]);
    }

    #[test]
    fn reads_calendar_sources_only() {
        let data = "[Data Source]\nDisplayName=Work\nEnabled=true\n[Calendar]\nBackendName=caldav\nSelected=false\n";
        let source = CalendarSource::from_data("w".into(), "/p".into(), data.into()).unwrap();
        assert_eq!(source.display_name, "Work");
        assert!(source.enabled);
        assert!(!source.selected);
        assert!(CalendarSource::from_data("a".into(), "/p".into(), "[Address Book]\n".into()).is_none());
    }
}
