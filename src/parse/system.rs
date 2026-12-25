//! The router itself: load, internet, radios.

use super::sections::Sections;
use super::{Problems, MAX_LIST};
use crate::model::{AirReport, Mac, PortReport, Radio, RadioRole, Switches, SystemInfo};
use std::collections::HashMap;

pub fn system(sections: &Sections, problems: &mut Problems) -> SystemInfo {
    let mut info = SystemInfo::default();
    let Some(section) = sections.first("sys") else {
        problems.add("The router's uptime, load and memory are missing.");
        return info;
    };
    // Told apart by their looks: a missing file would shift the rest up.
    for line in section.lines() {
        let cols: Vec<&str> = line.split_whitespace().collect();
        match cols[..] {
            ["cpu", ..] => {
                if let Some((busy, total)) = cpu_ticks(&cols[1..]) {
                    info.cpu_busy_ticks = Some(busy);
                    info.cpu_total_ticks = Some(total);
                }
            }
            ["Mem:", total, used, ..] => {
                info.mem_total_kb = total.parse().ok();
                info.mem_used_kb = used.parse().ok();
            }
            [uptime, _] if info.uptime_s.is_none() => {
                info.uptime_s = uptime.split('.').next().and_then(|s| s.parse().ok());
                info.clock_s = uptime.parse().ok().filter(|s: &f64| s.is_finite());
            }
            [load1, _, _, tasks, _] if tasks.contains('/') => {
                info.load1 = load1.parse().ok().filter(|l: &f32| l.is_finite() && *l >= 0.0);
            }
            _ => {}
        }
    }
    // Some routers count in thousandths of a degree.
    info.temperature_c = sections
        .first("heat")
        .and_then(|s| s.body.trim().parse::<f32>().ok())
        .map(|t| if t > 1000.0 { t / 1000.0 } else { t })
        .filter(|t| (1.0..200.0).contains(t));
    let SystemInfo { uptime_s, load1, cpu_busy_ticks, mem_total_kb, mem_used_kb, .. } = &info;
    if uptime_s.is_none()
        || load1.is_none()
        || cpu_busy_ticks.is_none()
        || mem_total_kb.is_none()
        || mem_used_kb.is_none()
    {
        problems.add("Some of the router's uptime, load and memory could not be read.");
    }
    info
}

/// Busy and total ticks. The columns are user, nice, system, idle, iowait,
/// irq, softirq, steal; the guest columns after them are already in user.
fn cpu_ticks(cols: &[&str]) -> Option<(u64, u64)> {
    let ticks: Vec<u64> = cols.iter().take(8).map(|c| c.parse().ok()).collect::<Option<_>>()?;
    let total = ticks.iter().try_fold(0u64, |sum, t| sum.checked_add(*t))?;
    let idle = ticks.get(3)? + ticks.get(4).unwrap_or(&0);
    Some((total - idle, total))
}

pub fn internet(sections: &Sections, problems: &mut Problems) -> Option<bool> {
    match sections.first("internet")?.body.trim() {
        "1" => Some(true),
        "0" => Some(false),
        "" => None,
        _ => {
            problems.add("The router's internet status could not be read.");
            None
        }
    }
}

/// The router's jacks. A script from before 0.0.0.6 does not report them, and
/// that is no problem.
pub fn ports(sections: &Sections, problems: &mut Problems) -> Vec<PortReport> {
    let mut ports: Vec<PortReport> = Vec::new();
    for line in sections.first("ports").into_iter().flat_map(|s| s.lines()) {
        let cols: Vec<&str> = line.split_whitespace().collect();
        let port = || {
            let [port, side @ ("wan" | "lan"), mbps, rx, tx] = cols[..] else { return None };
            Some(PortReport {
                port: port.parse().ok().filter(|p| (1..=16).contains(p))?,
                internet: side == "wan",
                link_mbps: Some(mbps.parse().ok()?).filter(|m| *m > 0),
                rx_bytes: rx.parse().ok()?,
                tx_bytes: tx.parse().ok()?,
            })
        };
        match port() {
            Some(p) if !ports.iter().any(|x| x.port == p.port) => ports.push(p),
            _ => problems.add("Some of the router's ports could not be read."),
        }
    }
    ports.sort_by_key(|p| p.port);
    ports
}

/// Which jack each device is behind.
pub fn jacks(sections: &Sections, problems: &mut Problems) -> Vec<(Mac, u8)> {
    let mut jacks = Vec::new();
    for line in sections.first("jacks").into_iter().flat_map(|s| s.lines()).take(MAX_LIST) {
        let jack = line.split_once(' ').and_then(|(mac, port)| Some((mac.parse().ok()?, port.trim().parse().ok()?)));
        match jack {
            Some(j) => jacks.push(j),
            None => problems.add("Some of the devices at the router's ports could not be read."),
        }
    }
    jacks
}

