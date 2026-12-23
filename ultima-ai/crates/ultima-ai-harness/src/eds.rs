//! Evolution Data Server (EDS) calendar integration for Ultima Assistant over raw `zbus 4`.
//!
//! Never reads or writes private `.ics` files: every read, create, and delete goes directly
//! through Evolution Data Server (or through Ultima Calendar's `org.ultima.AppAutomation`
//! when Ultima Calendar is running on the session bus) so events immediately appear in
//! Ultima Calendar, The Hub's `▲ FUTURE` timeline, and the Clock popover.

use chrono::{DateTime, Duration, Local, NaiveDate, NaiveDateTime, NaiveTime, TimeZone, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::time::Duration as StdDuration;
use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value as ZValue};

pub const SOURCES_PREFIX: &str = "org.gnome.evolution.dataserver.Sources";
pub const CALENDAR_PREFIX: &str = "org.gnome.evolution.dataserver.Calendar";
pub const DEFAULT_SOURCES_BUS: &str = "org.gnome.evolution.dataserver.Sources5";
pub const DEFAULT_CALENDAR_BUS: &str = "org.gnome.evolution.dataserver.Calendar8";
pub const SOURCE_MANAGER_PATH: &str = "/org/gnome/evolution/dataserver/SourceManager";
pub const SOURCE_IFACE: &str = "org.gnome.evolution.dataserver.Source";
pub const CALENDAR_FACTORY_PATH: &str = "/org/gnome/evolution/dataserver/CalendarFactory";
pub const CALENDAR_FACTORY_IFACE: &str = "org.gnome.evolution.dataserver.CalendarFactory";
pub const CALENDAR_IFACE: &str = "org.gnome.evolution.dataserver.Calendar";
pub const SYSTEM_CALENDAR_UID: &str = "system-calendar";

const EDS_TIMEOUT: StdDuration = StdDuration::from_secs(10);

type ManagedObjects =
    HashMap<OwnedObjectPath, HashMap<String, HashMap<String, OwnedValue>>>;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EdsEventSummary {
    pub uid: String,
    pub summary: String,
    pub start: String,
    pub end: String,
    pub all_day: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub location: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub calendar: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedIcalTime {
    pub ical_value: String,
    pub all_day: bool,
    pub utc: DateTime<Utc>,
}

/// Escape an RFC 5545 TEXT property value, neutralizing CR/LF injection.
pub fn escape_ical_text(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for c in raw.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            ';' => out.push_str("\\;"),
            ',' => out.push_str("\\,"),
            '\n' => out.push_str("\\n"),
            '\r' => {}
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}

pub fn unescape_ical_text(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('n') | Some('N') => out.push('\n'),
                Some(other) => out.push(other),
                None => {}
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// Fold an RFC 5545 content line at 75 octets without splitting UTF-8 codepoints.
pub fn fold_ical_line(line: &str) -> String {
    let mut out = String::new();
    let mut octets = 0usize;
    for ch in line.chars() {
        let len = ch.len_utf8();
        if octets + len > 75 {
            out.push_str("\r\n ");
            octets = 1;
        }
        out.push(ch);
        octets += len;
    }
    out
}

pub fn unfold_ical_lines(raw: &str) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    for line in raw.split('\n') {
        let line = line.strip_suffix('\r').unwrap_or(line);
        if let Some(rest) = line.strip_prefix([' ', '\t']) {
            if let Some(last) = lines.last_mut() {
                last.push_str(rest);
                continue;
            }
        }
        lines.push(line.to_string());
    }
    lines
}

/// Parse `"YYYY-MM-DD"`, RFC 3339, or local `"YYYY-MM-DDTHH:MM"` / `"YYYY-MM-DD HH:MM"`.
pub fn parse_event_time_input(raw: &str) -> Result<ParsedIcalTime, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("Calendar date/time cannot be empty".into());
    }
    if let Ok(dt) = DateTime::parse_from_rfc3339(trimmed) {
        let utc = dt.with_timezone(&Utc);
        return Ok(ParsedIcalTime {
            ical_value: utc.format("%Y%m%dT%H%M%SZ").to_string(),
            all_day: false,
            utc,
        });
    }
    if let Ok(date) = NaiveDate::parse_from_str(trimmed, "%Y-%m-%d") {
        let naive = date.and_time(NaiveTime::MIN);
        let utc = Local
            .from_local_datetime(&naive)
            .earliest()
            .map(|d| d.with_timezone(&Utc))
            .unwrap_or_else(|| Utc.from_utc_datetime(&naive));
        return Ok(ParsedIcalTime {
            ical_value: date.format("%Y%m%d").to_string(),
            all_day: true,
            utc,
        });
    }
    for fmt in [
        "%Y-%m-%dT%H:%M:%S",
        "%Y-%m-%dT%H:%M",
        "%Y-%m-%d %H:%M:%S",
        "%Y-%m-%d %H:%M",
    ] {
        if let Ok(naive) = NaiveDateTime::parse_from_str(trimmed, fmt) {
            let utc = Local
                .from_local_datetime(&naive)
                .earliest()
                .map(|d| d.with_timezone(&Utc))
                .unwrap_or_else(|| Utc.from_utc_datetime(&naive));
            return Ok(ParsedIcalTime {
                ical_value: utc.format("%Y%m%dT%H%M%SZ").to_string(),
                all_day: false,
                utc,
            });
        }
    }
    Err(format!(
        "Unrecognized calendar date/time `{trimmed}` (use RFC 3339, YYYY-MM-DDTHH:MM, or YYYY-MM-DD)"
    ))
}

