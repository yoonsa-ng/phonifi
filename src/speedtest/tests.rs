//! The course of a test, with a pretend iperf3 and a pretend network.

use super::*;
use std::path::Path;

const EVERY_S: i64 = 3600;

fn mac(n: u8) -> Mac {
    Mac([0x00, 0x00, 0x5e, 0x00, 0x53, n])
}

fn config(every_minutes: u32) -> SpeedtestConfig {
    SpeedtestConfig {
        host: "192.168.50.41".into(),
        port: 5201,
        every_minutes,
        seconds: 1,
        wired_limit_mbps: 940,
        skip_while_in_use: vec![8096],
    }
}

fn picture(state: SatState, age_s: i64) -> Snapshot {
    let satellite = |n, name: &str, state, tx| SatelliteView {
        mac: mac(n),
        name: name.into(),
        ip: None,
        model: None,
        firmware: None,
        state,
        since: None,
        failing: vec![],
        ping_ms: None,
        backhaul: Some(BackhaulView {
            tx_mbps: Some(tx),
            rx_mbps: None,
            ceiling_mbps: None,
            rssi_dbm: None,
            snr_db: None,
            channel: None,
            width_mhz: None,
            streams_tx: None,
            streams_rx: None,
            connected_s: None,
        }),
        client_count: 0,
    };
    Snapshot {
        version: "0",
        demo: false,
        freshness: Freshness {
            now: 1,
            last_good_poll: Some(api::now() - age_s),
            age_s: Some(0),
            stale: false,
            stale_after_s: 30,
            error: None,
            problems: vec![],
        },
        router: RouterView::default(),
        internet: None,
        satellites: vec![satellite(0x10, "Upstairs", state, 1921), satellite(0x20, "Garage", SatState::Up, 1200)],
        clients: vec![],
        missing: vec![],
    }
}

/// Not a test: the others run it in place of iperf3.
#[test]
#[ignore]
fn pretend_iperf3() {
    use std::io::Write;
    match std::env::var("PRETEND").as_deref() {
        Ok("babble") => {
            let block = [b' '; 4096];
            while std::io::stdout().write_all(&block).is_ok() {}
        }
        // Never ends by itself, and leaves signs of life.
        Ok("hang") => {
            let file = std::env::var("SIGNS_OF_LIFE").unwrap();
            for _ in 0..3000 {
                std::fs::OpenOptions::new().create(true).append(true).open(&file).unwrap().write_all(b".").unwrap();
                std::thread::sleep(Duration::from_millis(20));
            }
        }
        _ => {}
    }
}

fn pretend(what: &str) -> Command {
    let mut c = Command::new(std::env::current_exe().unwrap());
    c.args(["--exact", "speedtest::tests::pretend_iperf3", "--ignored", "--nocapture"]).env("PRETEND", what);
    c
}

fn speed(config: SpeedtestConfig, picture: Snapshot, command: fn(&SpeedtestConfig) -> Command) -> Arc<SpeedTests> {
    let store = Arc::new(Store::open(Path::new(":memory:")).unwrap());
    with_store(config, picture, command, store, vec![])
}

fn with_store(
    config: SpeedtestConfig,
    picture: Snapshot,
    command: fn(&SpeedtestConfig) -> Command,
    store: Arc<Store>,
    connections: Vec<PathBuf>,
) -> Arc<SpeedTests> {
    let (_, live) = watch::channel(Arc::new(picture));
    SpeedTests::new(Some(config), store, live, Means::Iperf3 { command, connections })
}

fn nowhere(_: &SpeedtestConfig) -> Command {
    Command::new("no-such-program-here")
}

fn hang(into: &Path) -> Command {
    let mut c = pretend("hang");
    c.env("SIGNS_OF_LIFE", into);
    c
}

