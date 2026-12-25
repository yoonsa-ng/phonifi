//! Comings and goings, for the event log.

use super::clients::GONE_S;
use super::words::counted;
use crate::model::*;
use std::collections::HashMap;

/// Good, complete polls without a device before it counts as gone.
const MISSES: u32 = 3;

/// The router, or a satellite.
type Place = Option<Mac>;

#[derive(Debug)]
struct Seen {
    name: String,
    place: Place,
    misses: u32,
    /// Seen somewhere else by the last poll only.
    moving: Option<Place>,
    here: Here,
    /// Good, complete polls in a row without it, even with a good excuse.
    absent: u32,
}

/// Everybody who is connected, as far as the event log has told.
#[derive(Debug, Default)]
pub struct Roster {
    devices: HashMap<Mac, Seen>,
    /// Who left from a satellite, and when: the router may still list them.
    /// After `GONE_S` its entry no longer counts.
    left_satellite: HashMap<Mac, Ts>,
    /// The first complete poll has been taken in: from then on, somebody
    /// unknown has joined.
    settled: bool,
    /// Who was here before PhoniFi restarted, until the first complete
    /// poll.
    before: HashMap<Mac, Here>,
    /// Changes to who is here since when, for the store.
    news: HashMap<Mac, Option<Here>>,
}

impl Roster {
    /// `before`: who was here when PhoniFi stopped, a moment ago.
    pub fn new(before: HashMap<Mac, Here>) -> Self {
        Self { before, ..Self::default() }
    }

    pub fn here(&self, mac: &Mac) -> Option<Here> {
        self.devices.get(mac).map(|d| d.here)
    }

    pub fn take_news(&mut self) -> Vec<(Mac, Option<Here>)> {
        self.news.drain().collect()
    }

    /// The router restarted, and everything plugged into it lost its link.
    pub fn router_restarted(&mut self, now: Ts) {
        for (mac, d) in self.devices.iter_mut().filter(|(_, d)| d.place.is_none()) {
            d.here = Here { since: now, witnessed: true };
            self.news.insert(*mac, Some(d.here));
        }
    }

    pub fn was_on_satellite(&self, mac: &Mac) -> bool {
        match self.devices.get(mac) {
            Some(d) => d.place.is_some(),
            None => self.left_satellite.contains_key(mac),
        }
    }

    pub fn count_on(&self, satellite: Mac) -> usize {
        self.devices.values().filter(|d| d.place == Some(satellite)).count()
    }

    /// `excused`: whether devices missing from this place have not left, but
    /// were cut off and get the time to come back.
    pub fn update(
        &mut self,
        now: Ts,
        clients: &[ClientView],
        complete: bool,
        excused: impl Fn(Place) -> bool,
        name_of: impl Fn(Place) -> String,
    ) -> Vec<Event> {
        let mut events = Vec::new();
        let mut tell = |kind, mac, text| events.push(Event { at: now, kind, mac: Some(mac), text });
        let mut absent: HashMap<Mac, Seen> = std::mem::take(&mut self.devices);
        for c in clients {
            let Some(mut d) = absent.remove(&c.mac) else {
                // It stays new until the owner says otherwise, but is news once.
                if self.settled && c.is_new && c.first_seen == Some(now) {
                    tell(EventKind::NewDevice, c.mac, format!("New device: {}", c.name));
                } else if self.settled {
                    tell(EventKind::Joined, c.mac, format!("{} joined", c.name));
                }
                let here = self.before.remove(&c.mac).unwrap_or(Here { since: now, witnessed: self.settled });
                self.news.insert(c.mac, Some(here));
                let d = Seen { name: c.name.clone(), place: c.satellite, misses: 0, moving: None, here, absent: 0 };
                self.devices.insert(c.mac, d);
                continue;
            };
            d.name.clone_from(&c.name);
            if d.absent >= MISSES {
                // It was cut off with its satellite, and has reconnected.
                d.here = Here { since: now, witnessed: true };
                self.news.insert(c.mac, Some(d.here));
            }
            (d.misses, d.absent) = (0, 0);
            if c.satellite == d.place {
                d.moving = None;
            } else if d.moving == Some(c.satellite) {
                let text = format!("{} moved from {} to {}", c.name, name_of(d.place), name_of(c.satellite));
                tell(EventKind::Moved, c.mac, text);
                (d.place, d.moving) = (c.satellite, None);
            } else {
                // For a moment after a move, the lists contradict each other.
                d.moving = Some(c.satellite);
            }
            self.devices.insert(c.mac, d);
        }
        let mut gone: Vec<(Mac, Seen)> = Vec::new();
        for (mac, mut d) in absent {
            if complete {
                d.absent = d.absent.saturating_add(1);
                d.misses += u32::from(!excused(d.place));
            }
            if d.misses >= MISSES {
                gone.push((mac, d));
            } else {
                self.devices.insert(mac, d);
            }
        }
        self.left_satellite.retain(|mac, at| {
            (0..=GONE_S as i64).contains(&now.saturating_sub(*at)) && !self.devices.contains_key(mac)
        });
        self.left_satellite.extend(gone.iter().filter(|(_, d)| d.place.is_some()).map(|(mac, _)| (*mac, now)));
        gone.sort_by(|a, b| (&a.1.name, a.0).cmp(&(&b.1.name, b.0)));
        for (mac, d) in gone {
            self.news.insert(mac, None);
            tell(EventKind::Left, mac, format!("{} left", d.name));
        }
        if complete {
            self.settled = true;
            // They left while PhoniFi was off.
            self.news.extend(self.before.drain().map(|(mac, _)| (mac, None)));
        }
        events
    }
}

/// ", 5 devices went with it"
pub fn went_with_it(devices: usize) -> String {
    match devices {
        0 => String::new(),
        n => format!(", {} went with it", counted(n as i64, "device")),
    }
}
