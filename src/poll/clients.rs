//! Who is connected, and where.

use super::names::Names;
use super::rates::RateWindow;
use crate::model::*;
use std::collections::{HashMap, HashSet};

/// Not heard for this long: a device that moved on may still be listed.
const IDLE_S: u64 = 300;
/// Not heard for this long: gone, whatever the list says.
pub const GONE_S: u64 = 3600;

/// What the engine knows about a satellite when the clients are sorted out.
pub struct Unit {
    pub mac: Mac,
    /// Its devices cannot be connected now, whatever the router's list says.
    pub cut_off: bool,
}

pub struct Scene<'a> {
    pub poll: &'a RouterPoll,
    pub units: &'a [Unit],
    pub rates: &'a RateWindow,
    pub names: &'a Names<'a>,
    /// Whether a device was last seen on a satellite.
    pub was_on_satellite: &'a dyn Fn(&Mac) -> bool,
}

/// The satellite a radio belongs to. Several can be `same_unit` if their
/// addresses are close, so the nearest one it is.
pub fn unit_of(mac: Mac, satellites: impl Iterator<Item = Mac>) -> Option<Mac> {
    satellites.filter(|s| s.same_unit(&mac)).min_by_key(|s| s.0[5].abs_diff(mac.0[5]))
}

pub fn role_of(poll: &RouterPoll, radio: &str) -> RadioRole {
    poll.radios.iter().find(|r| r.name == radio).map_or(RadioRole::Unknown, |r| r.role)
}

impl Scene<'_> {
    pub fn clients(&self) -> Vec<ClientView> {
        let satellites: HashMap<Mac, bool> = self.units.iter().map(|u| (u.mac, u.cut_off)).collect();
        let cut_off = |satellite: &Mac| satellites.get(satellite).copied().unwrap_or(false);
        // The Orbi units themselves: their addresses, and their radios', which
        // differ from them in the first byte.
        let mut orbi: HashSet<Mac> = satellites.keys().copied().collect();
        orbi.extend(self.poll.devices.iter().filter_map(|d| d.unit));
        let is_orbi = |mac: &Mac| orbi.iter().any(|u| u == mac || (u.0[0] != mac.0[0] && u.same_unit(mac)));

        let late = |s: Option<u64>| s.unwrap_or(u64::MAX);
        let mut on_router: HashMap<Mac, &Station> = HashMap::new();
        for s in &self.poll.stations {
            if role_of(self.poll, &s.radio) == RadioRole::Backhaul || is_orbi(&s.mac) {
                continue;
            }
            let rank = |s: &Station| (late(s.idle_s), late(s.connected_s));
            let best = on_router.entry(s.mac).or_insert(s);
            if rank(s) < rank(best) {
                *best = s;
            }
        }
        let mut on_satellite: HashMap<Mac, &SatelliteClient> = HashMap::new();
        for c in self.poll.satellite_clients.iter().filter(|c| !is_orbi(&c.mac)) {
            let rank = |c: &SatelliteClient| (cut_off(&c.satellite), late(c.connected_s));
            let best = on_satellite.entry(c.mac).or_insert(c);
            if rank(c) < rank(best) {
                *best = c;
            }
        }

        let mut out: Vec<ClientView> = Vec::new();
        let mut placed: HashSet<Mac> = HashSet::new();
        for (mac, c) in &on_satellite {
            let still_on_router = on_router.get(mac).is_some_and(|s| {
                s.idle_s.unwrap_or(0) <= IDLE_S && (cut_off(&c.satellite) || late(s.connected_s) <= late(c.connected_s))
            });
            if !still_on_router {
                placed.insert(*mac);
                if !cut_off(&c.satellite) {
                    out.push(self.satellite_client(c));
                }
            }
        }
        for (mac, s) in &on_router {
            let idle = s.idle_s.unwrap_or(0);
            // The entry of a device that went to a satellite outlives its
            // stay there. It does not mean that the device came back.
            let ghost = idle > GONE_S || (idle > IDLE_S && (self.was_on_satellite)(mac));
            if !ghost && placed.insert(*mac) {
                out.push(self.station(s));
            }
        }
        for d in self.poll.devices.iter().filter(|d| d.link == Some(Link::Wired) && !is_orbi(&d.mac)) {
            let Some(unit) = d.unit else { continue };
            let satellite = Some(unit).filter(|u| satellites.contains_key(u));
            // A satellite's own list is fresher, if there is one.
            let outdated =
                satellite.is_some_and(|s| cut_off(&s) || self.poll.satellite_clients.iter().any(|c| c.satellite == s));
            if !outdated && placed.insert(d.mac) {
                out.push(ClientView { satellite, ..self.client(d.mac, Link::Wired) });
            }
        }
        out.sort_by_cached_key(|c| (c.name.to_lowercase(), c.mac));
        out
    }

    fn client(&self, mac: Mac, link: Link) -> ClientView {
        let known = self.names.client(&mac);
        ClientView {
            mac,
            name: known.name,
            name_source: known.source,
            ip: known.ip,
            model: known.model,
            kind: known.kind,
            satellite: None,
            link,
            band: None,
            tx_mbps: None,
            rx_mbps: None,
            signal_dbm: None,
            signal_score: None,
            connected_s: None,
            tx_bytes: None,
            rx_bytes: None,
            is_new: false,
            private_mac: mac.is_private(),
            first_seen: None,
        }
    }

    fn satellite_client(&self, c: &SatelliteClient) -> ClientView {
        let plain = self.client(c.mac, c.link);
        ClientView {
            ip: c.ip.clone().or(plain.ip),
            satellite: Some(c.satellite),
            band: c.band,
            tx_mbps: c.tx_mbps,
            rx_mbps: c.rx_mbps,
            signal_score: c.signal_score,
            connected_s: c.connected_s,
            ..plain
        }
    }

    fn station(&self, s: &Station) -> ClientView {
        let radio = self.poll.radios.iter().find(|r| r.name == s.radio);
        let band = match (radio.and_then(|r| r.frequency_mhz), s.channel) {
            (Some(mhz), _) => Some(if mhz < 3000 { Band::G24 } else { Band::G5 }),
            (None, Some(channel)) => Some(if channel <= 14 { Band::G24 } else { Band::G5 }),
            (None, None) => None,
        };
        let (tx, rx) = self.rates.best(s);
        ClientView {
            band,
            tx_mbps: tx.map(|k| k / 1000),
            rx_mbps: rx.map(|k| k / 1000),
            signal_dbm: s.rssi_dbm,
            connected_s: s.connected_s,
            tx_bytes: s.tx_bytes,
            rx_bytes: s.rx_bytes,
            ..self.client(s.mac, Link::Wifi)
        }
    }
}
