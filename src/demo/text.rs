//! Writes the story as the router's `poll` command would print it. The layout
//! is `docs/poll-format.md`, down to the spaces.

use super::net::*;
use super::story::{Seen, Story};
use crate::model::{Band, Mac, SatState, Switch, Ts};
use std::io::Write;

const HEADER: &str = "ADDR               AID CHAN TXRATE RXRATE RSSI MINRSSI MAXRSSI IDLE  TXSEQ  RXSEQ  CAPS XCAPS ACAPS     \
                      ERP    STATE MAXRATE(DOT11) HTCAPS   VHTCAPS ASSOCTIME    IEs   MODE RXNSS TXNSS                   \
                      PSMODE";
/// The router refreshes its device list and link rates this rarely.
const SLOW: i64 = 15 * MIN;
/// How far into each quarter of an hour that happens.
const DEVICES_AT: i64 = 13 * MIN;
const NOISE_FLOOR: i32 = -92;

/// Writing to memory cannot fail.
macro_rules! line {
    ($out:expr, $($arg:tt)*) => {{ let _ = writeln!($out, $($arg)*); }};
}

/// One row of a radio's station list.
struct Station {
    mac: Mac,
    phy: &'static Phy,
    channel: u16,
    dbm: i32,
    /// The usual signal, which the lowest and highest hang on.
    usual_dbm: i32,
    idle: i64,
    connected: i64,
    power_save: u8,
    /// Rates in the station list and in `apstats`: two readings, which do not
    /// have to agree.
    row_kbps: (u32, u32),
    ap_kbps: (u32, u32),
    tx_bytes: u64,
    rx_bytes: u64,
}

pub fn poll(story: &Story, start: Ts, t: i64) -> Vec<u8> {
    let mut out = Vec::with_capacity(24_000);
    line!(out, "@@phoniquiti 1");
    system(&mut out, t, t - story.boot(t));
    ports(&mut out, story, t);
    line!(out, "@@internet\n1");
    stations(&mut out, story, t);
    satellites(&mut out, story, t);
    air(&mut out, t);
    jacks(&mut out, story, t);
    channels(&mut out);
    switches(&mut out, story, t);
    satellite_devices(&mut out, story, start, t);
    link_rates(&mut out, story, start, t);
    devices(&mut out, story, start, t);
    leases(&mut out, story, t);
    satellite_log(&mut out, story, start, t);
    line!(out, "@@end");
    out
}

fn upper(mac: Mac) -> String {
    mac.to_string().to_uppercase()
}

/// As the satellites and the router's lists spell it: upper case, except
/// made-up addresses on a satellite.
fn on_satellite(mac: Mac) -> String {
    if mac.is_private() {
        mac.to_string()
    } else {
        upper(mac)
    }
}

/// Hours are not cut at 99.
fn clock(secs: i64) -> String {
    format!("{:02}:{:02}:{:02}", secs / HOUR, secs / MIN % 60, secs % 60)
}

/// The last time up to `t` that something done every `period` seconds, at
/// `phase`, was done.
fn last_tick(t: i64, phase: i64, period: i64) -> i64 {
    t - (t - phase).rem_euclid(period)
}

fn system(out: &mut Vec<u8>, t: i64, up: i64) {
    const CORES: i64 = 4;
    let busy = grow(901, up, 47.0);
    let part = |percent: u64| busy * percent / 100;
    let waiting = grow(902, up, 0.003);
    let ticks = (up * CORES * 100) as u64;
    let parts = [part(24), part(42), part(10), part(23)];
    let idle = ticks - parts.iter().sum::<u64>() - waiting;
    let load = 2.1 + 0.8 * noise(903, t, 120);
    let (load5, load15) = (2.2 + 0.4 * noise(904, t, 600), 2.3 + 0.2 * noise(905, t, 1800));
    line!(out, "@@sys");
    line!(out, "{up}.{:02} {}.{:02}", hash(906, t) % 40, idle / 100, idle % 100);
    line!(out, "{load:.2} {load5:.2} {load15:.2} 2/{} {}", 318 + hash(907, t) % 9, 2000 + (up * 3) % 30_000);
    line!(out, "cpu  {} 0 {} {idle} {waiting} {} {} 0 0 0", parts[0], parts[1], parts[2], parts[3]);
    let total = 890_560;
    let used = 429_000 + (12_000.0 * noise(908, t, 300)) as i64;
    line!(out, "Mem:{total:>15}{used:>11}{:>11}{:>11}{:>11}{:>11}", total - used, 14_600, 13_316, 69_712);
}

