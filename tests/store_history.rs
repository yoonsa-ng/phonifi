//! `Store` and the reference `MemoryHistory` behave the same; and what only
//! a file can get wrong.

use phoniquiti::history::{History, MemoryHistory};
use phoniquiti::model::*;
use phoniquiti::store::Store;
use rusqlite::Connection;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

const DAY: i64 = 86_400;
const T0: Ts = 1_700_000_040; // a whole minute

fn mac(n: u8) -> Mac {
    Mac([0x00, 0x00, 0x5e, 0x00, 0x53, n])
}

fn minute(sat: u8, ts: Ts) -> BackhaulMinute {
    BackhaulMinute {
        ts,
        satellite: mac(sat),
        state: SatState::Up,
        tx_mbps: Some(MinAvgMax { min: 960.5, avg: 1701.1, max: 1921.0 }),
        rx_mbps: Some(MinAvgMax { min: 1.0, avg: 2.0, max: 3.0 }),
        rssi_dbm: Some(MinAvgMax { min: -61.0, avg: -50.3, max: -49.0 }),
        snr_db: None,
        samples: 6,
    }
}

fn outage(sat: u8, started_at: Ts, ended_at: Option<Ts>) -> Outage {
    Outage {
        id: 0,
        satellite: mac(sat),
        kind: SatState::Down,
        started_at,
        ended_at,
        aftershocks: 2,
        dark_s: 75,
        requested: true,
    }
}

fn event(at: Ts, text: &str) -> Event {
    Event { at, kind: EventKind::NewDevice, mac: Some(mac(0x21)), text: text.into() }
}

/// What the trait has no way to read back.
trait Look: History {
    fn all_minutes(&self, sat: u8) -> Vec<BackhaulMinute>;
    fn all_events(&self) -> Vec<Event>;
    fn all_outages(&self) -> Vec<Outage>;
}

impl Look for Store {
    fn all_minutes(&self, sat: u8) -> Vec<BackhaulMinute> {
        self.minutes(&mac(sat), 0, i64::MAX).unwrap()
    }
    fn all_events(&self) -> Vec<Event> {
        self.events(0, i64::MAX, None, 500).unwrap()
    }
    fn all_outages(&self) -> Vec<Outage> {
        self.outages(0).unwrap()
    }
}

impl Look for MemoryHistory {
    fn all_minutes(&self, sat: u8) -> Vec<BackhaulMinute> {
        let mut v = self.inner.lock().unwrap().minutes.clone();
        v.retain(|m| m.satellite == mac(sat));
        v.sort_by_key(|m| m.ts);
        v
    }
    fn all_events(&self) -> Vec<Event> {
        let mut v: Vec<_> = self.inner.lock().unwrap().events.iter().rev().cloned().collect();
        v.sort_by_key(|e| -e.at);
        v
    }
    fn all_outages(&self) -> Vec<Outage> {
        let mut v = self.inner.lock().unwrap().outages.clone();
        v.sort_by_key(|o| (-o.started_at, -o.id));
        v
    }
}

