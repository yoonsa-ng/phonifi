//! Who is connected, where, and what the event log says about it.

mod poll_support;

use phoniquiti::discover::{Clue, Heard};
use phoniquiti::history::{History, MemoryHistory};
use phoniquiti::model::*;
use phoniquiti::poll::Engine;
use phoniquiti::store::Store;
use poll_support::*;
use std::collections::HashMap;
use std::net::Ipv4Addr;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use tokio::sync::watch;

const NONE: [&str; 0] = [];

fn macs(s: &Snapshot) -> Vec<Mac> {
    let mut all: Vec<Mac> = s.clients.iter().map(|c| c.mac).collect();
    all.sort();
    all
}
fn client(s: &Snapshot, mac: Mac) -> &ClientView {
    s.clients.iter().find(|c| c.mac == mac).unwrap_or_else(|| panic!("{mac} is missing"))
}
fn place(s: &Snapshot, mac: Mac) -> Option<Mac> {
    client(s, mac).satellite
}

#[test]
fn one_list_from_four() {
    let mut w = World::new();
    w.poll.stations.extend([
        station("ath0", phone(0x31)),
        Station { rssi_dbm: Some(-70), ..station("ath1", unit(0x41)) },
        // The satellite's own radio, on a client radio for once.
        station("ath0", Mac([0x02, 0, 0x5e, 0, 0x53, 0x12])),
    ]);
    w.poll.satellite_clients = vec![
        SatelliteClient { ip: Some("192.168.50.61".into()), ..on_satellite(UPSTAIRS, unit(0x61)) },
        SatelliteClient {
            link: Link::Wired,
            band: None,
            wired_port: Some(1),
            signal_score: None,
            connected_s: None,
            tx_mbps: Some(1000),
            rx_mbps: Some(1000),
            ..on_satellite(UPSTAIRS, unit(0x52))
        },
    ];
    w.poll.devices = vec![
        device(phone(0x31), "Unknown", Link::Wifi, ROUTER),
        device(unit(0x41), "THERMOSTAT", Link::Wifi, ROUTER),
        device(unit(0x42), "DESK-PC", Link::Wired, ROUTER),
        device(unit(0x52), "nas", Link::Wired, UPSTAIRS),
        device(UPSTAIRS, "SXS80", Link::Wired, ROUTER),
        // Listed, but not connected: the list is up to 15 minutes old.
        device(unit(0x43), "GONE-PHONE", Link::Wifi, ROUTER),
        DeviceReport { unit: None, ..device(unit(0x44), "GONE-PC", Link::Wired, ROUTER) },
        // The satellite's own, fresher list does not have it.
        device(unit(0x45), "UNPLUGGED", Link::Wired, UPSTAIRS),
    ];
    w.poll.leases = [(phone(0x31), Some("PHONE")), (unit(0x41), Some("lease name")), (unit(0x46), Some("LONG-GONE"))]
        .map(|(mac, name)| Lease { mac, ip: format!("192.168.50.1{}", mac.0[5]), name: name.map(Into::into) })
        .into();
    let s = w.step();
    assert_eq!(macs(&s), [unit(0x41), unit(0x42), unit(0x52), unit(0x61), phone(0x31)]);
    let names: Vec<(&str, NameSource)> = s.clients.iter().map(|c| (c.name.as_str(), c.name_source)).collect();
    assert_eq!(
        names,
        [
            ("00:00:5e:00:53:61", NameSource::Mac),
            ("DESK-PC", NameSource::Router),
            ("NAS", NameSource::Alias),
            ("PHONE", NameSource::Dhcp),
            ("THERMOSTAT", NameSource::Router),
        ]
    );
    assert_eq!(s.satellites[0].client_count, 2);

    let c = client(&s, unit(0x41));
    assert_eq!((c.band, c.link, c.satellite), (Some(Band::G24), Link::Wifi, None));
    assert_eq!((c.tx_mbps, c.rx_mbps, c.signal_dbm, c.signal_score), (Some(1201), Some(1080), Some(-70), None));
    assert_eq!((c.connected_s, c.tx_bytes, c.rx_bytes), (Some(1000), Some(5000), Some(700)));
    assert_eq!((c.kind, c.kind_source), (Some(Kind::Thermostat), Some(KindSource::Name)));
    assert_eq!((c.private_mac, client(&s, phone(0x31)).private_mac), (false, true));

    let c = client(&s, unit(0x61));
    assert_eq!((c.satellite, c.ip.as_deref()), (Some(UPSTAIRS), Some("192.168.50.61")));
    assert_eq!((c.signal_dbm, c.signal_score, c.tx_mbps, c.tx_bytes), (None, Some(56), Some(866), None));
    let c = client(&s, unit(0x52));
    assert_eq!((c.link, c.band, c.tx_mbps), (Link::Wired, None, Some(1000)));
    let c = client(&s, unit(0x42));
    assert_eq!((c.link, c.satellite, c.tx_mbps, c.ip.as_deref()), (Link::Wired, None, None, Some("192.168.50.66")));
}

