//! The normal poll, field by field.

use phoniquiti::model::*;
use phoniquiti::parse::parse_poll;

fn mac(s: &str) -> Mac {
    s.parse().unwrap()
}

fn normal() -> RouterPoll {
    parse_poll(include_bytes!("fixtures/poll-normal.txt"))
}

fn some(s: &str) -> Option<String> {
    Some(s.to_string())
}

#[test]
fn nothing_is_missing() {
    let p = normal();
    assert!(p.complete);
    assert_eq!(p.problems, Vec::<String>::new());
    assert_eq!((p.radios.len(), p.stations.len(), p.satellites.len()), (4, 5, 1));
    assert_eq!((p.satellite_clients.len(), p.devices.len(), p.leases.len(), p.link_events.len()), (4, 8, 4, 2));
}

#[test]
fn system_and_internet() {
    let p = normal();
    let expected = SystemInfo {
        uptime_s: Some(384692),
        clock_s: Some(384692.08),
        temperature_c: Some(64.0),
        load1: Some(2.25),
        cpu_busy_ticks: Some(4050060 + 7118140 + 1734694 + 4073474),
        cpu_total_ticks: Some(4050060 + 7118140 + 136283116 + 1240 + 1734694 + 4073474),
        mem_total_kb: Some(890560),
        mem_used_kb: Some(427236),
    };
    assert_eq!(p.system, expected);
    assert_eq!(p.internet, Some(true));
}

#[test]
fn radios() {
    let radio =
        |name: &str, role, mhz, chip| Radio { name: name.into(), role, frequency_mhz: Some(mhz), chip: some(chip) };
    let expected = [
        radio("ath0", RadioRole::Clients, 5240, "wifi0"),
        radio("ath1", RadioRole::Clients, 2462, "wifi1"),
        radio("ath11", RadioRole::Backhaul, 2462, "wifi1"),
        radio("ath2", RadioRole::Backhaul, 5785, "wifi2"),
    ];
    assert_eq!(normal().radios, expected);
}

#[test]
fn ports_and_who_is_behind_them() {
    let p = normal();
    let port =
        |port, link_mbps, rx_bytes, tx_bytes| PortReport { port, internet: port == 1, link_mbps, rx_bytes, tx_bytes };
    let expected = [
        port(1, Some(2500), 4712345678, 498765432),
        port(2, None, 0, 0),
        port(3, Some(1000), 81234567, 912345678),
        port(4, Some(100), 4567890, 23456789),
        port(5, None, 1200, 3400),
    ];
    assert_eq!(p.ports, expected);
    assert_eq!(p.jacks, [(mac("00:00:5e:00:53:42"), 3)]);
}

#[test]
fn what_is_switched_off() {
    let expected = Switches { lights: Some(false), ports_off: vec![5], blocked: Some(vec![mac("02:00:5e:00:53:81")]) };
    assert_eq!(normal().switches, Some(expected));

    let read = |lines: &str| parse_poll(format!("@@switches\n{lines}@@end\n").as_bytes()).switches;
    // Usually nothing is.
    assert_eq!(read(""), Some(Switches { lights: None, ports_off: vec![], blocked: Some(vec![]) }));
    // The router's filter gave no answer, which is not the same as nobody.
    assert_eq!(read("lights on\nblocked ?\n"), Some(Switches { lights: Some(true), ports_off: vec![], blocked: None }));
}

#[test]
fn what_the_radios_offer() {
    let expected = [
        ("wifi1".to_string(), (1..=11).collect::<Vec<u16>>()),
        ("wifi0".to_string(), vec![36, 40, 44, 48, 52, 56, 60, 64]),
    ];
    assert_eq!(normal().channels, expected);

    let read = |text: &str| parse_poll(format!("{text}@@end\n").as_bytes());
    // A script from before 0.0.0.13 says nothing about it, and that is fine.
    let old = read("");
    assert!(old.channels.is_empty() && !old.problems.iter().any(|p| p.contains("channels")));
    for bad in ["36 x", "0 1", "5180", "-1", "36;40"] {
        let p = read(&format!("@@channels wifi0\n{bad}\n"));
        assert!(p.channels.is_empty() && p.problems.iter().any(|p| p.contains("channels")), "{bad}");
    }
    let twice = read("@@channels wifi0\n36 36\n@@channels wifi0\n40\n@@channels wifi1\n\n");
    assert_eq!(twice.channels, [("wifi0".to_string(), vec![36])]);
}

#[test]
fn how_busy_the_air_is() {
    let air = |chip: &str, own, others, networks| AirReport {
        chip: chip.into(),
        own_pct: Some(own),
        others_pct: Some(others),
        networks: Some(networks),
    };
    let expected = [air("wifi1", 6.0, 41.0, 3), air("wifi0", 3.0, 2.0, 1), air("wifi2", 12.0, 5.0, 0)];
    assert_eq!(normal().air, expected);
}

