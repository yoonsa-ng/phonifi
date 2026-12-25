//! The router's jacks, radios and traffic, and how long devices stay.

mod poll_support;

use phoniquiti::history::{History, MemoryHistory};
use phoniquiti::model::*;
use phoniquiti::store::Store;
use poll_support::*;
use std::path::Path;
use std::sync::Arc;

const DESK: Mac = unit(0x42);

fn port(port: u8, link_mbps: Option<u32>, rx_bytes: u64, tx_bytes: u64) -> PortReport {
    PortReport { port, internet: port == 1, link_mbps, rx_bytes, tx_bytes }
}

/// The network after a poll in which the router's clock shows `clock_s` and
/// its internet jack has counted this much.
fn traffic(w: &mut World, clock_s: f64, rx: u64, tx: u64) -> (Option<f32>, Option<f32>) {
    w.poll.system.clock_s = Some(clock_s);
    w.poll.ports = vec![port(1, Some(2500), rx, tx), port(3, Some(1000), 0, 0)];
    let r = w.step().router;
    assert_eq!((r.ports[0].from_mbps, r.ports[0].to_mbps), (r.down_mbps, r.up_mbps));
    (r.down_mbps, r.up_mbps)
}

#[test]
fn traffic_by_the_routers_own_clock() {
    let mut w = World::new();
    assert_eq!(traffic(&mut w, 1000.0, 5_000_000, 100_000), (None, None), "nothing to compare with");
    // Eight seconds, not the ten between the polls.
    assert_eq!(traffic(&mut w, 1008.0, 15_000_000, 1_100_000), (Some(10.0), Some(1.0)));
    assert_eq!(traffic(&mut w, 1018.0, 15_000_000, 1_100_000), (Some(0.0), Some(0.0)));
    // The router restarted, and its counters with it.
    assert_eq!(traffic(&mut w, 60.0, 1000, 1000), (None, None));
    assert_eq!(traffic(&mut w, 70.0, 1_251_000, 1000), (Some(1.0), Some(0.0)));
    // Too long ago to say anything about now.
    assert_eq!(traffic(&mut w, 4000.0, 9_000_000, 9000), (None, None));
}

/// By the counter of its jack, unless somebody else is on it too.
#[test]
fn traffic_of_a_wired_device() {
    let mut w = World::new();
    w.poll.devices = vec![device(DESK, "DESK-PC", Link::Wired, ROUTER)];
    w.poll.jacks = vec![(DESK, 3)];
    let step = |w: &mut World, i: u64| {
        w.poll.system.clock_s = Some(1000.0 + i as f64 * 10.0);
        w.poll.ports = vec![port(3, Some(1000), i * 1_250_000, i * 12_500_000)];
        let s = w.step();
        let c = s.clients.iter().find(|c| c.mac == DESK).unwrap();
        (c.to_mbps, c.from_mbps, c.tx_bytes)
    };
    assert_eq!(step(&mut w, 0), (None, None, None));
    assert_eq!(step(&mut w, 1), (Some(10.0), Some(1.0), None));
    // A switch, and a second device behind it.
    w.poll.devices.push(device(unit(0x43), "TV", Link::Wired, ROUTER));
    w.poll.jacks.push((unit(0x43), 3));
    assert_eq!(step(&mut w, 2), (None, None, None));
    w.until(T0 + 600);
    let slots = w.memory().slots.clone();
    let desk = slots.iter().find(|s| s.mac == DESK).unwrap();
    assert_eq!((desk.link, desk.port), (Some(Link::Wired), Some(3)));
    assert_eq!((desk.tx_bytes, desk.rx_bytes), (Some(12_500_000), Some(1_250_000)));
}

#[test]
fn a_cable_is_as_fast_as_its_jack() {
    let mut w = World::new();
    w.poll.devices = vec![device(DESK, "DESK-PC", Link::Wired, ROUTER), device(unit(0x43), "TV", Link::Wired, ROUTER)];
    w.poll.ports = vec![port(3, Some(1000), 0, 0), port(4, None, 0, 0)];
    w.poll.jacks = vec![(DESK, 3), (unit(0x44), 4)];
    let s = w.step();
    let of = |s: &Snapshot, name: &str| {
        let c = s.clients.iter().find(|c| c.name == name).unwrap();
        (c.port, c.tx_mbps, c.rx_mbps)
    };
    assert_eq!(of(&s, "DESK-PC"), (Some(3), Some(1000), Some(1000)));
    assert_eq!(of(&s, "TV"), (None, None, None));
    // A router script from before 0.0.0.6 says neither.
    (w.poll.ports, w.poll.jacks) = (vec![], vec![]);
    let s = w.step();
    assert_eq!(of(&s, "DESK-PC"), (None, None, None));
    assert!(s.router.ports.is_empty() && s.freshness.problems.is_empty());
}