#[test]
fn the_list_is_sorted_by_name() {
    let mut w = World::new();
    for (i, name) in ["beta", "Alpha", "alpha", "Gamma", "BETA"].into_iter().enumerate() {
        w.poll.devices.push(device(unit(0x45 - i as u8), name, Link::Wired, ROUTER));
    }
    let s = w.step();
    let order: Vec<(&str, u8)> = s.clients.iter().map(|c| (c.name.as_str(), c.mac.0[5])).collect();
    assert_eq!(order, [("alpha", 0x43), ("Alpha", 0x44), ("BETA", 0x41), ("beta", 0x45), ("Gamma", 0x42)]);
}

#[test]
fn a_device_on_the_router_and_on_a_satellite() {
    let on = |idle, on_router: Option<u64>, on_sat: Option<u64>| {
        let mut w = World::new();
        w.poll.stations.push(Station { idle_s: idle, connected_s: on_router, ..station("ath0", phone(0x71)) });
        w.poll.satellite_clients = vec![SatelliteClient { connected_s: on_sat, ..on_satellite(UPSTAIRS, phone(0x71)) }];
        let s = w.step();
        assert_eq!(s.clients.len(), 1);
        place(&s, phone(0x71))
    };
    // The router's entry has gone quiet.
    assert_eq!(on(Some(301), Some(5), Some(90_000)), Some(UPSTAIRS));
    // Otherwise, whoever got it last.
    assert_eq!(on(Some(300), Some(5), Some(90_000)), None);
    assert_eq!(on(Some(10), Some(90_000), Some(5)), Some(UPSTAIRS));
    assert_eq!(on(None, None, Some(5)), Some(UPSTAIRS));
    assert_eq!(on(None, None, None), None);
}

#[test]
fn quiet_devices_stay_for_an_hour() {
    let mut w = World::new();
    for (last, idle) in [(0x31, 299), (0x32, 301), (0x33, 3600), (0x34, 3601), (0x35, 400_000)] {
        w.poll.stations.push(Station { idle_s: Some(idle), ..station("ath0", phone(last)) });
    }
    assert_eq!(macs(&w.step()), [phone(0x31), phone(0x32), phone(0x33)]);
}

/// The router keeps the entry of a device that went to a satellite. When the
/// device then leaves for good, it has not come back to the router.
#[test]
fn a_ghost_is_not_a_return() {
    let mut w = World::new();
    w.poll.stations.push(Station { idle_s: Some(500), ..station("ath0", phone(0x71)) });
    w.poll.satellite_clients = vec![on_satellite(UPSTAIRS, phone(0x71))];
    assert_eq!(place(&w.step(), phone(0x71)), Some(UPSTAIRS));
    w.poll.satellite_clients.clear();
    let s = w.steps(100);
    assert_eq!((s.clients.len(), w.new_events()), (0, vec!["02:00:5e:00:53:71 left".into()]));
    // Heard again: now it has.
    w.poll.stations[1].idle_s = Some(2);
    assert_eq!(place(&w.steps(2), phone(0x71)), None);
    assert_eq!(w.new_events(), ["02:00:5e:00:53:71 joined"]);
}