/// Build an EDS `(occur-in-time-range? ...)` S-expression query.
pub fn build_eds_range_query(start_utc: DateTime<Utc>, end_utc: DateTime<Utc>) -> String {
    let f = |d: DateTime<Utc>| d.format("%Y%m%dT%H%M%SZ").to_string();
    format!(
        "(occur-in-time-range? (make-time \"{}\") (make-time \"{}\"))",
        f(start_utc),
        f(end_utc)
    )
}

/// Pick the highest versioned EDS bus name (e.g. `Sources5`, `Calendar8`) from bus lists.
pub fn pick_eds_bus_name(names: &[String], prefix: &str, fallback: &str) -> String {
    names
        .iter()
        .filter_map(|name| {
            let ver: u32 = name.strip_prefix(prefix)?.parse().ok()?;
            Some((ver, name.as_str()))
        })
        .max()
        .map_or_else(|| fallback.to_string(), |(_, n)| n.to_string())
}

/// Whether an EDS source keyfile represents an enabled, selected `[Calendar]` source.
pub fn is_visible_calendar_keyfile(data: &str) -> bool {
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
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        let is_false = v.trim().eq_ignore_ascii_case("false");
        match (group.as_str(), k.trim()) {
            ("Data Source", "Enabled") if is_false => enabled = false,
            ("Calendar", "Selected") if is_false => selected = false,
            _ => {}
        }
    }
    has_calendar && enabled && selected
}