/// Waits until the pretend iperf3 is at work.
async fn alive(file: &Path) {
    let deadline = Instant::now() + Duration::from_secs(20);
    while !file.exists() {
        assert!(Instant::now() < deadline, "it never started");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

async fn is_dead(file: &Path) -> bool {
    let size = || std::fs::metadata(file).unwrap().len();
    let before = size();
    tokio::time::sleep(Duration::from_millis(400)).await;
    size() == before
}

/// Starts it, waits for its end, and returns what was saved.
async fn result(s: &Arc<SpeedTests>, requested: bool) -> SpeedTest {
    let test = s.begin(requested).await.unwrap_or_else(|no| panic!("{no:?}"));
    assert!(s.course().running);
    s.complete(test).await;
    assert!(!s.course().running);
    let mut all = s.store.speed_tests(0).unwrap();
    assert_eq!(all.len(), 1);
    all.remove(0)
}

async fn refusal(s: &Arc<SpeedTests>, requested: bool) -> String {
    match s.begin(requested).await {
        Err(No::Because(why)) => {
            assert!(!s.course().running, "the next one may start");
            assert_eq!(s.store.speed_tests(0).unwrap(), []);
            why
        }
        Err(No::AlreadyRunning) => panic!("nothing is running"),
        Ok(_) => panic!("it started"),
    }
}

#[test]
fn the_schedule() {
    let now = 1_768_440_000;
    let long_up = 100_000;
    // Never tested: a minute after the start.
    assert_eq!(due(None, now, 0, EVERY_S), now + 60);
    assert_eq!(due(None, now, 45, EVERY_S), now + 15);
    assert_eq!(due(None, now, long_up, EVERY_S), now);
    // By the last one, whether this program or the one before ran it.
    assert_eq!(due(Some(now - 1000), now, 0, EVERY_S), now + 2600);
    assert_eq!(due(Some(now - 1000), now, long_up, EVERY_S), now + 2600);
    // Overdue: at once, but not within the first minute.
    assert_eq!(due(Some(now - 9000), now, long_up, EVERY_S), now);
    assert_eq!(due(Some(now - 9000), now, 10, EVERY_S), now + 50);
    assert_eq!(due(Some(now - 3590), now, 0, EVERY_S), now + 60);
}

#[tokio::test]
async fn a_restart_starts_no_extra_test() {
    let store = Arc::new(Store::open(Path::new(":memory:")).unwrap());
    let start = |every| with_store(config(every), picture(SatState::Up, 0), nowhere, store.clone(), vec![]);
    let near = |a: Option<Ts>, b: Ts| assert!(a.is_some_and(|a| (a - b).abs() <= 2), "{a:?} is not {b}");
    let now = api::now();
    near(start(60).next_at(), now + 60);
    let add = |at, skipped: Option<&str>| {
        let record = SpeedTest { at, skipped: skipped.map(String::from), ..start(0).blank(false) };
        store.add_speed_test(&record).unwrap();
    };
    add(now - 1200, None);
    near(start(60).next_at(), now + 2400);
    add(now - 600, Some("Upstairs was disconnected."));
    near(start(60).next_at(), now + 3000);
    // Only the button.
    assert_eq!(start(0).next_at(), None);
    // Saved before the clock was set back a year.
    add(now + 365 * 86_400, None);
    near(start(60).next_at(), now + 3600);
}

#[tokio::test]
async fn a_test_that_works() {
    // The test program greets before it runs a test, which is not JSON. So
    // the answer comes from a file, by a program that is always there.
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("answer.json"), iperf::tests::GOOD).unwrap();
    let s = speed(config(60), picture(SatState::Up, 0), nowhere);
    let mut show = Command::new(if cfg!(windows) { "cmd" } else { "cat" });
    if cfg!(windows) {
        show.args(["/d", "/c", "type"]);
    }
    show.arg("answer.json").current_dir(dir.path());
    let slot = Slot(s.clone());
    let test =
        Test { record: s.blank(true), satellite: "Upstairs".into(), child: Some(iperf::spawn(show).unwrap()), slot };
    s.complete(test).await;
    let all = s.store.speed_tests(0).unwrap();
    let t = &all[0];
    assert_eq!((t.mbps, t.retransmits, t.seconds), (Some(935.7), Some(31), Some(5.0)));
    assert_eq!((t.satellite, t.negotiated_mbps, t.requested), (Some(mac(0x10)), Some(1921), true));
    assert_eq!(t.skipped, None);
}

#[tokio::test]
async fn reasons_not_to_start() {
    for (state, age_s, words) in [
        (SatState::Up, 31, "router is not answering"),
        (SatState::Up, -500, "router is not answering"),
        (SatState::Degraded, 0, "Upstairs is only partly working"),
        (SatState::Hung, 0, "Upstairs is not answering"),
        (SatState::Down, 0, "Upstairs is disconnected"),
        (SatState::Unknown, 0, "nobody knows how Upstairs is doing"),
        (SatState::Up, 0, "not installed"),
    ] {
        let s = speed(config(60), picture(state, age_s), nowhere);
        let why = refusal(&s, true).await;
        assert!(why.contains(words) && why.ends_with('.'), "{state:?}: {why}");
        // Written down for later.
        assert_eq!(
            refusal(&s, false).await,
            why.replace(" is ", if words == "not installed" { " is " } else { " was " })
        );
    }
    let nobody = Snapshot { satellites: vec![], ..picture(SatState::Up, 0) };
    assert!(refusal(&speed(config(60), nobody, nowhere), true).await.contains("no satellite"));

    let (_, live) = watch::channel(Arc::new(picture(SatState::Up, 0)));
    let store = Arc::new(Store::open(Path::new(":memory:")).unwrap());
    let none = SpeedTests::new(None, store, live, Means::MadeUp);
    assert!(refusal(&none, true).await.contains("settings"));
    assert_eq!(none.next_at(), None);
}

#[tokio::test]
#[cfg(target_endian = "little")]
async fn somebody_is_watching_tv() {
    let dir = tempfile::tempdir().unwrap();
    let table = dir.path().join("tcp");
    std::fs::write(&table, "   0: 0232A8C0:1FA0 4D32A8C0:C350 01 0:0 0:0 0 998 0 1\n").unwrap();
    let store = Arc::new(Store::open(Path::new(":memory:")).unwrap());
    let s = with_store(config(60), picture(SatState::Up, 0), nowhere, store, vec![table.clone()]);
    for requested in [true, false] {
        assert!(refusal(&s, requested).await.contains("port 8096"));
    }
    std::fs::write(&table, "").unwrap();
    assert!(refusal(&s, true).await.contains("not installed"));
}

#[tokio::test]
async fn what_goes_wrong_on_the_way_is_saved() {
    let s = speed(config(60), picture(SatState::Up, 0), |_| pretend("babble"));
    let t = result(&s, true).await;
    assert_eq!((t.mbps, t.requested, t.negotiated_mbps), (None, true, Some(1921)));
    assert!(t.skipped.as_ref().unwrap().contains("made no sense"), "{t:?}");
    // The next one goes by it.
    let next = s.next_at().unwrap();
    assert!((next - t.at - EVERY_S).abs() <= 1, "{next}");
}

#[tokio::test]
async fn a_program_that_hangs_is_killed() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("signs");
    let child = iperf::spawn(hang(&file)).unwrap();
    alive(&file).await;
    assert!(!is_dead(&file).await);
    assert_eq!(iperf::finish(child, Duration::from_millis(100)).await, Err(Trouble::NoAnswer));
    assert!(is_dead(&file).await);
}