/// The parser passes on whatever the router's lists say.
#[test]
fn a_device_on_two_radios_is_one_device() {
    let on = |a: (Option<u64>, Option<u64>), b: (Option<u64>, Option<u64>)| {
        let mut w = World::new();
        w.poll.stations.extend([
            Station { idle_s: a.0, connected_s: a.1, ..station("ath0", phone(0x31)) },
            Station { idle_s: b.0, connected_s: b.1, ..station("ath1", phone(0x31)) },
        ]);
        let s = w.steps(3);
        assert_eq!(s.clients.len(), 1);
        // Both carry the same counters.
        assert_eq!((s.clients[0].tx_bytes, s.clients[0].rx_bytes), (Some(5000), Some(700)));
        s.clients[0].band.unwrap()
    };
    assert_eq!(on((Some(200), Some(5)), (Some(3), Some(900))), Band::G24);
    assert_eq!(on((Some(3), Some(900)), (Some(200), Some(5))), Band::G5);
    assert_eq!(on((Some(0), Some(900)), (Some(0), Some(5))), Band::G24);
    assert_eq!(on((None, Some(5)), (Some(0), Some(900))), Band::G24);
    assert_eq!(on((Some(0), Some(5)), (Some(0), Some(5))), Band::G5);
}

#[test]
fn a_device_under_two_satellites_is_one_device() {
    let world = |upstairs, garage| {
        let mut w = World::new();
        w.poll.satellites.push(report(GARAGE, "192.168.50.25"));
        w.poll.stations.push(link(GARAGE_RADIO));
        w.poll.satellite_clients = vec![
            SatelliteClient { connected_s: upstairs, ..on_satellite(UPSTAIRS, phone(0x71)) },
            SatelliteClient { connected_s: garage, ..on_satellite(GARAGE, phone(0x71)) },
        ];
        w
    };
    for (upstairs, garage, wanted) in [
        (Some(18_000), Some(90), GARAGE),
        (Some(90), Some(18_000), UPSTAIRS),
        (None, Some(18_000), GARAGE),
        (Some(18_000), None, UPSTAIRS),
        (Some(90), Some(90), UPSTAIRS),
        (None, None, UPSTAIRS),
    ] {
        let s = world(upstairs, garage).step();
        assert_eq!((s.clients.len(), place(&s, phone(0x71))), (1, Some(wanted)), "{upstairs:?} {garage:?}");
        assert_eq!(s.satellites.iter().map(|s| s.client_count).sum::<usize>(), 1);
    }
    // A dark satellite has no devices, however fresh its entry looks.
    let mut w = world(Some(90), Some(18_000));
    w.step();
    w.down();
    assert_eq!(place(&w.steps(3), phone(0x71)), Some(GARAGE));
}

/// Five devices on Upstairs and one on the router.
fn busy() -> World {
    let mut w = World::new();
    w.poll.stations.push(station("ath0", phone(0x31)));
    w.poll.satellite_clients =
        [phone(0x71), phone(0x72), unit(0x61), unit(0x62)].map(|m| on_satellite(UPSTAIRS, m)).into();
    w.poll.satellite_clients.push(SatelliteClient { link: Link::Wired, ..on_satellite(UPSTAIRS, unit(0x52)) });
    w.poll.devices =
        vec![device(unit(0x42), "DESK-PC", Link::Wired, ROUTER), device(unit(0x52), "nas", Link::Wired, UPSTAIRS)];
    w
}

