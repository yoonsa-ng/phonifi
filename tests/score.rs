//! The experience score: the arithmetic at its edges, and the answer.

use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::Request;
use http_body_util::BodyExt;
use phoniquiti::api::{router, AppState};
use phoniquiti::config::ServerConfig;
use phoniquiti::control::{Controls, Nobody};
use phoniquiti::extras::Extras;
use phoniquiti::history::History;
use phoniquiti::internet::InternetWatch;
use phoniquiti::model::*;
use phoniquiti::score::{judge, Reason, Score};
use phoniquiti::speedtest::SpeedTests;
use phoniquiti::store::Store;
use serde_json::{json, Value};
use std::net::SocketAddr;
use std::path::Path;
use std::sync::Arc;
use tokio::sync::watch;
use tower::ServiceExt;

const NOW: Ts = 1_768_440_000;
const DAY: i64 = 86_400;
const MIN: i64 = 60;
const UPSTAIRS: Mac = Mac([0x00, 0x00, 0x5e, 0x00, 0x53, 0x10]);
const GARAGE: Mac = Mac([0x00, 0x00, 0x5e, 0x00, 0x53, 0x30]);

/// A working satellite with a perfect link.
fn satellite(mac: Mac, name: &str) -> SatelliteView {
    SatelliteView {
        mac,
        name: name.into(),
        ip: None,
        model: None,
        firmware: None,
        state: SatState::Up,
        since: Some(NOW - DAY),
        failing: vec![],
        ping_ms: None,
        backhaul: Some(BackhaulView {
            tx_mbps: Some(2402),
            rx_mbps: Some(2402),
            ceiling_mbps: Some(2402),
            rssi_dbm: Some(-50),
            snr_db: None,
            channel: None,
            width_mhz: None,
            streams_tx: None,
            streams_rx: None,
            connected_s: None,
        }),
        client_count: 0,
    }
}

fn upstairs() -> SatelliteView {
    satellite(UPSTAIRS, "Upstairs")
}

fn garage() -> SatelliteView {
    satellite(GARAGE, "Garage")
}

fn linked(mut s: SatelliteView, tx: Option<u32>, ceiling: Option<u32>, dbm: Option<i32>) -> SatelliteView {
    let b = s.backhaul.as_mut().unwrap();
    (b.tx_mbps, b.ceiling_mbps, b.rssi_dbm) = (tx, ceiling, dbm);
    s
}

fn dark(mut s: SatelliteView, state: SatState, since: Option<Ts>) -> SatelliteView {
    (s.state, s.since) = (state, since);
    s.backhaul = s.backhaul.filter(|_| state == SatState::Hung);
    s
}

fn network(satellites: Vec<SatelliteView>) -> Snapshot {
    Snapshot {
        version: phoniquiti::version::VERSION,
        demo: false,
        freshness: Freshness {
            now: NOW,
            last_good_poll: Some(NOW),
            age_s: Some(0),
            stale: false,
            stale_after_s: 30,
            error: None,
            problems: vec![],
        },
        router: RouterView { reachable: true, ..Default::default() },
        internet: None,
        satellites,
        clients: vec![],
        missing: vec![],
    }
}

/// Dark from the first to the last second.
fn outage(satellite: Mac, started_at: Ts, ended_at: Option<Ts>) -> Outage {
    Outage {
        id: 0,
        satellite,
        kind: SatState::Down,
        started_at,
        ended_at,
        aftershocks: 0,
        dark_s: ended_at.unwrap_or(NOW) - started_at,
        requested: false,
    }
}

/// An outage `days` ago that lasted `minutes`.
fn past(satellite: Mac, days: i64, minutes: i64) -> Outage {
    outage(satellite, NOW - days * DAY, Some(NOW - days * DAY + minutes * MIN))
}

/// Whatever happens, the list must explain the score.
#[track_caller]
fn score(satellites: Vec<SatelliteView>, outages: &[Outage]) -> Score {
    let s = judge(&network(satellites), outages, NOW);
    let points: Vec<i64> = s.deductions.iter().map(|d| d.points).collect();
    assert_eq!(s.score, Some(100 - points.iter().sum::<i64>()));
    assert!((0..=100).contains(&s.score.unwrap()));
    assert!(points.iter().all(|p| *p > 0) && points.is_sorted_by(|a, b| a >= b), "{points:?}");
    s
}

