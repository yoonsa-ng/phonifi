//! Polls that are cut off, incomplete or nonsense.

use phoniquiti::model::*;
use phoniquiti::parse::parse_poll;

const NORMAL: &str = include_str!("fixtures/poll-normal.txt");
const CUT_OFF: &str = "The router's answer was cut off.";
const NO_SYSTEM: &str = "The router's uptime, load and memory are missing.";
const NO_LISTS: &str = "The router's Wi-Fi device lists are missing.";

fn parse(text: &str) -> RouterPoll {
    parse_poll(text.as_bytes())
}

/// The poll without the sections of this name.
fn without(name: &str) -> String {
    let mut out = String::new();
    let mut skip = false;
    for line in NORMAL.split_inclusive('\n') {
        if let Some(header) = line.strip_prefix("@@") {
            skip = header.split_whitespace().next() == Some(name);
        }
        if !skip {
            out += line;
        }
    }
    assert!(out.len() < NORMAL.len(), "{name}");
    out
}

/// `cut` is `full` or unknown.
fn holds<T: PartialEq + std::fmt::Debug>(cut: &Option<T>, full: &Option<T>, at: usize) {
    assert!(cut.is_none() || cut == full, "cut at {at}: {cut:?} is not {full:?}");
}

#[test]
fn a_cut_off_poll_never_invents_anything() {
    let full = parse(NORMAL);
    // A column stands in for an average rate that was cut off.
    let columns = parse(&without("ap"));
    for at in 0..=NORMAL.len() {
        let p = parse_poll(&NORMAL.as_bytes()[..at]);
        // The last byte is only a line break.
        assert_eq!(p.complete, at >= NORMAL.len() - 1, "cut at {at}");
        assert_eq!(p.problems.iter().any(|w| w == CUT_OFF), !p.complete, "cut at {at}");

        holds(&p.system.uptime_s, &full.system.uptime_s, at);
        holds(&p.system.cpu_total_ticks, &full.system.cpu_total_ticks, at);
        holds(&p.system.mem_used_kb, &full.system.mem_used_kb, at);
        holds(&p.internet, &full.internet, at);
        for r in &p.radios {
            let f = full.radios.iter().find(|f| f.name == r.name).unwrap();
            assert!(r.role == f.role || r.role == RadioRole::Unknown, "cut at {at}");
            holds(&r.frequency_mhz, &f.frequency_mhz, at);
        }
        for (i, s) in p.stations.iter().enumerate() {
            let (f, c) = (&full.stations[i], &columns.stations[i]);
            assert!(s.tx_kbps == f.tx_kbps || s.tx_kbps == c.tx_kbps, "cut at {at}");
            assert!(s.rx_kbps == f.rx_kbps || s.rx_kbps == c.rx_kbps, "cut at {at}");
            holds(&s.snr_db, &f.snr_db, at);
            holds(&s.tx_bytes, &f.tx_bytes, at);
            holds(&s.rx_bytes, &f.rx_bytes, at);
            let same = Station {
                tx_kbps: s.tx_kbps,
                rx_kbps: s.rx_kbps,
                snr_db: s.snr_db,
                tx_bytes: s.tx_bytes,
                rx_bytes: s.rx_bytes,
                ..f.clone()
            };
            assert_eq!(*s, same, "cut at {at}");
        }
        for s in &p.satellites {
            let f = &full.satellites[0];
            holds(&s.ping_ok, &f.ping_ok, at);
            holds(&s.ping_ms, &f.ping_ms, at);
            assert_eq!(*s, SatelliteReport { ping_ok: s.ping_ok, ping_ms: s.ping_ms, ..f.clone() });
        }
        for (i, c) in p.satellite_clients.iter().enumerate() {
            let f = &full.satellite_clients[i];
            holds(&c.tx_mbps, &f.tx_mbps, at);
            holds(&c.rx_mbps, &f.rx_mbps, at);
            assert_eq!(*c, SatelliteClient { tx_mbps: c.tx_mbps, rx_mbps: c.rx_mbps, ..f.clone() }, "cut at {at}");
        }
        assert!(full.devices.starts_with(&p.devices), "cut at {at}");
        assert!(full.leases.starts_with(&p.leases), "cut at {at}");
        assert!(full.link_events.starts_with(&p.link_events), "cut at {at}");
    }
}

