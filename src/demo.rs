//! A fictional network. The only data that may ever appear in screenshots or
//! other public material. LANE D.

use crate::history::History;
use crate::model::Ts;
use crate::source::{RawPoll, Source, SourceError};

pub struct DemoSource {}

impl DemoSource {
    /// `start` is the demo's "now"; its story runs from there.
    pub fn new(_start: Ts) -> Self {
        Self {}
    }

    /// The raw poll at a given moment. `poll` calls this with the real time.
    pub fn at(&self, _now: Ts) -> Result<RawPoll, SourceError> {
        Err(SourceError::Unreachable)
    }
}

impl Source for DemoSource {
    async fn poll(&mut self) -> Result<RawPoll, SourceError> {
        self.at(chrono::Utc::now().timestamp())
    }
}

/// Fill an empty store with the days before `now`.
pub fn seed_history(_history: &dyn History, _now: Ts) -> anyhow::Result<()> {
    Ok(())
}