/// The only deduction, or 0 and nothing.
#[track_caller]
fn only(kind: Reason, satellites: Vec<SatelliteView>, outages: &[Outage]) -> (i64, String) {
    let s = score(satellites, outages);
    assert!(s.deductions.len() <= 1 && s.deductions.iter().all(|d| d.kind == kind), "{s:?}");
    s.deductions.into_iter().next().map(|d| (d.points, d.text)).unwrap_or_default()
}

#[test]
fn a_good_network_loses_nothing() {
    let nothing = Score { score: Some(100), deductions: vec![] };
    assert_eq!(score(vec![upstairs(), garage()], &[]), nothing);
    // The router alone. A satellite that was taken away is no reason.
    assert_eq!(score(vec![], &[outage(UPSTAIRS, NOW - 3 * DAY, None)]), nothing);
    // Degraded has no price of its own.
    assert_eq!(score(vec![SatelliteView { state: SatState::Degraded, ..upstairs() }], &[]), nothing);
}

#[test]
fn the_link_rate_slides_from_75_to_25_percent() {
    for (tx, points) in [
        (4000, 0),
        (2400, 0),
        (1801, 0),
        (1800, 0),
        (1781, 0),
        (1779, 1),
        (1500, 8),
        (1200, 15),
        (621, 29),
        (619, 30),
        (600, 30),
        (599, 30),
        (0, 30),
    ] {
        let x = linked(upstairs(), Some(tx), Some(2400), Some(-50));
        assert_eq!(only(Reason::LinkRate, vec![x], &[]).0, points, "{tx}");
    }
    for (tx, ceiling) in [(None, Some(2400)), (Some(1), None), (Some(0), Some(0)), (None, None)] {
        assert_eq!(only(Reason::LinkRate, vec![linked(upstairs(), tx, ceiling, None)], &[]).0, 0);
    }
    let (points, text) = only(Reason::LinkRate, vec![linked(upstairs(), Some(900), Some(2402), None)], &[]);
    assert_eq!((points, text.as_str()), (23, "Upstairs links at 900 of 2,402 Mbps"));
}

#[test]
fn the_signal_slides_from_65_to_75() {
    for (dbm, points) in [(0, 0), (-40, 0), (-64, 0), (-65, 0), (-66, 1), (-70, 5), (-74, 9), (-75, 10), (-120, 10)] {
        let x = linked(upstairs(), None, None, Some(dbm));
        assert_eq!(only(Reason::Signal, vec![x], &[]).0, points, "{dbm}");
    }
    let (_, text) = only(Reason::Signal, vec![linked(garage(), None, None, Some(-70))], &[]);
    assert_eq!(text, "The signal to Garage is -70 dBm; -65 or better costs nothing");
}

#[test]
fn only_the_worst_link_and_the_worst_signal_count() {
    // Garage is slower, but closer to what it could do.
    let fast = linked(upstairs(), Some(1200), Some(2400), Some(-66));
    let slow = linked(garage(), Some(720), Some(1200), Some(-71));
    for all in [vec![fast.clone(), slow.clone()], vec![slow, fast]] {
        let s = score(all, &[]);
        let got: Vec<_> = s.deductions.iter().map(|d| (d.points, d.kind, d.satellite)).collect();
        assert_eq!(got, [(15, Reason::LinkRate, UPSTAIRS), (6, Reason::Signal, GARAGE)]);
    }
}

#[test]
fn outages_cost_5_each_and_1_for_10_minutes() {
    let cost = |minutes: &[i64]| {
        let all: Vec<_> = minutes.iter().zip(1..).map(|(m, days)| past(UPSTAIRS, days, *m)).collect();
        only(Reason::Outages, vec![upstairs()], &all)
    };
    assert_eq!(cost(&[]).0, 0);
    assert_eq!(cost(&[0]), (5, "Upstairs was out once in the last 7 days, for 0 s".into()));
    assert_eq!((cost(&[9]).0, cost(&[10]).0, cost(&[19]).0, cost(&[20]).0), (5, 6, 6, 7));
    // Every full 10 minutes of the sum that the sentence names.
    assert_eq!(cost(&[7, 5]), (11, "Upstairs was out 2 times in the last 7 days, 12 min in all".into()));
    assert_eq!(cost(&[3, 1, 80]).0, 23);
    assert_eq!(
        cost(&[3, 1, 80]).1,
        "Upstairs was out 3 times in the last 7 days, 1 h 24 min in all: not its best week"
    );
}