#[test]
fn each_section_can_be_missing() {
    let full = parse(NORMAL);
    let check = |name: &str, expected: RouterPoll| assert_eq!(parse(&without(name)), expected, "without {name}");
    let problem = |text: &str| vec![text.to_string()];

    check("phoniquiti", full.clone());
    check("sys", RouterPoll { system: SystemInfo::default(), problems: problem(NO_SYSTEM), ..full.clone() });
    check("internet", RouterPoll { internet: None, ..full.clone() });
    // A router script from before 0.0.0.6 has none of these.
    check("ports", RouterPoll { ports: vec![], ..full.clone() });
    check("jacks", RouterPoll { jacks: vec![], ..full.clone() });
    check("air", RouterPoll { air: vec![], ..full.clone() });
    // Nor does an older one say what is switched off.
    check("switches", RouterPoll { switches: None, ..full.clone() });
    check("heat", RouterPoll { system: SystemInfo { temperature_c: None, ..full.system.clone() }, ..full.clone() });
    check("sta", RouterPoll { stations: vec![], problems: problem(NO_LISTS), ..full.clone() });
    check("satellite", RouterPoll { satellites: vec![], ..full.clone() });
    check("satdevices", RouterPoll { satellite_clients: vec![], ..full.clone() });
    check("devices", RouterPoll { devices: vec![], ..full.clone() });
    check("leases", RouterPoll { leases: vec![], ..full.clone() });
    check("satlog", RouterPoll { link_events: vec![], ..full.clone() });
    check("end", RouterPoll { complete: false, problems: problem(CUT_OFF), ..full.clone() });

    let mut p = full.clone();
    p.radios.iter_mut().for_each(|r| (r.role, r.chip) = (RadioRole::Unknown, None));
    p.problems = problem("The roles of the router's radios are missing, so satellites cannot be told from devices.");
    check("topology", p);

    let mut p = full.clone();
    p.radios.iter_mut().for_each(|r| r.frequency_mhz = None);
    check("radio", p);

    let mut p = full.clone();
    (p.satellites[0].ping_ok, p.satellites[0].ping_ms) = (None, None);
    check("satping", p);

    let mut p = full.clone();
    p.satellite_clients.iter_mut().for_each(|c| (c.tx_mbps, c.rx_mbps) = (None, None));
    check("linkrate", p);

    // Rates fall back to the columns of the row.
    let p = parse(&without("ap"));
    let rates: Vec<_> = p.stations.iter().map(|s| (s.tx_kbps, s.rx_kbps)).collect();
    let kbps = |tx, rx| (Some(tx), Some(rx));
    let away = (Some(6000), None);
    assert_eq!(rates, [kbps(1201000, 1201000), kbps(48000, 864000), away, kbps(72000, 65000), kbps(48000, 1921000)]);
    assert!(p.stations.iter().all(|s| s.tx_bytes.is_none() && s.rx_bytes.is_none()));
    assert_eq!(p.problems, Vec::<String>::new());
}

#[test]
fn unknown_sections_are_ignored() {
    let text = NORMAL.replace("@@devices", "@@weather\n00:00:5e:00:53:21 rain\n@@devices");
    assert_eq!(parse(&text), parse(NORMAL));
    assert_eq!(parse(&NORMAL.replace('\n', "  \r\n")), parse(NORMAL));
}

#[test]
fn empty_input() {
    for text in ["", "\n", "Connection closed", "@@", "@@\n\n@@@@\n"] {
        let problems = [CUT_OFF, NO_SYSTEM, NO_LISTS].map(String::from).to_vec();
        assert_eq!(parse(text), RouterPoll { problems, ..Default::default() }, "{text:?}");
    }
    let p = parse("@@end\n");
    assert!(p.complete);
    assert_eq!(p.problems, [NO_SYSTEM, NO_LISTS]);
}

#[test]
fn one_bad_row_costs_only_itself() {
    let full = parse(NORMAL);
    let part = |what: &str| [format!("Part of {what} could not be read.")];

    // The SNR line below the bad row must not land on the row above it.
    let p = parse(&NORMAL.replace("02:00:5e:00:53:31    2   48", "garbage 48"));
    assert_eq!(p.stations.len(), 4);
    assert_eq!(p.stations[0], full.stations[0]);
    assert_eq!(p.stations[1], full.stations[2]);
    assert_eq!(p.problems, part("the router's Wi-Fi device list"));

    // An unreadable column leaves the rest of the row.
    let p = parse(&NORMAL.replace("  1  157  48M   1921M  -52", "  1  157  48M   1921M  ???"));
    assert_eq!(p.stations[4], Station { rssi_dbm: None, ..full.stations[4].clone() });
    assert_eq!(p.problems, part("the router's Wi-Fi device list"));

    let p = parse(&NORMAL.replace("\"DeviceMAC\": \"00:00:5E:00:53:42\"", "\"DeviceMAC\": \"?\""));
    assert_eq!(p.devices.len(), 7);
    assert_eq!(p.problems, part("the router's device list"));

    let p = parse(&NORMAL.replace("\"attached device mac address\": \"00:00:5E:00:53:51\",", "oops"));
    assert_eq!(p.satellite_clients.len(), 3);
    assert_eq!(p.problems, part("the list of devices on satellites"));

    let p = parse(&NORMAL.replace("00:00:5E:00:53:51 100 100", "00:00:5E:00:53:51 100"));
    assert_eq!((p.satellite_clients[1].tx_mbps, p.satellite_clients[2].tx_mbps), (None, Some(48)));
    assert_eq!(p.problems, ["Some link rates of devices on satellites could not be read."]);

    let p = parse(&NORMAL.replace("Rx Data Bytes                   = 39874795", "Rx Data Bytes = lots"));
    assert_eq!(p.stations[0], Station { rx_bytes: None, ..full.stations[0].clone() });
    assert_eq!(p.problems, ["Some traffic counters could not be read."]);

    let p = parse(&NORMAL.replace("\n1\n@@topology", "\nmaybe\n@@topology"));
    assert_eq!((p.internet, p.problems.len()), (None, 1));
    let p = parse(&NORMAL.replace("\n5.785\n", "\nfast\n"));
    assert_eq!((p.radios[3].frequency_mhz, p.problems.len()), (None, 1));

    // What is switched off: the rest of the list counts all the same.
    let bad =
        ["port 5 on", "port 0 off", "port 17 off", "port off", "lights maybe", "blocked", "blocked 02:00", "gone"];
    for bad in bad {
        let p = parse(&NORMAL.replace("\nport 5 off\n", &format!("\n{bad}\n")));
        let expected = Switches { ports_off: vec![], ..full.switches.clone().unwrap() };
        assert_eq!(
            (p.switches, p.problems),
            (Some(expected), part("what is switched off at the router").into()),
            "{bad}"
        );
    }
}

