//! The web server: JSON API and the embedded page. LANE C.

use crate::config::ServerConfig;
use crate::model::Snapshot;
use crate::store::Store;
use std::sync::Arc;
use tokio::sync::watch;

#[derive(Clone)]
pub struct AppState {
    pub live: watch::Receiver<Arc<Snapshot>>,
    pub store: Arc<Store>,
    pub server: Arc<ServerConfig>,
}

pub fn router(state: AppState) -> anyhow::Result<axum::Router> {
    Ok(axum::Router::new().with_state(state))
}
