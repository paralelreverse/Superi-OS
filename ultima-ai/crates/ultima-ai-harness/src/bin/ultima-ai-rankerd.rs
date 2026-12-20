//! `ultima-ai-rankerd` — Lightweight session D-Bus daemon serving
//! `org.ultima.AI.RankNotification` at `/org/ultima/AI/RankNotification` for Phase 2's
//! `The Hub`, backed by local `LFM3-VL` (`--reasoning off`) with fast deterministic fallback.

use ultima_ai_harness::notification_ranker::NotificationRankerService;
use zbus::ConnectionBuilder;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt()
        .with_env_filter("ultima_ai_rankerd=info")
        .init();

    let _conn = ConnectionBuilder::session()?
        .name("org.ultima.AI.RankNotification")?
        .serve_at("/org/ultima/AI/RankNotification", NotificationRankerService::default())?
        .build()
        .await?;

    tracing::info!("ultima-ai-rankerd listening on org.ultima.AI.RankNotification");
    std::future::pending::<()>().await;
    Ok(())
}