#[test]
fn a_dark_satellite_takes_its_devices_with_it() {
    // The router leaves the list in place, drops the entry, or empties it at
    // once: nothing of that shows.
    for list_stays in [true, false] {
        for set in [World::hung as fn(&mut World), World::down] {
            let mut w = busy();
            let s = w.steps(5);
            assert_eq!((s.clients.len(), s.satellites[0].client_count), (7, 5));
            let there = w.poll.satellite_clients.clone();
            set(&mut w);
            if !list_stays {
                w.poll.satellite_clients.clear();
            }
            w.step();
            let s = w.steps(1);
            assert_eq!((macs(&s), s.satellites[0].client_count), (vec![unit(0x42), phone(0x31)], 0));
            w.steps(60);
            let events = w.new_events();
            assert_eq!(events.len(), 1, "{events:?}");
            let did = if w.outages()[0].kind == SatState::Down { "disconnected" } else { "stopped answering" };
            assert_eq!(events[0], format!("Upstairs {did}, 5 devices went with it (up for at least 50 s before)"));

            // They come back one after the other.
            w.up();
            w.poll.satellite_clients.clear();
            w.poll.devices.pop();
            w.steps(3);
            for c in there {
                w.poll.satellite_clients.push(c);
                w.steps(4);
            }
            let s = w.steps(100);
            assert_eq!(s.satellites[0].client_count, 5);
            assert_eq!(w.new_events(), ["Upstairs is back after 10 min"]);
        }
    }
}

#[test]
fn who_does_not_come_back_has_left() {
    let mut w = busy();
    w.step();
    w.down();
    w.steps(10);
    w.up();
    w.poll.satellite_clients.remove(0);
    w.steps(50);
    assert_eq!(w.new_events().len(), 2);
    w.steps(30);
    assert_eq!(w.new_events(), ["02:00:5e:00:53:71 left"]);
}

#[test]
fn one_bad_poll_makes_no_noise() {
    let mut w = busy();
    w.step();
    for _ in 0..10 {
        w.down();
        // Already gone from the page, but not from the log.
        let s = w.step();
        assert_eq!((s.satellites[0].state, s.satellites[0].client_count), (SatState::Up, 0));
        w.up();
        assert_eq!(w.step().satellites[0].client_count, 5);
    }
    assert_eq!(w.events(), NONE);
}

#[test]
fn a_device_flees_from_a_dark_satellite() {
    let mut w = busy();
    w.step();
    w.down();
    w.steps(5);
    // The router's list still has it Upstairs, too.
    w.poll.stations.push(Station { connected_s: Some(8), ..station("ath0", phone(0x71)) });
    let s = w.steps(5);
    assert_eq!(place(&s, phone(0x71)), None);
    assert_eq!(w.events()[1..], ["02:00:5e:00:53:71 moved from Upstairs to the router"]);
}

#[test]
fn joining_and_leaving() {
    let mut w = World::new();
    w.poll.devices = vec![device(unit(0x42), "DESK-PC", Link::Wired, ROUTER)];
    w.poll.stations.push(station("ath0", phone(0x31)));
    w.poll.leases = vec![Lease { mac: phone(0x31), ip: "192.168.50.31".into(), name: Some("Blue phone".into()) }];
    w.step();
    assert_eq!(w.events(), NONE, "who was there before PhoniFi has not joined");
    w.poll.stations.pop();
    w.steps(2);
    w.poll.stations.push(station("ath0", phone(0x31)));
    w.step();
    assert_eq!(w.events(), NONE, "two polls are not enough");
    w.poll.stations.pop();
    w.steps(3);
    assert_eq!(w.new_events(), ["Blue phone left"]);
    w.steps(10);
    w.poll.stations.push(station("ath0", phone(0x31)));
    w.steps(10);
    assert_eq!(w.new_events(), ["Blue phone joined"]);

    // Polls that were cut off do not count, and take nobody off the page.
    w.poll.complete = false;
    w.poll.stations.clear();
    w.poll.devices.clear();
    let s = w.steps(20);
    assert_eq!((s.clients.len(), w.events()), (2, vec![]));
    assert_eq!(client(&s, phone(0x31)).name, "Blue phone");
    // Nor do failed ones.
    w.fails(100);
    w.poll.complete = true;
    w.steps(2);
    assert!(!w.new_events().iter().any(|e| e.contains("left")));
    w.step();
    assert_eq!(w.new_events(), ["Blue phone left"]);
}