/// Build a bare RFC 5545 `VEVENT` component suitable for EDS `CreateObjects`.
pub fn build_vevent_component(
    uid: &str,
    summary: &str,
    start: &ParsedIcalTime,
    end: Option<&ParsedIcalTime>,
    location: Option<&str>,
    description: Option<&str>,
) -> Result<String, String> {
    let clean_summary = summary.trim();
    if clean_summary.is_empty() {
        return Err("Calendar event summary cannot be empty".into());
    }
    let stamp = Utc::now().format("%Y%m%dT%H%M%SZ").to_string();
    let default_end = if start.all_day {
        let next_day = start.utc.date_naive() + Duration::days(1);
        ParsedIcalTime {
            ical_value: next_day.format("%Y%m%d").to_string(),
            all_day: true,
            utc: start.utc + Duration::days(1),
        }
    } else {
        let end_utc = start.utc + Duration::hours(1);
        ParsedIcalTime {
            ical_value: end_utc.format("%Y%m%dT%H%M%SZ").to_string(),
            all_day: false,
            utc: end_utc,
        }
    };
    let end_time = end.unwrap_or(&default_end);

    let mut lines = vec![
        "BEGIN:VEVENT".to_string(),
        format!("UID:{}", escape_ical_text(uid)),
        format!("DTSTAMP:{stamp}"),
        format!("SUMMARY:{}", escape_ical_text(clean_summary)),
        if start.all_day {
            format!("DTSTART;VALUE=DATE:{}", start.ical_value)
        } else {
            format!("DTSTART:{}", start.ical_value)
        },
        if end_time.all_day {
            format!("DTEND;VALUE=DATE:{}", end_time.ical_value)
        } else {
            format!("DTEND:{}", end_time.ical_value)
        },
    ];
    if let Some(loc) = location.map(str::trim).filter(|s| !s.is_empty()) {
        lines.push(format!("LOCATION:{}", escape_ical_text(loc)));
    }
    if let Some(desc) = description.map(str::trim).filter(|s| !s.is_empty()) {
        lines.push(format!("DESCRIPTION:{}", escape_ical_text(desc)));
    }
    lines.push("END:VEVENT".to_string());

    let mut out = String::new();
    for l in lines {
        out.push_str(&fold_ical_line(&l));
        out.push_str("\r\n");
    }
    Ok(out)
}

/// Parse bare `VEVENT` strings returned by EDS `GetObjectList` into structured summaries.
pub fn parse_eds_vevents(raw_objects: &[String], calendar_uid: Option<&str>) -> Vec<EdsEventSummary> {
    let mut events = Vec::new();
    for raw in raw_objects {
        let mut in_event = false;
        let mut uid = String::new();
        let mut summary = String::new();
        let mut start = String::new();
        let mut end = String::new();
        let mut all_day = false;
        let mut location: Option<String> = None;
        let mut description: Option<String> = None;

        for line in unfold_ical_lines(raw) {
            let trimmed = line.trim();
            if trimmed.eq_ignore_ascii_case("BEGIN:VEVENT") {
                in_event = true;
                uid.clear();
                summary.clear();
                start.clear();
                end.clear();
                all_day = false;
                location = None;
                description = None;
                continue;
            }
            if trimmed.eq_ignore_ascii_case("END:VEVENT") {
                if in_event && !summary.is_empty() {
                    events.push(EdsEventSummary {
                        uid: uid.clone(),
                        summary: summary.clone(),
                        start: start.clone(),
                        end: end.clone(),
                        all_day,
                        location: location.clone(),
                        description: description.clone(),
                        calendar: calendar_uid.map(str::to_string),
                    });
                }
                in_event = false;
                continue;
            }
            if !in_event {
                continue;
            }
            let Some((head, value)) = trimmed.split_once(':') else {
                continue;
            };
            let prop_name = head.split(';').next().unwrap_or("").to_ascii_uppercase();
            match prop_name.as_str() {
                "UID" => uid = unescape_ical_text(value.trim()),
                "SUMMARY" => summary = unescape_ical_text(value.trim()),
                "DTSTART" => {
                    start = value.trim().to_string();
                    all_day = head.to_ascii_uppercase().contains("VALUE=DATE") || start.len() == 8;
                }
                "DTEND" => end = value.trim().to_string(),
                "LOCATION" => {
                    let v = unescape_ical_text(value.trim());
                    if !v.is_empty() {
                        location = Some(v);
                    }
                }
                "DESCRIPTION" => {
                    let v = unescape_ical_text(value.trim());
                    if !v.is_empty() {
                        description = Some(v);
                    }
                }
                _ => {}
            }
        }
    }
    events
}

async fn timed<T>(fut: impl std::future::Future<Output = zbus::Result<T>>) -> zbus::Result<T> {
    tokio::time::timeout(EDS_TIMEOUT, fut)
        .await
        .unwrap_or_else(|_| Err(zbus::Error::Failure("Evolution Data Server call timed out".into())))
}

fn zval_str(v: &OwnedValue) -> Option<String> {
    match &**v {
        ZValue::Str(s) => Some(s.as_str().to_string()),
        _ => None,
    }
}

