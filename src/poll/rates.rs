//! Link rates.

use crate::model::*;
use std::collections::{HashMap, HashSet, VecDeque};

const WINDOW_S: i64 = 60;
/// What control frames are sent at.
const CONTROL_KBPS: u32 = 48_000;
/// This many readings in a row are not all of control frames.
const ENOUGH: usize = 3;

/// The highest rate of the last minute, for each station and direction. One
/// reading in three shows the slow rate of a control frame, not of the link.
#[derive(Debug, Default)]
pub struct RateWindow {
    // By radio too: a device can be listed on two.
    stations: HashMap<(String, Mac), Readings>,
}

#[derive(Debug, Default)]
struct Readings {
    connected_s: Option<u64>,
    /// When, to the station, from the station.
    list: VecDeque<(Ts, Option<u32>, Option<u32>)>,
}

impl RateWindow {
    /// `whole`: the poll was complete, so a station it does not list is gone.
    pub fn add(&mut self, now: Ts, stations: &[Station], whole: bool) {
        let mut listed = HashSet::new();
        for s in stations {
            let key = (s.radio.clone(), s.mac);
            let r = self.stations.entry(key.clone()).or_default();
            if matches!((s.connected_s, r.connected_s), (Some(new), Some(old)) if new < old) {
                r.list.clear();
            }
            r.connected_s = s.connected_s;
            r.list.push_back((now, s.tx_kbps, s.rx_kbps));
            listed.insert(key);
        }
        self.stations.retain(|key, r| {
            // A clock that jumped back leaves readings from the "future".
            r.list.retain(|(at, ..)| (0..=WINDOW_S).contains(&(now - at)));
            !r.list.is_empty() && (!whole || listed.contains(key))
        });
    }

    /// kbit/s to and from the station.
    pub fn best(&self, s: &Station) -> (Option<u32>, Option<u32>) {
        let Some(r) = self.stations.get(&(s.radio.clone(), s.mac)) else { return (None, None) };
        (r.list.iter().filter_map(|r| r.1).max(), r.list.iter().filter_map(|r| r.2).max())
    }

    /// The same for the history, which must not show a slow link after every
    /// start: a slow rate counts only once there are enough readings.
    pub fn sure(&self, s: &Station) -> (Option<u32>, Option<u32>) {
        let enough = self.stations.get(&(s.radio.clone(), s.mac)).is_some_and(|r| r.list.len() >= ENOUGH);
        let sure = |kbps: Option<u32>| kbps.filter(|k| enough || *k > CONTROL_KBPS);
        let (tx, rx) = self.best(s);
        (sure(tx), sure(rx))
    }
}

/// The most a link can negotiate with its streams, width and Wi-Fi generation.
pub fn ceiling_mbps(streams: Option<u8>, width_mhz: Option<u16>, mode: Option<&str>) -> Option<u32> {
    let mode = mode?.to_ascii_uppercase();
    let per_stream = if mode.contains("11AX") {
        match width_mhz? {
            20 => 143.4,
            40 => 286.8,
            80 => 600.5,
            160 => 1201.0,
            _ => return None,
        }
    } else if mode.contains("11AC") || mode.contains("VHT") {
        match width_mhz? {
            20 => 86.7,
            40 => 200.0,
            80 => 433.3,
            _ => return None,
        }
    } else if mode.contains("11N") {
        match width_mhz? {
            20 => 72.2,
            40 => 150.0,
            _ => return None,
        }
    } else {
        return None;
    };
    let streams = streams.filter(|s| *s > 0)?;
    Some((per_stream * f64::from(streams)).round() as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ceilings() {
        for (streams, width, mode, mbps) in [
            (4, 80, "11AXA_HE80", Some(2402)),
            (2, 80, "11AXA_HE80", Some(1201)),
            (4, 160, "11AXA_HE160", Some(4804)),
            (2, 40, "11AXG_HE40", Some(574)),
            (2, 20, "11AXG_HE20", Some(287)),
            (2, 80, "11AC_VHT80", Some(867)),
            (1, 40, "11AC_VHT40", Some(200)),
            (3, 20, "11AC_VHT20", Some(260)),
            (1, 20, "11NG_HT20", Some(72)),
            (2, 40, "11NA_HT40PLUS", Some(300)),
            (2, 80, "11NA_HT80", None),
            (0, 80, "11AXA_HE80", None),
            (1, 20, "11G", None),
        ] {
            assert_eq!(ceiling_mbps(Some(streams), Some(width), Some(mode)), mbps, "{streams} x {width} {mode}");
        }
        assert_eq!(ceiling_mbps(None, Some(80), Some("11AXA_HE80")), None);
        assert_eq!(ceiling_mbps(Some(4), None, Some("11AXA_HE80")), None);
        assert_eq!(ceiling_mbps(Some(4), Some(80), None), None);
    }
}