#[test]
fn stations() {
    let p = normal();
    let laptop = Station {
        radio: "ath0".into(),
        mac: mac("00:00:5e:00:53:21"),
        channel: Some(48),
        rssi_dbm: Some(-41),
        snr_db: Some(51),
        streams_tx: Some(2),
        streams_rx: Some(2),
        width_mhz: Some(80),
        mode: some("11AXA_HE80"),
        connected_s: Some(3 * 3600 + 10 * 60 + 22),
        idle_s: Some(2),
        tx_kbps: Some(1080900),
        rx_kbps: Some(1201000),
        tx_bytes: Some(101568144),
        rx_bytes: Some(39874795),
    };
    assert_eq!(p.stations[0], laptop);

    // After the repeated header; hours beyond 99; an average rate of 0.
    let away = &p.stations[2];
    assert_eq!((away.mac, away.idle_s, away.snr_db), (mac("02:00:5e:00:53:71"), Some(5120), Some(22)));
    assert_eq!(away.connected_s, Some(121 * 3600 + 9));
    assert_eq!((away.tx_kbps, away.rx_kbps, away.tx_bytes), (Some(6000), None, Some(0)));

    // Blank columns.
    let thermostat = &p.stations[3];
    assert_eq!((thermostat.radio.as_str(), thermostat.channel, thermostat.width_mhz), ("ath1", Some(11), Some(20)));
    assert_eq!((thermostat.streams_tx, thermostat.streams_rx), (Some(1), Some(1)));
    assert_eq!(thermostat.connected_s, Some(26 * 3600 + 15 * 60 + 40));

    let satellite = &p.stations[4];
    assert_eq!((satellite.radio.as_str(), satellite.mac), ("ath2", mac("06:00:5e:00:53:13")));
    assert_eq!((satellite.streams_tx, satellite.streams_rx), (Some(4), Some(4)));
    assert_eq!((satellite.tx_kbps, satellite.rx_kbps), (Some(1921600), Some(1921600)));
}

#[test]
fn satellite() {
    let expected = SatelliteReport {
        mac: mac("00:00:5e:00:53:10"),
        ip: some("192.168.50.24"),
        model: some("SXS80"),
        firmware: some("V4.3.3.200"),
        status: Some(2),
        ping_ok: Some(true),
        ping_ms: Some(1.672),
    };
    assert_eq!(normal().satellites, [expected]);
}

#[test]
fn satellite_clients() {
    let p = normal();
    let wired = SatelliteClient {
        satellite: mac("00:00:5e:00:53:10"),
        mac: mac("00:00:5e:00:53:52"),
        ip: some("192.168.50.50"),
        link: Link::Wired,
        band: None,
        wired_port: Some(1),
        signal_score: None,
        connected_s: None,
        tx_mbps: Some(1000),
        rx_mbps: Some(1000),
    };
    assert_eq!(p.satellite_clients[0], wired);
    let doorbell = SatelliteClient {
        mac: mac("00:00:5e:00:53:61"),
        ip: some("192.168.50.61"),
        link: Link::Wifi,
        band: Some(Band::G24),
        wired_port: None,
        signal_score: Some(44),
        connected_s: Some(26 * 3600 + 12 * 60 + 3),
        tx_mbps: Some(48),
        rx_mbps: Some(65),
        ..wired
    };
    assert_eq!(p.satellite_clients[2], doorbell);
    let tablet = &p.satellite_clients[3];
    assert_eq!((tablet.ip.as_ref(), tablet.band, tablet.connected_s), (None, Some(Band::G5), Some(2110)));
}

#[test]
fn devices_and_leases() {
    let p = normal();
    let thermostat = DeviceReport {
        mac: mac("00:00:5e:00:53:41"),
        ip: some("192.168.50.41"),
        name: some("THERMOSTAT"),
        link: Some(Link::Wifi),
        band: Some(Band::G24),
        unit: Some(mac("00:00:5e:00:53:01")),
    };
    assert_eq!(p.devices[1], thermostat);
    let tv = &p.devices[4];
    assert_eq!(tv.name, None);
    assert_eq!((tv.link, tv.band, tv.unit), (Some(Link::Wired), None, Some(mac("00:00:5e:00:53:10"))));
    // The satellite stays in.
    let satellite = &p.devices[7];
    assert_eq!(satellite.mac, mac("00:00:5e:00:53:10"));
    assert_eq!((satellite.link, satellite.band), (Some(Link::Wifi), Some(Band::G5)));

    let phone = Lease { mac: mac("02:00:5e:00:53:31"), ip: "192.168.50.31".into(), name: some("PHONE") };
    assert_eq!(p.leases[1], phone);
    assert_eq!(p.leases[3].name, None);
}

#[test]
fn link_events() {
    let satellite = mac("00:00:5e:00:53:10");
    let expected = [
        LinkEvent { at: 1768362346, satellite, kind: LinkEventKind::Lost },
        LinkEvent { at: 1768363343, satellite, kind: LinkEventKind::Returned },
    ];
    assert_eq!(normal().link_events, expected);
}
