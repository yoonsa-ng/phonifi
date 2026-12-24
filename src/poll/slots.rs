//! Five minutes of history per device: where it was, how well it was heard,
//! and what went through.

use super::minutes::Stat;
use crate::history::History;
use crate::model::*;
use std::collections::HashMap;

pub const SLOT_S: i64 = 300;
/// Counters read further apart than this are not compared: nobody knows how
/// often the device reconnected in between.
const GAP_S: i64 = 300;

#[derive(Debug, Default)]
struct Slot {
    satellite: Option<Mac>,
    link: Option<Link>,
    band: Option<Band>,
    port: Option<u8>,
    signal: Stat,
    tx_bytes: Option<u64>,
    rx_bytes: Option<u64>,
}

/// A device's counters, as last read.
#[derive(Debug)]
struct Counter {
    at: Ts,
    connected_s: Option<u64>,
    tx_bytes: u64,
    rx_bytes: u64,
}

#[derive(Debug, Default)]
pub struct Slots {
    ts: Ts,
    /// The last good poll.
    last: Option<Ts>,
    slots: HashMap<Mac, Slot>,
    counters: HashMap<Mac, Counter>,
}

/// The router's jack that a device is on.
fn jack_of(c: &ClientView) -> Option<u8> {
    c.port.filter(|_| c.link == Link::Wired && c.satellite.is_none())
}

impl Slots {
    /// Adds one good poll, and tells each device what flows to it and from it.
    pub fn add(&mut self, now: Ts, clients: &mut [ClientView], ports: &[PortView], history: &dyn History) {
        self.turn(now, history);
        let since_last = self.last.replace(now).map(|t| now - t).filter(|s| (1..=GAP_S).contains(s));
        let mut on_port: HashMap<u8, usize> = HashMap::new();
        for port in clients.iter().filter_map(jack_of) {
            *on_port.entry(port).or_default() += 1;
        }
        for c in clients {
            let slot = self.slots.entry(c.mac).or_default();
            if slot.satellite != c.satellite {
                // The two units measure in different ways.
                (slot.satellite, slot.signal) = (c.satellite, Stat::default());
            }
            (slot.link, slot.band, slot.port) = (Some(c.link), c.band, c.port);
            slot.signal.add(match c.satellite {
                None => c.signal_dbm.map(|v| v as f32),
                Some(_) => c.signal_score.map(|v| v as f32),
            });

            (c.to_mbps, c.from_mbps) = (None, None);
            // Bytes to it and from it since the poll before.
            let moved = if let Some((tx, rx)) = c.tx_bytes.zip(c.rx_bytes) {
                let counter = Counter { at: now, connected_s: c.connected_s, tx_bytes: tx, rx_bytes: rx };
                Some(match self.counters.insert(c.mac, counter) {
                    Some(old) if (0..=GAP_S).contains(&(now - old.at)) => {
                        let goes_on = c.connected_s >= old.connected_s && tx >= old.tx_bytes && rx >= old.rx_bytes;
                        // They start at zero when a device reconnects.
                        let (sent, received) = if goes_on { (tx - old.tx_bytes, rx - old.rx_bytes) } else { (tx, rx) };
                        let seconds = now - old.at;
                        if seconds > 0 {
                            let mbps = |bytes: u64| Some((bytes as f64 * 8.0 / 1e6 / seconds as f64) as f32);
                            (c.to_mbps, c.from_mbps) = (mbps(sent), mbps(received));
                        }
                        (sent, received)
                    }
                    _ => (0, 0),
                })
            } else {
                // What goes through a jack is this device's, if no other is on it.
                let port = jack_of(c).filter(|p| on_port[p] == 1).and_then(|p| ports.iter().find(|x| x.port == p));
                (c.to_mbps, c.from_mbps) = (port.and_then(|p| p.to_mbps), port.and_then(|p| p.from_mbps));
                c.to_mbps.zip(c.from_mbps).zip(since_last).map(|((to, from), seconds)| {
                    let bytes = |mbps: f32| (f64::from(mbps) * 1e6 / 8.0 * seconds as f64) as u64;
                    (bytes(to), bytes(from))
                })
            };
            if let Some((sent, received)) = moved {
                slot.tx_bytes = Some(slot.tx_bytes.unwrap_or(0) + sent);
                slot.rx_bytes = Some(slot.rx_bytes.unwrap_or(0) + received);
            }
        }
        self.counters.retain(|_, c| (now - c.at).abs() <= GAP_S);
    }

    /// Saves what was collected once its five minutes are over.
    pub fn turn(&mut self, now: Ts, history: &dyn History) {
        let ts = now.div_euclid(SLOT_S) * SLOT_S;
        if ts == self.ts {
            return;
        }
        let done: Vec<DeviceSlot> = self
            .slots
            .drain()
            .map(|(mac, s)| DeviceSlot {
                ts: self.ts,
                mac,
                satellite: s.satellite,
                link: s.link,
                band: s.band,
                port: s.port,
                signal: s.signal.result(),
                tx_bytes: s.tx_bytes,
                rx_bytes: s.rx_bytes,
            })
            .collect();
        self.ts = ts;
        if !done.is_empty() {
            if let Err(e) = history.record_device_slots(&done) {
                tracing::warn!("could not save where the devices were: {e:#}");
            }
        }
    }
}
