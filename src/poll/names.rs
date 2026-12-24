//! What to call things.

use crate::config::Aliases;
use crate::model::*;
use std::collections::HashMap;

/// The names one poll offers, under those of the owner.
pub struct Names<'a> {
    aliases: &'a Aliases,
    satellites: &'a HashMap<Mac, String>,
    devices: HashMap<Mac, &'a DeviceReport>,
    leases: HashMap<Mac, &'a Lease>,
}

pub struct Known {
    pub name: String,
    pub source: NameSource,
    pub ip: Option<String>,
    pub model: Option<String>,
    pub kind: Option<String>,
}

impl<'a> Names<'a> {
    pub fn new(aliases: &'a Aliases, satellites: &'a HashMap<Mac, String>, poll: &'a RouterPoll) -> Self {
        Self {
            aliases,
            satellites,
            devices: poll.devices.iter().map(|d| (d.mac, d)).collect(),
            leases: poll.leases.iter().map(|l| (l.mac, l)).collect(),
        }
    }

    pub fn client(&self, mac: &Mac) -> Known {
        let device = self.devices.get(mac);
        let lease = self.leases.get(mac);
        let (name, source) = if let Some(alias) = text(self.aliases.get(mac)) {
            (alias, NameSource::Alias)
        } else if let Some(name) = device.and_then(|d| text(d.name.as_ref())) {
            (name, NameSource::Router)
        } else if let Some(name) = lease.and_then(|l| text(l.name.as_ref())) {
            (name, NameSource::Dhcp)
        } else {
            (mac.to_string(), NameSource::Mac)
        };
        Known {
            name,
            source,
            ip: lease.map(|l| l.ip.clone()).or_else(|| device?.ip.clone()),
            model: device.and_then(|d| text(d.model.as_ref())),
            kind: device.and_then(|d| text(d.kind.as_ref())),
        }
    }

    /// `None`: nobody has named it.
    pub fn satellite(&self, report: &SatelliteReport) -> Option<String> {
        let own_name = || {
            let name = text(self.devices.get(&report.mac)?.name.as_ref())?;
            let just_the_model = report.model.as_ref().is_some_and(|m| m.trim().eq_ignore_ascii_case(&name));
            (!just_the_model).then_some(name)
        };
        text(self.satellites.get(&report.mac)).or_else(|| text(self.aliases.get(&report.mac))).or_else(own_name)
    }
}

fn text(raw: Option<&String>) -> Option<String> {
    let s = raw?.trim();
    (!s.is_empty() && !s.eq_ignore_ascii_case("unknown")).then(|| s.to_string())
}
