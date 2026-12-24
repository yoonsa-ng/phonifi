//! SQLite history. LANE C.

use crate::history::History;
use crate::model::*;
use std::collections::HashMap;
use std::path::Path;

pub struct Store {}

impl Store {
    /// `:memory:` keeps everything in memory.
    pub fn open(_path: &Path) -> anyhow::Result<Store> {
        Ok(Store {})
    }
    /// Minutes with `from <= ts < to`, oldest first.
    pub fn minutes(&self, _satellite: &Mac, _from: Ts, _to: Ts) -> anyhow::Result<Vec<BackhaulMinute>> {
        Ok(vec![])
    }
    /// Outages that were still going at or after `from`, newest first.
    pub fn outages(&self, _from: Ts) -> anyhow::Result<Vec<Outage>> {
        Ok(vec![])
    }
    /// Newest first.
    pub fn events(&self, _limit: u32) -> anyhow::Result<Vec<Event>> {
        Ok(vec![])
    }
    /// `false`: no such device.
    pub fn acknowledge(&self, _mac: &Mac, _now: Ts) -> anyhow::Result<bool> {
        Ok(false)
    }
}

impl History for Store {
    fn record_minute(&self, _m: &BackhaulMinute) -> anyhow::Result<()> {
        Ok(())
    }
    fn save_outage(&self, _o: &Outage) -> anyhow::Result<i64> {
        Ok(1)
    }
    fn last_outage(&self, _satellite: &Mac) -> anyhow::Result<Option<Outage>> {
        Ok(None)
    }
    fn record_event(&self, _e: &Event) -> anyhow::Result<()> {
        Ok(())
    }
    fn note_devices(&self, _now: Ts, _present: &[Mac]) -> anyhow::Result<HashMap<Mac, DeviceMemory>> {
        Ok(HashMap::new())
    }
    fn prune(&self, _now: Ts, _days: u32) -> anyhow::Result<()> {
        Ok(())
    }
}
