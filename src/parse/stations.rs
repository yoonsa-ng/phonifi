//! Devices and satellites on the router's own radios.

use super::sections::Sections;
use super::system::radio_name;
use super::{text, Problems, MAX_LIST};
use crate::model::{Mac, Station};
use std::collections::{HashMap, HashSet};

const PART: &str = "Part of the router's Wi-Fi device list could not be read.";

pub fn stations(sections: &Sections, problems: &mut Problems) -> Vec<Station> {
    let counters = counters(sections, problems);
    let mut out: Vec<Station> = Vec::new();
    let mut seen = HashSet::new();
    let mut lists = 0;
    for section in sections.all("sta") {
        let Some(radio) = radio_name(section.arg) else { continue };
        lists += 1;
        // Whether the last row was kept, so that its SNR line has an owner.
        let mut kept = false;
        for line in section.lines() {
            let cols: Vec<&str> = line.split_whitespace().collect();
            if cols[0] == "ADDR" {
                continue;
            }
            if let Some(rest) = line.trim_start().strip_prefix("SNR") {
                if let Some(station) = out.last_mut().filter(|_| kept) {
                    station.snr_db = rest.trim_start().strip_prefix(':').and_then(|v| v.trim().parse().ok());
                }
                continue;
            }
            let Ok(mac) = cols[0].parse::<Mac>() else {
                // Other indented lines are details of the row above.
                if !line.starts_with(char::is_whitespace) {
                    problems.add(PART);
                    kept = false;
                }
                continue;
            };
            kept = false;
            if out.len() == MAX_LIST {
                problems.add(PART);
                return out;
            }
            if !seen.insert((radio, mac)) {
                continue;
            }
            let (station, whole) = station(radio, mac, &cols, counters.get(&mac));
            if !whole {
                problems.add(PART);
            }
            out.push(station);
            kept = true;
        }
    }
    if lists == 0 {
        problems.add("The router's Wi-Fi device lists are missing.");
    }
    out
}

/// One row, and whether its fixed columns were all readable. Some columns
/// further right are blank, so those are found by their looks or from the end.
fn station(radio: &str, mac: Mac, cols: &[&str], counters: Option<&Counters>) -> (Station, bool) {
    let col = |i: usize| cols.get(i).copied().unwrap_or("");
    let rate = |i: usize| col(i).strip_suffix('M').and_then(|r| r.parse::<u32>().ok()?.checked_mul(1000));
    let (channel, tx, rx) = (col(2).parse().ok(), rate(3), rate(4));
    let (rssi_dbm, idle_s) = (col(5).parse().ok(), col(8).parse().ok());
    let whole = channel.is_some() && tx.is_some() && rx.is_some() && rssi_dbm.is_some() && idle_s.is_some();

    let right = cols.get(11..).unwrap_or(&[]);
    let mode = right.iter().find_map(|c| c.strip_prefix("IEEE80211_MODE_"));
    let (streams_rx, streams_tx) = match right {
        [.., rx, tx, power_save] if power_save.parse::<u8>().is_ok() => match (rx.parse(), tx.parse()) {
            (Ok(rx @ 1..), Ok(tx @ 1..)) => (Some(rx), Some(tx)),
            _ => (None, None),
        },
        _ => (None, None),
    };
    let none = Counters::default();
    let counters = counters.unwrap_or(&none);
    let kbps = |average: Option<u32>, column: Option<u32>| average.filter(|r| *r > 0).or(column).filter(|r| *r > 0);
    let station = Station {
        radio: radio.to_string(),
        mac,
        channel,
        rssi_dbm,
        snr_db: None,
        streams_tx,
        streams_rx,
        width_mhz: mode.and_then(width_mhz),
        mode: mode.and_then(text::name),
        connected_s: right.iter().find_map(|c| text::hms(c)),
        idle_s,
        tx_kbps: kbps(counters.tx_kbps, tx),
        rx_kbps: kbps(counters.rx_kbps, rx),
        tx_bytes: counters.tx_bytes,
        rx_bytes: counters.rx_bytes,
    };
    (station, whole)
}

/// 80 from `11AXA_HE80`, 40 from `11NG_HT40PLUS`, nothing from `11G`.
fn width_mhz(mode: &str) -> Option<u16> {
    let (_, width) = mode.rsplit_once('_')?;
    width.trim_matches(|c: char| !c.is_ascii_digit()).parse().ok()
}

#[derive(Default)]
struct Counters {
    tx_bytes: Option<u64>,
    rx_bytes: Option<u64>,
    tx_kbps: Option<u32>,
    rx_kbps: Option<u32>,
}

fn counters(sections: &Sections, problems: &mut Problems) -> HashMap<Mac, Counters> {
    let mut all = HashMap::new();
    for section in sections.all("ap") {
        let mut c = Counters::default();
        let mut whole = true;
        for (name, value) in section.lines().filter_map(|l| l.split_once('=')) {
            let value = value.trim();
            whole &= match name.trim() {
                "Tx Success Data Bytes" => set(&mut c.tx_bytes, value),
                "Rx Data Bytes" => set(&mut c.rx_bytes, value),
                "Average Tx Rate (kbps)" => set(&mut c.tx_kbps, value),
                "Average Rx Rate (kbps)" => set(&mut c.rx_kbps, value),
                _ => true,
            };
        }
        match section.arg.parse() {
            Ok(mac) => drop(all.entry(mac).or_insert(c)),
            Err(_) => whole = false,
        }
        if !whole {
            problems.add("Some traffic counters could not be read.");
        }
    }
    all
}

/// Whether the value could be read.
fn set<T: std::str::FromStr>(slot: &mut Option<T>, value: &str) -> bool {
    *slot = value.parse().ok();
    slot.is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn widths() {
        for (mode, width) in
            [("11AXA_HE80", Some(80)), ("11NG_HT40PLUS", Some(40)), ("11AXA_HE160", Some(160)), ("11G", None)]
        {
            assert_eq!(width_mhz(mode), width, "{mode}");
        }
    }
}