#[test]
fn what_is_switched_off_at_the_router() {
    let mut w = World::new();
    let of = |s: &Snapshot| (s.router.lights, s.router.ports_off.clone(), s.router.kept_out.clone());
    assert_eq!(of(&w.step()), (None, None, None), "the script is too old");
    w.poll.switches = Some(Switches { lights: Some(false), ports_off: vec![3], blocked: Some(vec![DESK]) });
    let off = (Some(false), Some(vec![3]), Some(vec![DESK]));
    assert_eq!(of(&w.step()), off);
    // A poll that was cut off before it came to that says nothing new.
    (w.poll.switches, w.poll.complete) = (None, false);
    assert_eq!(of(&w.step()), off);
    (w.poll.switches, w.poll.complete) = (Some(Switches::default()), true);
    assert_eq!(of(&w.step()), (None, Some(vec![]), None));
}

#[test]
fn radios_that_share_a_chip_are_one() {
    let mut w = World::new();
    let on = |name, role, mhz, chip: &str| Radio { chip: Some(chip.into()), ..radio(name, role, mhz) };
    w.poll.radios = vec![
        on("ath0", RadioRole::Clients, 5240, "wifi0"),
        on("ath1", RadioRole::Clients, 2437, "wifi1"),
        on("ath11", RadioRole::Backhaul, 2437, "wifi1"),
        on("ath2", RadioRole::Backhaul, 5785, "wifi2"),
    ];
    w.poll.stations.extend([station("ath0", phone(0x31)), station("ath0", phone(0x32)), station("ath1", phone(0x33))]);
    w.poll.air =
        vec![AirReport { chip: "wifi1".into(), own_pct: Some(10.0), others_pct: Some(25.0), networks: Some(51) }];
    let r = w.step().router.radios;
    let short: Vec<_> = r
        .iter()
        .map(|r| (r.chip.as_str(), r.channel, r.for_devices, r.for_satellites, r.client_count, r.others_pct))
        .collect();
    let want = [
        ("wifi1", Some(6), true, true, 1, Some(25.0)),
        ("wifi0", Some(48), true, false, 2, None),
        ("wifi2", Some(157), false, true, 0, None),
    ];
    assert_eq!(short, want);
}

#[test]
fn a_minute_of_the_router() {
    let mut w = World::new();
    w.until(T0 + 60);
    assert!(w.memory().router.is_empty(), "the old script has nothing to save");
    for i in 0..6 {
        w.poll.system.temperature_c = Some(60.0 + i as f32);
        traffic(&mut w, 1000.0 + i as f64 * 10.0, i * 12_500_000, 0);
    }
    w.until(T0 + 190);
    let m = w.memory().router[0].clone();
    // Its first poll was in the next minute already.
    assert_eq!((m.ts, m.temperature_c), (T0 + 60, Some(62.0)));
    assert_eq!(m.down, Some(MinAvgMax { min: 10.0, avg: 10.0, max: 10.0 }));
}

#[test]
fn five_minutes_of_a_device() {
    let mut w = World::new();
    let phone_at = |w: &mut World, dbm, connected_s, bytes| {
        w.poll.stations.truncate(1);
        w.poll.stations.push(Station {
            rssi_dbm: Some(dbm),
            connected_s: Some(connected_s),
            tx_bytes: Some(bytes),
            rx_bytes: Some(bytes / 10),
            ..station("ath0", phone(0x31))
        });
        let c = w.step().clients[0].clone();
        c.to_mbps.zip(c.from_mbps)
    };
    assert_eq!(phone_at(&mut w, -50, 1000, 70_000), None);
    assert_eq!(phone_at(&mut w, -60, 1010, 90_000), Some((0.016, 0.0016)));
    // It reconnected: the counters begin again.
    phone_at(&mut w, -70, 3, 5000);
    w.poll.stations.truncate(1);
    assert!(w.memory().slots.is_empty());
    w.until(T0 + 600);
    let slots = w.memory().slots.clone();
    assert_eq!(slots.len(), 1, "{slots:?}");
    let s = &slots[0];
    assert_eq!((s.ts, s.mac, s.satellite), (T0, phone(0x31), None));
    assert_eq!(s.signal, Some(MinAvgMax { min: -70.0, avg: -60.0, max: -50.0 }));
    assert_eq!((s.tx_bytes, s.rx_bytes), (Some(25_000), Some(2500)));
}

