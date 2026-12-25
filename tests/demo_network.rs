//! The fictional network: its text has the router's layout, its story happens
//! on time, and nothing in it could belong to a real network.

use phoniquiti::demo::{seed_history, DemoSource, Scene};
use phoniquiti::history::{History, MemoryHistory};
use phoniquiti::model::*;
use phoniquiti::source::SourceError;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Mutex;

const START: Ts = 1_768_440_007;
const LOOP: i64 = 1800;
const UPSTAIRS: &str = "00:00:5e:00:53:14";
const UPSTAIRS_RADIO: &str = "06:00:5e:00:53:17";
const GARAGE: &str = "00:00:5e:00:53:28";
const GARAGE_RADIO: &str = "06:00:5e:00:53:2b";
const TABLET: &str = "02:00:5e:00:53:47";
const RED_PHONE: &str = "02:00:5e:00:53:53";
const FIRST_NEW_PHONE: &str = "02:00:5e:00:53:60";

// ---------------------------------------------------------------------------
// A strict little reader, so that these tests do not depend on the parser
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
struct Row {
    radio: String,
    connected: i64,
    idle: i64,
    rssi: i32,
    row_tx: u32,
    ap_tx: u32,
    ap_rx: u32,
    tx_bytes: u64,
    rx_bytes: u64,
}

#[derive(Debug, Default)]
struct Read {
    names: Vec<String>,
    uptime: f64,
    ticks: Vec<u64>,
    radios: Vec<String>,
    rows: BTreeMap<String, Row>,
    headers: usize,
    /// Signal, status, answered the ping.
    satellites: BTreeMap<String, (i32, u32, bool)>,
    /// By satellite: its devices and their link times.
    attached: BTreeMap<String, BTreeMap<String, String>>,
    attached_at: Ts,
    link_rates: BTreeMap<String, (Ts, Vec<String>)>,
    devices_at: Ts,
    /// Name, interface and unit.
    devices: BTreeMap<String, (String, String, String)>,
    leases: BTreeMap<String, String>,
    /// By jack: speed, bytes in and out.
    ports: BTreeMap<u8, (u32, u64, u64)>,
    jacks: BTreeMap<String, u8>,
    switches: Vec<String>,
    log: Vec<String>,
}

fn secs(clock: &str) -> i64 {
    let p: Vec<i64> = clock.split(':').map(|x| x.parse().unwrap()).collect();
    assert!(p.len() == 3 && p[1] < 60 && p[2] < 60, "{clock}");
    p[0] * 3600 + p[1] * 60 + p[2]
}

fn number<T: std::str::FromStr>(s: &str) -> T {
    s.parse().unwrap_or_else(|_| panic!("not a number: {s:?}"))
}

fn json(body: &[&str]) -> serde_json::Value {
    serde_json::from_str(&body.join("\n")).unwrap()
}

