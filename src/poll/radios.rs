//! The router's Wi-Fi chips: what each is for, its channel, and how busy that
//! is.

use crate::model::*;

/// Radios that share a chip share its channel, so they are one here.
pub fn views(poll: &RouterPoll, clients: &[ClientView]) -> Vec<RadioView> {
    let mut chips: Vec<&str> = Vec::new();
    for chip in poll.radios.iter().filter_map(|r| r.chip.as_deref()) {
        if !chips.contains(&chip) {
            chips.push(chip);
        }
    }
    let on: Vec<Option<&str>> = clients
        .iter()
        .filter(|c| c.link == Link::Wifi && c.satellite.is_none())
        .map(|c| {
            // An entry on another radio can outlive the stay there.
            let station = poll.stations.iter().filter(|s| s.mac == c.mac).min_by_key(|s| s.idle_s.unwrap_or(0))?;
            poll.radios.iter().find(|r| r.name == station.radio)?.chip.as_deref()
        })
        .collect();
    let mut views: Vec<RadioView> = chips
        .into_iter()
        .map(|chip| {
            let radios = || poll.radios.iter().filter(move |r| r.chip.as_deref() == Some(chip));
            let mhz = radios().find_map(|r| r.frequency_mhz);
            let air = poll.air.iter().find(|a| a.chip == chip);
            RadioView {
                chip: chip.to_string(),
                band: mhz.map(|mhz| if mhz < 3000 { Band::G24 } else { Band::G5 }),
                channel: mhz.and_then(channel),
                channels: poll.channels.iter().find(|(c, _)| c == chip).map(|(_, all)| all.clone()),
                for_devices: radios().any(|r| r.role == RadioRole::Clients),
                for_satellites: radios().any(|r| r.role == RadioRole::Backhaul),
                own_pct: air.and_then(|a| a.own_pct),
                others_pct: air.and_then(|a| a.others_pct),
                networks: air.and_then(|a| a.networks),
                client_count: on.iter().filter(|c| **c == Some(chip)).count(),
            }
        })
        .collect();
    views.sort_by_key(|r| (r.band.map(|b| b != Band::G24), !r.for_devices, r.chip.clone()));
    views
}

fn channel(mhz: u32) -> Option<u16> {
    let n = match mhz {
        2484 => 14,
        2412..=2472 => (mhz - 2407) / 5,
        5160..=5885 => (mhz - 5000) / 5,
        _ => return None,
    };
    u16::try_from(n).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn channels() {
        for (mhz, n) in [(2412, Some(1)), (2437, Some(6)), (2462, Some(11)), (2484, Some(14)), (2480, None)] {
            assert_eq!(channel(mhz), n, "{mhz}");
        }
        for (mhz, n) in [(5240, Some(48)), (5785, Some(157)), (5745, Some(149)), (3000, None), (9999, None)] {
            assert_eq!(channel(mhz), n, "{mhz}");
        }
    }
}