/// If the first poll is cut off, the next one is not full of newcomers.
#[test]
fn a_first_poll_that_was_cut_off() {
    let mut w = busy();
    let whole = w.poll.clone();
    w.poll = RouterPoll { complete: false, satellite_clients: vec![], devices: vec![], ..whole.clone() };
    w.steps(2);
    w.poll = whole;
    w.steps(5);
    assert_eq!(w.events(), NONE);
}

#[test]
fn moving() {
    let mut w = busy();
    w.poll.satellites.push(report(GARAGE, "192.168.50.25"));
    w.poll.stations.push(link(GARAGE_RADIO));
    w.poll.leases = vec![Lease { mac: phone(0x31), ip: "192.168.50.31".into(), name: Some("Green phone".into()) }];
    w.step();
    // To the satellite, while the router still lists it.
    w.poll.satellite_clients.push(SatelliteClient { connected_s: Some(4), ..on_satellite(UPSTAIRS, phone(0x31)) });
    assert_eq!(place(&w.step(), phone(0x31)), Some(UPSTAIRS), "the page is right at once");
    w.steps(5);
    assert_eq!(w.new_events(), ["Green phone moved from the router to Upstairs"]);
    // From there to the other one, and back to the router.
    w.poll.satellite_clients.last_mut().unwrap().satellite = GARAGE;
    w.steps(5);
    assert_eq!(w.new_events(), ["Green phone moved from Upstairs to Garage"]);
    w.poll.satellite_clients.pop();
    w.steps(5);
    assert_eq!(w.new_events(), ["Green phone moved from Garage to the router"]);

    // Lists that contradict each other for one poll are no move.
    for _ in 0..5 {
        w.poll.satellite_clients.push(SatelliteClient { connected_s: Some(4), ..on_satellite(UPSTAIRS, phone(0x31)) });
        w.step();
        w.poll.satellite_clients.pop();
        w.step();
    }
    assert_eq!(w.new_events(), NONE);
}

#[test]
fn a_new_device() {
    let mut w = World::new();
    w.poll.stations.push(station("ath0", phone(0x31)));
    let s = w.step();
    assert_eq!((s.clients[0].is_new, s.clients[0].first_seen), (false, Some(T0)));
    // During the first day, everybody is known.
    w.now += 3600;
    w.poll.stations.push(station("ath0", phone(0x32)));
    assert!(!client(&w.step(), phone(0x32)).is_new);
    assert_eq!(w.new_events(), ["02:00:5e:00:53:32 joined"]);
    w.now += 86_400;
    w.poll.stations.push(station("ath0", phone(0x33)));
    w.poll.leases = vec![Lease { mac: phone(0x33), ip: "192.168.50.33".into(), name: Some("VISITOR".into()) }];
    let s = w.step();
    let c = client(&s, phone(0x33));
    assert_eq!((c.is_new, c.first_seen), (true, Some(w.now)));
    assert_eq!(w.new_events(), ["New device: VISITOR"]);
    assert!(client(&w.steps(5), phone(0x33)).is_new);

    // It goes and comes back: still marked as new, but no longer news.
    let visitor = w.poll.stations.pop().unwrap();
    w.steps(60);
    w.poll.stations.push(visitor);
    assert!(client(&w.step(), phone(0x33)).is_new);
    let events = w.new_events();
    assert_eq!(events.len(), 2, "{events:?}");
    assert!(events[0].ends_with(" left") && events[1].ends_with(" joined"), "{events:?}");

    // Acknowledged.
    w.memory().devices.get_mut(&phone(0x33)).unwrap().is_new = false;
    assert!(!client(&w.steps(6), phone(0x33)).is_new);
    assert_eq!(w.new_events(), NONE);
}