fn behaves(h: &dyn Look) {
    // Minutes: replaced, kept apart by satellite, exact, missing stays missing.
    h.record_minute(&minute(0x10, T0 + 60)).unwrap();
    h.record_minute(&minute(0x10, T0)).unwrap();
    h.record_minute(&minute(0x11, T0)).unwrap();
    let mut later = minute(0x10, T0);
    (later.state, later.tx_mbps, later.rssi_dbm, later.samples) = (SatState::Hung, None, None, 0);
    h.record_minute(&later).unwrap();
    assert_eq!(h.all_minutes(0x10), [later, minute(0x10, T0 + 60)]);
    assert_eq!(h.all_minutes(0x11), [minute(0x11, T0)]);

    // Outages.
    assert_eq!(h.last_outage(&mac(0x10)).unwrap(), None);
    assert!(h.save_outage(&Outage { id: 7, ..outage(0x10, T0, None) }).is_err());
    assert!(h.save_outage(&Outage { id: -1, ..outage(0x10, T0, None) }).is_err());
    let newest = h.save_outage(&outage(0x10, T0 + 500, None)).unwrap();
    let older = h.save_outage(&outage(0x10, T0 + 100, Some(T0 + 200))).unwrap();
    let other = h.save_outage(&outage(0x11, T0 + 900, None)).unwrap();
    assert!(newest > 0 && older > 0 && newest != older && other != older);
    let open = Outage { id: newest, ..outage(0x10, T0 + 500, None) };
    assert_eq!(h.last_outage(&mac(0x10)).unwrap(), Some(open.clone()));
    let closed =
        Outage { kind: SatState::Hung, ended_at: Some(T0 + 600), aftershocks: 3, dark_s: 90, requested: false, ..open };
    assert_eq!(h.save_outage(&closed).unwrap(), newest);
    assert_eq!(h.last_outage(&mac(0x10)).unwrap(), Some(closed));
    // Of two that started together, the one saved last.
    let twin = h.save_outage(&outage(0x10, T0 + 500, Some(T0 + 501))).unwrap();
    assert_eq!(h.last_outage(&mac(0x10)).unwrap().unwrap().id, twin);

    // Events of the same second stay in order.
    for e in [event(T0, "a"), event(T0 + 5, "b"), event(T0 + 5, "c"), event(T0 + 1, "d")] {
        h.record_event(&e).unwrap();
    }
    let plain = Event { at: T0 + 9, kind: EventKind::RouterUnreachable, mac: None, text: "Ünïcode 'quoted'".into() };
    h.record_event(&plain).unwrap();
    assert_eq!(h.all_events()[0], plain);
    assert_eq!(h.all_events().iter().skip(1).map(|e| e.text.as_str()).collect::<String>(), "cbda");

    // Devices: the first day's are known, later ones new, first_seen stays.
    let seen = |now: Ts, who: &[u8]| {
        let present: Vec<Mac> = who.iter().map(|n| mac(*n)).collect();
        let got = h.note_devices(now, &present).unwrap();
        assert_eq!(got.len(), present.iter().collect::<HashSet<_>>().len());
        who.iter().map(|n| (got[&mac(*n)].first_seen - T0, got[&mac(*n)].is_new)).collect::<Vec<_>>()
    };
    assert_eq!(seen(T0, &[]), []);
    assert_eq!(seen(T0 + 100, &[0x21, 0x21]), [(100, false), (100, false)]);
    assert_eq!(seen(T0 + DAY - 1, &[0x22]), [(DAY - 1, false)]);
    assert_eq!(seen(T0 + DAY, &[0x23, 0x21]), [(DAY, true), (100, false)]);
    assert_eq!(seen(T0 + 90 * DAY, &[0x21, 0x22, 0x23]), [(100, false), (DAY - 1, false), (DAY, true)]);

    // Pruning: the edge stays, an open outage stays, devices stay.
    let now = T0 + 30 * DAY + 60;
    h.prune(now, 30).unwrap();
    assert_eq!(h.all_minutes(0x10), [minute(0x10, T0 + 60)]);
    assert_eq!(h.all_minutes(0x11), []);
    assert_eq!(h.all_events(), []);
    assert_eq!(h.all_outages().len(), 4);
    h.prune(now + 600, 30).unwrap();
    assert_eq!(h.all_outages(), [Outage { id: other, ..outage(0x11, T0 + 900, None) }]);
    assert_eq!(h.last_outage(&mac(0x10)).unwrap(), None);
    h.prune(now + 900 * DAY, 1).unwrap();
    assert_eq!(h.all_outages().len(), 1);
    assert_eq!(seen(T0 + 91 * DAY, &[0x21, 0x23]), [(100, false), (DAY, true)]);
}

#[test]
fn memory_history_behaves() {
    behaves(&MemoryHistory::default());
}

#[test]
fn store_behaves() {
    behaves(&Store::open(Path::new(":memory:")).unwrap());
    let (_dir, path) = place();
    behaves(&Store::open(&path).unwrap());
}

/// A path in folders that do not exist yet.
fn place() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("new folder").join("deeper").join("history.db");
    (dir, path)
}