fn read(bytes: &[u8]) -> Read {
    let text = String::from_utf8_lossy(bytes);
    assert!(text.starts_with("@@phoniquiti 1\n@@sys\n") && text.ends_with("\n@@end\n"));
    let mut out = Read::default();
    for section in text.strip_prefix("@@").unwrap().split("\n@@") {
        let mut body: Vec<&str> = section.lines().collect();
        let head: Vec<&str> = body.remove(0).split(' ').collect();
        out.names.push(head[0].into());
        match (head[0], &head[1..]) {
            ("phoniquiti", ["1"]) | ("end", []) => assert!(body.is_empty()),
            ("sys", []) => {
                assert_eq!(body.len(), 4);
                let up: Vec<f64> = body[0].split(' ').map(number).collect();
                let load: Vec<&str> = body[1].split(' ').collect();
                assert!(up.len() == 2 && load.len() == 5 && load[..3].iter().all(|l| number::<f64>(l) < 8.0));
                out.uptime = up[0];
                out.ticks = body[2].strip_prefix("cpu  ").unwrap().split(' ').map(number).collect();
                assert_eq!(out.ticks.len(), 10);
                let mem = body[3].strip_prefix("Mem:").unwrap().split_ascii_whitespace();
                let mem: Vec<u64> = mem.map(number).collect();
                assert!(mem.len() == 6 && mem[0] == mem[1] + mem[2]);
            }
            ("ports", []) => {
                let ports = body.iter().map(|l| {
                    let f: Vec<&str> = l.split(' ').collect();
                    assert!(f.len() == 5 && (f[1] == "wan") == (f[0] == "1"), "{l}");
                    (number(f[0]), (number(f[2]), number(f[3]), number(f[4])))
                });
                out.ports = ports.collect();
                assert_eq!(out.ports.len(), 5);
            }
            ("heat", []) => assert!(body.len() == 1 && (50.0..80.0).contains(&number::<f64>(body[0]))),
            ("air", [chip]) => {
                let f: Vec<f64> = body[0].split(' ').map(number).collect();
                assert!(body.len() == 1 && f.len() == 3 && f[0] > 0.0 && f[1] >= 0.0 && f[0] + f[1] < 100.0, "{chip}");
            }
            ("jacks", []) => {
                for l in body {
                    let (mac, jack) = l.split_once(' ').unwrap();
                    assert!(out.ports[&number(jack)].0 > 0, "{l}");
                    assert!(out.jacks.insert(mac.into(), number(jack)).is_none());
                }
            }
            ("channels", [chip]) => {
                let offered: Vec<u16> = body.iter().flat_map(|l| l.split(' ')).map(number).collect();
                // Never the link to the satellites.
                let right = match *chip {
                    "wifi1" => offered.iter().all(|c| (1..=11).contains(c)) && offered.len() == 11,
                    "wifi0" => offered.iter().all(|c| (36..=64).contains(c)) && offered.len() == 8,
                    _ => false,
                };
                assert!(right, "{chip}: {offered:?}");
            }
            ("switches", []) => {
                for l in &body {
                    let f: Vec<&str> = l.split(' ').collect();
                    assert!(
                        matches!(f[..], ["lights", "on" | "off"] | ["port", "2" | "3" | "4" | "5", "off"])
                            || matches!(f[..], ["blocked", mac] if mac.starts_with("0") && mac.len() == 17),
                        "{l}"
                    );
                }
                out.switches = body.iter().map(|l| l.to_string()).collect();
            }
            ("internet", []) => assert_eq!(body, ["1"]),
            ("topology", []) => {
                for l in body {
                    let f: Vec<&str> = l.split(':').collect();
                    assert!(f.len() == 4 && ["NORMAL", "BACKHAUL"].contains(&f[0]) && f[1] == "AP", "{l}");
                    out.radios.push(f[3].into());
                }
                out.radios.sort();
            }
            ("radio", [_]) => assert!(body.len() == 1 && (2.0..6.0).contains(&number::<f64>(body[0]))),
            ("sta", [radio]) => read_stations(&mut out, radio, &body),
            ("ap", [mac]) => read_counters(out.rows.get_mut(*mac).expect("a listed station"), &body),
            ("satellite", [_]) => {
                let f: Vec<&str> = body[0].split(' ').collect();
                assert!(body.len() == 1 && f.len() == 9 && f[2] == "SXS80" && f[7] == "5GHz", "{f:?}");
                assert_eq!((f[3] == "-100", f[6] == "None"), (f[8] == "0", f[8] == "0"));
                out.satellites.insert(f[0].to_lowercase(), (number(f[3]), number(f[8]), false));
            }
            ("satping", [mac]) => {
                if let [reply] = body[..] {
                    assert!(reply.starts_with("64 bytes from 192.168.50.1") && reply.ends_with(" ms"));
                    out.satellites.get_mut(&mac.to_lowercase()).unwrap().2 = true;
                } else {
                    assert!(body.is_empty());
                }
            }
            ("satdevices", [at]) => {
                out.attached_at = number(at);
                for sat in json(&body).as_array().unwrap() {
                    let (mac, list) = sat.as_object().unwrap().iter().next().unwrap();
                    let list = list.as_array().unwrap().iter().map(read_attached);
                    out.attached.insert(mac.to_lowercase(), list.collect());
                }
            }
            ("linkrate", [mac, at]) => {
                let macs = body.iter().map(|l| {
                    let f: Vec<&str> = l.split(' ').collect();
                    assert!(f.len() == 3 && number::<u32>(f[1]) > 0 && number::<u32>(f[2]) > 0, "{l}");
                    f[0].to_lowercase()
                });
                out.link_rates.insert(mac.to_lowercase(), (number(at), macs.collect()));
            }
            ("devices", [at]) => {
                out.devices_at = number(at);
                for d in json(&body).as_array().unwrap() {
                    let f = |k: &str| d[k].as_str().unwrap().to_string();
                    assert_eq!(d.as_object().unwrap().len(), 7);
                    let entry = (f("DeviceName"), f("ConnectionInterface"), f("ConnAPMac").to_lowercase());
                    assert!(out.devices.insert(f("DeviceMAC").to_lowercase(), entry).is_none());
                }
            }
            ("leases", []) => {
                for l in body {
                    let f: Vec<&str> = l.split(';').collect();
                    assert!(f.len() == 3 && f[1].starts_with("192.168.50."), "{l}");
                    assert!(out.leases.insert(f[0].to_lowercase(), f[2].into()).is_none());
                }
            }
            ("satlog", []) => out.log = body.iter().map(|l| l.to_string()).collect(),
            other => panic!("unexpected section {other:?}"),
        }
    }
    out
}

