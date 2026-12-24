//! The buttons: disconnect a device, reboot a satellite, reboot the router.
//! LANE E.

use crate::api::AppState;
use crate::config::ControlsConfig;
use crate::model::*;
use crate::store::Store;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use tokio::sync::watch;

/// Everything the router can be told. There is no way to say anything else.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Order {
    Disconnect(Mac),
    RebootSatellite(Mac),
    RebootRouter,
}

/// Carries an order to the router: the real one over SSH, or the demo's.
pub trait Commander: Send + Sync {
    /// `Err` holds a sentence for the owner.
    fn send(&self, order: Order) -> Pin<Box<dyn Future<Output = Result<(), String>> + Send + '_>>;
}

/// Stands in until there is a real one.
pub struct Nobody;

impl Commander for Nobody {
    fn send(&self, _order: Order) -> Pin<Box<dyn Future<Output = Result<(), String>> + Send + '_>> {
        Box::pin(async { Err("The router cannot be told anything yet.".into()) })
    }
}

/// The buttons as the API sees them.
pub struct Controls {}

impl Controls {
    pub fn start(
        _config: ControlsConfig,
        _commander: Arc<dyn Commander>,
        _store: Arc<Store>,
        _live: watch::Receiver<Arc<Snapshot>>,
    ) -> Arc<Self> {
        Arc::new(Self {})
    }
}

/// `GET /api/actions` and `POST /api/actions/...`.
pub fn routes() -> axum::Router<AppState> {
    axum::Router::new()
}
