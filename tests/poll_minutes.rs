//! Rates, the history's minutes, the router's load, and the endless loop.

mod poll_support;

use phoniquiti::history::MemoryHistory;
use phoniquiti::model::*;
use phoniquiti::poll::{run, Engine};
use phoniquiti::source::{RawPoll, Source, SourceError};
use poll_support::*;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::watch;
use SatState::*;

fn tx(s: &Snapshot) -> Option<u32> {
    s.satellites[0].backhaul.as_ref().and_then(|b| b.tx_mbps)
}
fn set_link(w: &mut World, tx_kbps: u32, connected_s: u64) {
    let l = w.poll.stations.iter_mut().find(|s| s.radio == "ath2").unwrap();
    (l.tx_kbps, l.connected_s) = (Some(tx_kbps), Some(connected_s));
}

#[test]
fn false_readings_do_not_show() {
    let mut w = World::new();
    let s = w.step();
    let b = s.satellites[0].backhaul.clone().unwrap();
    assert_eq!((b.tx_mbps, b.rx_mbps, b.ceiling_mbps), (Some(1921), Some(1729), Some(2402)));
    assert_eq!((b.rssi_dbm, b.snr_db, b.channel, b.width_mhz), (Some(-50), Some(42), Some(157), Some(80)));
    assert_eq!((b.streams_tx, b.streams_rx, b.connected_s), (Some(4), Some(4), Some(1000)));
    for i in 0..100 {
        let false_one = i % 3 != 1;
        set_link(&mut w, if false_one { 48_000 } else { 1_729_400 }, 1010 + i * 10);
        assert!(tx(&w.step()) >= Some(1729), "poll {i}");
    }
    // A link that really is slow shows after a minute.
    for i in 0..7 {
        set_link(&mut w, 48_000, 5000 + i);
        w.step();
    }
    assert_eq!(tx(&w.step()), Some(48));
}

#[test]
fn a_new_connection_starts_afresh() {
    let mut w = World::new();
    w.steps(3);
    set_link(&mut w, 600_000, 4);
    assert_eq!(tx(&w.step()), Some(600));
    // So does one that was gone for a poll, however long it says it lasted.
    w.up();
    w.steps(2);
    w.down();
    assert_eq!(tx(&w.step()), None);
    w.up();
    set_link(&mut w, 700_000, 9000);
    assert_eq!(tx(&w.step()), Some(700));
}

#[test]
fn a_devices_rate_is_the_best_of_the_minute() {
    let mut w = World::new();
    let rate = |w: &mut World, kbps| {
        w.poll.stations.retain(|s| s.radio != "ath0");
        w.poll.stations.push(Station { tx_kbps: Some(kbps), ..station("ath0", phone(0x31)) });
        w.step().clients[0].tx_mbps
    };
    assert_eq!(rate(&mut w, 48_000), Some(48));
    assert_eq!(rate(&mut w, 1_201_000), Some(1201));
    assert_eq!(rate(&mut w, 48_000), Some(1201));
}

#[test]
fn a_minute() {
    let mut w = World::new();
    for (i, (kbps, dbm)) in [(1_000_000, -50), (48_000, -52), (2_000_000, -54)].into_iter().enumerate() {
        set_link(&mut w, kbps, 1000 + i as u64);
        w.poll.stations[0].rssi_dbm = Some(dbm);
        w.step();
    }
    w.fails(1);
    assert!(w.memory().minutes.is_empty(), "written when it is over");
    w.until(T0 + 60);
    let m = w.memory().minutes[0].clone();
    assert_eq!((m.ts, m.satellite, m.state, m.samples), (T0, UPSTAIRS, Up, 5));
    // The readings have been through the window.
    assert_eq!(m.tx_mbps, Some(MinAvgMax { min: 1000.0, avg: 1600.0, max: 2000.0 }));
    let rssi = m.rssi_dbm.unwrap();
    assert_eq!((rssi.min, rssi.max), (-54.0, -50.0));
    assert_eq!(m.snr_db, Some(MinAvgMax { min: 42.0, avg: 42.0, max: 42.0 }));
}

#[test]
fn control_frames_right_after_the_start_are_not_saved() {
    let mut w = World::new();
    for (i, kbps) in [48_000, 48_000, 1_921_600].into_iter().enumerate() {
        set_link(&mut w, kbps, 1000 + i as u64 * 10);
        w.step();
    }
    w.until(T0 + 60);
    let tx = w.memory().minutes[0].tx_mbps.unwrap();
    assert!(tx.min > 1900.0, "{tx:?}");
    // A link that is slow all the time is saved as it is.
    let mut w = World::new();
    for i in 0..7 {
        set_link(&mut w, 48_000, 1000 + i * 10);
        w.step();
    }
    let tx = w.memory().minutes[0].tx_mbps;
    assert_eq!(tx, Some(MinAvgMax { min: 48.0, avg: 48.0, max: 48.0 }));
}

#[test]
fn a_minute_shows_the_worst_of_it() {
    let mut w = World::new();
    w.until(T0 + 50);
    w.hung();
    w.until(T0 + 90);
    w.down();
    w.until(T0 + 170);
    w.up();
    w.until(T0 + 230);
    w.deaf();
    w.until(T0 + 300);
    let m: Vec<(Ts, SatState, u32, bool)> =
        w.memory().minutes.iter().map(|m| (m.ts - T0, m.state, m.samples, m.tx_mbps.is_some())).collect();
    // The return takes two polls, the first of them at 180.
    assert_eq!(
        m,
        [(0, Up, 6, true), (60, Down, 6, true), (120, Down, 6, false), (180, Down, 6, true), (240, Degraded, 6, true)]
    );
}

