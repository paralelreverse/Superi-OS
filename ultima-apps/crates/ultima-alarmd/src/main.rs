//! `ultima-alarmd`: persistent systemd user daemon (`org.ultima.Alarms`) that stores and
//! rings Ultima Clock's alarms and timers, so they fire when the Clock window is closed.

mod notify;
mod service;

use chrono::Local;
use service::AlarmsService;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::signal::unix::{signal, SignalKind};
use tokio::sync::{mpsc, Notify};
use ultima_alarmd::engine::Engine;
use ultima_alarmd::model::RingingItem;
use ultima_alarmd::ringer::Ringer;
use ultima_alarmd::wake::{WakeEvent, WakeTimer};
use ultima_alarmd::{BUS_NAME, OBJECT_PATH};

pub type Shared = Arc<Mutex<Engine>>;

/// How often the loop re-checks while idle (catches time-zone changes, which do not
/// move the wall clock the wake timer watches). This timer pauses during suspend.
const IDLE_RECHECK: Duration = Duration::from_secs(60);
/// While ringing, how often the sound is restarted when it ends.
const RINGING_RECHECK: Duration = Duration::from_millis(750);

fn store_path() -> PathBuf {
    dirs::data_local_dir()
        .unwrap_or_else(|| PathBuf::from("/tmp"))
        .join("ultima/alarms.json")
}

fn lock(engine: &Shared) -> std::sync::MutexGuard<'_, Engine> {
    engine.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("ultima_alarmd=info")),
        )
        .init();

    let engine: Shared = Arc::new(Mutex::new(Engine::load(store_path())));
    let wake = WakeTimer::new()?;
    let changed = Arc::new(Notify::new());

    let conn = zbus::connection::Builder::session()?
        .serve_at(
            OBJECT_PATH,
            AlarmsService {
                engine: engine.clone(),
                changed: changed.clone(),
                wake_supported: wake.wakes_system(),
            },
        )?
        .name(BUS_NAME)?
        .build()
        .await?;
    let iface = conn
        .object_server()
        .interface::<_, AlarmsService>(OBJECT_PATH)
        .await?;
    tracing::info!(
        wake_from_suspend = wake.wakes_system(),
        "ultima-alarmd listening on {BUS_NAME}"
    );

    let (notify_tx, mut notify_rx) = mpsc::channel(16);
    let mut notifier = match notify::Notifier::new(&conn, notify_tx).await {
        Ok(notifier) => Some(notifier),
        Err(error) => {
            tracing::warn!(%error, "no notification server: alarms will only sound");
            None
        }
    };
    let mut ringer = Ringer::default();
    let mut announced: Vec<RingingItem> = Vec::new();
    let mut terminate = signal(SignalKind::terminate())?;
    let mut interrupt = signal(SignalKind::interrupt())?;

    loop {
        // Ring whatever is due, then re-arm for the next item.
        let (fired, ringing, (waking, quiet)) = {
            let mut engine = lock(&engine);
            let now = Local::now();
            let fired = engine.evaluate(&now);
            (
                fired,
                engine.ringing().to_vec(),
                engine.next_due_split(&now),
            )
        };
        if !fired.is_empty() {
            for item in &fired {
                tracing::info!(id = %item.id, label = %item.label, kind = ?item.kind, "ringing");
            }
            let ctxt = iface.signal_context();
            let _ = service::emit_alarms_changed(ctxt).await;
            let _ = service::emit_timers_changed(ctxt).await;
        }
        if ringing != announced {
            if let Some(notifier) = &mut notifier {
                notifier.sync(&ringing).await;
            }
            let json = serde_json::to_string(&ringing).unwrap_or_else(|_| "[]".into());
            let _ = service::emit_ringing_changed(iface.signal_context(), &json).await;
            announced.clone_from(&ringing);
        }
        match ringing.first() {
            Some(item) => ringer.ring(&item.ringtone),
            None => ringer.stop(),
        }
        if let Err(error) = wake.arm(waking, quiet) {
            tracing::warn!(%error, "failed to arm the wake timer");
        }

        let recheck = if ringing.is_empty() {
            IDLE_RECHECK
        } else {
            RINGING_RECHECK
        };
        tokio::select! {
            event = wake.wait() => match event {
                Ok(WakeEvent::Expired) => {}
                Ok(WakeEvent::ClockChanged) => tracing::info!("wall clock changed; rescheduling"),
                Err(error) => {
                    tracing::warn!(%error, "wake timer failed");
                    tokio::time::sleep(Duration::from_secs(1)).await;
                }
            },
            () = changed.notified() => {}
            () = tokio::time::sleep(recheck) => {}
            Some((id, action)) = notify_rx.recv() => {
                let resolved = notifier
                    .as_mut()
                    .and_then(|notifier| notifier.resolve(id, action.as_deref()));
                if let Some(resolved) = resolved {
                    let acted = {
                        let mut engine = lock(&engine);
                        match &resolved {
                            notify::UserAction::Snooze(item) => engine.snooze(item, &Local::now()),
                            notify::UserAction::Dismiss(item) => engine.dismiss(item),
                        }
                    };
                    if acted {
                        let _ = service::emit_alarms_changed(iface.signal_context()).await;
                    }
                }
            }
            _ = terminate.recv() => break,
            _ = interrupt.recv() => break,
        }
    }

    ringer.stop();
    if let Some(notifier) = &mut notifier {
        notifier.sync(&[]).await;
    }
    tracing::info!("ultima-alarmd stopped");
    Ok(())
}