/// From the left up to RXSEQ, from the right for the last three, as the
/// format document says.
fn read_stations(out: &mut Read, radio: &str, body: &[&str]) {
    assert!(body[0].starts_with("ADDR  "));
    let mut lines = body.iter();
    while let Some(l) = lines.next() {
        if l.starts_with("ADDR") {
            out.headers += 1;
            assert_eq!(l, &body[0]);
            continue;
        }
        let f: Vec<&str> = l.split_ascii_whitespace().collect();
        let mode = f.iter().find(|x| x.starts_with("IEEE80211_MODE_")).unwrap();
        assert!(["HE80", "VHT80", "_HT20"].iter().any(|w| mode.ends_with(w)), "{mode}");
        let last: Vec<u8> = f[f.len() - 3..].iter().map(|x| number(x)).collect();
        assert!(last[0] == last[1] && last[2] < 2);
        let clocks: Vec<&&str> = f[1..].iter().filter(|x| x.contains(':')).collect();
        assert_eq!(clocks.len(), 1);
        let snr = lines.next().unwrap().strip_prefix(" SNR\t\t\t\t: ").unwrap();
        let rssi: i32 = number(f[5]);
        assert!(number::<i32>(snr) > 0 && number::<i32>(f[6]) <= rssi && rssi <= number(f[7]), "{l}");
        number::<u32>(f[4].strip_suffix('M').unwrap());
        let row = Row {
            radio: radio.into(),
            connected: secs(clocks[0]),
            idle: number(f[8]),
            rssi,
            row_tx: number(f[3].strip_suffix('M').unwrap()),
            ap_tx: 0,
            ap_rx: 0,
            tx_bytes: 0,
            rx_bytes: 0,
        };
        assert!(row.idle <= row.connected);
        assert!(out.rows.insert(f[0].into(), row).is_none());
    }
}

fn read_counters(row: &mut Row, body: &[&str]) {
    const LABELS: [&str; 6] = [
        "Tx Success Data Bytes",
        "Rx Data Bytes",
        "Average Tx Rate (kbps)",
        "Average Rx Rate (kbps)",
        "Rx RSSI",
        "Band Width",
    ];
    assert!(body.len() == 7 && body[6].starts_with("chainmask (NSS) "));
    let value = |i: usize| number::<u64>(body[i].strip_prefix(&format!("{:<32}= ", LABELS[i])).unwrap());
    let v: Vec<u64> = (0..6).map(value).collect();
    (row.tx_bytes, row.rx_bytes, row.ap_tx, row.ap_rx) = (v[0], v[1], v[2] as u32, v[3] as u32);
}

/// The address and the link time.
fn read_attached(d: &serde_json::Value) -> (String, String) {
    let f = |k: &str| d[&format!("attached {k}")].as_str().unwrap();
    assert_eq!(d.as_object().unwrap().len(), 8);
    let score: u32 = number(f("rssi"));
    if f("connection type") == "wired" {
        assert!(score == 100 && f("link time").is_empty() && number::<u8>(f("wired port")) > 0);
    } else {
        assert!((1..100).contains(&score) && f("wired port").is_empty() && secs(f("link time")) >= 0);
    }
    (f("device mac address").to_lowercase(), f("link time").to_string())
}

fn story() -> DemoSource {
    DemoSource::with_scene(START, Scene::Story)
}

fn at(source: &DemoSource, t: i64) -> (Read, Option<bool>) {
    let p = source.at(START + t).unwrap();
    assert_eq!(p.taken_at, START + t);
    (read(&p.text), p.canary_ok)
}

/// What the checks of one poll add up to, for each satellite.
fn states(r: &Read) -> (SatState, SatState) {
    let state = |sat: &str, radio: &str, deaf: SatState| {
        let (dbm, status, ping) = r.satellites[sat];
        let linked = r.rows.get(radio);
        assert_eq!(linked.is_some(), status != 0);
        assert!(linked.is_none_or(|row| row.radio == "ath2" && row.rssi == dbm));
        match (linked.is_some(), ping) {
            (true, true) => SatState::Up,
            (true, false) => deaf,
            (false, false) => SatState::Down,
            (false, true) => panic!("a ping without a link"),
        }
    };
    // Only Upstairs ever hangs; `canary_ok` tells the two apart.
    (state(UPSTAIRS, UPSTAIRS_RADIO, SatState::Hung), state(GARAGE, GARAGE_RADIO, SatState::Degraded))
}

// ---------------------------------------------------------------------------
// The live story
// ---------------------------------------------------------------------------

#[test]
fn the_same_moment_gives_the_same_bytes() {
    let (a, b) = (story(), story());
    for t in (0..2 * LOOP).rev().step_by(37) {
        match (a.at(START + t), b.at(START + t)) {
            (Ok(x), Ok(y)) => {
                assert!(x.text == y.text && x.canary_ok == y.canary_ok);
                states(&read(&x.text));
            }
            (x, y) => assert_eq!(x.unwrap_err(), y.unwrap_err()),
        }
    }
    assert_ne!(a.at(START).unwrap().text, a.at(START + 5).unwrap().text);
    // A clock that steps back stays at the beginning.
    assert_eq!(a.at(START - 90).unwrap().text, a.at(START).unwrap().text);
}

