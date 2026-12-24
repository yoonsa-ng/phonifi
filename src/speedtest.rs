//! Measures what really gets through to the device behind the satellite, with
//! `iperf3`. LANE B.

use crate::api::AppState;
use crate::config::SpeedtestConfig;
use crate::history::History;
use crate::model::*;
use crate::store::Store;
use std::sync::Arc;
use tokio::sync::watch;

/// The speed test as the API sees it.
pub struct SpeedTests {}

impl SpeedTests {
    /// Starts the schedule. `None` in `config`: there is no speed test.
    /// `demo` makes results up instead of running `iperf3`.
    pub fn start(
        _config: Option<SpeedtestConfig>,
        _store: Arc<Store>,
        _live: watch::Receiver<Arc<Snapshot>>,
        _demo: bool,
    ) -> Arc<Self> {
        Arc::new(Self {})
    }
}

/// `GET` and `POST /api/speedtest`.
pub fn routes() -> axum::Router<AppState> {
    axum::Router::new()
}

/// Fill the demo's store with the results of the days before `now`. Runs after
/// `demo::seed_history`.
pub fn seed_demo(_store: &Store, _now: Ts) -> anyhow::Result<()> {
    let _: Option<&dyn History> = None;
    Ok(())
}