#[test]
fn minutes_without_the_router_are_unknown_and_those_without_phoniquiti_are_missing() {
    let mut w = World::new();
    w.until(T0 + 50);
    w.fails(14);
    w.until(T0 + 230);
    // Off for ten minutes.
    w.restart();
    w.now = T0 + 830;
    w.until(T0 + 900);
    let m: Vec<(Ts, SatState, u32)> = w.memory().minutes.iter().map(|m| (m.ts - T0, m.state, m.samples)).collect();
    assert_eq!(m, [(0, Up, 6), (60, Unknown, 0), (120, Unknown, 0), (840, Up, 6)]);
}

#[test]
fn every_satellite_has_its_minutes() {
    let mut w = World::new();
    w.poll.satellites.push(report(GARAGE, "192.168.50.25"));
    w.poll.stations.push(Station { tx_kbps: Some(900_000), ..link(GARAGE_RADIO) });
    w.until(T0 + 60);
    let m = w.memory().minutes.clone();
    assert_eq!(
        m.iter().map(|m| (m.satellite, m.tx_mbps.unwrap().max)).collect::<Vec<_>>(),
        [(UPSTAIRS, 1921.6), (GARAGE, 900.0)]
    );
}

/// Two satellites with neighbouring addresses.
#[test]
fn a_radio_belongs_to_the_nearest_satellite() {
    let (a, b) = (unit(0xa0), unit(0xa8));
    let radio_of = |last| Mac([0x06, 0, 0x5e, 0, 0x53, last]);
    let mut w = World::new();
    w.poll.satellites = vec![report(a, "192.168.50.24"), report(b, "192.168.50.25")];
    w.poll.stations = vec![
        Station { rssi_dbm: Some(-61), ..link(radio_of(0xab)) },
        Station { rssi_dbm: Some(-51), ..link(radio_of(0xa3)) },
    ];
    let s = w.step();
    let rssi: Vec<_> = s.satellites.iter().map(|s| s.backhaul.as_ref().unwrap().rssi_dbm.unwrap()).collect();
    assert_eq!(rssi, [-51, -61]);
}

#[test]
fn the_routers_load() {
    let mut w = World::new();
    let system = |uptime, busy, total| SystemInfo {
        uptime_s: Some(uptime),
        clock_s: Some(uptime as f64),
        temperature_c: None,
        load1: Some(2.25),
        cpu_busy_ticks: Some(busy),
        cpu_total_ticks: Some(total),
        mem_total_kb: Some(1000),
        mem_used_kb: Some(480),
    };
    w.poll.system = system(100, 1000, 10_000);
    let r = w.step().router;
    assert_eq!((r.reachable, r.internet, r.uptime_s, r.load1), (true, Some(true), Some(100), Some(2.25)));
    assert_eq!((r.cpu_pct, r.mem_pct), (None, Some(48.0)));
    w.poll.system = system(110, 1500, 12_000);
    assert_eq!(w.step().router.cpu_pct, Some(25.0));
    w.poll.system = SystemInfo { mem_total_kb: Some(0), ..system(120, 1500, 12_000) };
    let r = w.step().router;
    assert_eq!((r.cpu_pct, r.mem_pct), (None, None));
    // The counters start again.
    w.poll.system = system(5, 10, 100);
    assert_eq!(w.step().router.cpu_pct, None);
    w.poll.system = system(15, 60, 200);
    assert_eq!(w.step().router.cpu_pct, Some(50.0));
    let s = w.fail();
    assert_eq!((s.router.reachable, s.router.cpu_pct), (false, Some(50.0)));
}

struct Slow {
    running: Arc<AtomicUsize>,
    polls: Arc<AtomicUsize>,
}

impl Source for Slow {
    async fn poll(&mut self) -> Result<RawPoll, SourceError> {
        assert_eq!(self.running.fetch_add(1, Ordering::SeqCst), 0, "two polls at once");
        tokio::time::sleep(Duration::from_millis(1500)).await;
        self.running.fetch_sub(1, Ordering::SeqCst);
        self.polls.fetch_add(1, Ordering::SeqCst);
        Err(SourceError::Timeout)
    }
}

#[tokio::test]
async fn the_loop_goes_on_after_failures_and_never_overlaps() {
    let polls = Arc::new(AtomicUsize::new(0));
    let source = Slow { running: Arc::default(), polls: polls.clone() };
    let engine = Engine::new(&config(""), Default::default(), Arc::new(MemoryHistory::default()), false);
    let (tx, mut rx) = watch::channel(Arc::new(engine.empty(0)));
    let task = tokio::spawn(run(source, engine, 1, tx));
    for _ in 0..3 {
        tokio::time::timeout(Duration::from_secs(20), rx.changed()).await.unwrap().unwrap();
        let s = rx.borrow_and_update().clone();
        assert_eq!(s.freshness.error.as_deref(), Some("The router took too long to answer."));
        assert!(!s.router.reachable);
    }
    task.abort();
    assert!((3..=4).contains(&polls.load(Ordering::SeqCst)));
}