#[test]
fn every_poll_has_the_routers_layout_and_the_right_moment() {
    let demo = story();
    let mut before: Option<(i64, Read)> = None;
    let mut counters: HashMap<String, (i64, Row)> = HashMap::new();
    let mut reconnects = 0;
    for t in (0..2 * LOOP).step_by(5) {
        let m = t % LOOP;
        if (840..900).contains(&m) {
            assert_eq!(demo.at(START + t).unwrap_err(), SourceError::Unreachable);
            continue;
        }
        let (r, canary) = at(&demo, t);
        let now = START + t;

        // Sections and their order.
        let mut want = vec!["phoniquiti", "sys", "ports", "heat", "internet", "topology"];
        r.radios.iter().for_each(|_| want.extend(["radio", "sta"]));
        r.rows.iter().for_each(|_| want.push("ap"));
        want.extend([
            "satellite",
            "satping",
            "satellite",
            "satping",
            "air",
            "air",
            "air",
            "jacks",
            "channels",
            "channels",
            "switches",
        ]);
        want.extend(["satdevices", "linkrate", "linkrate"]);
        want.extend(["devices", "leases", "satlog", "end"]);
        assert_eq!(r.names, want, "at {t}");
        assert!(r.headers > r.radios.len(), "no repeated header at {t}");

        assert!(r.switches.is_empty(), "nobody pressed anything");

        // Both satellites.
        let upstairs = match m {
            360..510 => SatState::Hung,
            510..600 | 660..668 => SatState::Down,
            _ => SatState::Up,
        };
        let garage = if (1080..1200).contains(&m) { SatState::Degraded } else { SatState::Up };
        assert_eq!(states(&r), (upstairs, garage), "at {t}");
        assert_eq!(canary, Some(!upstairs.is_dark()));
        assert_eq!(r.radios.contains(&"ath11".to_string()), upstairs != SatState::Down);

        // Their devices.
        assert!((0..10).contains(&(now - r.attached_at)));
        assert_eq!(r.attached.contains_key(UPSTAIRS), upstairs != SatState::Down, "at {t}");
        assert_eq!(r.attached[GARAGE].len(), 5);
        let (rates_at, rated) = &r.link_rates[GARAGE];
        assert!((0..900).contains(&(now - rates_at)) && rated.len() == 5);
        assert!((0..900).contains(&(now - r.link_rates[UPSTAIRS].0)));

        // The router's list is old, and names the satellites.
        assert!((0..900).contains(&(now - r.devices_at)));
        assert_eq!((r.devices[UPSTAIRS].0.as_str(), r.devices[GARAGE].0.as_str()), ("Upstairs", "Garage"));

        // The tablet: one move, and a minute as a ghost.
        let upstairs_has = |mac: &str| r.attached.get(UPSTAIRS).is_some_and(|l| l.contains_key(mac));
        let gone_or_settling = (510..700).contains(&m);
        assert!(upstairs_has(TABLET) == (m >= 240) || gone_or_settling, "at {t}");
        assert_eq!(r.rows.contains_key(TABLET), m < 300, "at {t}");
        assert!(!(240..300).contains(&m) || r.rows[TABLET].idle == m - 240);

        // The red phone has been a ghost for hours.
        let ghost = &r.rows[RED_PHONE];
        assert!(ghost.idle > 3 * 3600 && ghost.connected > 99 * 3600 && ghost.ap_rx == 0 && ghost.row_tx == 6);
        assert_eq!(secs(&r.attached[GARAGE][RED_PHONE]), ghost.idle - (now - r.attached_at));

        // The new phone, known to the leases first.
        let phone = format!("02:00:5e:00:53:{:02x}", 0x60 + 37 * (t / LOOP));
        assert_eq!(r.rows.contains_key(&phone), m >= 120);
        assert_eq!(r.leases.contains_key(&phone), m >= 120);
        assert_eq!(r.devices.contains_key(&phone), m >= 780);

        // The log: true times, oldest first, nothing from the future.
        let mut last = String::new();
        assert!((12..=20).contains(&r.log.len()));
        for l in &r.log {
            let (time, _) = l.strip_prefix('{').unwrap().split_once("}[agent.c:").unwrap();
            let when = chrono::NaiveDateTime::parse_from_str(time, "%Y-%m-%d %H:%M:%S").unwrap();
            assert!(when.and_utc().timestamp() <= now && *time >= *last);
            last = time.into();
        }
        let dropped = chrono::DateTime::from_timestamp(now - m + 510, 0).unwrap().format("{%Y-%m-%d %H:%M:%S}");
        let line = format!("{dropped}[agent.c:416] satellite 00:00:5E:00:53:14 disconnect");
        assert_eq!(r.log.contains(&line), m >= 510, "at {t}");
        assert_eq!(r.log.last().unwrap().ends_with(" reconnect"), upstairs != SatState::Down);

        // Counters only ever grow while a connection lasts.
        for (mac, row) in &r.rows {
            if let Some((then, old)) = counters.get(mac) {
                if row.connected == old.connected + (t - then) {
                    assert!(row.tx_bytes >= old.tx_bytes && row.rx_bytes >= old.rx_bytes, "{mac} at {t}");
                } else {
                    assert!(row.connected < t - then && row.tx_bytes < old.tx_bytes, "{mac} at {t}");
                    reconnects += 1;
                }
            }
            counters.insert(mac.clone(), (t, row.clone()));
        }
        if let Some((then, old)) = before {
            assert_eq!((r.uptime - old.uptime).round() as i64, t - then);
            assert!(r.ticks.iter().zip(&old.ticks).all(|(new, old)| new >= old), "at {t}");
            let counted = r.ports.iter().zip(&old.ports);
            assert!(counted.into_iter().all(|(new, old)| new.1 .1 >= old.1 .1 && new.1 .2 >= old.1 .2), "at {t}");
            let total = |r: &Read| r.ticks.iter().sum::<u64>();
            assert_eq!(total(&r) - total(&old), 400 * (t - then) as u64);
        }
        before = Some((t, r));
    }
    // Upstairs twice in each loop; the tablet at the start of the second.
    assert_eq!(reconnects, 5);
}