// ---------------------------------------------------------------------------
// Since when
// ---------------------------------------------------------------------------

fn here(s: &Snapshot, mac: Mac) -> Option<(Ts, bool)> {
    s.clients.iter().find(|c| c.mac == mac)?.here.map(|h| (h.since - T0, h.witnessed))
}

#[test]
fn how_long_a_device_has_been_here() {
    let mut w = World::new();
    let desk = device(DESK, "DESK-PC", Link::Wired, ROUTER);
    w.poll.devices = vec![desk.clone()];
    assert_eq!(here(&w.step(), DESK), Some((0, false)), "it was here before anybody looked");
    let tv = device(unit(0x43), "TV", Link::Wired, ROUTER);
    w.poll.devices.push(tv);
    assert_eq!(here(&w.step(), unit(0x43)), Some((10, true)));
    assert_eq!(here(&w.steps(100), DESK), Some((0, false)));

    // A poll or two without it are nothing.
    w.poll.devices.remove(0);
    w.steps(2);
    w.poll.devices.push(desk.clone());
    assert_eq!(here(&w.step(), DESK), Some((0, false)));
    // Nor is a router that does not answer.
    w.fails(30);
    assert_eq!(here(&w.step(), DESK), Some((0, false)));
    // Gone and back.
    w.poll.devices.retain(|d| d.mac != DESK);
    w.steps(3);
    w.poll.devices.push(desk);
    let s = w.step();
    assert_eq!(here(&s, DESK), Some((w.now - T0, true)));
}

#[test]
fn a_dark_satellite_breaks_the_stay_of_its_devices() {
    let mut w = World::new();
    w.poll.satellite_clients = vec![on_satellite(UPSTAIRS, phone(0x31))];
    w.steps(3);
    w.down();
    w.poll.satellite_clients.clear();
    w.steps(12);
    w.up();
    w.poll.satellite_clients = vec![on_satellite(UPSTAIRS, phone(0x31))];
    // It counts as back after two good polls.
    let s = w.steps(2);
    assert_eq!(here(&s, phone(0x31)), Some((w.now - T0, true)));
}

#[test]
fn a_move_is_no_break() {
    let mut w = World::new();
    w.poll.stations.push(station("ath0", phone(0x31)));
    w.steps(3);
    w.poll.stations.truncate(1);
    w.poll.satellite_clients = vec![on_satellite(UPSTAIRS, phone(0x31))];
    let s = w.steps(5);
    assert_eq!(s.clients[0].satellite, Some(UPSTAIRS));
    assert_eq!(here(&s, phone(0x31)), Some((0, false)));
}

#[test]
fn a_restart_of_the_router_breaks_every_cable() {
    let mut w = World::new();
    w.poll.devices = vec![device(DESK, "DESK-PC", Link::Wired, ROUTER)];
    w.poll.system.uptime_s = Some(5000);
    w.steps(3);
    w.poll.system.uptime_s = Some(40);
    let s = w.step();
    assert_eq!(here(&s, DESK), Some((w.now - 40 - T0, true)));
    assert!(w.events().contains(&"The router restarted".to_string()), "{:?}", w.events());
}

#[test]
fn a_short_restart_of_phoniquiti_forgets_nothing() {
    let mut w = World::with(Arc::new(MemoryHistory::default()));
    w.poll.devices = vec![device(DESK, "DESK-PC", Link::Wired, ROUTER)];
    w.steps(3);
    w.restart();
    w.poll.devices.push(device(unit(0x43), "TV", Link::Wired, ROUTER));
    let s = w.step();
    assert_eq!(here(&s, DESK), Some((0, false)));
    // Nobody saw when this one came.
    assert_eq!(here(&s, unit(0x43)), Some((30, false)));
}

#[test]
fn the_store_forgets_after_a_long_one() {
    let s = Store::open(Path::new(":memory:")).unwrap();
    s.note_devices(T0, &[DESK, unit(0x43)]).unwrap();
    let h = Here { since: T0 - 7000, witnessed: true };
    s.save_here(&[(DESK, Some(h)), (unit(0x43), Some(h))]).unwrap();
    s.save_here(&[(unit(0x43), None)]).unwrap();
    assert_eq!(s.here(T0 + 300).unwrap(), [(DESK, h)].into());
    assert_eq!(s.here(T0 + 7200).unwrap(), [].into());
    assert_eq!(s.here(T0 - 7200).unwrap(), [].into(), "a clock that was wrong");
}
