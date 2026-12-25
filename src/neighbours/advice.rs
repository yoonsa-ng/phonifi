//! Which channels are the quietest for the router's own Wi-Fi.
//!
//! On 2.4 GHz only three channels do not overlap: 1, 6 and 11. On 5 GHz the
//! router sends 80 MHz wide, which is four channels at once, so there a whole
//! block of four is one place. The link to the satellites is the router's own
//! business: nothing is ever proposed for it.

use super::Shown;
use crate::model::{Band, Mac, RadioView};
use serde::Serialize;
use std::collections::HashMap;

const CANDIDATES: [u16; 3] = [1, 6, 11];
/// The first channel of each block on 5 GHz.
const BLOCKS: [u16; 6] = [36, 52, 100, 116, 132, 149];
/// Another place must have this much less on it to be worth the trouble.
const CLEARLY: f64 = 0.3;
/// And at least so much less: a network that is hardly there is no reason to
/// make everybody reconnect.
const WORTH: f64 = 0.15;
/// Less overlap than this, in MHz, disturbs nobody.
const TOUCHES: u32 = 5;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Advice {
    pub band: Band,
    /// Where the router is now.
    pub present: Option<u16>,
    /// Where it should be. The same if nothing is clearly better.
    pub best: u16,
    pub text: String,
    /// The router would have to make way for radar there.
    pub radar: bool,
    /// What was compared, the router's present place included.
    pub places: Vec<Load>,
}

/// What others have in one place.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Load {
    /// Where the router's main channel would be.
    pub channel: u16,
    /// All that it would take up.
    pub first: u16,
    pub last: u16,
    /// Other people's.
    pub networks: usize,
    pub loudest_dbm: Option<i32>,
    /// The owner's satellites. They have channels of their own, and would have
    /// to share this one with the router.
    pub satellites: usize,
    /// Each network by its loudness and by how much of the place it covers.
    /// 1 is a neighbour in the next room who covers all of it.
    pub score: f64,
}

/// Whether a router has to listen for radar there, and make way for it.
pub fn has_radar(channel: u16) -> bool {
    (52..=144).contains(&channel)
}

/// `radar`: whether the owner allows such channels.
pub fn plan(networks: &[Shown], radios: &[RadioView], radar: bool) -> Vec<Advice> {
    [on_2g(networks, radios), on_5g(networks, radios, radar)].into_iter().flatten().collect()
}

/// `None`: nothing was heard on 2.4 GHz at all, not even the own network.
pub fn on_2g(networks: &[Shown], radios: &[RadioView]) -> Option<Advice> {
    let here: Vec<&Shown> = networks.iter().filter(|n| n.band == "2.4").collect();
    let own = here.iter().filter(|n| n.own && n.satellite.is_none()).max_by_key(|n| n.network.signal_dbm);
    let radio = radios.iter().find(|r| r.band == Some(Band::G24) && r.for_devices);
    let present = radio.and_then(|r| r.channel).or(own.and_then(|n| u16::try_from(n.channel).ok()));
    if here.is_empty() {
        return None;
    }
    let offered = |c: &u16| radio.and_then(|r| r.channels.as_ref()).is_none_or(|all| all.contains(c));
    let places: Vec<Load> = CANDIDATES.into_iter().filter(offered).map(|c| load(c, (c, c), &here)).collect();
    let Some(present) = present else {
        let best = quietest(&places)?.channel;
        let text = format!("Of the channels 1, 6 and 11 on 2.4 GHz, channel {best} is the quietest here.");
        return Some(Advice { band: Band::G24, present: None, best, text, radar: false, places });
    };
    let now = load(present, (present, present), &here);
    let place = format!("On 2.4 GHz the router is on channel {present}.");
    let stay = match quietest(&places).is_some_and(|best| best.channel == present) {
        true => format!("{place} Of the channels 1, 6 and 11, that is the quietest one here."),
        false => format!("{place} None of the channels 1, 6 and 11 is clearly quieter here."),
    };
    Some(decide(Band::G24, now, places, stay))
}

