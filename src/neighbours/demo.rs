//! A made-up street around the fictional network. Nothing is scanned.

use crate::demo::net::{mac, Unit};
use crate::model::*;
use crate::probe::scan::{Network, Scan, Security};
use crate::speedtest::chance;

const OWN: &str = "Fictional Home";

/// Name, main channel, width, middle channel, signal, security.
type Around = (Option<&'static str>, u32, u32, u32, i32, Security);

/// The router's 2.4 GHz channel is the fullest, as in `demo/net.rs`.
const AROUND: [Around; 22] = [
    (Some("Birch Lane 9"), 11, 20, 11, -52, Security::Wpa2),
    (Some("Cafe Corner Guests"), 11, 20, 11, -61, Security::Open),
    (Some("Upstairs Neighbor"), 11, 20, 11, -57, Security::Wpa2Wpa3),
    (Some("Number 14"), 11, 20, 11, -66, Security::Wpa2),
    (None, 11, 20, 11, -70, Security::Wpa2),
    (Some("Printer-Setup"), 11, 20, 11, -78, Security::Open),
    (Some("Garden House"), 11, 40, 9, -74, Security::Wpa2),
    (Some("The Attic"), 9, 20, 9, -81, Security::Wpa),
    (Some("Birch Lane 7"), 6, 20, 6, -63, Security::Wpa2),
    (Some("Yellow Door"), 6, 20, 6, -72, Security::Wpa2Wpa3),
    (Some("Workshop"), 6, 20, 6, -79, Security::Wep),
    (None, 6, 20, 6, -84, Security::Wpa2),
    (Some("Corner Shop"), 1, 20, 1, -76, Security::Wpa2),
    (Some("Number 22"), 1, 20, 1, -85, Security::Wpa2),
    (Some("Birch Lane 9"), 44, 80, 42, -64, Security::Wpa2),
    (Some("Upstairs Neighbor"), 36, 80, 42, -68, Security::Wpa2Wpa3),
    (Some("Office Two"), 48, 40, 46, -83, Security::Enterprise),
    (Some("Number 14"), 100, 80, 106, -75, Security::Wpa2),
    (Some("Yellow Door"), 52, 160, 50, -80, Security::Wpa3),
    (Some("Garden House"), 149, 80, 155, -86, Security::Wpa2),
    (Some("Cafe Corner Guests"), 132, 20, 132, -88, Security::Owe),
    (Some("Birch Lane 7"), 165, 20, 165, -82, Security::Wpa2),
];

/// The same moment always gives the same picture, with the router where
/// `radios` has it.
pub fn made_up(at: Ts, radios: &[RadioView]) -> Scan {
    let on = |band, usual: u32| {
        let radio = radios.iter().find(|r| r.band == Some(band) && r.for_devices);
        radio.and_then(|r| r.channel).map_or(usual, u32::from)
    };
    let (slow, fast) = (on(Band::G24, 11), on(Band::G5, 48));
    let own = |unit: Unit, offset: u8, first: u8, name: Option<&str>, span: (u32, u32, u32), signal_dbm| {
        let base = unit.mac().0;
        let (main, width_mhz, middle) = span;
        Network {
            bssid: mac(first, base[5] + offset),
            name: name.map(String::from),
            mhz: mhz(main),
            width_mhz,
            middle_mhz: mhz(middle),
            signal_dbm,
            security: Security::Wpa2Wpa3,
            stations: name.map(|_| 3 + u32::from(offset)),
            busy_pct: name.map(|_| 24),
        }
    };
    let mut networks = vec![
        own(Unit::Router, 1, 0x06, Some(OWN), (slow, 20, slow), -24),
        own(Unit::Router, 2, 0x06, Some(OWN), (fast, 80, if fast < 52 { 42 } else { 58 }), -31),
        // Between the router and its satellites: it has no name.
        own(Unit::Router, 3, 0x06, None, (157, 80, 155), -33),
        own(Unit::Upstairs, 1, 0x06, Some(OWN), (11, 20, 11), -49),
        own(Unit::Upstairs, 2, 0x06, Some(OWN), (48, 80, 42), -58),
        own(Unit::Garage, 1, 0x06, Some(OWN), (11, 20, 11), -67),
    ];
    for (i, (name, main, width_mhz, middle, dbm, security)) in AROUND.into_iter().enumerate() {
        let drift = |salt: u64| chance(at.div_euclid(600), 40 + salt + i as u64);
        networks.push(Network {
            bssid: mac(0x02, 0x60 + 4 * i as u8),
            name: name.map(String::from),
            mhz: mhz(main),
            width_mhz,
            middle_mhz: mhz(middle),
            signal_dbm: dbm + (drift(0) * 5.0) as i32 - 2,
            security,
            stations: (i % 3 != 0).then(|| (drift(100) * 7.0) as u32),
            busy_pct: (i % 3 != 0).then(|| (8.0 + drift(200) * 40.0) as u32),
        });
    }
    networks.sort_by_key(|n| (-n.signal_dbm, n.bssid.0));
    Scan { on: Some(OWN.into()), networks }
}

/// Of a channel, or of the middle between channels.
fn mhz(channel: u32) -> u32 {
    if channel > 14 {
        5000 + 5 * channel
    } else {
        2407 + 5 * channel
    }
}
