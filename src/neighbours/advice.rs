//! Which channel is the quietest on 2.4 GHz.
//!
//! Only three channels there do not overlap: 1, 6 and 11. On 5 GHz there is
//! room for everybody, and what counts there is how busy a channel is, which
//! the router measures better.

use super::Shown;
use crate::model::{Band, RadioView};
use serde::Serialize;

const CANDIDATES: [u32; 3] = [1, 6, 11];
/// Another channel must have this much less on it to be worth the trouble.
const CLEARLY: f64 = 0.3;
/// Less overlap than this, in MHz, disturbs nobody.
const TOUCHES: u32 = 5;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Advice {
    /// Where the router is now.
    pub present: Option<u32>,
    /// Where it should be. The same if nothing is clearly better.
    pub best: u32,
    pub text: String,
}

/// What other people have on one channel.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Load {
    channel: u32,
    networks: usize,
    loudest_dbm: Option<i32>,
    /// Each network by its loudness and by how much of the channel it covers.
    weight: f64,
}

/// `None`: nothing was heard on 2.4 GHz at all, not even the own network.
pub fn advice(networks: &[Shown], radios: &[RadioView]) -> Option<Advice> {
    let here: Vec<&Shown> = networks.iter().filter(|n| n.band == "2.4").collect();
    let own = here.iter().filter(|n| n.own).max_by_key(|n| n.network.signal_dbm).map(|n| n.channel);
    let radio = radios.iter().find(|r| r.band == Some(Band::G24) && r.for_devices).and_then(|r| r.channel);
    let present = radio.map(u32::from).or(own);
    if here.is_empty() {
        return None;
    }
    let others: Vec<&Shown> = here.into_iter().filter(|n| !n.own).collect();
    let loads = CANDIDATES.map(|c| load(c, &others));
    let best = loads.into_iter().min_by(|a, b| a.weight.total_cmp(&b.weight))?;
    let Some(present) = present else {
        let text = format!("Of the channels 1, 6 and 11 on 2.4 GHz, channel {} is the quietest here.", best.channel);
        return Some(Advice { present: None, best: best.channel, text });
    };
    let now = load(present, &others);
    if best.channel == present || best.weight >= now.weight * (1.0 - CLEARLY) {
        let place = format!("On 2.4 GHz the router is on channel {present}.");
        let text = match best.channel == present {
            true => format!("{place} Of the channels 1, 6 and 11, that is the quietest one here."),
            false => format!("{place} None of the channels 1, 6 and 11 is clearly quieter here."),
        };
        return Some(Advice { present: Some(present), best: present, text });
    }
    let loudest = match (best.loudest_dbm, now.loudest_dbm) {
        (Some(there), Some(here)) if there < here => format!(", and the loudest is weaker ({there} dBm, not {here})"),
        _ => String::new(),
    };
    let text = format!(
        "On 2.4 GHz, channel {} would be quieter than channel {present}, where the router is now: {} it, against {}{loudest}.",
        best.channel,
        match best.networks {
            0 => "no other network reaches into".into(),
            1 => "1 other network reaches into".into(),
            n => format!("{n} other networks reach into"),
        },
        now.networks,
    );
    Some(Advice { present: Some(present), best: best.channel, text: text.replace('-', "\u{2212}") })
}