/// The router's jacks: number, side, speed, bytes in and out.
fn ports(out: &mut Vec<u8>, story: &Story, t: i64) {
    let up = t - story.boot(t);
    let (down, up_per_s) = INTERNET_PER_S;
    line!(out, "@@ports");
    let plugged = story.present(t);
    for port in 2..=5 {
        let dev = plugged.iter().find(|s| s.unit == Unit::Router && matches!(s.dev.via, Via::Wired(p, _) if p == port));
        let mbps = dev.map_or(0, |s| if let Via::Wired(_, mbps) = s.dev.via { mbps } else { 0 });
        let per_s = if dev.is_some() { 6e5 / f64::from(port) } else { 0.0 };
        let seed = 0xd000 + u64::from(port);
        line!(out, "{port} lan {mbps} {} {}", grow(seed, up, per_s / 5.0), grow(seed + 16, up, per_s));
    }
    line!(out, "1 wan 2500 {} {}", grow(0xd001, up, down), grow(0xd011, up, up_per_s));
    line!(out, "@@heat\n{:.0}", temperature(t, 0.4));
}

fn air(out: &mut Vec<u8>, t: i64) {
    for chip in &CHIPS {
        let (own, others) = chip.busy(t, 0.4);
        line!(out, "@@air {}\n{own:.0} {others:.0} {}", chip.name, chip.networks);
    }
}

fn jacks(out: &mut Vec<u8>, story: &Story, t: i64) {
    line!(out, "@@jacks");
    for s in story.present(t).iter().filter(|s| s.unit == Unit::Router) {
        if let Via::Wired(port, _) = s.dev.via {
            line!(out, "{} {port}", s.dev.mac);
        }
    }
}

/// Never those of the link to the satellites.
fn channels(out: &mut Vec<u8>) {
    line!(out, "@@channels wifi1\n1 7 2 8 3 9 4 10 5 11 6");
    line!(out, "@@channels wifi0\n36 52 40 56 44 60 48 64");
}

fn switches(out: &mut Vec<u8>, story: &Story, t: i64) {
    line!(out, "@@switches");
    if let Some(on) = story.lights(t) {
        line!(out, "lights {}", if on { "on" } else { "off" });
    }
    let off = story.off(t);
    for what in &off {
        if let Switch::Port(n) = what {
            line!(out, "port {n} off");
        }
    }
    for what in &off {
        if let Switch::Device(mac) = what {
            line!(out, "blocked {mac}");
        }
    }
}

// ---------------------------------------------------------------------------
// Radios
// ---------------------------------------------------------------------------

fn satellite_dbm(unit: Unit, t: i64) -> i32 {
    let (usual, swing) = if unit == Unit::Garage { (-68, 3.0) } else { (-52, 2.0) };
    usual + (swing * noise(unit.seed() + 0x3000, t, 90)).round() as i32
}

/// One reading in three shows the slow rate of the last control frame.
fn is_false_reading(seed: u64, t: i64) -> bool {
    let slot = t.div_euclid(5);
    hash(seed, slot.div_euclid(3)) % 3 == slot.rem_euclid(3) as u64
}