/// A small fixed-seed generator, so a failure can be repeated.
struct Random(u64);

impl Random {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as usize % n
    }
}

#[test]
fn garbage_never_panics() {
    let mut r = Random(0x5eed_0f0a_11ad);
    for _ in 0..300 {
        let noise: Vec<u8> = (0..r.below(4000)).map(|_| r.below(256) as u8).collect();
        assert!(!parse_poll(&noise).complete);
    }
    // Scraps of the format in any order get further in than noise does.
    let mut scraps: Vec<&str> = NORMAL.split_inclusive([' ', '\n', ':', '"']).collect();
    scraps.extend([
        "@@",
        "\n@@",
        "\n",
        "{",
        "}",
        "[",
        "]",
        "\\",
        "\"",
        "=",
        ";",
        "é",
        "\0",
        "-1",
        "99999999999999999999",
    ]);
    for _ in 0..500 {
        let text: String = (0..r.below(2000)).map(|_| scraps[r.below(scraps.len())]).collect();
        parse(&text);
    }
}

#[test]
fn a_damaged_poll_never_panics() {
    let mut r = Random(0xda3a_6ed0_0001);
    for _ in 0..3000 {
        let mut text = NORMAL.as_bytes().to_vec();
        for _ in 0..1 + r.below(8) {
            let at = r.below(text.len());
            match r.below(4) {
                0 => text[at] = r.below(256) as u8,
                1 => drop(text.remove(at)),
                2 => text.insert(at, b"\n\"@:{}[];\\ 0\xff"[r.below(13)]),
                _ => drop(text.drain(at..(at + r.below(300)).min(text.len()))),
            }
        }
        let p = parse_poll(&text);
        assert!(p.stations.len() < 10 && p.devices.len() < 10);
    }
}

#[test]
fn size_is_bounded() {
    let mut text = String::from("@@sta ath0\n");
    for i in 0..3000 {
        text += &format!("02:00:5e:00:{:02x}:{:02x} 1 48 6M 6M -70 -77 -66 1 0 1\n", i / 256, i % 256);
    }
    text += "@@leases\n";
    for i in 0..3000 {
        text += &format!("02:00:5e:00:{:02x}:{:02x};192.168.50.7;X\n", i / 256, i % 256);
    }
    text += "@@end\n";
    let p = parse(&text);
    assert_eq!((p.stations.len(), p.leases.len(), p.complete), (1000, 1000, true));
    assert!(p.problems.iter().any(|w| w.contains("DHCP")));

    let mut text = NORMAL.replace("@@end\n", "@@padding\n") + &"x\n".repeat(1 << 20);
    text += "@@end\n";
    let p = parse(&text);
    assert!(!p.complete);
    assert_eq!(p.stations.len(), 5);
    assert_eq!(p.problems, ["The router's answer was too long, so the end of it was ignored."]);
}

#[test]
fn hostile_bulk_is_not_slow() {
    // None of these may be scanned again from every line of it.
    for piece in
        ["@@devices\n[\n", "@@satdevices\n[{\"\n", "@@x\n@@ap\n", "[", "{\"a\":", "@@", "\"", "@@satping x\n", ";\n"]
    {
        let start = std::time::Instant::now();
        parse(&piece.repeat((1 << 20) / piece.len()));
        parse(&format!("@@devices\n{}", piece.repeat((1 << 20) / piece.len() - 20)));
        assert!(start.elapsed().as_secs() < 30, "{piece:?} took {:?}", start.elapsed());
    }
}
