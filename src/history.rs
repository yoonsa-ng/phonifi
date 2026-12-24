//! What the poller needs from storage. `store::Store` is the real one; tests
//! use `MemoryHistory`.

use crate::model::*;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

pub trait History: Send + Sync {
    /// Add or replace one satellite's minute.
    fn record_minute(&self, m: &BackhaulMinute) -> anyhow::Result<()>;

    /// Save an outage. `id == 0` inserts and returns the new id; otherwise it
    /// updates that row.
    fn save_outage(&self, o: &Outage) -> anyhow::Result<i64>;

    /// The newest outage of a satellite, to carry on after a restart.
    fn last_outage(&self, satellite: &Mac) -> anyhow::Result<Option<Outage>>;

    fn record_event(&self, e: &Event) -> anyhow::Result<()>;

    /// Remember these devices as present at `now`. Devices seen during the
    /// first 24 hours of the database's life count as known; later ones are
    /// new until acknowledged. Returns what is known about each.
    fn note_devices(&self, now: Ts, present: &[Mac]) -> anyhow::Result<HashMap<Mac, DeviceMemory>>;

    /// What Phoniquiti itself calls these devices, for when they are away.
    fn remember_names(&self, _named: &[(Mac, String, Option<Kind>)]) -> anyhow::Result<()> {
        Ok(())
    }

    /// Since when devices have been here, or `None` for those that left.
    fn save_here(&self, _news: &[(Mac, Option<Here>)]) -> anyhow::Result<()> {
        Ok(())
    }

    /// What `save_here` was told, unless Phoniquiti was off for so long that
    /// it means nothing any more.
    fn here(&self, _now: Ts) -> anyhow::Result<HashMap<Mac, Here>> {
        Ok(HashMap::new())
    }

    /// Add or replace one minute of the router.
    fn record_router_minute(&self, _m: &RouterMinute) -> anyhow::Result<()> {
        Ok(())
    }

    /// Add or replace five minutes of each of these devices.
    fn record_device_slots(&self, _slots: &[DeviceSlot]) -> anyhow::Result<()> {
        Ok(())
    }

    /// Add or replace one minute of internet checks.
    fn record_internet_minute(&self, _m: &InternetMinute) -> anyhow::Result<()> {
        Ok(())
    }

    /// As `save_outage`.
    fn save_internet_outage(&self, o: &InternetOutage) -> anyhow::Result<i64> {
        Ok(o.id.max(1))
    }

    /// The owner's own names and types for devices. Asked with every poll.
    fn labels(&self) -> Arc<HashMap<Mac, Label>> {
        Arc::default()
    }

    /// Whether the owner asked, in `from..=to`, for a reboot that takes this
    /// satellite down: its own or the router's.
    fn reboot_requested(&self, _satellite: &Mac, _from: Ts, _to: Ts) -> anyhow::Result<bool> {
        Ok(false)
    }

    /// Drop everything older than `days`. Devices and actions are kept.
    fn prune(&self, now: Ts, days: u32) -> anyhow::Result<()>;
}

/// Keeps everything in memory. For tests.
#[derive(Default)]
pub struct MemoryHistory {
    pub inner: Mutex<Memory>,
}

#[derive(Default)]
pub struct Memory {
    pub minutes: Vec<BackhaulMinute>,
    pub outages: Vec<Outage>,
    pub events: Vec<Event>,
    pub devices: HashMap<Mac, DeviceMemory>,
    pub started: Option<Ts>,
    pub names: HashMap<Mac, (String, Option<Kind>)>,
    pub here: HashMap<Mac, Here>,
    pub router: Vec<RouterMinute>,
    pub slots: Vec<DeviceSlot>,
}

impl History for MemoryHistory {
    fn record_minute(&self, m: &BackhaulMinute) -> anyhow::Result<()> {
        let mut i = self.inner.lock().unwrap();
        i.minutes.retain(|x| (x.ts, x.satellite) != (m.ts, m.satellite));
        i.minutes.push(m.clone());
        Ok(())
    }
    fn save_outage(&self, o: &Outage) -> anyhow::Result<i64> {
        let mut i = self.inner.lock().unwrap();
        if o.id == 0 {
            let id = i.outages.iter().map(|o| o.id).max().unwrap_or(0) + 1;
            i.outages.push(Outage { id, ..o.clone() });
            return Ok(id);
        }
        let row = i.outages.iter_mut().find(|x| x.id == o.id).ok_or_else(|| anyhow::anyhow!("no outage {}", o.id))?;
        *row = o.clone();
        Ok(o.id)
    }
    fn last_outage(&self, satellite: &Mac) -> anyhow::Result<Option<Outage>> {
        let i = self.inner.lock().unwrap();
        Ok(i.outages.iter().filter(|o| o.satellite == *satellite).max_by_key(|o| o.started_at).cloned())
    }
    fn record_event(&self, e: &Event) -> anyhow::Result<()> {
        self.inner.lock().unwrap().events.push(e.clone());
        Ok(())
    }
    fn note_devices(&self, now: Ts, present: &[Mac]) -> anyhow::Result<HashMap<Mac, DeviceMemory>> {
        let mut i = self.inner.lock().unwrap();
        let started = *i.started.get_or_insert(now);
        let mut out = HashMap::new();
        for m in present {
            let d = *i.devices.entry(*m).or_insert(DeviceMemory { first_seen: now, is_new: now - started >= 86_400 });
            out.insert(*m, d);
        }
        Ok(out)
    }
    fn remember_names(&self, named: &[(Mac, String, Option<Kind>)]) -> anyhow::Result<()> {
        self.inner.lock().unwrap().names.extend(named.iter().map(|(mac, name, kind)| (*mac, (name.clone(), *kind))));
        Ok(())
    }
    fn save_here(&self, news: &[(Mac, Option<Here>)]) -> anyhow::Result<()> {
        let mut i = self.inner.lock().unwrap();
        for (mac, here) in news {
            match here {
                Some(here) => i.here.insert(*mac, *here),
                None => i.here.remove(mac),
            };
        }
        Ok(())
    }
    fn here(&self, _now: Ts) -> anyhow::Result<HashMap<Mac, Here>> {
        Ok(self.inner.lock().unwrap().here.clone())
    }
    fn record_router_minute(&self, m: &RouterMinute) -> anyhow::Result<()> {
        self.inner.lock().unwrap().router.push(m.clone());
        Ok(())
    }
    fn record_device_slots(&self, slots: &[DeviceSlot]) -> anyhow::Result<()> {
        self.inner.lock().unwrap().slots.extend_from_slice(slots);
        Ok(())
    }
    fn prune(&self, now: Ts, days: u32) -> anyhow::Result<()> {
        let cut = now - i64::from(days) * 86_400;
        let mut i = self.inner.lock().unwrap();
        i.minutes.retain(|m| m.ts >= cut);
        i.events.retain(|e| e.at >= cut);
        i.outages.retain(|o| o.ended_at.is_none_or(|t| t >= cut));
        Ok(())
    }
}