fn stations(out: &mut Vec<u8>, story: &Story, t: i64) {
    let mut on_2g = vec![];
    let mut on_5g = vec![];
    let mut backhaul = vec![];
    let on = (story.channel(Band::G24, t), story.channel(Band::G5, t));
    let rates = |phy: &Phy, seed: u64, doubtful: bool| {
        let (tx, rx) = (pick(phy.kbps, seed + 0x4000, t / 20), pick(phy.kbps, seed + 0x5000, t / 20));
        let read = |salt| if doubtful && is_false_reading(seed + salt, t) { 48_000 } else { tx };
        ((read(0x6000), rx), (read(0x7000), rx))
    };
    let mut add = |dev: &Dev, since: i64, left: Option<i64>| {
        let Via::Wifi(phy, usual) = dev.via else { return };
        let seed = dev.seed();
        let sleepy = dev.mac.is_private();
        let usual_dbm = if left.is_some() { usual - 20 } else { usual };
        let (row_kbps, ap_kbps) = match left {
            Some(_) => ((6_000, 0), (6_000, 0)),
            None => rates(phy, seed, sleepy),
        };
        let connected = t - since;
        let active = left.map_or(connected, |left| left - since);
        let station = Station {
            mac: dev.mac,
            phy,
            channel: if phy.band == "5G" { on.1 } else { on.0 },
            dbm: usual_dbm + (3.0 * noise(seed + 0x3000, t, 60)).round() as i32,
            usual_dbm,
            idle: match left {
                Some(left) => t - left,
                None => ((hash(seed + 0x8000, t) % if sleepy { 40 } else { 6 }) as i64).min(connected),
            },
            connected,
            power_save: u8::from(sleepy && hash(seed + 0x9000, t / 15) % 3 > 0),
            row_kbps,
            ap_kbps,
            tx_bytes: grow(seed + 0x1000, active, dev.per_s),
            rx_bytes: grow(seed + 0x2000, active, dev.per_s / 7.0),
        };
        if phy.band == "5G" { &mut on_5g } else { &mut on_2g }.push(station);
    };
    for g in story.ghosts(t) {
        add(&g.dev, g.since, Some(g.left));
    }
    for s in story.present(t).iter().filter(|s| s.unit == Unit::Router) {
        add(&s.dev, s.since, None);
    }
    for (unit, phy, per_s) in [(Unit::Upstairs, &UPSTAIRS_LINK, 240e3), (Unit::Garage, &GARAGE_LINK, 65e3)] {
        if story.state(unit, t) == SatState::Down {
            continue;
        }
        let since = story.link_since(unit, t);
        let seed = unit.seed();
        let (row_kbps, ap_kbps) = rates(phy, seed, true);
        // Nothing gets through a hung satellite.
        let active = story.last_word(unit, t) - since;
        backhaul.push(Station {
            mac: unit.radio(),
            phy,
            channel: phy.channel,
            dbm: satellite_dbm(unit, t),
            usual_dbm: if unit == Unit::Garage { -68 } else { -52 },
            idle: 0,
            connected: t - since,
            power_save: 0,
            row_kbps,
            ap_kbps,
            tx_bytes: grow(seed + 0x1000, active, per_s),
            rx_bytes: grow(seed + 0x2000, active, per_s / 6.0),
        });
    }

    // The router gives up its spare backhaul radio while Upstairs is gone.
    let spare = story.state(Unit::Upstairs, t) != SatState::Down;
    line!(out, "@@topology\nNORMAL:AP:wifi1:ath1");
    if spare {
        line!(out, "BACKHAUL:AP:wifi1:ath11");
    }
    line!(out, "NORMAL:AP:wifi0:ath0\nBACKHAUL:AP:wifi2:ath2");
    radio(out, "ath0", on.1, &on_5g);
    radio(out, "ath1", on.0, &on_2g);
    if spare {
        radio(out, "ath11", on.0, &[]);
    }
    radio(out, "ath2", UPSTAIRS_LINK.channel, &backhaul);
    for s in on_5g.iter().chain(&on_2g).chain(&backhaul) {
        line!(out, "@@ap {}", s.mac);
        line!(out, "Tx Success Data Bytes           = {}", s.tx_bytes);
        line!(out, "Rx Data Bytes                   = {}", s.rx_bytes);
        line!(out, "Average Tx Rate (kbps)          = {}", s.ap_kbps.0);
        line!(out, "Average Rx Rate (kbps)          = {}", s.ap_kbps.1);
        line!(out, "Rx RSSI                         = {}", s.dbm - NOISE_FLOOR + 3);
        line!(out, "Band Width                      = {}", s.phy.width);
        line!(out, "chainmask (NSS)                 tx({0}) rx({0})", s.phy.streams);
    }
}