#[test]
fn a_file_is_still_there_after_a_restart() {
    let (_dir, path) = place();
    let id = {
        let s = Store::open(&path).unwrap();
        s.record_minute(&minute(0x10, T0)).unwrap();
        s.record_event(&event(T0, "hello")).unwrap();
        s.note_devices(T0, &[mac(0x21)]).unwrap();
        s.save_outage(&outage(0x10, T0, None)).unwrap()
    };
    let s = Store::open(&path).unwrap();
    assert_eq!(s.all_minutes(0x10), [minute(0x10, T0)]);
    assert_eq!(s.all_events(), [event(T0, "hello")]);
    assert_eq!(s.last_outage(&mac(0x10)).unwrap(), Some(Outage { id, ..outage(0x10, T0, None) }));
    // The first day counts from the first start, not from this one.
    let seen = s.note_devices(T0 + 2 * DAY, &[mac(0x21), mac(0x22)]).unwrap();
    assert_eq!(seen[&mac(0x21)], DeviceMemory { first_seen: T0, is_new: false });
    assert_eq!(seen[&mac(0x22)], DeviceMemory { first_seen: T0 + 2 * DAY, is_new: true });
}

#[cfg(unix)]
#[test]
fn only_the_owner_can_read_the_file() {
    use std::os::unix::fs::PermissionsExt;
    let (_dir, path) = place();
    let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
    let s = Store::open(&path).unwrap();
    s.record_event(&event(T0, "x")).unwrap();
    assert_eq!(mode(&path), 0o600);
    assert_eq!(mode(&path.with_file_name("history.db-wal")), 0o600);
    assert_eq!(mode(path.parent().unwrap()), 0o700);
    drop(s);
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
    drop(Store::open(&path).unwrap());
    assert_eq!(mode(&path), 0o600);
}

#[test]
fn queries_take_their_limits_literally() {
    let s = Store::open(Path::new(":memory:")).unwrap();
    for n in 0..10 {
        s.record_minute(&minute(0x10, T0 + n * 60)).unwrap();
        s.record_event(&event(T0 + n, &n.to_string())).unwrap();
    }
    let got = s.minutes(&mac(0x10), T0 + 60, T0 + 240).unwrap();
    assert_eq!(got.iter().map(|m| (m.ts - T0) / 60).collect::<Vec<_>>(), [1, 2, 3]);
    assert_eq!(
        s.events(0, i64::MAX, None, 3).unwrap().iter().map(|e| e.text.as_str()).collect::<Vec<_>>(),
        ["9", "8", "7"]
    );

    let ended = s.save_outage(&outage(0x10, T0, Some(T0 + 100))).unwrap();
    let open = s.save_outage(&outage(0x11, T0 - 50, None)).unwrap();
    let ids = |from| s.outages(from).unwrap().iter().map(|o| o.id).collect::<Vec<_>>();
    assert_eq!(ids(T0 + 100), [ended, open]);
    assert_eq!(ids(T0 + 101), [open]);
}

#[test]
fn acknowledged_devices_stop_being_new_for_good() {
    let s = Store::open(Path::new(":memory:")).unwrap();
    s.note_devices(T0, &[mac(0x21)]).unwrap();
    let is_new = |now| s.note_devices(now, &[mac(0x22)]).unwrap()[&mac(0x22)].is_new;
    assert!(is_new(T0 + 3 * DAY));
    assert!(s.acknowledge(&mac(0x22), T0 + 3 * DAY).unwrap());
    assert!(!is_new(T0 + 4 * DAY));
    assert!(s.acknowledge(&mac(0x22), T0 + 5 * DAY).unwrap());
    assert!(s.acknowledge(&mac(0x21), T0).unwrap());
    assert!(!s.acknowledge(&mac(0x99), T0).unwrap());
}

/// The demo writes a month of two satellites, minute by minute, before its
/// page opens.
#[test]
fn a_month_of_single_minutes_is_written_quickly() {
    let s = Store::open(Path::new(":memory:")).unwrap();
    let started = std::time::Instant::now();
    for n in 0..43_200 {
        s.record_minute(&minute(0x10, T0 + n * 60)).unwrap();
        s.record_minute(&minute(0x11, T0 + n * 60)).unwrap();
    }
    let took = started.elapsed();
    println!("86,400 minutes took {took:?}");
    assert!(took.as_secs() < if cfg!(debug_assertions) { 20 } else { 5 }, "{took:?}");
    assert_eq!(s.all_minutes(0x11).len(), 43_200);
}