#[tokio::test]
async fn one_at_a_time() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("signs");
    let s = speed(config(60), picture(SatState::Up, 0), nowhere);
    // As `begin` does, with a program that needs to know its file.
    s.course().running = true;
    let child = Some(iperf::spawn(hang(&file)).unwrap());
    let first = Test { record: s.blank(true), satellite: "Upstairs".into(), child, slot: Slot(s.clone()) };
    for requested in [true, false] {
        assert!(matches!(s.begin(requested).await, Err(No::AlreadyRunning)));
    }
    assert!(s.course().running);
    alive(&file).await;
    // Phoniquiti stops: the program ends with it, and the place is free.
    drop(first);
    assert!(is_dead(&file).await && !s.course().running);
    assert!(refusal(&s, true).await.contains("not installed"));
}

/// The schedule itself: overdue from the start, so it runs once at once.
#[tokio::test]
async fn scheduled_skips_are_saved() {
    let mut s = speed(config(60), picture(SatState::Down, 0), nowhere);
    // As if the first minute were over.
    let Some(earlier) = Instant::now().checked_sub(Duration::from_secs(70)) else { return };
    Arc::get_mut(&mut s).unwrap().started = earlier;
    let schedule = tokio::spawn(s.clone().keep_schedule());
    let deadline = Instant::now() + Duration::from_secs(10);
    while s.store.speed_tests(0).unwrap().is_empty() && Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    tokio::time::sleep(Duration::from_millis(100)).await;
    schedule.abort();
    let all = s.store.speed_tests(0).unwrap();
    assert_eq!(all.len(), 1, "{all:?}");
    assert_eq!(all[0].skipped.as_deref(), Some("Upstairs was disconnected."));
    assert_eq!((all[0].requested, all[0].satellite), (false, Some(mac(0x10))));
    assert!(s.next_at().unwrap() > api::now() + 3500);
}