/// `note_devices` writes to the SD card.
#[test]
fn the_store_is_asked_once_a_minute() {
    #[derive(Default)]
    struct Counting(MemoryHistory, AtomicUsize);
    impl History for Counting {
        fn record_minute(&self, m: &BackhaulMinute) -> anyhow::Result<()> {
            self.0.record_minute(m)
        }
        fn save_outage(&self, o: &Outage) -> anyhow::Result<i64> {
            self.0.save_outage(o)
        }
        fn last_outage(&self, satellite: &Mac) -> anyhow::Result<Option<Outage>> {
            self.0.last_outage(satellite)
        }
        fn record_event(&self, e: &Event) -> anyhow::Result<()> {
            self.0.record_event(e)
        }
        fn note_devices(&self, now: Ts, present: &[Mac]) -> anyhow::Result<HashMap<Mac, DeviceMemory>> {
            self.1.fetch_add(1, Ordering::Relaxed);
            self.0.note_devices(now, present)
        }
        fn prune(&self, now: Ts, days: u32) -> anyhow::Result<()> {
            self.0.prune(now, days)
        }
    }
    let history = Arc::new(Counting::default());
    let mut w = busy();
    w.engine = Engine::new(&config(""), Default::default(), history.clone(), false);
    w.until(T0 + 590);
    assert_eq!(history.1.load(Ordering::Relaxed), 10);
    w.poll.stations.push(station("ath0", phone(0x77)));
    w.step();
    assert_eq!(history.1.load(Ordering::Relaxed), 11, "right away for somebody unknown");
}

/// Everybody has to reconnect, and the router forgets its wired devices.
#[test]
fn a_router_restart_is_not_an_exodus() {
    let mut w = busy();
    w.poll.system.uptime_s = Some(500_000);
    w.steps(3);
    let before = w.poll.clone();
    w.fails(18);
    w.poll.system.uptime_s = Some(60);
    w.poll.stations.clear();
    w.poll.satellite_clients.clear();
    w.poll.devices.clear();
    let s = w.steps(5);
    assert_eq!(macs(&s), [unit(0x42)], "the wired one was never gone");
    w.poll = RouterPoll { system: w.poll.system.clone(), ..before };
    w.steps(5);
    let mut events = w.new_events();
    events.retain(|e| !e.starts_with("The router") && !e.starts_with("Upstairs"));
    assert_eq!(events, NONE);
    // But who stays away has left, in the end.
    w.poll.stations.retain(|s| s.mac != phone(0x31));
    w.steps(60);
    assert_eq!(w.new_events(), ["02:00:5e:00:53:31 left"]);
}

/// The last cable is pulled, or its jack switched off: that is no restart.
#[test]
fn the_last_wired_device_leaves() {
    let mut w = World::new();
    w.poll.system.uptime_s = Some(500_000);
    w.poll.devices = vec![device(unit(0x42), "DESK-PC", Link::Wired, ROUTER)];
    w.steps(3);
    // The list is empty for a moment.
    let list = std::mem::take(&mut w.poll.devices);
    assert_eq!(macs(&w.steps(5)), [unit(0x42)]);
    w.poll.devices = list;
    w.step();
    assert_eq!(w.new_events(), NONE);

    w.poll.devices.clear();
    assert_eq!(macs(&w.steps(20)), []);
    assert_eq!(w.new_events(), ["DESK-PC left"]);
}

