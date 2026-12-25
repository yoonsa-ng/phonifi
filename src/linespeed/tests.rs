//! The course of a test, with a pretend helper.

use super::*;
use crate::demo::{DemoSource, Scene};
use crate::history::MemoryHistory;
use crate::model::Snapshot;
use crate::poll::Engine;
use crate::store::Store;
use std::path::Path;
use tokio::sync::watch;

const SOON: Duration = Duration::from_millis(600);

fn config(every_hours: u32) -> InternetSpeedConfig {
    InternetSpeedConfig { every_hours, seconds: 3, ..Default::default() }
}

fn store() -> Arc<Store> {
    Arc::new(Store::open(Path::new(":memory:")).unwrap())
}

fn live() -> watch::Receiver<Arc<Snapshot>> {
    let now = api::now();
    let poll = DemoSource::with_scene(now, Scene::Calm).at(now);
    let mut engine =
        Engine::new(&crate::config::Config::demo(), Default::default(), Arc::new(MemoryHistory::default()), true);
    watch::channel(Arc::new(engine.ingest(now, poll))).1
}

fn speed(config: InternetSpeedConfig, store: Arc<Store>, dir: &Path) -> (Arc<LineSpeed>, Arc<Turns>) {
    let internet = InternetWatch::start(None, store.clone(), live(), None);
    let turns = Arc::new(Turns::default());
    let mail = Mail::within(dir, SOON);
    (LineSpeed::new(config, store, internet, turns.clone(), Some(mail), vec![]), turns)
}

/// Answers each new request with `result`.
fn helper(dir: &Path, result: Value) -> tokio::task::JoinHandle<()> {
    let dir = dir.to_path_buf();
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_millis(20)).await;
            let Ok(text) = std::fs::read(dir.join("ask")) else { continue };
            let _ = std::fs::remove_file(dir.join("ask"));
            let ask: Value = serde_json::from_slice(&text).unwrap();
            assert_eq!(ask["ask"], json!({"seconds": 3}));
            let reply = json!({"id": ask["id"], "at": api::now(), "result": result});
            std::fs::write(dir.join("answer.json"), reply.to_string()).unwrap();
        }
    })
}

async fn once(s: &Arc<LineSpeed>, requested: bool) -> InternetSpeed {
    let test = s.begin(requested).await.unwrap_or_else(|no| panic!("{no:?}"));
    assert!(s.course.running());
    s.complete(test).await;
    assert!(!s.course.running());
    s.store.internet_speeds(0).unwrap().pop().unwrap()
}

fn good() -> Value {
    json!({"Ok": {"down_mbps": 912.4, "up_mbps": 41.0, "ms": 6.5, "bytes": 600_000_000}})
}

#[tokio::test]
async fn a_test_that_works() {
    let dir = tempfile::tempdir().unwrap();
    let h = helper(dir.path(), good());
    let (s, turns) = speed(config(12), store(), dir.path());
    let t = once(&s, true).await;
    h.abort();
    assert_eq!((t.down_mbps, t.up_mbps, t.ms, t.bytes), (Some(912.4), Some(41.0), Some(6.5), Some(600_000_000)));
    assert_eq!((t.skipped, t.requested), (None, true));
    assert!(s.course.next_at().is_some_and(|at| (at - t.at - 12 * 3600).abs() <= 1));
    // The other test may go now.
    assert!(turns.take(Who::Satellite));
}

#[tokio::test]
async fn what_the_helper_says_went_wrong() {
    for (result, word) in [
        (json!({"Err": "no_answer"}), "did not answer"),
        (json!({"Err": "refused"}), "refused"),
        (json!({"Err": "broke_off"}), "broke off"),
        (json!({"Err": "no_program"}), "curl"),
        (json!({"Err": "bad_request"}), "another version"),
        (json!({"Err": "something else"}), "no sense"),
        // A speed that no line has.
        (json!({"Ok": {"down_mbps": -5.0, "up_mbps": 41.0, "ms": null, "bytes": 1}}), "no sense"),
        (json!({"Ok": {"down_mbps": 1e9, "up_mbps": 41.0, "ms": null, "bytes": 1}}), "no sense"),
        (json!({"Ok": {"down_mbps": 0.0, "up_mbps": 41.0, "ms": null, "bytes": 1}}), "no sense"),
        (json!({"Ok": {"down_mbps": 5.0, "up_mbps": 41.0, "ms": -1.0, "bytes": 1}}), "no sense"),
        (json!({"Ok": {"down_mbps": 5.0, "up_mbps": 41.0, "ms": 1.0, "bytes": 1_u64 << 50}}), "no sense"),
        (json!({"Ok": {"down_mbps": 5.0, "up_mbps": 41.0, "ms": 1.0}}), "no sense"),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let h = helper(dir.path(), result.clone());
        let (s, _) = speed(config(12), store(), dir.path());
        let t = once(&s, false).await;
        h.abort();
        assert_eq!((t.down_mbps, t.up_mbps, t.ms, t.bytes, t.requested), (None, None, None, None, false));
        assert!(t.skipped.as_ref().unwrap().contains(word), "{result}: {t:?}");
        // The next try does not wait half a day.
        assert!(s.course.next_at().is_some_and(|at| (at - t.at - 3600).abs() <= 1));
    }
}

