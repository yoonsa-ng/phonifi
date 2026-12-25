//! The course of a scan, with a pretend helper.

use super::*;
use crate::demo::{DemoSource, Scene};
use crate::history::MemoryHistory;
use crate::poll::Engine;
use crate::probe::scan;
use std::path::Path;

const SOON: Duration = Duration::from_millis(600);
const SCAN: &str = include_str!("../../tests/fixtures/iw-scan.txt");

fn live() -> watch::Receiver<Arc<Snapshot>> {
    let now = api::now();
    let poll = DemoSource::with_scene(now, Scene::Calm).at(now);
    let mut engine =
        Engine::new(&crate::config::Config::demo(), Default::default(), Arc::new(MemoryHistory::default()), true);
    watch::channel(Arc::new(engine.ingest(now, poll))).1
}

fn neighbours(every_minutes: u32, dir: &Path) -> Arc<Neighbours> {
    let c = NeighboursConfig { every_minutes, skip_while_in_use: vec![8377], ..Default::default() };
    Neighbours::new(c, live(), Some(Mail::within(dir, SOON)), vec![dir.join("tcp")])
}

fn heard() -> Scan {
    Scan { on: Some("Example Home".into()), networks: scan::read(SCAN) }
}

/// Answers the next request with `result`.
async fn answer(dir: &Path, result: Value) {
    loop {
        tokio::time::sleep(Duration::from_millis(20)).await;
        let Ok(text) = std::fs::read(dir.join("ask")) else { continue };
        let ask: Value = serde_json::from_slice(&text).unwrap();
        assert_eq!(ask["ask"], json!({"interface": "wlan0"}));
        let reply = json!({"id": ask["id"], "at": api::now(), "result": result});
        std::fs::write(dir.join("answer.json"), reply.to_string()).unwrap();
        return;
    }
}

async fn once(n: &Arc<Neighbours>, dir: &Path, result: Value) {
    let slot = n.begin(true).await.unwrap_or_else(|no| panic!("{no:?}"));
    tokio::join!(n.complete(slot), answer(dir, result));
    assert!(!n.course.running());
}

#[tokio::test]
async fn a_scan_that_works_and_one_that_does_not() {
    let dir = tempfile::tempdir().unwrap();
    let n = neighbours(60, dir.path());
    once(&n, dir.path(), json!({"Ok": heard()})).await;
    let at = {
        let seen = n.seen();
        let (at, scan) = seen.scan.as_ref().unwrap();
        assert_eq!((scan, seen.skipped.is_none()), (&heard(), true));
        *at
    };
    assert!(n.course.next_at().is_some_and(|next| (next - at - 3600).abs() <= 1));
    for (result, word) in [
        (json!({"Err": "no_program"}), "iw is not installed"),
        (json!({"Err": "no_interface"}), "no Wi-Fi card called wlan0"),
        (json!({"Err": "turned_off"}), "turned off"),
        (json!({"Err": "not_allowed"}), "may not use"),
        (json!({"Err": "busy"}), "busy"),
        (json!({"Err": "failed"}), "failed"),
        (json!({"Err": "on fire"}), "no sense"),
        (json!({"Ok": {"on": null}}), "no sense"),
    ] {
        once(&n, dir.path(), result).await;
        let seen = n.seen();
        // The last picture stays, with the reason beside it.
        assert_eq!(seen.scan, Some((at, heard())));
        assert!(seen.skipped.as_ref().unwrap().1.contains(word), "{:?}", seen.skipped);
    }
    once(&n, dir.path(), json!({"Ok": heard()})).await;
    assert_eq!(n.seen().skipped, None);
}