/// `None`: nothing was heard on 5 GHz, or the router does not say where it is.
fn on_5g(networks: &[Shown], radios: &[RadioView], radar: bool) -> Option<Advice> {
    let here: Vec<&Shown> = networks.iter().filter(|n| n.band == "5").collect();
    let radio = radios.iter().find(|r| r.band == Some(Band::G5) && r.for_devices && !r.for_satellites)?;
    let present = radio.channel?;
    if here.is_empty() {
        return None;
    }
    let block = |c: u16| BLOCKS.into_iter().find(|first| (*first..=first + 12).contains(&c));
    let home = block(present);
    let now = load(present, home.map_or((present, present), |first| (first, first + 12)), &here);
    let place = format!("On 5 GHz the router is on channel {present}.");
    let own = |n: &&&Shown| n.own && n.satellite.is_none() && n.channel == u32::from(present);
    if here.iter().find(own).is_some_and(|n| n.network.width_mhz > 80) {
        let stay = format!("{place} It sends 160 MHz wide there, which leaves nothing to choose from.");
        return Some(decide(Band::G5, now, vec![], stay));
    }
    // A radio keeps to its own part of the band. Without the router's word,
    // that is the part it is in.
    let offers = |c: u16| match &radio.channels {
        Some(all) => all.contains(&c),
        None => (c <= 64) == (present <= 64),
    };
    // The main channel keeps its position in the block.
    let position = home.map_or(0, |first| present - first);
    let target = |first: u16| {
        let all = [first + position, first, first + 4, first + 8, first + 12];
        all.into_iter().find(|c| offers(*c))
    };
    let others: Vec<(u16, u16)> =
        BLOCKS.into_iter().filter(|b| Some(*b) != home).filter_map(|b| Some((b, target(b)?))).collect();
    let (allowed, not_allowed): (Vec<_>, Vec<_>) = others.into_iter().partition(|(b, _)| radar || !has_radar(*b));
    let places: Vec<Load> = allowed.into_iter().map(|(b, c)| load(c, (b, b + 12), &here)).collect();
    let stay = match (places.is_empty(), not_allowed.is_empty()) {
        (false, _) => format!("{place} Nothing else that it offers is clearly quieter here."),
        (true, true) => format!("{place} It offers nothing else to choose from."),
        (true, false) => format!(
            "{place} It sends on channels {} to {} at once. The others that it offers have to make way for radar, which \
             Phoniquiti's settings do not allow.",
            now.first, now.last
        ),
    };
    Some(decide(Band::G5, now, places, stay))
}

fn quietest(places: &[Load]) -> Option<&Load> {
    places.iter().min_by(|a, b| a.score.total_cmp(&b.score))
}

/// `stay`: what to say if it is best where it is.
fn decide(band: Band, now: Load, mut places: Vec<Load>, stay: String) -> Advice {
    let present = Some(now.channel);
    let better = |best: &&Load| best.score < now.score * (1.0 - CLEARLY) && best.score <= now.score - WORTH;
    let best = quietest(&places).filter(better).cloned();
    if !places.iter().any(|p| p.first == now.first) {
        places.push(now.clone());
        places.sort_by_key(|p| p.first);
    }
    let Some(best) = best else {
        return Advice { band, present, best: now.channel, text: stay, radar: false, places };
    };
    let loudest = match (best.loudest_dbm, now.loudest_dbm) {
        (Some(there), Some(here)) if there < here => {
            format!(", and the loudest is weaker (\u{2212}{} dBm, not \u{2212}{})", there.abs(), here.abs())
        }
        _ => String::new(),
    };
    let (verb, against) = (if best.networks + best.satellites > 1 { "reach" } else { "reaches" }, company(&now, ""));
    let text = format!(
        "On {band}, {} would be quieter than {}, where the router is now: {} {verb} into {}, against {against}{loudest}.",
        best.called(),
        now.called(),
        company(&best, if best.networks == 1 { " other network" } else { " other networks" }),
        if best.first == best.last { "it" } else { "them" },
    );
    Advice { band, present, best: best.channel, text, radar: has_radar(best.channel), places }
}

impl Load {
    fn called(&self) -> String {
        match self.first == self.last {
            true => format!("channel {}", self.channel),
            false => format!("channels {} to {}", self.first, self.last),
        }
    }
}

/// "3 other networks and one of your satellites"
fn company(l: &Load, networks: &str) -> String {
    let satellites = match l.satellites {
        0 => None,
        1 => Some("one of your satellites".to_string()),
        n => Some(format!("{n} of your satellites")),
    };
    match (l.networks, satellites) {
        (0, Some(s)) => s,
        (0, None) if !networks.is_empty() => "no other network".into(),
        (n, None) => format!("{n}{networks}"),
        (n, Some(s)) => format!("{n}{networks} and {s}"),
    }
}