#[tokio::test]
async fn without_a_helper() {
    let dir = tempfile::tempdir().unwrap();
    let (s, _) = speed(config(12), store(), dir.path());
    let t = once(&s, true).await;
    assert!(t.skipped.unwrap().contains("not installed"));
}

#[tokio::test]
async fn it_waits_its_turn() {
    let dir = tempfile::tempdir().unwrap();
    let (s, turns) = speed(config(12), store(), dir.path());
    assert!(turns.take(Who::Satellite));
    match s.begin(true).await {
        Err(No::Because(why)) => assert!(why.contains("satellite link is being tested")),
        _ => panic!(),
    }
    assert!(matches!(s.begin(false).await, Err(No::AlreadyRunning)));
    turns.done(Who::Satellite);
    let test = s.begin(true).await.unwrap_or_else(|_| panic!());
    assert!(!turns.take(Who::Satellite), "the satellite test waits for this one");
    assert!(matches!(s.begin(true).await, Err(No::AlreadyRunning)));
    drop(test);
    assert!(turns.take(Who::Satellite) && s.store.internet_speeds(0).unwrap().is_empty());
}

#[tokio::test]
async fn reasons_not_to_start() {
    let dir = tempfile::tempdir().unwrap();
    // Somebody watches TV over the machine.
    let table = dir.path().join("tcp");
    std::fs::write(&table, "  sl  local_address rem_address   st\n   0: 0132A8C0:20B9 2A32A8C0:C350 01\n").unwrap();
    let watching = InternetSpeedConfig { skip_while_in_use: vec![8377], ..config(12) };
    let internet = InternetWatch::start(None, store(), live(), None);
    let new = |c: InternetSpeedConfig, mail| {
        LineSpeed::new(c, store(), internet.clone(), Default::default(), mail, vec![table.clone()])
    };
    let why = |no: No| match no {
        No::Because(why) => why,
        no => panic!("{no:?}"),
    };
    let s = new(watching.clone(), Some(Mail::within(dir.path(), SOON)));
    let button = why(s.begin(true).await.err().unwrap());
    assert!(
        button.contains("port 8377") && button.contains(" is using ") && button.contains("a test could"),
        "{button}"
    );
    assert!(why(s.begin(false).await.err().unwrap()).contains(" was using "));
    // The demo does not look at the machine it runs on.
    assert!(new(watching, None).begin(true).await.is_ok());
}

#[tokio::test]
async fn the_schedule_goes_on_after_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let store = store();
    let at = api::now() - 7200;
    let test = |skipped: Option<&str>, at| InternetSpeed {
        id: 0,
        at,
        down_mbps: None,
        up_mbps: None,
        ms: None,
        bytes: None,
        skipped: skipped.map(String::from),
        requested: false,
    };
    store.add_internet_speed(&test(None, at)).unwrap();
    let next = |hours| speed(config(hours), store.clone(), dir.path()).0.course.next_at();
    assert_eq!(next(12), Some(at + 12 * 3600));
    assert_eq!(next(0), None);
    // A failure is made up for an hour later, but not before the minute after
    // the start.
    store.add_internet_speed(&test(Some("The internet was out."), at + 60)).unwrap();
    assert!(next(12).is_some_and(|t| (t - api::now() - 60).abs() <= 2));
}

#[tokio::test]
async fn the_schedule_runs_by_itself() {
    let dir = tempfile::tempdir().unwrap();
    let h = helper(dir.path(), good());
    let (s, _) = speed(config(1), store(), dir.path());
    let Some(course) = Course::long_up(3600) else { return };
    let mut s = Arc::try_unwrap(s).ok().unwrap();
    s.course = course;
    let s = Arc::new(s);
    let schedule = tokio::spawn(s.clone().keep_schedule());
    for _ in 0..200 {
        if !s.store.internet_speeds(0).unwrap().is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let tests = s.store.internet_speeds(0).unwrap();
    assert_eq!(tests.len(), 1);
    assert_eq!((tests[0].requested, tests[0].down_mbps), (false, Some(912.4)));
    schedule.abort();
    h.abort();
}