#[test]
fn a_hung_satellite_stands_still() {
    let demo = story();
    let (a, b) = (at(&demo, 365).0, at(&demo, 505).0);
    assert_eq!(a.rows[UPSTAIRS_RADIO].tx_bytes, b.rows[UPSTAIRS_RADIO].tx_bytes);
    assert_eq!(b.rows[UPSTAIRS_RADIO].connected - a.rows[UPSTAIRS_RADIO].connected, 140);
    assert_eq!(a.attached[UPSTAIRS], b.attached[UPSTAIRS]);
    // Everyone is back a minute after the aftershock, with new connections.
    let after = at(&demo, 730).0;
    assert_eq!(after.attached[UPSTAIRS].len(), 8);
    assert!(after.attached[UPSTAIRS].values().all(|time| time.is_empty() || secs(time) < 70));
    assert_eq!(after.rows[UPSTAIRS_RADIO].connected, 730 - 668);
}

#[test]
fn backhaul_rates_are_right_two_times_in_three() {
    let demo = DemoSource::with_scene(START, Scene::Calm);
    let polls: Vec<Read> = (0..3600).step_by(5).map(|t| at(&demo, t).0).collect();
    for (radio, range, worst_best) in
        [(UPSTAIRS_RADIO, 1_700_000..=1_921_600, 1_921_600), (GARAGE_RADIO, 900_000..=1_201_000, 970_000)]
    {
        let tx: Vec<u32> = polls.iter().map(|r| r.rows[radio].ap_tx).collect();
        let (bad, good): (Vec<u32>, Vec<u32>) = tx.iter().partition(|r| **r == 48_000);
        assert_eq!(bad.len(), tx.len() / 3);
        assert!(good.iter().all(|r| range.contains(r)));
        assert!(polls.iter().all(|r| range.contains(&r.rows[radio].ap_rx)));
        // The highest reading of nearly every minute is close to the best.
        let high = tx.windows(12).filter(|w| w.iter().any(|r| *r >= worst_best)).count();
        assert!(high * 100 > tx.len() * 95, "{high}");
        assert!(polls.iter().any(|r| r.rows[radio].row_tx == 48));
    }
    let garage: BTreeSet<i32> = polls.iter().map(|r| r.rows[GARAGE_RADIO].rssi).collect();
    assert!(garage.len() > 3 && garage.iter().all(|r| (-72..=-64).contains(r)), "{garage:?}");
}

#[test]
fn the_network_has_its_oddities() {
    let demo = story();
    let raw = demo.at(START).unwrap().text;
    assert!(std::str::from_utf8(&raw).is_err(), "the cut name is not UTF-8");
    let (r, _) = at(&demo, 0);
    assert_eq!(r.devices.len(), 24 - 1 + 2);
    // Joined a moment ago: in the leases, not in the list.
    let laptop = "00:00:5e:00:53:4e";
    assert!(r.leases[laptop] == "SCHOOL-LAPTOP" && !r.devices.contains_key(laptop));
    assert!(r.attached[UPSTAIRS].contains_key(laptop) && !r.link_rates[UPSTAIRS].1.contains(&laptop.to_string()));
    assert_eq!(r.devices.values().filter(|d| d.0 == "Unknown").count(), 2);
    assert_eq!(r.leases.values().filter(|n| *n == "Unknown").count(), 2);
    assert_eq!(r.devices.values().filter(|d| d.1 == "wired").count(), 6);
    assert!(r.devices.values().any(|d| d.0.len() > 60 && d.0.is_ascii()));
    assert!(r.devices.values().any(|d| d.0.starts_with("書斎")));
    // In the second loop the first phone is still in the list, but gone.
    let (r, _) = at(&demo, LOOP + 5);
    assert!(r.devices.contains_key(FIRST_NEW_PHONE) && r.leases.contains_key(FIRST_NEW_PHONE));
    assert!(!r.rows.contains_key(FIRST_NEW_PHONE));
}