#[test]
fn pruning_works_through_more_than_one_batch() {
    let s = Store::open(Path::new(":memory:")).unwrap();
    for n in 0..1300 {
        s.record_minute(&minute(0x10 + (n % 2) as u8, T0 + n * 60)).unwrap();
        s.record_event(&event(T0 + n * 60, "x")).unwrap();
        s.save_outage(&outage(0x10, T0 + n * 60, Some(T0 + n * 60))).unwrap();
    }
    s.prune(T0 + DAY + 1200 * 60, 1).unwrap();
    assert_eq!(s.all_minutes(0x10).len() + s.all_minutes(0x11).len(), 100);
    assert_eq!(s.all_events().len(), 100);
    assert_eq!(s.all_outages().len(), 100);
    // A freed id is not handed out again.
    s.prune(T0 + 900 * DAY, 1).unwrap();
    assert_eq!(s.save_outage(&outage(0x10, T0, None)).unwrap(), 1301);
}

fn refused(path: &Path) -> String {
    match Store::open(path) {
        Ok(_) => panic!("{} was accepted", path.display()),
        Err(e) => format!("{e:#}"),
    }
}

#[test]
fn a_newer_versions_file_is_refused_and_left_alone() {
    let (_dir, path) = place();
    drop(Store::open(&path).unwrap());
    Connection::open(&path).unwrap().pragma_update(None, "user_version", 99).unwrap();
    let before = std::fs::read(&path).unwrap();
    let why = refused(&path);
    assert!(why.contains("newer version") && why.contains("99") && why.contains("history.db"), "{why}");
    assert_eq!(std::fs::read(&path).unwrap(), before);
}

#[test]
fn another_programs_database_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("other.db");
    Connection::open(&path).unwrap().execute_batch("CREATE TABLE theirs (x)").unwrap();
    assert!(refused(&path).contains("another program"));
}

#[test]
fn damaged_files_are_reported() {
    let (dir, path) = place();
    {
        let s = Store::open(&path).unwrap();
        for n in 0..2000 {
            s.record_event(&event(T0 + n, "something long enough to fill a few pages")).unwrap();
        }
    }
    let good = std::fs::read(&path).unwrap();
    assert!(good.len() > 100_000, "{}", good.len());

    let mut scribbled = good.clone();
    scribbled[20_000..60_000].fill(0xa5);
    let mut no_header = good.clone();
    no_header[..100].fill(0x20);
    let cases = [
        ("text", b"This is not a database, but it is long enough to have a header. ".repeat(40)),
        ("cut", good[..good.len() / 2].to_vec()),
        ("scribbled", scribbled),
        ("no header", no_header),
    ];
    for (what, bytes) in cases {
        let path = dir.path().join(format!("{what}.db"));
        std::fs::write(&path, bytes).unwrap();
        let why = refused(&path);
        assert!(why.contains("damaged") && why.contains(what), "{what}: {why}");
    }
    // A folder is not a file.
    assert!(refused(dir.path()).contains("cannot use the history database"));
}

#[test]
fn labels_are_kept() {
    let (_dir, path) = place();
    let s = Store::open(&path).unwrap();
    let name = |n: &str| LabelChange { name: Some(Some(n.to_string())), ..Default::default() };
    assert!(!s.set_label(&mac(0x21), name("Lamp"), T0).unwrap(), "never seen");
    assert!(s.labels().is_empty());
    s.note_devices(T0, &[mac(0x20)]).unwrap();
    assert!(s.note_devices(T0 + 2 * DAY, &[mac(0x21), mac(0x22)]).unwrap()[&mac(0x21)].is_new);

    assert!(s.set_label(&mac(0x21), name("Lamp"), T0).unwrap());
    assert!(s
        .set_label(&mac(0x21), LabelChange { kind: Some(Some(Kind::Printer3d)), ..Default::default() }, T0)
        .unwrap());
    assert!(s.set_label(&mac(0x22), name("Gone"), T0).unwrap());
    assert!(s.set_label(&mac(0x22), LabelChange { name: Some(None), ..Default::default() }, T0).unwrap());
    let sams = LabelChange { owner: Some(Some("Sam".into())), watched: Some(true), ..Default::default() };
    assert!(s.set_label(&mac(0x21), sams, T0).unwrap());
    let known = s.note_devices(T0 + 2 * DAY, &[mac(0x21)]).unwrap();
    assert!(!known[&mac(0x21)].is_new, "who names a device knows it");
    s.prune(T0 + 900 * DAY, 1).unwrap();

    let before = s.labels();
    let lamp =
        Label { name: Some("Lamp".into()), kind: Some(Kind::Printer3d), owner: Some("Sam".into()), watched: true };
    assert_eq!(before[&mac(0x21)], lamp);
    assert_eq!(before.len(), 1);
    drop(s);
    assert_eq!(Store::open(&path).unwrap().labels(), before);
}

