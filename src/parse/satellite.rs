//! Satellites, the devices behind them, and their drops and returns.

use super::sections::Sections;
use super::{json, text, Problems, MAX_LIST};
use crate::model::{Link, LinkEvent, LinkEventKind, Mac, SatelliteClient, SatelliteReport};
use chrono::NaiveDateTime;
use std::collections::{HashMap, HashSet};

pub fn satellites(sections: &Sections, problems: &mut Problems) -> Vec<SatelliteReport> {
    const PART: &str = "Part of the satellite list could not be read.";
    let mut pings = HashMap::new();
    for section in sections.all("satping") {
        let reply = section.lines().find(|l| l.contains("bytes from"));
        match section.arg.parse::<Mac>() {
            // Without a section after it, the reply may just be cut off.
            Ok(_) if reply.is_none() && !section.closed => {}
            Ok(mac) => drop(pings.entry(mac).or_insert(reply)),
            Err(_) => problems.add("A satellite's ping result could not be read."),
        }
    }

    let mut out: Vec<SatelliteReport> = Vec::new();
    let mut seen = HashSet::new();
    for line in sections.all("satellite").flat_map(|s| s.lines()) {
        let cols: Vec<&str> = line.split_whitespace().collect();
        let Ok(mac) = cols[0].parse::<Mac>() else {
            problems.add(PART);
            continue;
        };
        if out.len() == MAX_LIST {
            problems.add(PART);
            break;
        }
        if !seen.insert(mac) {
            continue;
        }
        // With a field missing, only the two ends are where they should be.
        let (model, firmware) = match cols[..] {
            [_, _, model, _, firmware, _, _, _, _] => (text::name(model), text::name(firmware)),
            _ => {
                problems.add(PART);
                (None, None)
            }
        };
        let reply = pings.get(&mac);
        out.push(SatelliteReport {
            mac,
            ip: cols.get(1).and_then(|ip| text::ip(ip)),
            model,
            firmware,
            // Always last, and never one of the first seven: those hold a 0 too.
            status: cols.get(7..).and_then(|c| c.last()?.parse().ok()),
            ping_ok: reply.map(|r| r.is_some()),
            ping_ms: reply.copied().flatten().and_then(ping_ms),
        });
    }
    out
}

/// From `64 bytes from 192.168.50.24: seq=0 ttl=64 time=1.672 ms`.
fn ping_ms(reply: &str) -> Option<f32> {
    let (_, time) = reply.split_once("time=")?;
    time.split_whitespace().next()?.parse().ok().filter(|t: &f32| t.is_finite() && *t >= 0.0)
}

pub fn clients(sections: &Sections, problems: &mut Problems) -> Vec<SatelliteClient> {
    const PART: &str = "Part of the list of devices on satellites could not be read.";
    let rates = link_rates(sections, problems);
    let (rows, whole) = sections.first("satdevices").map_or((vec![], true), |s| json::rows(s.body));
    if !whole {
        problems.add(PART);
    }
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for row in rows {
        let (Some(satellite), Ok(mac)) = (row.owner, row.get("attached device mac address").parse::<Mac>()) else {
            problems.add(PART);
            continue;
        };
        if out.len() == MAX_LIST {
            problems.add(PART);
            break;
        }
        if !seen.insert((satellite, mac)) {
            continue;
        }
        let connection = row.get("attached connection type").trim();
        let wired_port = row.get("attached wired port").trim().parse().ok();
        let wired = connection.eq_ignore_ascii_case("wired") || (connection.is_empty() && wired_port.is_some());
        let (tx_mbps, rx_mbps) = rates.get(&(satellite, mac)).copied().unwrap_or_default();
        out.push(SatelliteClient {
            satellite,
            mac,
            ip: text::ip(row.get("attached device ip address")),
            link: if wired { Link::Wired } else { Link::Wifi },
            band: text::band(connection),
            wired_port,
            signal_score: row.get("attached rssi").trim().parse().ok().filter(|s| !wired && *s <= 100),
            connected_s: text::hms(row.get("attached link time")),
            tx_mbps,
            rx_mbps,
        });
    }
    out
}

type Rates = (Option<u32>, Option<u32>);

/// Mbit/s to and from each device, by satellite and device: a device that
/// moved can still be on its old satellite's list.
fn link_rates(sections: &Sections, problems: &mut Problems) -> HashMap<(Mac, Mac), Rates> {
    let mut rates = HashMap::new();
    for section in sections.all("linkrate") {
        let satellite = section.arg.split_whitespace().next().and_then(|m| m.parse::<Mac>().ok());
        for line in section.lines() {
            let cols: Vec<&str> = line.split_whitespace().collect();
            let row = match cols[..] {
                [mac, tx, rx, ..] => match (mac.parse::<Mac>(), tx.parse::<u32>(), rx.parse::<u32>()) {
                    (Ok(mac), Ok(tx), Ok(rx)) => {
                        Some((mac, (Some(tx).filter(|r| *r > 0), Some(rx).filter(|r| *r > 0))))
                    }
                    _ => None,
                },
                _ => None,
            };
            match (satellite, row) {
                (Some(satellite), Some((mac, rate))) => drop(rates.entry((satellite, mac)).or_insert(rate)),
                _ => problems.add("Some link rates of devices on satellites could not be read."),
            }
        }
    }
    rates
}

pub fn link_events(sections: &Sections) -> Vec<LinkEvent> {
    let mut events = Vec::new();
    for event in sections.first("satlog").into_iter().flat_map(|s| s.lines()).filter_map(link_event) {
        if events.len() < MAX_LIST && !events.contains(&event) {
            events.push(event);
        }
    }
    events.sort_by_key(|e| e.at);
    events
}

/// From `{2026-01-15 03:45:46}[agent.c:416] satellite <mac> disconnect`. The
/// whole line has to look like that; the log also quotes other text.
fn link_event(line: &str) -> Option<LinkEvent> {
    let (time, rest) = line.trim().strip_prefix('{')?.split_once('}')?;
    let (_, message) = rest.strip_prefix('[')?.split_once(']')?;
    let words: Vec<&str> = message.split_whitespace().collect();
    let ["satellite", mac, what] = words[..] else { return None };
    let kind = match what {
        "disconnect" => LinkEventKind::Lost,
        "reconnect" => LinkEventKind::Returned,
        _ => return None,
    };
    let at = NaiveDateTime::parse_from_str(time, "%Y-%m-%d %H:%M:%S").ok()?.and_utc().timestamp();
    Some(LinkEvent { at, satellite: mac.parse().ok()?, kind })
}