#[test]
fn devices_are_what_they_say_or_what_their_names_say() {
    let mut w = World::new();
    w.poll.stations.extend([0x31, 0x32, 0x33, 0x34].map(|n| station("ath0", phone(n))));
    w.poll.devices = vec![
        device(phone(0x31), "SHELF", Link::Wifi, ROUTER),
        device(phone(0x32), "localhost", Link::Wifi, ROUTER),
        device(phone(0x33), "JANES-IPHONE", Link::Wifi, ROUTER),
    ];
    let clue = |name: &str, model: &str| Clue { name: Some(name.into()), model: Some(model.into()), ..Clue::default() };
    let at = |n: u8| Ipv4Addr::new(192, 168, 50, n);
    let say = |all: Vec<(Ipv4Addr, Clue)>| Arc::new(all.into_iter().collect::<Heard>());
    let (tx, rx) = watch::channel(say(vec![]));
    w.engine.listen_to(rx);

    let s = w.step();
    let kind = |s: &Snapshot, n: u8| (client(s, phone(n)).kind, client(s, phone(n)).kind_source);
    assert_eq!(kind(&s, 0x31), (None, None));
    assert_eq!(kind(&s, 0x33), (Some(Kind::Phone), Some(KindSource::Name)));
    assert_eq!(client(&s, phone(0x32)).name_source, NameSource::Mac, "localhost is no name");

    tx.send_replace(say(vec![
        (at(0x31), clue("Kitchen", "Example Smart Display")),
        (at(0x32), clue("Example Soundbar 7", "EX-7")),
        (at(0x99), clue("Nobody", "Example TV")),
    ]));
    let s = w.step();
    assert_eq!(kind(&s, 0x31), (Some(Kind::Display), Some(KindSource::Announced)));
    let c = client(&s, phone(0x31));
    assert_eq!((c.name.as_str(), c.announced_name.as_deref()), ("SHELF", Some("Kitchen")));
    let c = client(&s, phone(0x32));
    assert_eq!(
        (c.name.as_str(), c.name_source, c.kind),
        ("Example Soundbar 7", NameSource::Announced, Some(Kind::Speaker))
    );

    // Another device gets the address before the next round. What was said
    // stays with the one that said it.
    w.poll.devices[0].ip = None;
    w.poll
        .devices
        .push(DeviceReport { ip: Some(at(0x31).to_string()), ..device(phone(0x34), "NEW", Link::Wifi, ROUTER) });
    let s = w.step();
    assert_eq!((kind(&s, 0x31).0, kind(&s, 0x34).0), (Some(Kind::Display), None));
    // Asleep during the next round, but still the same thing.
    tx.send_replace(say(vec![]));
    assert_eq!(kind(&w.step(), 0x31).0, Some(Kind::Display));
}

#[test]
fn the_owner_has_the_last_word() {
    let store = Arc::new(Store::open(Path::new(":memory:")).unwrap());
    let mut w = World::new();
    w.engine = Engine::new(&config(""), Default::default(), store.clone(), false);
    w.poll.stations.push(station("ath0", phone(0x31)));
    w.poll.devices = vec![device(phone(0x31), "WORK-LAPTOP", Link::Wifi, ROUTER)];
    w.step();
    let label = |name: Option<&str>, kind| {
        assert!(store
            .set_label(
                &phone(0x31),
                LabelChange { name: Some(name.map(Into::into)), kind: Some(kind), ..Default::default() },
                T0
            )
            .unwrap());
    };
    let mut look = || {
        let s = w.step();
        let c = client(&s, phone(0x31)).clone();
        assert_eq!((c.automatic.name.as_str(), c.automatic.kind), ("WORK-LAPTOP", Some(Kind::Laptop)));
        (c.name, c.name_source, c.kind, c.kind_source)
    };
    use {KindSource as K, NameSource as N};
    label(Some("Jane"), None);
    assert_eq!(look(), ("Jane".into(), N::Owner, Some(Kind::Laptop), Some(K::Name)));
    // A name can say what it is. What was picked counts more.
    label(Some("Hall lamp"), None);
    assert_eq!(look(), ("Hall lamp".into(), N::Owner, Some(Kind::Light), Some(K::Name)));
    label(Some("Hall lamp"), Some(Kind::Hub));
    assert_eq!(look(), ("Hall lamp".into(), N::Owner, Some(Kind::Hub), Some(K::Owner)));
    label(None, None);
    assert_eq!(look(), ("WORK-LAPTOP".into(), N::Router, Some(Kind::Laptop), Some(K::Name)));
}
