//! The router's own device list and its DHCP leases.

use super::sections::Sections;
use super::{json, text, Problems, MAX_LIST};
use crate::model::{DeviceReport, Lease, Link, Mac};
use std::collections::HashSet;

pub fn devices(sections: &Sections, problems: &mut Problems) -> Vec<DeviceReport> {
    const PART: &str = "Part of the router's device list could not be read.";
    let (rows, whole) = sections.first("devices").map_or((vec![], true), |s| json::rows(s.body));
    if !whole {
        problems.add(PART);
    }
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for row in rows {
        let Ok(mac) = row.get("DeviceMAC").parse::<Mac>() else {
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
        let connection = row.get("ConnectionInterface").trim();
        let band = text::band(connection);
        let link = if connection.eq_ignore_ascii_case("wired") {
            Some(Link::Wired)
        } else if band.is_some() || connection.to_ascii_lowercase().contains("wireless") {
            Some(Link::Wifi)
        } else {
            None
        };
        out.push(DeviceReport {
            mac,
            ip: text::ip(row.get("DeviceIP")),
            // It also has a model and a type, but those are guesses, and bad
            // ones. `identify` does without them.
            name: text::name(&text::unescape(row.get("DeviceName"))),
            link,
            band,
            unit: row.get("ConnAPMac").parse().ok(),
        });
    }
    out
}

pub fn leases(sections: &Sections, problems: &mut Problems) -> Vec<Lease> {
    const PART: &str = "Part of the router's DHCP lease list could not be read.";
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for line in sections.first("leases").into_iter().flat_map(|s| s.lines()) {
        let mut fields = line.splitn(3, ';');
        let mut field = || fields.next().unwrap_or("");
        let (Ok(mac), Some(ip)) = (field().parse::<Mac>(), text::ip(field())) else {
            problems.add(PART);
            continue;
        };
        if out.len() == MAX_LIST {
            problems.add(PART);
            break;
        }
        if seen.insert(mac) {
            out.push(Lease { mac, ip, name: text::name(field()) });
        }
    }
    out
}
