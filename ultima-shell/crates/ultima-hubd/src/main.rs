//! Entry point for `ultima-hubd` (`org.freedesktop.Notifications` + `org.ultima.Hub`),
//! with persistent notification history and background Bottles/Wine bridge inbox watcher.

use serde::Deserialize;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use ultima_hubd::eds_sync::default_eds_ics_path;
use ultima_hubd::persistence::{default_bottles_bridge_inbox, default_hub_store_path};
use ultima_hubd::ranker::{rank_notification_with_fallback, NotificationSource};
use ultima_hubd::service::{FdoNotificationsService, HubState, UltimaHubService};
use zbus::ConnectionBuilder;

#[derive(Debug, Deserialize)]
struct BridgeToast {
    bottle: String,
    app_name: String,
    summary: String,
    body: String,
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt()
        .with_env_filter("ultima_hubd=info")
        .init();

    let state = Arc::new(Mutex::new(HubState::load(
        default_eds_ics_path(),
        default_hub_store_path(),
    )));

    let _conn = ConnectionBuilder::session()?
        .name("org.freedesktop.Notifications")?
        .name("org.ultima.Hub")?
        .serve_at(
            "/org/freedesktop/Notifications",
            FdoNotificationsService { state: state.clone() },
        )?
        .serve_at("/org/ultima/Hub", UltimaHubService { state: state.clone() })?
        .build()
        .await?;

    tracing::info!("ultima-hubd listening on org.freedesktop.Notifications & org.ultima.Hub");

    // Background loop: drain Bottles/Wine bridge inbox JSON drops & periodically prune/persist.
    let inbox = default_bottles_bridge_inbox();
    let _ = std::fs::create_dir_all(&inbox);
    let mut tick = tokio::time::interval(Duration::from_secs(5));
    loop {
        tick.tick().await;
        if let Ok(entries) = std::fs::read_dir(&inbox) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.extension().and_then(|e| e.to_str()) != Some("json") {
                    continue;
                }
                if let Ok(raw) = std::fs::read_to_string(&path) {
                    if let Ok(toast) = serde_json::from_str::<BridgeToast>(&raw) {
                        let label = format!("{} ({})", toast.app_name, toast.bottle);
                        let ranking = rank_notification_with_fallback(&label, &toast.summary, &toast.body).await;
                        let mut guard = state.lock().expect("hub state lock");
                        guard.push_ranked(
                            0,
                            label,
                            toast.summary,
                            toast.body,
                            ranking,
                            NotificationSource::BottlesWine,
                        );
                    }
                }
                let _ = std::fs::remove_file(&path);
            }
        }
    }
}