#[test]
fn only_what_can_be_true() {
    let one = |change: fn(&mut Network)| {
        let mut scan = heard();
        change(&mut scan.networks[0]);
        fit(scan)
    };
    assert!(one(|_| {}).is_some());
    for bad in [
        (|n: &mut Network| n.mhz = 1) as fn(&mut Network),
        |n| n.width_mhz = 0,
        |n| n.width_mhz = 320,
        |n| n.middle_mhz = 0,
        |n| n.middle_mhz = u32::MAX,
        |n| n.signal_dbm = 21,
        |n| n.signal_dbm = i32::MIN,
        |n| n.busy_pct = Some(101),
    ] {
        assert_eq!(one(bad), None);
    }
    let mut many = heard();
    many.networks = vec![many.networks[0].clone(); MAX_NETWORKS + 1];
    assert_eq!(fit(many), None);
    let odd = one(|n| n.name = Some("a\u{202e}b\n\u{1b}[31m".into())).unwrap();
    assert_eq!(odd.networks[0].name.as_deref(), Some("ab[31m"));
    assert_eq!(one(|n| n.name = Some("\u{0}".into())).unwrap().networks[0].name, None);
}

#[tokio::test]
async fn without_a_helper_or_while_somebody_watches() {
    let dir = tempfile::tempdir().unwrap();
    let n = neighbours(60, dir.path());
    let slot = n.begin(true).await.unwrap_or_else(|_| panic!());
    assert!(matches!(n.begin(true).await, Err(No::AlreadyRunning)));
    n.complete(slot).await;
    assert!(n.seen().skipped.as_ref().unwrap().1.contains("not installed"));
    assert!(n.course.next_at().is_some());
    std::fs::write(dir.path().join("tcp"), "x\n 0: 0132A8C0:20B9 2A32A8C0:C350 01\n").unwrap();
    match n.begin(true).await {
        Err(No::Because(why)) => assert!(why.contains("port 8377") && why.contains("a scan could"), "{why}"),
        _ => panic!(),
    }
}

/// After a restart the last picture is there again.
#[tokio::test]
async fn what_is_left_from_before() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("answer.json");
    let at = api::now() - 600;
    std::fs::write(&file, json!({"id": 1, "at": at, "result": {"Ok": heard()}}).to_string()).unwrap();
    let n = neighbours(60, dir.path());
    assert_eq!(n.seen().scan, Some((at, heard())));
    assert_eq!(n.course.next_at(), Some(at + 3600));
    for bad in [
        json!({"id": 1, "at": at + 1_000_000, "result": {"Ok": heard()}}),
        json!({"id": 1, "at": at, "result": {"Err": "failed"}}),
        json!({"id": 1, "at": at, "result": "x"}),
    ] {
        std::fs::write(&file, bad.to_string()).unwrap();
        assert_eq!(neighbours(60, dir.path()).seen().scan, None);
    }
}

#[test]
fn whose_is_it() {
    let own = |scan: &Scan, satellites: &[SatelliteView]| -> Vec<u8> {
        let mut own: Vec<u8> = shown(scan, satellites).iter().filter(|n| n.own).map(|n| n.network.bssid.0[5]).collect();
        own.sort();
        own
    };
    // By name, and what comes from the same boxes: 17 has no name.
    assert_eq!(own(&heard(), &[]), [0x01, 0x03]);
    let satellites = live().borrow().satellites.clone();
    // Its unit is 14, a satellite of the demo.
    assert_eq!(own(&heard(), &satellites), [0x01, 0x03, 0x17]);
    // Not on Wi-Fi: only addresses can tell.
    assert_eq!(own(&Scan { on: None, ..heard() }, &satellites), [0x17]);
    assert!(own(&Scan { on: None, ..heard() }, &[]).is_empty());
}

#[test]
fn the_demo() {
    let scan = demo::made_up(1_768_440_030, &[]);
    assert_eq!(scan, demo::made_up(1_768_440_030, &[]));
    assert_eq!(fit(scan.clone()), Some(scan.clone()));
    let snapshot = live().borrow().clone();
    let all = shown(&scan, &snapshot.satellites);
    assert_eq!(all.iter().filter(|n| n.own).count(), 6);
    let advice = advice::on_2g(&all, &snapshot.router.radios).unwrap();
    assert_eq!((advice.present, advice.best), (Some(11), 1), "{}", advice.text);
}