fn radio(out: &mut Vec<u8>, name: &str, channel: u16, stations: &[Station]) {
    let mhz = if channel > 14 { 5000 + 5 * channel } else { 2407 + 5 * channel };
    // As the router writes it: 5.24, not 5.240.
    let frequency = f64::from(mhz) / 1000.0;
    line!(out, "@@radio {name}\n{frequency}\n@@sta {name}\n{HEADER}");
    for (i, s) in stations.iter().enumerate() {
        if i > 0 && i % 3 == 0 {
            line!(out, "{HEADER}");
        }
        line!(out, "{}\n SNR\t\t\t\t: {}", row(i + 1, s), s.dbm - NOISE_FLOOR);
    }
}

fn row(aid: usize, s: &Station) -> String {
    let p = s.phy;
    format!(
        "{} {aid:>4} {:>4} {:>3}M   {:>4}M {:>4}    {:>4}    {:>4} {:>4} {:>6} {:>7} {:>5} {:>5} NULL    0          \
         b {:>14} {:>15} {:>15} {}     RSN WME IEEE80211_MODE_{}  {} {}   {}  ",
        s.mac,
        s.channel,
        s.row_kbps.0 / 1000,
        s.row_kbps.1 / 1000,
        s.dbm,
        s.usual_dbm - 7,
        s.usual_dbm + 4,
        s.idle,
        0,
        65535,
        p.caps,
        p.xcaps,
        p.max_kbps,
        p.htcaps,
        p.vhtcaps,
        clock(s.connected),
        p.mode,
        p.streams,
        p.streams,
        s.power_save
    )
}

// ---------------------------------------------------------------------------
// Satellites
// ---------------------------------------------------------------------------

fn satellites(out: &mut Vec<u8>, story: &Story, t: i64) {
    for (i, unit) in Unit::SATELLITES.into_iter().enumerate() {
        let (mac, ip) = (upper(unit.mac()), unit.ip());
        let (dbm, uplink, status) = match story.state(unit, t) {
            SatState::Down => (-100, "None".into(), 0),
            _ => (satellite_dbm(unit, t), upper(Unit::Router.mac()), 2),
        };
        line!(out, "@@satellite {}\n{mac} {ip} SXS80 {dbm} V4.3.3.200 0 {uplink} 5GHz {status}", i + 1);
        line!(out, "@@satping {mac}");
        if story.answers_ping(unit, t) {
            let usual = if unit == Unit::Garage { 3.1 } else { 1.6 };
            let ms = usual * (0.8 + chance(unit.seed() + 0xa000, t));
            line!(out, "64 bytes from {ip}: seq=0 ttl=64 time={ms:.3} ms");
        }
    }
}

/// A JSON object whose fields stand at column 8, as both lists have them.
fn object(indent: usize, fields: &[(&str, String)]) -> String {
    let pad = " ".repeat(indent);
    let fields: Vec<String> =
        fields.iter().map(|(k, v)| format!("        \"{k}\": {}", serde_json::json!(v))).collect();
    format!("{pad}{{\n{}\n{pad}}}", fields.join(",\n"))
}

fn satellite_devices(out: &mut Vec<u8>, story: &Story, start: Ts, t: i64) {
    let written = last_tick(t, 0, 10);
    let units: Vec<String> = Unit::SATELLITES
        .into_iter()
        .filter(|u| story.state(*u, written) != SatState::Down)
        .map(|unit| {
            // A hung satellite leaves its last report behind.
            let at = story.last_word(unit, written);
            let list = story.present(at).into_iter().filter(|s| s.unit == unit);
            let list: Vec<String> = list.map(|s| satellite_device(&s, at)).collect();
            format!("  {{\n    \"{}\": [\n{}\n    ]\n  }}", upper(unit.mac()), list.join(",\n"))
        })
        .collect();
    line!(out, "@@satdevices {}\n[\n{}\n]", start + written, units.join(",\n"));
}

