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
    slots: HashMap<Mac, Slot>,
    counters: HashMap<Mac, Counter>,
}

impl Slots {
    /// Adds one good poll.
    pub fn add(&mut self, now: Ts, clients: &[ClientView], history: &dyn History) {
        self.turn(now, history);
        for c in clients {
            let slot = self.slots.entry(c.mac).or_default();
            if slot.satellite != c.satellite {
                // The two units measure in different ways.
                (slot.satellite, slot.signal) = (c.satellite, Stat::default());
            }
            slot.signal.add(match c.satellite {
                None => c.signal_dbm.map(|v| v as f32),
                Some(_) => c.signal_score.map(|v| v as f32),
            });
            let Some((tx, rx)) = c.tx_bytes.zip(c.rx_bytes) else { continue };
            let (sent, received) = match self.counters.get(&c.mac) {
                Some(old) if (0..=GAP_S).contains(&(now - old.at)) => {
                    let goes_on = c.connected_s >= old.connected_s && tx >= old.tx_bytes && rx >= old.rx_bytes;
                    // They start at zero when a device reconnects.
                    if goes_on {
                        (tx - old.tx_bytes, rx - old.rx_bytes)
                    } else {
                        (tx, rx)
                    }
                }
                _ => (0, 0),
            };
            slot.tx_bytes = Some(slot.tx_bytes.unwrap_or(0) + sent);
            slot.rx_bytes = Some(slot.rx_bytes.unwrap_or(0) + received);
            let counter = Counter { at: now, connected_s: c.connected_s, tx_bytes: tx, rx_bytes: rx };
            self.counters.insert(c.mac, counter);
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
