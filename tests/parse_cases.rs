//! Situations other than a quiet day.

use phoniquiti::model::*;
use phoniquiti::parse::parse_poll;

fn mac(s: &str) -> Mac {
    s.parse().unwrap()
}

#[test]
fn the_satellite_is_gone() {
    let p = parse_poll(include_bytes!("fixtures/poll-satellite-gone.txt"));
    assert!(p.complete);
    assert_eq!(p.problems, Vec::<String>::new());
    let expected = SatelliteReport {
        mac: mac("00:00:5e:00:53:10"),
        ip: Some("192.168.50.24".into()),
        model: Some("SXS80".into()),
        firmware: Some("V4.3.3.200".into()),
        status: Some(0),
        ping_ok: Some(false),
        ping_ms: None,
    };
    assert_eq!(p.satellites, [expected]);
    let backhaul =
        Radio { name: "ath2".into(), role: RadioRole::Backhaul, frequency_mhz: None, chip: Some("wifi2".into()) };
    assert_eq!(p.radios[1], backhaul);
    assert!(p.stations.iter().all(|s| s.radio == "ath0"));
    assert_eq!(p.satellite_clients, []);
    assert_eq!(p.link_events.len(), 1);
}

#[test]
fn a_status_is_only_read_from_its_own_place() {
    let gone = include_str!("fixtures/poll-satellite-gone.txt");
    let status = |line: &str| {
        let p = parse_poll(gone.replace("192.168.50.24 SXS80 -100 V4.3.3.200 0 None 5GHz 0", line).as_bytes());
        assert_eq!(p.problems, ["Part of the satellite list could not be read."], "{line}");
        p.satellites[0].status
    };
    assert_eq!(status("SXS80 -100 V4.3.3.200 0 None 5GHz 0"), Some(0));
    assert_eq!(status("192.168.50.24 SXS80 -52 V4.3.3.200 0"), None);
    assert_eq!(status("192.168.50.24 SXS80 -52 V4.3.3.200 0 None 5GHz"), None);
    assert_eq!(status(""), None);
}

#[test]
fn a_cut_off_ping_is_not_a_failed_one() {
    let ping =
        "@@satellite 1\n00:00:5E:00:53:10 192.168.50.24 SXS80 -52 V1 0 None 5GHz 2\n@@satping 00:00:5E:00:53:10\n";
    assert_eq!(parse_poll(ping.as_bytes()).satellites[0].ping_ok, None);
    assert_eq!(parse_poll(format!("{ping}@@leases\n").as_bytes()).satellites[0].ping_ok, Some(false));
    assert_eq!(parse_poll(format!("{ping}64 bytes from 192.168.").as_bytes()).satellites[0].ping_ok, None);
}

#[test]
fn two_satellites() {
    let p = parse_poll(include_bytes!("fixtures/poll-two-satellites.txt"));
    assert!(p.complete);
    assert_eq!(p.problems, Vec::<String>::new());
    let (first, second) = (mac("00:00:5e:00:53:10"), mac("00:00:5e:00:53:90"));

    let sats: Vec<_> = p.satellites.iter().map(|s| (s.mac, s.status, s.ping_ok, s.ping_ms)).collect();
    assert_eq!(sats, [(first, Some(2), Some(true), Some(1.672)), (second, Some(3), Some(false), None)]);

    // The tablet is on both lists, each with its own numbers.
    let tablet = mac("02:00:5e:00:53:71");
    let clients: Vec<_> =
        p.satellite_clients.iter().map(|c| (c.satellite, c.mac, c.signal_score, c.tx_mbps, c.rx_mbps)).collect();
    let expected = [
        (first, mac("00:00:5e:00:53:52"), None, Some(1000), Some(1000)),
        (first, tablet, Some(12), Some(24), Some(6)),
        (second, tablet, Some(77), Some(1201), Some(1080)),
        (second, mac("00:00:5e:00:53:62"), Some(38), Some(72), None),
    ];
    assert_eq!(clients, expected);
    assert_eq!(p.satellite_clients[3].connected_s, Some(360_000));

    // Sorted, and the line that was there twice counted once.
    let events: Vec<_> = p.link_events.iter().map(|e| (e.at, e.satellite, e.kind)).collect();
    let expected = [
        (1768362346, first, LinkEventKind::Lost),
        (1768363343, first, LinkEventKind::Returned),
        (1768381200, second, LinkEventKind::Lost),
    ];
    assert_eq!(events, expected);
}

#[test]
fn hostile_names_stay_names() {
    let p = parse_poll(include_bytes!("fixtures/poll-hostile-names.txt"));
    assert!(p.complete);
    let names: Vec<_> = p.devices.iter().map(|d| d.name.as_deref().unwrap()).collect();
    let long = format!("gnp.exe {}", "A".repeat(56));
    let expected =
        ["FIRST", "line@@end]@@leasesbreak", "\"}]@@end[31m", "<script>alert(1)</script>", long.as_str(), "Käthe's 📱"];
    assert_eq!(names, expected);
    assert_eq!(p.devices[5].band, Some(Band::G24));

    let leases: Vec<_> = p.leases.iter().map(|l| l.name.as_deref().unwrap()).collect();
    assert_eq!(leases, ["@@end", "a;b;c", "LAST"]);
    assert_eq!(p.problems, ["Part of the router's DHCP lease list could not be read."]);
    assert!(p.link_events.is_empty() && p.satellites.is_empty());
}

#[test]
fn unescaped_quotes_cannot_rename_another_device() {
    let normal = include_str!("fixtures/poll-normal.txt");
    let evil = r#"x", "DeviceMAC": "00:00:5E:00:53:42"#;
    let p = parse_poll(normal.replace("WORK-LAPTOP", evil).as_bytes());
    assert_eq!(p.problems, Vec::<String>::new());
    assert_eq!(p.devices.len(), 8);
    assert_eq!((p.devices[0].mac, p.devices[0].name.as_deref()), (mac("00:00:5e:00:53:21"), Some(evil)));
    assert_eq!(p.devices[2].name.as_deref(), Some("DESK-PC"));
}

#[test]
fn bytes_that_are_not_utf8_are_replaced() {
    let mut text = include_bytes!("fixtures/poll-normal.txt").to_vec();
    let at = text.windows(7).position(|w| w == b"DESK-PC").unwrap();
    text[at + 4] = 0xe9;
    let p = parse_poll(&text);
    assert_eq!(p.devices[2].name.as_deref(), Some("DESK\u{fffd}PC"));
    assert_eq!((p.devices.len(), p.complete, p.problems.len()), (8, true, 0));
}