fn satellite_device(s: &Seen, at: i64) -> String {
    let d = &s.dev;
    let nameless = d.name.is_empty();
    let (port, score, time) = match d.via {
        Via::Wired(port, _) => (port.to_string(), 100, String::new()),
        Via::Wifi(_, dbm) => {
            let score = (dbm + 100) * 3 / 2 + (4.0 * noise(d.seed() + 0x3000, at, 60)) as i32;
            (String::new(), score.clamp(1, 99), clock(at - s.since))
        }
    };
    object(
        6,
        &[
            // Both the address and the name can be empty.
            ("attached device ip address", if nameless { String::new() } else { ip(d.ip) }),
            ("attached device mac address", on_satellite(d.mac)),
            ("attached device name", if nameless { String::new() } else { "Unknown".into() }),
            ("attached connection type", d.interface()),
            ("attached wired port", port),
            ("attached rssi", score.to_string()),
            ("attached acl mode", "Allow".into()),
            ("attached link time", time),
        ],
    )
}

fn link_rates(out: &mut Vec<u8>, story: &Story, start: Ts, t: i64) {
    for (unit, phase) in [(Unit::Upstairs, 200), (Unit::Garage, 400)] {
        let at = last_tick(story.last_word(unit, t), phase, SLOW);
        line!(out, "@@linkrate {} {}", upper(unit.mac()), start + at);
        for s in story.present(at).iter().filter(|s| s.unit == unit) {
            let (tx, rx) = match s.dev.via {
                Via::Wired(_, mbps) => (mbps, mbps),
                Via::Wifi(phy, _) => {
                    let rate = |salt| pick(phy.kbps, s.dev.seed() + salt, at) / 1000;
                    (rate(0x4000), rate(0x5000))
                }
            };
            line!(out, "{} {tx} {rx}", on_satellite(s.dev.mac));
        }
    }
}

// ---------------------------------------------------------------------------
// The router's lists
// ---------------------------------------------------------------------------

fn devices(out: &mut Vec<u8>, story: &Story, start: Ts, t: i64) {
    let at = last_tick(t, DEVICES_AT, SLOW);
    let entry = |mac: Mac, ip: String, name: &str, kind: &str, model: &str, interface: String, unit: Unit| {
        object(
            4,
            &[
                ("DeviceMAC", upper(mac)),
                ("DeviceIP", ip),
                ("DeviceName", if name.is_empty() { "Unknown" } else { name }.into()),
                ("DeviceTypeName", kind.into()),
                ("DeviceModel", model.into()),
                ("ConnectionInterface", interface),
                ("ConnAPMac", upper(unit.mac())),
            ],
        )
    };
    let present = story.present(at);
    let mut list: Vec<String> = present
        .iter()
        .map(|s| {
            let d = &s.dev;
            entry(d.mac, ip(d.ip), d.name, d.kind, d.model, d.interface(), s.unit)
        })
        .collect();
    // Satellites stay listed even while they are gone: a held outage would
    // otherwise lose their names after a while.
    list.extend(
        Unit::SATELLITES.map(|u| entry(u.mac(), u.ip(), u.name(), "Router", "Unknown", "5G".into(), Unit::Router)),
    );
    line!(out, "@@devices {}\n[\n{}\n]", start + at, list.join(",\n"));
}

fn leases(out: &mut Vec<u8>, story: &Story, t: i64) {
    line!(out, "@@leases");
    for d in story.leases(t) {
        let name = if d.name.is_empty() { "Unknown".into() } else { d.name.replace(' ', "-") };
        let _ = write!(out, "{};{};", upper(d.mac), ip(d.ip));
        // The router cuts long names, even in the middle of a character.
        out.extend(name.bytes().take(31));
        out.push(b'\n');
    }
}

