//! The SSH link to the router. LANE B.

use crate::config::Config;
use crate::source::{RawPoll, Source, SourceError};

pub struct RouterLink {}

impl RouterLink {
    pub fn new(_config: &Config) -> anyhow::Result<Self> {
        Ok(Self {})
    }
}

impl Source for RouterLink {
    async fn poll(&mut self) -> Result<RawPoll, SourceError> {
        Err(SourceError::Unreachable)
    }
}