#[test]
fn only_the_last_7_days_count() {
    let week = NOW - 7 * DAY;
    let cost = |o: Outage| only(Reason::Outages, vec![upstairs()], &[o]);
    assert_eq!(cost(outage(UPSTAIRS, week - 5000, Some(week))).0, 0);
    let across = cost(outage(UPSTAIRS, week - 5000, Some(week + 1)));
    assert_eq!(across, (5, "Upstairs was out once in the last 7 days, for 1 s".into()));
    assert_eq!(cost(outage(UPSTAIRS, week - 5000, Some(week + 1199))).0, 6);
    assert_eq!(cost(outage(UPSTAIRS, week, Some(week + 1200))).0, 7);
    // Short returns in between are not dark.
    let broken = Outage { dark_s: 700, aftershocks: 1, ..outage(UPSTAIRS, NOW - DAY, Some(NOW - DAY + 1300)) };
    assert_eq!(cost(broken).0, 6);
    // A clock that was set back makes nothing negative.
    assert_eq!(cost(outage(UPSTAIRS, NOW + 500, None)).0, 5);
}

#[test]
fn outages_cost_40_at_most() {
    let many = |mac, n: i64| (1..=n).map(|i| outage(mac, NOW - i * 3600, Some(NOW - i * 3600 + 1))).collect::<Vec<_>>();
    let cost = |outages: &[Outage]| {
        let s = score(vec![upstairs(), garage()], outages);
        s.deductions.into_iter().map(|d| (d.points, d.satellite, d.text.contains("40 at most"))).collect::<Vec<_>>()
    };
    assert_eq!(cost(&many(UPSTAIRS, 8)), [(40, UPSTAIRS, false)]);
    assert_eq!(cost(&many(UPSTAIRS, 9)), [(40, UPSTAIRS, true)]);
    // The worst is charged first, and the other shares what is left.
    let both = |upstairs, garage| cost(&[many(UPSTAIRS, upstairs), many(GARAGE, garage)].concat());
    assert_eq!(both(1, 2), [(10, GARAGE, false), (5, UPSTAIRS, false)]);
    assert_eq!(both(3, 5), [(25, GARAGE, false), (15, UPSTAIRS, false)]);
    assert_eq!(both(4, 5), [(25, GARAGE, false), (15, UPSTAIRS, true)]);
    assert_eq!(both(9, 5), [(40, UPSTAIRS, true)]);
    let long = score(vec![upstairs()], &[outage(UPSTAIRS, NOW - 30 * DAY, None)]);
    assert_eq!(long.score, Some(60));
    assert_eq!(
        long.deductions[0].text,
        "Upstairs was out once in the last 7 days, for 7 days: not its best week (all outages together cost 40 at most)"
    );
}

#[test]
fn dark_right_now_costs_20_once() {
    for state in [SatState::Hung, SatState::Down] {
        let (points, text) = only(Reason::DarkNow, vec![dark(upstairs(), state, Some(NOW - 725))], &[]);
        assert_eq!((points, text), (20, format!("Upstairs has been {} for 12 min", state.as_str())));
    }
    let both = vec![dark(upstairs(), SatState::Down, Some(NOW - 65)), dark(garage(), SatState::Hung, None)];
    let (points, text) = only(Reason::DarkNow, both, &[]);
    assert_eq!((points, text.as_str()), (20, "Upstairs has been down for 1 min and Garage is hung right now"));

    // The outage that is going on counts as one of the week's, too.
    let s = score(vec![dark(upstairs(), SatState::Down, Some(NOW - 720))], &[outage(UPSTAIRS, NOW - 720, None)]);
    let got: Vec<_> = s.deductions.iter().map(|d| (d.points, d.kind)).collect();
    assert_eq!((s.score, got), (Some(74), vec![(20, Reason::DarkNow), (6, Reason::Outages)]));
}