fn satellite_log(out: &mut Vec<u8>, story: &Story, start: Ts, t: i64) {
    let mut log = vec![];
    for unit in Unit::SATELLITES {
        let (mac, ip) = (upper(unit.mac()), unit.ip());
        // A restart empties the log.
        for s in story.spells(unit, t).iter().filter(|s| s.state == SatState::Down && s.from > story.booted(t)) {
            log.push((s.from, format!("[agent.c:393] check satellite connection: {ip} disconnected")));
            log.push((s.from, format!("[agent.c:416] satellite {mac} disconnect")));
            if s.to <= t {
                log.push((s.to, format!("[agent.c:544] satellite {mac} reconnect")));
            }
        }
    }
    log.sort_by_key(|l| l.0);
    line!(out, "@@satlog");
    for (at, text) in &log[log.len().saturating_sub(20)..] {
        let time = chrono::DateTime::from_timestamp(start + at, 0).unwrap_or_default();
        line!(out, "{{{}}}{text}", time.format("%Y-%m-%d %H:%M:%S"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The real layout, as the shared sample has it.
    const SAMPLE: &str = include_str!("../../tests/fixtures/poll-normal.txt");

    fn sample_line(start: &str) -> &'static str {
        SAMPLE.lines().find(|l| l.starts_with(start)).unwrap()
    }

    #[test]
    fn rows_match_the_routers_layout() {
        assert_eq!(HEADER, sample_line("ADDR"));
        #[allow(clippy::too_many_arguments)]
        fn check(
            aid: usize,
            last: u8,
            first: u8,
            phy: &'static Phy,
            dbm: i32,
            idle: i64,
            time: i64,
            ps: u8,
            tx: u32,
            rx: u32,
        ) {
            let s = Station {
                mac: mac(first, last),
                phy,
                channel: phy.channel,
                dbm,
                usual_dbm: dbm,
                idle,
                connected: time,
                power_save: ps,
                row_kbps: (tx, rx),
                ap_kbps: (0, 0),
                tx_bytes: 0,
                rx_bytes: 0,
            };
            assert_eq!(row(aid, &s), sample_line(&format!("{} ", s.mac)));
        }
        let hms = |h: i64, m: i64, s: i64| h * HOUR + m * MIN + s;
        check(1, 0x21, 0, &AX5, -41, 2, hms(3, 10, 22), 0, 1_201_000, 1_201_000);
        check(2, 0x31, 2, &AX5, -63, 14, hms(0, 42, 7), 1, 48_000, 864_800);
        check(3, 0x71, 2, &AX5, -70, 5120, hms(121, 0, 9), 0, 6_000, 0);
        check(1, 0x41, 0, &N24, -58, 4, hms(26, 15, 40), 1, 72_200, 65_000);
        check(1, 0x13, 6, &UPSTAIRS_LINK, -52, 0, hms(26, 14, 55), 0, 48_000, 1_921_600);
    }

    #[test]
    fn objects_match_the_routers_layout() {
        let text = object(
            4,
            &[
                ("DeviceMAC", "00:00:5E:00:53:41".into()),
                ("DeviceIP", "192.168.50.41".into()),
                ("DeviceName", "THERMOSTAT".into()),
                ("DeviceTypeName", IOT_KIND.into()),
                ("DeviceModel", "Example Thermostat 2".into()),
                ("ConnectionInterface", "2.4G Wireless1".into()),
                ("ConnAPMac", "00:00:5E:00:53:01".into()),
            ],
        );
        assert!(SAMPLE.contains(&text), "{text}");
        let nas = Dev { via: Via::Wired(1, 1000), ip: 50, mac: mac(0, 0x52), ..DEVICES[12] };
        let text = satellite_device(&Seen { dev: nas, unit: Unit::Upstairs, since: 0 }, 9);
        assert!(SAMPLE.contains(&text), "{text}");
    }
    const IOT_KIND: &str = "IoT (Generic)";

    #[test]
    fn slow_lists_lag_by_less_than_their_period() {
        for t in [0, 1, 779, 780, 781, 1679, 1680, 1800] {
            let at = last_tick(t, DEVICES_AT, SLOW);
            assert!((0..SLOW).contains(&(t - at)) && (at - DEVICES_AT) % SLOW == 0, "{t} {at}");
        }
    }
}
