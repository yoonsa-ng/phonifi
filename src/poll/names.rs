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
    pub hostname: Option<String>,
    pub ip: Option<String>,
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
        let own = device
            .and_then(|d| text(d.name.as_ref()))
            .map(|name| (name, NameSource::Router))
            .or_else(|| Some((text(lease?.name.as_ref())?, NameSource::Dhcp)));
        let hostname = own.as_ref().map(|(name, _)| name.clone());
        let alias = text(self.aliases.get(mac)).map(|name| (name, NameSource::Alias));
        let (name, source) = alias.or(own).unwrap_or_else(|| (mac.to_string(), NameSource::Mac));
        Known { name, source, hostname, ip: lease.map(|l| l.ip.clone()).or_else(|| device?.ip.clone()) }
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

/// "localhost" is what a device says that was never given a name.
fn text(raw: Option<&String>) -> Option<String> {
    let s = raw?.trim();
    (!["", "unknown", "localhost"].iter().any(|n| s.eq_ignore_ascii_case(n))).then(|| s.to_string())
}