#[test]
fn what_the_owner_asked_for_is_free() {
    let asked = |mac, end| Outage { requested: true, ..outage(mac, NOW - 6000, end) };
    let down = dark(upstairs(), SatState::Down, Some(NOW - 6000));
    assert_eq!(score(vec![down.clone()], &[asked(UPSTAIRS, None)]).score, Some(100));
    assert_eq!(score(vec![upstairs()], &[asked(UPSTAIRS, Some(NOW - 60))]).score, Some(100));
    // Another satellite's reboot, or one that is over, excuses nothing.
    assert_eq!(score(vec![down.clone(), garage()], &[asked(GARAGE, None)]).score, Some(80));
    assert_eq!(score(vec![down.clone()], &[asked(UPSTAIRS, Some(NOW - 60))]).score, Some(80));
    let s = score(vec![down, dark(garage(), SatState::Hung, None)], &[asked(UPSTAIRS, None)]);
    assert_eq!((s.deductions[0].satellite, s.deductions[0].text.as_str()), (GARAGE, "Garage is hung right now"));
}

#[test]
fn everything_at_once_is_exactly_0() {
    let worst = vec![dark(upstairs(), SatState::Down, None), linked(garage(), Some(10), Some(1201), Some(-90))];
    let s = score(worst, &[outage(UPSTAIRS, NOW - 9 * DAY, None), outage(GARAGE, NOW - 9 * DAY, Some(NOW - 60))]);
    let got: Vec<_> = s.deductions.iter().map(|d| (d.points, d.kind)).collect();
    let all = [(40, Reason::Outages), (30, Reason::LinkRate), (20, Reason::DarkNow), (10, Reason::Signal)];
    assert_eq!((s.score, got), (Some(0), all.to_vec()));
}

#[test]
fn no_score_while_nothing_is_known() {
    let unknown = |s| SatelliteView { state: SatState::Unknown, ..s };
    let down = [outage(UPSTAIRS, NOW - 60, None)];
    let nothing = Score { score: None, deductions: vec![] };
    assert_eq!(judge(&network(vec![unknown(upstairs()), unknown(garage())]), &down, NOW), nothing);
    for satellites in [vec![], vec![upstairs()]] {
        let mut old = network(satellites);
        old.freshness.stale = true;
        assert_eq!(judge(&old, &down, NOW), nothing);
    }
    // One of two is enough to go by.
    assert_eq!(score(vec![unknown(upstairs()), garage()], &[]).score, Some(100));
}

#[tokio::test]
async fn the_answer_is_as_documented() {
    let store = Arc::new(Store::open(Path::new(":memory:")).unwrap());
    // The server goes by the real time.
    let now = chrono::Utc::now().timestamp();
    for days in [1, 9] {
        let start = now - days * DAY;
        store.save_outage(&outage(UPSTAIRS, start, Some(start + 720))).unwrap();
    }
    let fresh = |age: i64| {
        let mut s = network(vec![upstairs()]);
        s.freshness.last_good_poll = Some(now - age);
        Arc::new(s)
    };
    let (live, rx) = watch::channel(fresh(5));
    let speed = SpeedTests::start(None, store.clone(), rx.clone(), false);
    let internet = InternetWatch::start(None, store.clone(), rx.clone(), None);
    let controls = Controls::start(Default::default(), Arc::new(Nobody), store.clone(), rx.clone());
    let app = router(AppState {
        live: rx,
        store,
        server: Arc::new(ServerConfig::default()),
        speed,
        controls,
        internet,
        extras: Extras::new(Default::default(), Path::new(""), true),
        probes: Default::default(),
    })
    .unwrap();
    let ask = || async {
        let from: SocketAddr = "127.0.0.1:50000".parse().unwrap();
        let mut req = Request::builder().uri("/api/score").header("host", "localhost").body(Body::empty()).unwrap();
        req.extensions_mut().insert(ConnectInfo(from));
        let res = app.clone().oneshot(req).await.unwrap();
        assert_eq!(res.status(), 200);
        serde_json::from_slice::<Value>(&res.into_body().collect().await.unwrap().to_bytes()).unwrap()
    };
    assert_eq!(
        ask().await,
        json!({"score": 94, "deductions": [{"points": 6, "kind": "outages", "satellite": "00:00:5e:00:53:10",
               "text": "Upstairs was out once in the last 7 days, for 12 min"}]})
    );
    // The poller got stuck, whatever its last snapshot says.
    live.send_replace(fresh(100));
    assert_eq!(ask().await, json!({"score": null, "deductions": []}));
}