async fn discover_eds_buses(conn: &zbus::Connection) -> (String, String) {
    let mut names = Vec::new();
    if let Ok(reply) = conn
        .call_method(
            Some("org.freedesktop.DBus"),
            "/org/freedesktop/DBus",
            Some("org.freedesktop.DBus"),
            "ListNames",
            &(),
        )
        .await
    {
        if let Ok(list) = reply.body().deserialize::<Vec<String>>() {
            names.extend(list);
        }
    }
    if let Ok(reply) = conn
        .call_method(
            Some("org.freedesktop.DBus"),
            "/org/freedesktop/DBus",
            Some("org.freedesktop.DBus"),
            "ListActivatableNames",
            &(),
        )
        .await
    {
        if let Ok(list) = reply.body().deserialize::<Vec<String>>() {
            names.extend(list);
        }
    }
    (
        pick_eds_bus_name(&names, SOURCES_PREFIX, DEFAULT_SOURCES_BUS),
        pick_eds_bus_name(&names, CALENDAR_PREFIX, DEFAULT_CALENDAR_BUS),
    )
}

async fn list_eds_calendar_uids(conn: &zbus::Connection, sources_bus: &str) -> Vec<String> {
    let res = timed(async {
        let proxy = zbus::Proxy::new(
            conn,
            sources_bus,
            SOURCE_MANAGER_PATH,
            "org.freedesktop.DBus.ObjectManager",
        )
        .await?;
        let objects: ManagedObjects = proxy.call("GetManagedObjects", &()).await?;
        let mut uids = Vec::new();
        for ifaces in objects.values() {
            let Some(props) = ifaces.get(SOURCE_IFACE) else {
                continue;
            };
            let Some(uid) = props.get("UID").and_then(zval_str) else {
                continue;
            };
            let data = props.get("Data").and_then(zval_str).unwrap_or_default();
            if is_visible_calendar_keyfile(&data) {
                uids.push(uid);
            }
        }
        Ok::<_, zbus::Error>(uids)
    })
    .await;

    match res {
        Ok(mut uids) if !uids.is_empty() => {
            uids.sort();
            uids
        }
        _ => vec![SYSTEM_CALENDAR_UID.to_string()],
    }
}

async fn open_eds_calendar<'a>(
    conn: &'a zbus::Connection,
    calendar_bus: &str,
    uid: &str,
) -> Result<zbus::Proxy<'a>, String> {
    let factory = zbus::Proxy::new(
        conn,
        calendar_bus,
        CALENDAR_FACTORY_PATH,
        CALENDAR_FACTORY_IFACE,
    )
    .await
    .map_err(|e| format!("EDS CalendarFactory proxy error: {e}"))?;

    let (path, bus): (String, String) = timed(factory.call("OpenCalendar", &(uid,)))
        .await
        .map_err(|e| format!("EDS OpenCalendar({uid}) failed: {e}"))?;

    let cal = zbus::Proxy::new(conn, bus, path, CALENDAR_IFACE)
        .await
        .map_err(|e| format!("EDS Calendar proxy error: {e}"))?;

    timed(cal.call_method("Open", &()))
        .await
        .map_err(|e| format!("EDS Calendar.Open({uid}) failed: {e}"))?;
    Ok(cal)
}

async fn calendar_app_is_running(conn: &zbus::Connection) -> bool {
    conn.call_method(
        Some("org.freedesktop.DBus"),
        "/org/freedesktop/DBus",
        Some("org.freedesktop.DBus"),
        "NameHasOwner",
        &("org.ultima.Calendar",),
    )
    .await
    .ok()
    .and_then(|r| r.body().deserialize::<bool>().ok())
    .unwrap_or(false)
}