// ---------------------------------------------------------------------------
// Scenes
// ---------------------------------------------------------------------------

#[test]
fn scenes_hold_for_ever() {
    use SatState::*;
    let times = [0, 25, 30, 35, 125, 400, 845, 1100, 1800, 5000, 90_000, 9_000_000];
    for (scene, upstairs, garage) in
        [(Scene::Calm, Up, Up), (Scene::Hung, Hung, Up), (Scene::Down, Down, Up), (Scene::Degraded, Up, Degraded)]
    {
        let demo = DemoSource::with_scene(START, scene);
        for t in times {
            let (r, canary) = at(&demo, t);
            let upstairs = if t < 30 { Up } else { upstairs };
            assert_eq!(states(&r), (upstairs, garage), "{scene:?} at {t}");
            assert_eq!(canary, Some(!upstairs.is_dark()));
            assert!(r.rows[TABLET].idle < 60 && !r.leases.values().any(|n| n == "VISITOR-PHONE"));
            assert_eq!((r.devices[UPSTAIRS].0.as_str(), r.devices[GARAGE].0.as_str()), ("Upstairs", "Garage"));
        }
    }
    let new = DemoSource::with_scene(START, Scene::NewDevice);
    let gone = DemoSource::with_scene(START, Scene::Unreachable);
    for t in times {
        let (r, _) = at(&new, t);
        assert_eq!(r.rows[FIRST_NEW_PHONE].connected, t + 20);
        assert_eq!(states(&r), (Up, Up));
        if t < 30 {
            assert_eq!(states(&at(&gone, t).0), (Up, Up));
        } else {
            assert_eq!(gone.at(START + t).unwrap_err(), SourceError::Unreachable);
        }
    }
    assert!(!at(&new, 0).0.devices.contains_key(FIRST_NEW_PHONE));
}

// ---------------------------------------------------------------------------
// Addresses
// ---------------------------------------------------------------------------

/// Every MAC and IPv4 address in a text, wherever it stands.
fn addresses(text: &str) -> (BTreeSet<Mac>, BTreeSet<String>) {
    let mut macs = BTreeSet::new();
    for w in text.as_bytes().windows(17) {
        let fits = |(i, b): (usize, &u8)| if i % 3 == 2 { *b == b':' } else { b.is_ascii_hexdigit() };
        if w.iter().enumerate().all(fits) {
            macs.insert(std::str::from_utf8(w).unwrap().parse().unwrap());
        }
    }
    let is_ip = |w: &&str| w.split('.').count() == 4 && w.split('.').all(|p| p.parse::<u8>().is_ok());
    let words = text.split(|c: char| !(c.is_ascii_alphanumeric() || c == '.'));
    (macs, words.filter(is_ip).map(String::from).collect())
}

fn assert_fictional(text: &str) -> BTreeSet<Mac> {
    let (macs, ips) = addresses(text);
    for m in &macs {
        assert!(matches!(m.0, [0x00 | 0x02 | 0x06, 0x00, 0x5e, 0x00, 0x53, _]), "{m}");
        assert_eq!(m.0[0] == 0x06, [0x17, 0x2b].contains(&m.0[5]), "{m}");
    }
    assert!(ips.iter().all(|ip| ip.starts_with("192.168.50.")), "{ips:?}");
    macs
}

#[test]
fn the_matcher_finds_addresses() {
    let (macs, ips) = addresses("x=AA:bb:CC:dd:EE:ff;192.168.1.7 V4.3.3.200 \"1.2.3.4\",1.300.2.3");
    assert_eq!(macs.iter().map(Mac::to_string).collect::<Vec<_>>(), ["aa:bb:cc:dd:ee:ff"]);
    assert_eq!(ips.into_iter().collect::<Vec<_>>(), ["1.2.3.4", "192.168.1.7"]);
}

#[test]
fn addresses_are_fictional_and_units_never_confused() {
    let demo = story();
    let mut all = BTreeSet::new();
    let mut phones = BTreeSet::new();
    // Until the new phones' addresses come round again.
    for n in 0..160 {
        for m in [130, 550, 1700] {
            let raw = demo.at(START + n * LOOP + m).unwrap().text;
            all.extend(assert_fictional(&String::from_utf8_lossy(&raw)));
            if m == 1700 {
                let visitors = read(&raw).devices.into_iter().filter(|d| d.1 .0 == "VISITOR-PHONE");
                phones.extend(visitors.map(|d| d.0));
            }
        }
    }
    assert_eq!(phones.len(), 160);
    let units: [Mac; 3] = ["00:00:5e:00:53:01", UPSTAIRS, GARAGE].map(|m| m.parse().unwrap());
    let rest = all.into_iter().filter(|m| !units.contains(m));
    let (radios, clients): (Vec<Mac>, Vec<Mac>) = rest.partition(|m| m.0[0] == 0x06);
    assert_eq!((radios.len(), clients.len()), (2, 24 + 160));
    let matches = |unit: &Mac, list: &[Mac]| list.iter().filter(|m| unit.same_unit(m)).count();
    for (i, unit) in units.iter().enumerate() {
        assert_eq!((matches(unit, &units), matches(unit, &clients)), (1, 0));
        assert_eq!(matches(unit, &radios), usize::from(i > 0));
    }
    assert!(units[1].same_unit(&UPSTAIRS_RADIO.parse().unwrap()));
    assert!(radios.iter().all(|r| matches(r, &radios) == 1 && matches(r, &clients) == 0));
}

