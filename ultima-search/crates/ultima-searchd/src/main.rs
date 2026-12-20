//! `ultima-searchd` — Always-on ultra-lean local search daemon (~25-40 MB idle)
//! serving `org.ultima.Search` over the user session D-Bus.

mod pipeline;
mod service;

use service::SearchService;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use ultima_search_core::db::SearchDb;
use ultima_search_core::xattr_store::MetadataFallbackDb;
use zbus::ConnectionBuilder;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt()
        .with_env_filter("ultima_searchd=info")
        .init();

    let data_dir = dirs::data_local_dir()
        .unwrap_or_else(|| PathBuf::from("/tmp"))
        .join("ultima/search");
    std::fs::create_dir_all(&data_dir)?;

    let db = SearchDb::open(&data_dir.join("search.db"))?;
    let fallback_db = MetadataFallbackDb::open(&data_dir.join("metadata_store.db"))?;
    let svc = SearchService::new(Arc::new(Mutex::new(db)), Arc::new(Mutex::new(fallback_db)));

    let _conn = ConnectionBuilder::session()?
        .name("org.ultima.Search")?
        .serve_at("/org/ultima/Search", svc)?
        .build()
        .await?;

    tracing::info!("ultima-searchd listening on org.ultima.Search");
    std::future::pending::<()>().await;
    Ok(())
}