async fn call_calendar_automation(
    conn: &zbus::Connection,
    action_id: &str,
    params: &Value,
) -> Result<Value, String> {
    let params_str = params.to_string();
    let reply = timed(conn.call_method(
        Some("org.ultima.Calendar"),
        "/org/ultima/AppAutomation",
        Some("org.ultima.AppAutomation"),
        "ExecuteAction",
        &(action_id, params_str.as_str()),
    ))
    .await
    .map_err(|e| format!("org.ultima.Calendar.{action_id} failed: {e}"))?;

    let raw = reply
        .body()
        .deserialize::<String>()
        .map_err(|e| format!("Invalid reply from org.ultima.Calendar: {e}"))?;
    let parsed: Value = serde_json::from_str(&raw)
        .map_err(|e| format!("Malformed JSON from org.ultima.Calendar: {e}"))?;
    if !parsed.get("ok").and_then(Value::as_bool).unwrap_or(false) {
        let msg = parsed
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("Calendar action failed");
        return Err(msg.to_string());
    }
    Ok(parsed)
}

/// Execute `calendar_events` (`list` | `create` | `delete`) against Evolution Data Server
/// (or live `org.ultima.Calendar` `AppAutomation` if running). Never writes a private `.ics`.
pub async fn execute_calendar_tool(args: &Value) -> Result<(String, String), String> {
    let action = args
        .get("action")
        .and_then(Value::as_str)
        .ok_or_else(|| "calendar_events requires `action`: 'list', 'create', or 'delete'".to_string())?;

    let conn = zbus::Connection::session()
        .await
        .map_err(|e| format!("Cannot connect to session D-Bus for Evolution Data Server: {e}"))?;

    match action {
        "list" => {
            if calendar_app_is_running(&conn).await {
                let mut p = serde_json::Map::new();
                if let Some(s) = args.get("start").and_then(Value::as_str) {
                    p.insert("start".into(), json!(s));
                }
                if let Some(e) = args.get("end").and_then(Value::as_str) {
                    p.insert("end".into(), json!(e));
                }
                if let Ok(res) = call_calendar_automation(&conn, "list_events", &Value::Object(p)).await {
                    let data = res
                        .get("data_json")
                        .and_then(Value::as_str)
                        .unwrap_or("[]")
                        .to_string();
                    return Ok((
                        "Listed events via Ultima Calendar (EDS)".into(),
                        data,
                    ));
                }
            }

            let now = Utc::now();
            let start_utc = match args.get("start").and_then(Value::as_str) {
                Some(s) => parse_event_time_input(s)?.utc,
                None => now - Duration::hours(1),
            };
            let end_utc = match args.get("end").and_then(Value::as_str) {
                Some(e) => {
                    let parsed = parse_event_time_input(e)?;
                    if parsed.all_day {
                        parsed.utc + Duration::days(1)
                    } else {
                        parsed.utc
                    }
                }
                None => start_utc + Duration::days(7),
            };
            let query = build_eds_range_query(start_utc, end_utc);
            let (sources_bus, calendar_bus) = discover_eds_buses(&conn).await;
            let uids = if let Some(cal) = args.get("calendar").and_then(Value::as_str) {
                vec![cal.to_string()]
            } else {
                list_eds_calendar_uids(&conn, &sources_bus).await
            };

            let mut all_events = Vec::new();
            let mut reached_any = false;
            let mut last_err: Option<String> = None;
            for uid in &uids {
                match open_eds_calendar(&conn, &calendar_bus, uid).await {
                    Ok(cal) => {
                        match timed(cal.call::<_, _, Vec<String>>("GetObjectList", &(query.as_str(),))).await {
                            Ok(objects) => {
                                reached_any = true;
                                all_events.extend(parse_eds_vevents(&objects, Some(uid)));
                            }
                            Err(e) => last_err = Some(format!("EDS GetObjectList({uid}) failed: {e}")),
                        }
                    }
                    Err(e) => last_err = Some(e),
                }
            }
            if !reached_any {
                return Err(last_err.unwrap_or_else(|| "Evolution Data Server unavailable".into()));
            }
            let payload = serde_json::to_string(&all_events).unwrap_or_else(|_| "[]".into());
            Ok((
                format!("Fetched {} event(s) from Evolution Data Server", all_events.len()),
                payload,
            ))
        }
        "create" => {
            let summary = args
                .get("summary")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| "calendar_events create requires non-empty `summary`".to_string())?;
            let start_raw = args
                .get("start")
                .and_then(Value::as_str)
                .ok_or_else(|| "calendar_events create requires `start` (RFC 3339 or YYYY-MM-DD)".to_string())?;
            let start_parsed = parse_event_time_input(start_raw)?;
            let end_parsed = match args.get("end").and_then(Value::as_str) {
                Some(e) => Some(parse_event_time_input(e)?),
                None => None,
            };
            let location = args.get("location").and_then(Value::as_str);
            let description = args.get("description").and_then(Value::as_str);
            let cal_uid = args
                .get("calendar")
                .and_then(Value::as_str)
                .unwrap_or(SYSTEM_CALENDAR_UID);

            if calendar_app_is_running(&conn).await {
                let end_rfc = end_parsed
                    .as_ref()
                    .map(|p| {
                        if p.all_day {
                            p.utc.format("%Y-%m-%d").to_string()
                        } else {
                            p.utc.to_rfc3339()
                        }
                    })
                    .unwrap_or_else(|| {
                        if start_parsed.all_day {
                            (start_parsed.utc + Duration::days(1))
                                .format("%Y-%m-%d")
                                .to_string()
                        } else {
                            (start_parsed.utc + Duration::hours(1)).to_rfc3339()
                        }
                    });
                let start_rfc = if start_parsed.all_day {
                    start_parsed.utc.format("%Y-%m-%d").to_string()
                } else {
                    start_parsed.utc.to_rfc3339()
                };
                let mut p = json!({
                    "summary": summary,
                    "start": start_rfc,
                    "end": end_rfc,
                    "calendar": cal_uid,
                });
                if let Some(loc) = location {
                    p["location"] = json!(loc);
                }
                if let Some(desc) = description {
                    p["description"] = json!(desc);
                }
                let res = call_calendar_automation(&conn, "create_event", &p).await?;
                let msg = res
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or("Event created in Ultima Calendar (EDS)");
                let data = res
                    .get("data_json")
                    .and_then(Value::as_str)
                    .unwrap_or(msg)
                    .to_string();
                return Ok((format!("Created `{summary}` in Ultima Calendar (EDS)"), data));
            }

            let uid = format!(
                "ultima-assistant-{}@localhost",
                Utc::now().timestamp_nanos_opt().unwrap_or(0)
            );
            let vevent = build_vevent_component(
                &uid,
                summary,
                &start_parsed,
                end_parsed.as_ref(),
                location,
                description,
            )?;
            let (_, calendar_bus) = discover_eds_buses(&conn).await;
            let cal = open_eds_calendar(&conn, &calendar_bus, cal_uid).await?;
            let objects = vec![vevent.clone()];
            let with_flags = timed(cal.call_method("CreateObjects", &(objects.clone(), 0u32))).await;
            let created_reply = match with_flags {
                Ok(r) => Ok(r),
                Err(_) => timed(cal.call_method("CreateObjects", &(objects,))).await,
            };
            let reply = created_reply
                .map_err(|e| format!("EDS CreateObjects failed on `{cal_uid}`: {e}"))?;
            let created_uids: Vec<String> = reply.body().deserialize().unwrap_or_else(|_| vec![uid.clone()]);
            let final_uid = created_uids.into_iter().next().unwrap_or(uid);
            Ok((
                format!("Created `{summary}` in Evolution Data Server ({cal_uid})"),
                json!({
                    "ok": true,
                    "uid": final_uid,
                    "calendar": cal_uid,
                    "summary": summary,
                    "start": start_parsed.ical_value,
                })
                .to_string(),
            ))
        }
        "delete" => {
            let uid = args
                .get("uid")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| "calendar_events delete requires non-empty `uid`".to_string())?;
            let cal_uid = args
                .get("calendar")
                .and_then(Value::as_str)
                .unwrap_or(SYSTEM_CALENDAR_UID);

            if calendar_app_is_running(&conn).await {
                let res = call_calendar_automation(
                    &conn,
                    "delete_event",
                    &json!({ "uid": uid, "calendar": cal_uid }),
                )
                .await?;
                return Ok((
                    format!("Deleted event `{uid}` via Ultima Calendar (EDS)"),
                    res.to_string(),
                ));
            }

            let (_, calendar_bus) = discover_eds_buses(&conn).await;
            let cal = open_eds_calendar(&conn, &calendar_bus, cal_uid).await?;
            let targets: Vec<(&str, &str)> = vec![(uid, "")];
            timed(cal.call_method("RemoveObjects", &(targets, "all", 0u32)))
                .await
                .map_err(|e| format!("EDS RemoveObjects({uid}) failed: {e}"))?;
            Ok((
                format!("Deleted event `{uid}` from Evolution Data Server ({cal_uid})"),
                json!({ "ok": true, "deleted_uid": uid, "calendar": cal_uid }).to_string(),
            ))
        }
        other => Err(format!(
            "Unsupported calendar_events action `{other}` (expected list, create, or delete)"
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_escaped_vevent_and_blocks_crlf_injection() {
        let start = parse_event_time_input("2026-12-21T12:30:00Z").unwrap();
        let end = parse_event_time_input("2026-12-21T13:15:00Z").unwrap();
        let vevent = build_vevent_component(
            "evt-42@ultima",
            "Team Sync\r\nATTENDEE:mailto:evil@example.com",
            &start,
            Some(&end),
            Some("Room A, Floor 2"),
            Some("Agenda;\nLine 2"),
        )
        .unwrap();

        assert!(vevent.starts_with("BEGIN:VEVENT\r\n"));
        assert!(vevent.contains("DTSTART:20261221T123000Z\r\n"));
        assert!(vevent.contains("DTEND:20261221T131500Z\r\n"));
        assert!(!vevent.contains("\r\nATTENDEE:"));
        assert!(vevent.contains("LOCATION:Room A\\, Floor 2\r\n"));

        let parsed = parse_eds_vevents(&[vevent], Some(SYSTEM_CALENDAR_UID));
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].uid, "evt-42@ultima");
        assert_eq!(parsed[0].location.as_deref(), Some("Room A, Floor 2"));
        assert_eq!(parsed[0].calendar.as_deref(), Some(SYSTEM_CALENDAR_UID));
    }

    #[test]
    fn parses_all_day_and_local_times_and_rejects_garbage() {
        let day = parse_event_time_input("2026-12-24").unwrap();
        assert!(day.all_day);
        assert_eq!(day.ical_value, "20261224");

        let local = parse_event_time_input("2026-12-21 14:30").unwrap();
        assert!(!local.all_day);
        assert!(local.ical_value.ends_with('Z'));

        assert!(parse_event_time_input("not-a-date").is_err());
    }

    #[test]
    fn picks_highest_eds_bus_and_filters_visible_calendars() {
        let names = vec![
            "org.gnome.evolution.dataserver.Sources5".into(),
            "org.gnome.evolution.dataserver.Calendar8".into(),
            "org.gnome.evolution.dataserver.Calendar9".into(),
        ];
        assert_eq!(
            pick_eds_bus_name(&names, CALENDAR_PREFIX, DEFAULT_CALENDAR_BUS),
            "org.gnome.evolution.dataserver.Calendar9"
        );
        assert!(is_visible_calendar_keyfile(
            "[Data Source]\nEnabled=true\n[Calendar]\nSelected=true\n"
        ));
        assert!(!is_visible_calendar_keyfile(
            "[Data Source]\nEnabled=false\n[Calendar]\nSelected=true\n"
        ));
        assert!(!is_visible_calendar_keyfile(
            "[Data Source]\nEnabled=true\n[Address Book]\n"
        ));
    }

    #[test]
    fn builds_valid_eds_time_range_sexp() {
        let from = Utc.with_ymd_and_hms(2026, 12, 20, 0, 0, 0).unwrap();
        let to = Utc.with_ymd_and_hms(2026, 12, 27, 0, 0, 0).unwrap();
        assert_eq!(
            build_eds_range_query(from, to),
            "(occur-in-time-range? (make-time \"20261220T000000Z\") (make-time \"20261227T000000Z\"))"
        );
    }
}