// ---------------------------------------------------------------------------
// The days before
// ---------------------------------------------------------------------------

/// `MemoryHistory`, with minutes that are found quickly.
#[derive(Default)]
struct QuickHistory {
    rest: MemoryHistory,
    minutes: Mutex<BTreeMap<(Mac, Ts), BackhaulMinute>>,
}

impl History for QuickHistory {
    fn record_minute(&self, m: &BackhaulMinute) -> anyhow::Result<()> {
        assert!(self.minutes.lock().unwrap().insert((m.satellite, m.ts), m.clone()).is_none(), "twice: {}", m.ts);
        Ok(())
    }
    fn save_outage(&self, o: &Outage) -> anyhow::Result<i64> {
        self.rest.save_outage(o)
    }
    fn last_outage(&self, satellite: &Mac) -> anyhow::Result<Option<Outage>> {
        self.rest.last_outage(satellite)
    }
    fn record_event(&self, e: &Event) -> anyhow::Result<()> {
        self.rest.record_event(e)
    }
    fn note_devices(&self, now: Ts, present: &[Mac]) -> anyhow::Result<HashMap<Mac, DeviceMemory>> {
        self.rest.note_devices(now, present)
    }
    fn prune(&self, now: Ts, days: u32) -> anyhow::Result<()> {
        self.rest.prune(now, days)
    }
}

struct Past {
    minutes: BTreeMap<(Mac, Ts), BackhaulMinute>,
    outages: Vec<Outage>,
    events: Vec<Event>,
    devices: HashMap<Mac, DeviceMemory>,
}

fn past() -> Past {
    let h = QuickHistory::default();
    let began = std::time::Instant::now();
    seed_history(&h, START).unwrap();
    println!("seeded in {:?}", began.elapsed());
    let rest = h.rest.inner.into_inner().unwrap();
    Past { minutes: h.minutes.into_inner().unwrap(), outages: rest.outages, events: rest.events, devices: rest.devices }
}

fn satellites() -> [Mac; 2] {
    [UPSTAIRS, GARAGE].map(|m| m.parse().unwrap())
}

#[test]
fn six_believable_outages() {
    let past = past();
    assert_eq!(past.outages.len(), 6);
    for o in &past.outages {
        let ended = o.ended_at.unwrap();
        assert!(START - 30 * 86_400 < o.started_at && ended < START && o.kind.is_dark());
        assert_eq!(ended - o.started_at > o.dark_s, o.aftershocks > 0);
        assert!(past.events.iter().any(|e| e.at == o.started_at && e.mac == Some(o.satellite)));
        assert!(past.events.iter().any(|e| e.at == ended && e.text.ends_with(" is back")));
    }
    let count = |f: fn(&Outage) -> bool| past.outages.iter().filter(|o| f(o)).count();
    assert_eq!(count(|o| o.kind == SatState::Hung && o.dark_s == 17 * 60), 1);
    assert_eq!((count(|o| o.requested), count(|o| o.requested && o.dark_s == 180)), (1, 1));
    assert!(count(|o| o.aftershocks > 0) >= 2);
}