/// `span`: the first and the last channel that the router would take up.
fn load(channel: u16, (first, last): (u16, u16), here: &[&Shown]) -> Load {
    let mhz = |c: u16| match c {
        14 => 2484,
        1..=13 => 2407 + 5 * u32::from(c),
        _ => 5000 + 5 * u32::from(c),
    };
    let (low, high) = (mhz(first) - 10, mhz(last) + 10);
    let mut load = Load { channel, first, last, networks: 0, loudest_dbm: None, satellites: 0, score: 0.0 };
    // A satellite sends out several networks and is still one radio.
    let mut satellites: HashMap<Mac, f64> = HashMap::new();
    for n in here.iter().filter(|n| !n.own || n.satellite.is_some()) {
        let (from, to) =
            (n.network.middle_mhz - n.network.width_mhz / 2, n.network.middle_mhz + n.network.width_mhz / 2);
        let shared = to.min(high).saturating_sub(from.max(low));
        if shared < TOUCHES {
            continue;
        }
        // From hardly there to in the next room.
        let loud = ((f64::from(n.network.signal_dbm) + 95.0) / 45.0).clamp(0.05, 1.0);
        let weight = loud * f64::from(shared) / f64::from(high - low);
        if let Some(mac) = n.satellite {
            let loudest = satellites.entry(mac).or_default();
            *loudest = loudest.max(weight);
        } else {
            load.score += weight;
            load.networks += 1;
            load.loudest_dbm = load.loudest_dbm.max(Some(n.network.signal_dbm));
        }
    }
    load.satellites = satellites.len();
    load.score += satellites.values().sum::<f64>();
    load.score = (load.score * 100.0).round() / 100.0;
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
            satellite: None,
        }
    }

    /// 80 MHz wide, around `middle`.
    fn wide(channel: u32, middle: u32, signal_dbm: i32, own: bool) -> Shown {
        let mut n = network(channel, signal_dbm, own);
        n.band = "5";
        (n.network.mhz, n.network.width_mhz, n.network.middle_mhz) = (5000 + 5 * channel, 80, 5000 + 5 * middle);
        n
    }

    fn of_satellite(last: u8, n: Shown) -> Shown {
        Shown { own: true, satellite: Some(Mac([0, 0, 0x5e, 0, 0x53, last])), ..n }
    }

    fn radio(channel: u16) -> Vec<RadioView> {
        let band = if channel > 14 { Band::G5 } else { Band::G24 };
        vec![RadioView {
            chip: "wifi1".into(),
            band: Some(band),
            channel: Some(channel),
            channels: None,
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
        let a = on_2g(&all, &radio(11)).unwrap();
        assert_eq!((a.present, a.best), (Some(11), 1));
        assert_eq!(
            a.text,
            "On 2.4 GHz, channel 1 would be quieter than channel 11, where the router is now: 1 other network reaches \
             into it, against 3, and the loudest is weaker (\u{2212}80 dBm, not \u{2212}50)."
        );
        // Without the router's word, the own network says where it is.
        assert_eq!(on_2g(&all, &[]).unwrap(), a);
        let empty = [network(11, -20, true), network(11, -50, false)];
        assert!(on_2g(&empty, &radio(11)).unwrap().text.contains("no other network reaches into it, against 1."));
    }

    #[test]
    fn staying_where_it_is() {
        let all = [network(6, -80, false), network(1, -50, false), network(11, -50, false)];
        let a = on_2g(&all, &radio(6)).unwrap();
        assert_eq!((a.present, a.best), (Some(6), 6));
        assert!(a.text.contains("that is the quietest one"), "{}", a.text);
        // A little quieter is not worth it.
        let all = [network(6, -60, false), network(1, -62, false), network(11, -50, false)];
        let a = on_2g(&all, &radio(6)).unwrap();
        assert!(a.best == 6 && a.text.contains("clearly quieter"), "{a:?}");
        assert!(!a.text.contains('-') && on_2g(&[], &radio(6)).is_none());
        // Own networks do not count against a channel.
        let own = [network(6, -20, true), network(1, -80, false)];
        assert_eq!(on_2g(&own, &radio(6)).unwrap().best, 6);
    }

    #[test]
    fn between_the_three() {
        // On channel 3 it hears those on 1 and on 6.
        let all = [network(1, -50, false), network(6, -50, false), network(11, -85, false)];
        assert_eq!(on_2g(&all, &radio(3)).unwrap().best, 11);
        assert_eq!(load(3, (3, 3), &all.iter().collect::<Vec<_>>()).networks, 2);
        // Nobody knows where the router is.
        let a = on_2g(&all, &[]).unwrap();
        assert_eq!((a.present, a.best), (None, 11));
    }

    #[test]
    fn wide_networks_cover_more() {
        let mut wide = network(1, -50, false);
        (wide.network.width_mhz, wide.network.middle_mhz) = (40, 2422);
        let networks = |c| load(c, (c, c), &[&wide]).networks;
        assert_eq!((networks(1), networks(6), networks(11), networks(14)), (1, 1, 0, 0));
    }

    #[test]
    fn hardly_there_is_no_reason_to_move() {
        let a = on_2g(&[network(6, -92, false)], &radio(6)).unwrap();
        assert!(a.best == 6 && a.text.contains("clearly quieter"), "{a:?}");
    }

    #[test]
    fn only_what_the_radio_offers() {
        let all = [network(6, -50, false), network(1, -80, false)];
        assert_eq!(on_2g(&all, &radio(6)).unwrap().best, 11);
        let mut radios = radio(6);
        radios[0].channels = Some(vec![1, 6]);
        assert_eq!(on_2g(&all, &radios).unwrap().best, 1);
        // Between the three: what is compared includes where it is.
        let a = on_2g(&all, &radio(3)).unwrap();
        assert_eq!(a.places.iter().map(|p| p.channel).collect::<Vec<_>>(), [1, 3, 6, 11]);
    }

    /// The router would have to share the channel with its own satellite.
    #[test]
    fn satellites_are_company() {
        let neighbours = [network(6, -50, false), network(6, -55, false), network(1, -70, false)];
        assert_eq!(on_2g(&neighbours, &radio(6)).unwrap().best, 11);
        let near = |c| of_satellite(0x10, network(c, -50, false));
        let mut all = neighbours.to_vec();
        // Its second network on the same radio does not count again.
        all.extend([near(11), near(11), network(6, -20, true)]);
        let a = on_2g(&all, &radio(6)).unwrap();
        assert_eq!((a.best, a.places[2].satellites, a.places[2].networks, a.places[2].score), (1, 1, 0, 1.0));
        all.push(near(6));
        let text = on_2g(&all, &radio(6)).unwrap().text;
        assert!(text.contains("1 other network reaches into it, against 2 and one of your satellites, and"), "{text}");
    }

    #[test]
    fn four_channels_are_one_place() {
        let all =
            [wide(36, 42, -50, false), wide(44, 42, -60, false), wide(60, 58, -80, false), wide(48, 42, -30, true)];
        // Radar is not allowed, so there is nothing to choose from.
        let a = on_5g(&all, &radio(48), false).unwrap();
        assert_eq!((a.present, a.best, a.radar, a.places.len()), (Some(48), 48, false, 1));
        assert!(a.text.contains("channels 36 to 48 at once") && a.text.contains("radar"), "{}", a.text);
        let a = on_5g(&all, &radio(48), true).unwrap();
        assert_eq!((a.best, a.radar), (64, true));
        assert_eq!(
            a.text,
            "On 5 GHz, channels 52 to 64 would be quieter than channels 36 to 48, where the router is now: 1 other \
             network reaches into them, against 2, and the loudest is weaker (\u{2212}80 dBm, not \u{2212}50)."
        );
        // From there back again, with radar or without.
        let crowded = [wide(60, 58, -50, false), wide(36, 42, -80, false)];
        for radar in [true, false] {
            assert_eq!(on_5g(&crowded, &radio(52), radar).unwrap().best, 36);
        }
        // It is not driven away from where nobody is.
        assert_eq!(on_5g(&[wide(36, 42, -80, false)], &radio(52), false).unwrap().best, 52);
    }

    #[test]
    fn a_radio_keeps_to_its_part_of_the_band() {
        let all = [wide(149, 155, -50, false), wide(36, 42, -50, false)];
        let first = |radios: &[RadioView]| -> Vec<u16> {
            on_5g(&all, radios, true).unwrap().places.iter().map(|p| p.first).collect()
        };
        assert_eq!(first(&radio(48)), [36, 52]);
        assert_eq!(first(&radio(157)), [100, 116, 132, 149]);
        // Unless the router says what it offers.
        let mut radios = radio(48);
        radios[0].channels = Some(vec![36, 40, 44, 48, 149, 153]);
        let a = on_5g(&all, &radios, false).unwrap();
        // 161 would be the same position, but it is not offered.
        assert_eq!(a.places.iter().map(|p| p.channel).collect::<Vec<_>>(), [48, 149]);
        radios[0].channels = Some(vec![36, 40, 44, 48]);
        assert!(on_5g(&all, &radios, true).unwrap().text.contains("nothing else to choose from"));
    }

    #[test]
    fn nothing_for_the_link_to_the_satellites() {
        let all = [wide(157, 155, -50, false), wide(36, 42, -80, false)];
        let mut radios = radio(157);
        (radios[0].for_devices, radios[0].for_satellites) = (false, true);
        assert!(plan(&all, &radios, true).is_empty());
        radios[0].for_devices = true;
        assert!(plan(&all, &radios, true).is_empty());
        // Nor without the router's word, nor if this computer hears nothing there.
        assert!(plan(&all, &[], true).is_empty() && plan(&[], &radio(48), true).is_empty());
    }

    #[test]
    fn very_wide_ones_stay() {
        let mut own = wide(48, 50, -30, true);
        own.network.width_mhz = 160;
        let a = on_5g(&[own, wide(36, 42, -50, false)], &radio(48), true).unwrap();
        assert!(a.best == 48 && a.text.contains("160 MHz"), "{a:?}");
    }
}
