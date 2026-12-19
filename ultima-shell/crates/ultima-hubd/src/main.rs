//! Entry point for `ultima-hubd`.
//!
//! Normally started by cosmic-session through the `cosmic-notifications`
//! launcher (see this crate's `README.md`), so the session supervises it. It
//! queues for its bus names instead of failing when someone else holds them,
//! which keeps it from crash-looping next to another notification daemon.

use std::sync::{Arc, Mutex};
use std::time::Duration;
use ultima_hubd::eds_client::EdsClient;
use ultima_hubd::eds_sync::{block_uid, default_outbox_path, read_outbox, remove_from_outbox, FUTURE_WINDOW_DAYS};
use ultima_hubd::persistence::{default_bottles_bridge_inbox, default_hub_store_path};
use ultima_hubd::ranker::NotificationSource;
use ultima_hubd::service::{
    bridge_incoming, capture, lock, FdoNotificationsService, HubState, SharedEds, SharedState, UltimaHubService,
    FDO_PATH, HUB_PATH,
};
use zbus::fdo::{RequestNameFlags, RequestNameReply};

const FDO_NAME: &str = "org.freedesktop.Notifications";
const HUB_NAME: &str = "org.ultima.Hub";
const TICK: Duration = Duration::from_secs(5);
const EDS_REFRESH: Duration = Duration::from_secs(60);
const BRIDGE_MAX_BYTES: u64 = 64 * 1024;

#[derive(Debug, serde::Deserialize)]
struct BridgeToast {
    bottle: String,
    app_name: String,
    summary: String,
    body: String,
}

/// Ask for `name`, queueing behind the current owner if there is one.
async fn claim(conn: &zbus::Connection, name: &'static str) -> zbus::Result<()> {
    match conn.request_name_with_flags(name, RequestNameFlags::ReplaceExisting.into()).await? {
        RequestNameReply::PrimaryOwner | RequestNameReply::AlreadyOwner => {
            tracing::info!("owning {name}");
        }
        RequestNameReply::InQueue => {
            tracing::warn!("{name} is held by another program; queued and will take over when it exits");
        }
        RequestNameReply::Exists => {
            tracing::warn!("{name} is held by another program that does not allow queueing");
        }
    }
    Ok(())
}

async fn owns(dbus: &zbus::fdo::DBusProxy<'_>, me: &str, name: &'static str) -> bool {
    let Ok(bus_name) = zbus::names::BusName::try_from(name) else { return false };
    dbus.get_name_owner(bus_name).await.map(|o| o.as_str() == me).unwrap_or(false)
}

/// Move outbox events into EDS, then refresh the timeline from it.
async fn sync_calendar(state: &SharedState, eds: &SharedEds) {
    let outbox = lock(state).outbox_path();
    let mut client = eds.lock().await;
    let mut delivered = Vec::new();
    for block in read_outbox(&outbox) {
        if !client.create_event(&block).await {
            break;
        }
        if let Some(uid) = block_uid(&block) {
            delivered.push(uid);
        }
    }
    if !delivered.is_empty() {
        tracing::info!(count = delivered.len(), "moved outbox events into EDS");
        if let Err(e) = remove_from_outbox(&outbox, &delivered) {
            tracing::warn!(error = %e, "could not update the calendar outbox");
        }
    }
    let now = chrono::Local::now();
    let fetched = client
        .fetch_events(now - chrono::Duration::minutes(30), now + chrono::Duration::days(FUTURE_WINDOW_DAYS))
        .await;
    drop(client);
    let online = fetched.is_some();
    lock(state).set_future(fetched.unwrap_or_default(), online);
}

fn drain_bridge_inbox(state: &SharedState, conn: &zbus::Connection) {
    let inbox = default_bottles_bridge_inbox();
    let Ok(entries) = std::fs::read_dir(&inbox) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("json") {
            continue;
        }
        let small = entry.metadata().map(|m| m.len() <= BRIDGE_MAX_BYTES).unwrap_or(false);
        if small {
            match std::fs::read_to_string(&path).map(|raw| serde_json::from_str::<BridgeToast>(&raw)) {
                Ok(Ok(t)) => {
                    let incoming = bridge_incoming(&t.bottle, &t.app_name, &t.summary, &t.body);
                    capture(state, Some(conn.clone()), 0, incoming, NotificationSource::BottlesWine);
                }
                Ok(Err(e)) => tracing::warn!(file = %path.display(), error = %e, "bad bridge toast"),
                Err(e) => tracing::warn!(file = %path.display(), error = %e, "unreadable bridge toast"),
            }
        }
        let _ = std::fs::remove_file(&path);
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    if std::env::args().any(|a| a == "--version") {
        println!("ultima-hubd {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("ultima_hubd=info")),
        )
        .init();
    if std::env::var_os("DAEMON_NOTIFICATIONS_FD").is_some() {
        tracing::info!("started by cosmic-session in place of cosmic-notifications");
    }

    let state: SharedState = Arc::new(Mutex::new(HubState::load(default_hub_store_path(), default_outbox_path())));
    let eds_refresh = Arc::new(tokio::sync::Notify::new());

    let conn = zbus::ConnectionBuilder::session()?.build().await?;
    let eds: SharedEds = Arc::new(tokio::sync::Mutex::new(EdsClient::new(conn.clone())));
    conn.object_server()
        .at(FDO_PATH, FdoNotificationsService { state: state.clone() })
        .await?;
    conn.object_server()
        .at(
            HUB_PATH,
            UltimaHubService { state: state.clone(), eds: eds.clone(), eds_refresh: eds_refresh.clone() },
        )
        .await?;

    claim(&conn, HUB_NAME).await?;
    claim(&conn, FDO_NAME).await?;

    let me = conn.unique_name().map(|n| n.to_string()).unwrap_or_default();
    let dbus = zbus::fdo::DBusProxy::new(&conn).await?;

    {
        let (state, eds, refresh) = (state.clone(), eds.clone(), eds_refresh.clone());
        tokio::spawn(async move {
            loop {
                sync_calendar(&state, &eds).await;
                tokio::select! {
                    _ = tokio::time::sleep(EDS_REFRESH) => {}
                    _ = refresh.notified() => {}
                }
            }
        });
    }

    let inbox = default_bottles_bridge_inbox();
    let _ = std::fs::create_dir_all(&inbox);
    let mut hub_owner = owns(&dbus, &me, HUB_NAME).await;
    let mut tick = tokio::time::interval(TICK);
    let mut ticks: u64 = 0;
    loop {
        tick.tick().await;
        ticks += 1;

        let now_owner = owns(&dbus, &me, HUB_NAME).await;
        if now_owner && !hub_owner {
            tracing::info!("took over {HUB_NAME}; reloading history");
            lock(&state).reload_from_disk();
        }
        hub_owner = now_owner;

        let capturing = owns(&dbus, &me, FDO_NAME).await;
        lock(&state).set_capture_active(capturing);

        if hub_owner {
            drain_bridge_inbox(&state, &conn);
        }
        // Once a minute, let open drawers re-read ages and decay.
        if ticks % 12 == 0 {
            lock(&state).bump();
        }
    }
}