#[test]
fn past_minutes_agree_with_the_outages() {
    let past = past();
    let (first, last) = (START - 30 * 86_400, START - 60);
    assert!(past.minutes.values().all(|m| m.ts % 60 == 0 && m.ts >= first && m.ts <= last));
    for sat in satellites() {
        let mine: Vec<&BackhaulMinute> = past.minutes.values().filter(|m| m.satellite == sat).collect();
        let outages: Vec<&Outage> = past.outages.iter().filter(|o| o.satellite == sat).collect();
        // The gaps: 47, 12 and 26 minutes.
        let missing = 43_200 - mine.len();
        assert!((85..=92).contains(&missing), "{missing}");
        let (mut dark, mut unknown) = (0, 0);
        for m in mine {
            let during = outages.iter().find(|o| m.ts + 60 > o.started_at && m.ts < o.ended_at.unwrap());
            if m.state.is_dark() {
                dark += 1;
                assert!(during.is_some(), "dark without an outage at {}", m.ts);
            } else if let Some(o) = during {
                // Only the pause before an aftershock is light.
                assert!(o.aftershocks > 0 && m.ts > o.started_at);
            }
            let values = [m.tx_mbps, m.rx_mbps, m.rssi_dbm, m.snr_db];
            assert!(values.iter().flatten().all(|v| v.min <= v.avg && v.avg <= v.max), "{m:?}");
            assert!(m.tx_mbps.is_none_or(|v| v.min > 550.0 && v.max < 2402.0), "{m:?}");
            match m.state {
                SatState::Unknown => {
                    unknown += 1;
                    assert!(m.samples == 0 && values.iter().all(Option::is_none) && during.is_none());
                }
                SatState::Down => assert!(m.samples == 12),
                _ => assert!(m.samples > 0 && values.iter().all(Option::is_some)),
            }
        }
        assert!((3..=4).contains(&unknown));
        assert!(dark * 60 >= outages.iter().map(|o| o.dark_s).sum::<i64>(), "{dark}");
    }
    assert!(past.minutes.values().any(|m| m.state == SatState::Down && m.tx_mbps.is_none()));
    assert!(past.minutes.values().any(|m| m.state == SatState::Degraded));
}

#[test]
fn garage_suffers_in_the_evening() {
    let past = past();
    let zone = chrono::DateTime::from_timestamp(START, 0).unwrap().with_timezone(&chrono::Local);
    let offset = i64::from(zone.offset().local_minus_utc());
    let average = |sat: Mac, hours: std::ops::Range<i64>| {
        let wanted =
            |m: &&BackhaulMinute| m.satellite == sat && hours.contains(&((m.ts + offset).rem_euclid(86_400) / 3600));
        let all: Vec<f32> = past.minutes.values().filter(wanted).filter_map(|m| m.tx_mbps).map(|v| v.avg).collect();
        all.iter().sum::<f32>() / all.len() as f32
    };
    let [upstairs, garage] = satellites();
    assert!(average(garage, 8..14) - average(garage, 19..22) > 120.0);
    assert!(average(upstairs, 19..22) > 1750.0);
}

#[test]
fn past_events_make_sense() {
    let past = past();
    assert!((130..=170).contains(&past.events.len()), "{}", past.events.len());
    assert!(past.events.is_sorted_by_key(|e| e.at) && past.events.last().unwrap().at <= START - 60);
    let mut here: HashMap<Mac, bool> = HashMap::new();
    for e in &past.events {
        assert!(!e.text.starts_with(' ') && !e.text.is_empty(), "{e:?}");
        let is_here = match e.kind {
            EventKind::Joined | EventKind::NewDevice => true,
            EventKind::Left => false,
            EventKind::Moved => {
                assert!(*here.entry(e.mac.unwrap()).or_insert(true));
                continue;
            }
            _ => continue,
        };
        assert_ne!(here.insert(e.mac.unwrap(), is_here), Some(is_here), "{e:?}");
    }
    let texts: Vec<&str> = past.events.iter().map(|e| e.text.as_str()).collect();
    assert_fictional(&texts.join("\n"));
}

#[test]
fn the_live_story_carries_on_where_the_past_ends() {
    let (past, demo) = (past(), story());
    let (r, _) = at(&demo, 0);

    // Everyone at the start is known. The new phones are not.
    assert_eq!(r.leases.len(), 24);
    for mac in r.leases.keys() {
        let d = past.devices[&mac.parse::<Mac>().unwrap()];
        assert!(!d.is_new && d.first_seen == START - 30 * 86_400);
    }
    assert_eq!((past.devices.len(), past.devices.values().filter(|d| d.is_new).count()), (26, 2));
    for n in 0..160 {
        let r = at(&demo, n * LOOP + 125).0;
        let new: Vec<&String> = r.rows.keys().filter(|m| m[15..] >= *"60").collect();
        assert!(new.len() == 1 && !past.devices.contains_key(&new[0].parse().unwrap()), "{new:?}");
    }
    let macs: Vec<String> = past.devices.keys().map(Mac::to_string).collect();
    assert_fictional(&macs.join("\n"));

    // Connections began when the past says so.
    for (sat, radio) in satellites().into_iter().zip([UPSTAIRS_RADIO, GARAGE_RADIO]) {
        let ends = past.outages.iter().filter(|o| o.satellite == sat).filter_map(|o| o.ended_at);
        assert_eq!(Some(START - r.rows[radio].connected), ends.max());
    }
    let recent = past.events.iter().filter(|e| e.kind == EventKind::Joined && e.at > START - 86_400);
    assert_eq!(recent.clone().count(), 6);
    for e in recent {
        let mac = e.mac.unwrap().to_string();
        let on_router = r.rows.get(&mac).map(|row| row.connected);
        let upstairs = || r.attached[UPSTAIRS].get(&mac).map(|time| secs(time) + START - r.attached_at);
        assert_eq!(on_router.or_else(upstairs), Some(START - e.at), "{e:?}");
    }
}