/// What is switched off. A script that cannot switch anything has no such
/// section.
pub fn switches(sections: &Sections, problems: &mut Problems) -> Option<Switches> {
    let section = sections.first("switches")?;
    let mut lights = None;
    let mut ports_off = vec![];
    let mut blocked = Some(vec![]);
    for line in section.lines().take(MAX_LIST) {
        match *line.split_whitespace().collect::<Vec<_>>() {
            ["lights", "on"] => lights = Some(true),
            ["lights", "off"] => lights = Some(false),
            // The router's filter did not answer.
            ["blocked", "?"] => blocked = None,
            ["port", n, "off"] if n.parse().is_ok_and(|n: u8| (1..=16).contains(&n)) => {
                ports_off.extend(n.parse::<u8>());
            }
            ["blocked", mac] if mac.parse::<Mac>().is_ok() => {
                if let Some(blocked) = &mut blocked {
                    blocked.extend(mac.parse::<Mac>());
                }
            }
            _ => problems.add("Part of what is switched off at the router could not be read."),
        }
    }
    Some(Switches { lights, ports_off, blocked })
}

/// How busy the air is around each Wi-Fi chip.
pub fn air(sections: &Sections, problems: &mut Problems) -> Vec<AirReport> {
    let mut air: Vec<AirReport> = Vec::new();
    for section in sections.all("air").take(MAX_LIST) {
        let Some(chip) = radio_name(section.arg) else { continue };
        let percent = |s: &str| s.parse::<f32>().ok().filter(|p| (0.0..=100.0).contains(p));
        let cols: Vec<&str> = section.body.split_whitespace().collect();
        let [own, others, networks] = cols[..] else {
            problems.add("How busy the air is could not be read.");
            continue;
        };
        if !air.iter().any(|a| a.chip == chip) {
            air.push(AirReport {
                chip: chip.to_string(),
                own_pct: percent(own),
                others_pct: percent(others),
                networks: networks.parse().ok(),
            });
        }
    }
    air
}

/// The channels that each Wi-Fi chip can be told to use.
pub fn channels(sections: &Sections, problems: &mut Problems) -> Vec<(String, Vec<u16>)> {
    let mut all: Vec<(String, Vec<u16>)> = Vec::new();
    for section in sections.all("channels").take(MAX_LIST) {
        let Some(chip) = radio_name(section.arg) else { continue };
        let numbers = section.body.split_whitespace().take(MAX_LIST);
        let known = |n: &u16| (1..=177).contains(n);
        let Some(mut channels) = numbers.map(|n| n.parse().ok().filter(known)).collect::<Option<Vec<u16>>>() else {
            problems.add("The channels that a radio offers could not be read.");
            continue;
        };
        channels.sort_unstable();
        channels.dedup();
        if !channels.is_empty() && !all.iter().any(|(c, _)| c == chip) {
            all.push((chip.to_string(), channels));
        }
    }
    all
}

/// `ath0`. A dot marks a VLAN interface, which is not a radio.
pub fn radio_name(raw: &str) -> Option<&str> {
    let name = raw.split_whitespace().next()?;
    (name.len() < 16 && name.bytes().all(|b| b.is_ascii_alphanumeric())).then_some(name)
}

/// Every radio that any section names, in the order of the `@@radio` ones.
pub fn radios(sections: &Sections, problems: &mut Problems) -> Vec<Radio> {
    let mut roles: Vec<(&str, RadioRole, Option<&str>)> = Vec::new();
    for line in sections.first("topology").into_iter().flat_map(|s| s.lines()) {
        let mut fields = line.trim().split(':');
        let role = match fields.next() {
            Some("NORMAL") => RadioRole::Clients,
            Some("BACKHAUL") => RadioRole::Backhaul,
            _ => RadioRole::Unknown,
        };
        let chip = fields.nth(1).and_then(radio_name);
        match fields.next() {
            Some(name) => roles.extend(radio_name(name).map(|name| (name, role, chip))),
            None => problems.add("Some of the router's radio roles could not be read."),
        }
    }

    let mut frequencies = HashMap::new();
    for section in sections.all("radio") {
        let Some(name) = radio_name(section.arg) else { continue };
        let body = section.body.trim();
        let mhz = frequency_mhz(body);
        if mhz.is_none() && !body.is_empty() {
            problems.add("The frequency of a radio could not be read.");
        }
        frequencies.entry(name).or_insert(mhz);
    }

    let named = ["radio", "sta"].into_iter().flat_map(|kind| sections.all(kind)).filter_map(|s| radio_name(s.arg));
    let mut radios: Vec<Radio> = Vec::new();
    for name in named.chain(roles.iter().map(|r| r.0)) {
        if radios.len() < MAX_LIST && !radios.iter().any(|r| r.name == name) {
            let said = roles.iter().find(|r| r.0 == name);
            radios.push(Radio {
                name: name.to_string(),
                role: said.map_or(RadioRole::Unknown, |r| r.1),
                frequency_mhz: frequencies.get(name).copied().flatten(),
                chip: said.and_then(|r| r.2).map(str::to_string),
            });
        }
    }
    if roles.is_empty() && !radios.is_empty() {
        problems.add("The roles of the router's radios are missing, so satellites cannot be told from devices.");
    }
    radios
}

/// `5.24` is 5240 MHz.
fn frequency_mhz(raw: &str) -> Option<u32> {
    let ghz: f64 = raw.split_whitespace().next()?.parse().ok()?;
    (2.0..8.0).contains(&ghz).then_some((ghz * 1000.0).round() as u32)
}