#[test]
fn what_0_0_0_6_added() {
    let (_dir, path) = place();
    let v = |n: f32| Some(MinAvgMax { min: n, avg: n + 1.0, max: n + 2.0 });
    let air = AirMinute { chip: "wifi1".into(), own: v(5.0).unwrap(), others: v(30.0).unwrap() };
    let router = RouterMinute { ts: T0, down: v(9.0), up: None, temperature_c: Some(61.5), air: vec![air.clone()] };
    let internet = InternetMinute { ts: T0, tries: 6, failed: 1, ms: v(9.0) };
    let slot = |ts, n, satellite| DeviceSlot {
        ts,
        mac: mac(n),
        satellite,
        link: Some(Link::Wifi),
        band: Some(Band::G5),
        port: None,
        signal: v(-50.0),
        tx_bytes: Some(1 << 40),
        rx_bytes: None,
    };
    let slots = [slot(T0, 0x21, None), slot(T0, 0x22, Some(mac(0x10))), slot(T0 + 300, 0x21, None)];
    // One from before 0.0.0.8, and one on a cable.
    let slots = [
        DeviceSlot { link: None, band: None, ..slots[0].clone() },
        DeviceSlot { link: Some(Link::Wired), band: None, port: Some(2), signal: None, ..slots[1].clone() },
        slots[2].clone(),
    ];
    {
        let s = Store::open(&path).unwrap();
        s.record_router_minute(&router).unwrap();
        s.record_internet_minute(&internet).unwrap();
        s.record_device_slots(&slots).unwrap();
        s.note_devices(T0, &[mac(0x21), mac(0x22)]).unwrap();
        s.remember_names(&[(mac(0x21), "Blue phone".into(), Some(Kind::Phone))]).unwrap();
        s.record_event(&event(T0, "about 21")).unwrap();
        s.record_event(&Event { mac: None, ..event(T0 + 1, "about nobody") }).unwrap();
    }
    let s = Store::open(&path).unwrap();
    assert_eq!(s.router_minutes(T0, T0 + 60).unwrap(), [RouterMinute { air: vec![], ..router }]);
    assert_eq!(s.router_minutes(T0 + 1, T0 + 60).unwrap(), []);
    assert_eq!(s.air_minutes(T0, T0 + 60).unwrap(), [(T0, air)]);
    assert_eq!(s.internet_minutes(T0, T0 + 60).unwrap(), [internet]);
    assert_eq!(s.device_slots(None, T0, T0 + 600).unwrap(), slots);
    assert_eq!(s.device_slots(Some(&mac(0x21)), T0, T0 + 300).unwrap(), slots[..1]);
    assert_eq!(s.watched_slots(T0, T0 + 600).unwrap(), [T0, T0 + 300]);
    let known = s.devices(T0).unwrap();
    let blue = known.iter().find(|d| d.mac == mac(0x21)).unwrap();
    assert_eq!((blue.name.as_deref(), blue.kind, blue.first_seen), (Some("Blue phone"), Some(Kind::Phone), T0));
    assert_eq!((known.len(), s.devices(T0 + 1).unwrap().len()), (2, 0));
    let texts =
        |mac: Option<&Mac>| s.events(0, i64::MAX, mac, 9).unwrap().into_iter().map(|e| e.text).collect::<Vec<_>>();
    assert_eq!((texts(Some(&mac(0x21))), texts(None).len()), (vec!["about 21".to_string()], 2));

    let id = s.save_internet_outage(&InternetOutage { id: 0, started_at: T0, ended_at: None, fault: Fault::Provider });
    let o = InternetOutage { id: id.unwrap(), started_at: T0, ended_at: Some(T0 + 90), fault: Fault::Router };
    s.save_internet_outage(&o).unwrap();
    assert_eq!(s.internet_outages(T0 + 60).unwrap(), [o]);
    assert_eq!(s.internet_outages(T0 + 91).unwrap(), []);
}
