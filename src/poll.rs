//! The poller: raw polls in, snapshots and history out. LANE B.

use crate::config::{Aliases, Config};
use crate::history::History;
use crate::model::*;
use crate::parse::parse_poll;
use crate::source::{RawPoll, Source, SourceError};
use std::sync::Arc;
use tokio::sync::watch;

/// Turns polls into snapshots. Holds no clock and does no I/O besides
/// `History`, so tests can feed it any sequence of polls.
pub struct Engine {
    demo: bool,
    stale_after_s: i64,
    _history: Arc<dyn History>,
}

impl Engine {
    pub fn new(config: &Config, _aliases: Aliases, history: Arc<dyn History>, demo: bool) -> Self {
        Self { demo, stale_after_s: config.stale_after_s(), _history: history }
    }

    /// The snapshot before the first poll.
    pub fn empty(&self, now: Ts) -> Snapshot {
        Snapshot {
            version: crate::version::VERSION,
            demo: self.demo,
            freshness: Freshness {
                now,
                last_good_poll: None,
                age_s: None,
                stale: true,
                stale_after_s: self.stale_after_s,
                error: None,
                problems: vec![],
            },
            router: RouterView::default(),
            satellites: vec![],
            clients: vec![],
        }
    }

    pub fn ingest(&mut self, now: Ts, result: Result<RawPoll, SourceError>) -> Snapshot {
        match result {
            Ok(raw) => self.apply(now, &parse_poll(&raw.text), raw.canary_ok),
            Err(e) => self.fail(now, &e),
        }
    }

    /// A poll that worked.
    pub fn apply(&mut self, now: Ts, _poll: &RouterPoll, _canary_ok: Option<bool>) -> Snapshot {
        self.empty(now)
    }

    /// A poll that did not: keep the last known data, mark it, and record no
    /// outage.
    pub fn fail(&mut self, now: Ts, _why: &SourceError) -> Snapshot {
        self.empty(now)
    }
}

/// Poll for ever, publishing each snapshot.
pub async fn run<S: Source>(_source: S, _engine: Engine, _interval_s: u64, _out: watch::Sender<Arc<Snapshot>>) {}