fn load(channel: u32, others: &[&Shown]) -> Load {
    let middle = if channel == 14 { 2484 } else { 2407 + 5 * channel };
    let mut load = Load { channel, networks: 0, loudest_dbm: None, weight: 0.0 };
    for n in others.iter().map(|n| &n.network) {
        let (from, to) = (n.middle_mhz - n.width_mhz / 2, n.middle_mhz + n.width_mhz / 2);
        let shared = to.min(middle + 10).saturating_sub(from.max(middle - 10));
        if shared < TOUCHES {
            continue;
        }
        // From hardly there to in the next room.
        let loud = ((f64::from(n.signal_dbm) + 95.0) / 45.0).clamp(0.05, 1.0);
        load.weight += loud * f64::from(shared) / 20.0;
        load.networks += 1;
        load.loudest_dbm = load.loudest_dbm.max(Some(n.signal_dbm));
    }
    load
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Mac;
    use crate::probe::scan::{Network, Security};

    fn network(channel: u32, signal_dbm: i32, own: bool) -> Shown {
        let mhz = 2407 + 5 * channel;
        Shown {
            network: Network {
                bssid: Mac([2, 0, 0x5e, 0, 0x53, 0x60]),
                name: None,
                mhz,
                width_mhz: 20,
                middle_mhz: mhz,
                signal_dbm,
                security: Security::Wpa2,
                stations: None,
                busy_pct: None,
            },
            band: "2.4",
            channel,
            own,
        }
    }

    fn radio(channel: u16) -> Vec<RadioView> {
        vec![RadioView {
            chip: "wifi1".into(),
            band: Some(Band::G24),
            channel: Some(channel),
            for_devices: true,
            for_satellites: false,
            own_pct: None,
            others_pct: None,
            networks: None,
            client_count: 0,
        }]
    }

    #[test]
    fn a_quieter_channel() {
        let all = [
            network(11, -20, true),
            network(11, -50, false),
            network(11, -60, false),
            network(9, -70, false),
            network(6, -55, false),
            network(1, -80, false),
        ];
        let a = advice(&all, &radio(11)).unwrap();
        assert_eq!((a.present, a.best), (Some(11), 1));
        assert_eq!(
            a.text,
            "On 2.4 GHz, channel 1 would be quieter than channel 11, where the router is now: 1 other network reaches \
             into it, against 3, and the loudest is weaker (\u{2212}80 dBm, not \u{2212}50)."
        );
        // Without the router's word, the own network says where it is.
        assert_eq!(advice(&all, &[]).unwrap(), a);
        let empty = [network(11, -20, true), network(11, -50, false)];
        assert!(advice(&empty, &radio(11)).unwrap().text.contains("no other network reaches into it, against 1."));
    }

    #[test]
    fn staying_where_it_is() {
        let all = [network(6, -80, false), network(1, -50, false), network(11, -50, false)];
        let a = advice(&all, &radio(6)).unwrap();
        assert_eq!((a.present, a.best), (Some(6), 6));
        assert!(a.text.contains("that is the quietest one"), "{}", a.text);
        // A little quieter is not worth it.
        let all = [network(6, -60, false), network(1, -62, false), network(11, -50, false)];
        let a = advice(&all, &radio(6)).unwrap();
        assert!(a.best == 6 && a.text.contains("clearly quieter"), "{a:?}");
        assert!(!a.text.contains('-') && advice(&[], &radio(6)).is_none());
        // Own networks do not count against a channel.
        let own = [network(6, -20, true), network(1, -80, false)];
        assert_eq!(advice(&own, &radio(6)).unwrap().best, 6);
    }

    #[test]
    fn between_the_three() {
        // On channel 3 it hears those on 1 and on 6.
        let all = [network(1, -50, false), network(6, -50, false), network(11, -85, false)];
        assert_eq!(advice(&all, &radio(3)).unwrap().best, 11);
        assert_eq!(load(3, &all.iter().collect::<Vec<_>>()).networks, 2);
        // Nobody knows where the router is.
        let a = advice(&all, &[]).unwrap();
        assert_eq!((a.present, a.best), (None, 11));
    }

    #[test]
    fn wide_networks_cover_more() {
        let mut wide = network(1, -50, false);
        (wide.network.width_mhz, wide.network.middle_mhz) = (40, 2422);
        let networks = |c| load(c, &[&wide]).networks;
        assert_eq!((networks(1), networks(6), networks(11), networks(14)), (1, 1, 0, 0));
    }
}
