//! `/api/internet-speed` and `/api/neighbours`, request by request. The demo
//! stands in for the helpers; what those can run into is tested in
//! `src/linespeed`, `src/neighbours` and `src/probe`.

use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::Request;
use axum::Router;
use http_body_util::BodyExt;
use phoniquiti::api::{router, AppState};
use phoniquiti::config::{Config, InternetSpeedConfig, NeighboursConfig};
use phoniquiti::control::{Commander, Controls, Nobody, NotDone, Order, Sending};
use phoniquiti::demo::{DemoSource, Scene};
use phoniquiti::extras::Extras;
use phoniquiti::internet::InternetWatch;
use phoniquiti::model::*;
use phoniquiti::poll::Engine;
use phoniquiti::probe::Probes;
use phoniquiti::speedtest::{SpeedTests, Who};
use phoniquiti::store::Store;
use serde_json::{json, Value};
use std::net::SocketAddr;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::watch;
use tower::ServiceExt;

const JSON: (&str, &str) = ("content-type", "application/json");
const SPEED: &str = "/api/internet-speed";
const NEIGHBOURS: &str = "/api/neighbours";

fn now() -> Ts {
    chrono::Utc::now().timestamp()
}

struct Net {
    app: Router,
    store: Arc<Store>,
    satellite: Arc<SpeedTests>,
    live: watch::Sender<Arc<Snapshot>>,
}

/// The demo network with these settings.
fn net(change: impl FnOnce(&mut Config)) -> Net {
    net_told(Arc::new(Nobody), change)
}

/// And with this router to take the orders.
fn net_told(commander: Arc<dyn Commander>, change: impl FnOnce(&mut Config)) -> Net {
    let mut config = Config::demo();
    change(&mut config);
    let store = Arc::new(Store::open(Path::new(":memory:")).unwrap());
    let mut engine = Engine::new(&config, Default::default(), store.clone(), true);
    let picture = engine.ingest(now(), DemoSource::with_scene(now(), Scene::Calm).at(now()));
    let (sender, live) = watch::channel(Arc::new(picture));
    let satellite = SpeedTests::start(config.speedtest.clone(), store.clone(), live.clone(), true);
    let internet = InternetWatch::start(None, store.clone(), live.clone(), None);
    let app = router(AppState {
        store: store.clone(),
        server: Default::default(),
        speed: satellite.clone(),
        controls: Controls::start(config.controls, commander, store.clone(), live.clone()),
        probes: Probes::start(&config, &store, &live, &satellite, &internet, true),
        internet,
        extras: Extras::new(Default::default(), Path::new(""), true),
        live,
    })
    .unwrap();
    Net { app, store, satellite, live: sender }
}

fn off() -> Net {
    net(|c| (c.internet_speed, c.neighbours) = (None, None))
}

impl Net {
    async fn send(&self, line: &str, headers: &[(&str, &str)], body: &str) -> (u16, Value) {
        let (method, uri) = line.split_once(' ').unwrap();
        let mut req = Request::builder().method(method).uri(uri).header("host", "192.168.50.2:8480");
        for (k, v) in headers {
            req = req.header(*k, *v);
        }
        let mut req = req.body(Body::from(body.to_string())).unwrap();
        req.extensions_mut().insert(ConnectInfo(SocketAddr::from(([192, 168, 50, 77], 50_000))));
        let res = self.app.clone().oneshot(req).await.unwrap();
        let status = res.status().as_u16();
        assert_eq!(res.headers()["cache-control"], "no-store");
        (status, serde_json::from_slice(&res.into_body().collect().await.unwrap().to_bytes()).unwrap())
    }

    async fn get(&self, path: &str) -> Value {
        let (status, v) = self.send(&format!("GET {path}"), &[], "").await;
        assert_eq!(status, 200, "{v}");
        v
    }

    async fn press(&self, path: &str) -> (u16, Value) {
        self.send(&format!("POST {path}"), &[JSON], "{}").await
    }

    async fn when_done(&self, path: &str) -> Value {
        for _ in 0..200 {
            let v = self.get(path).await;
            if v["running"] == json!(false) {
                return v;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("it does not end");
    }

    #[track_caller]
    fn refused((status, v): (u16, Value), expected: u16, word: &str) {
        assert_eq!((status, &v["ok"]), (expected, &json!(false)), "{v}");
        assert!(v["error"].as_str().unwrap().contains(word), "{v}");
    }
}

fn keys(v: &Value) -> String {
    v.as_object().unwrap().keys().cloned().collect::<Vec<_>>().join(" ")
}

#[tokio::test]
async fn not_in_the_settings() {
    let n = off();
    let nothing = json!({"enabled": false, "running": false, "every_hours": null, "seconds": null,
                         "wired_limit_mbps": null, "next_at": null, "tests": []});
    assert_eq!(n.get(SPEED).await, nothing);
    let nothing = json!({"enabled": false, "running": false, "every_minutes": null, "next_at": null, "at": null,
                         "skipped": null, "on": null, "networks": [], "advice": null});
    assert_eq!(n.get(NEIGHBOURS).await, nothing);
    Net::refused(n.press(SPEED).await, 409, "settings");
    Net::refused(n.press(NEIGHBOURS).await, 409, "settings");
}

#[tokio::test]
async fn a_speed_test_by_hand() {
    let n = net(|c| c.internet_speed = Some(InternetSpeedConfig { seconds: 3, ..Default::default() }));
    let before = n.get(SPEED).await;
    assert_eq!((&before["enabled"], &before["running"], &before["tests"]), (&json!(true), &json!(false), &json!([])));
    assert_eq!((&before["every_hours"], &before["seconds"]), (&json!(12), &json!(3)));
    assert_eq!(before["wired_limit_mbps"], json!(940));
    assert!((55..=62).contains(&(before["next_at"].as_i64().unwrap() - now())), "{before}");

    assert_eq!(n.press(SPEED).await, (202, json!({"ok": true})));
    assert_eq!(n.get(SPEED).await["running"], json!(true));
    Net::refused(n.press(SPEED).await, 409, "already running");
    // Two at once would measure each other.
    Net::refused(n.press("/api/speedtest").await, 409, "internet is being tested");

    let after = n.when_done(SPEED).await;
    let tests = after["tests"].as_array().unwrap();
    assert_eq!(tests.len(), 1, "{after}");
    let t = &tests[0];
    assert_eq!(keys(t), "at bytes down_mbps id ms requested skipped up_mbps");
    assert!(t["down_mbps"].as_f64().unwrap() > 500.0 && t["bytes"].as_u64().unwrap() > 100_000_000, "{t}");
    assert_eq!((&t["requested"], &t["skipped"]), (&json!(true), &Value::Null));
    assert_eq!(after["next_at"], json!(t["at"].as_i64().unwrap() + 12 * 3600));
    assert_eq!(n.press("/api/speedtest").await.0, 202);
}

#[tokio::test]
async fn it_waits_for_the_satellite_test() {
    let n = net(|_| {});
    let turns = n.satellite.turns();
    assert!(turns.take(Who::Satellite));
    Net::refused(n.press(SPEED).await, 409, "satellite link is being tested");
    let v = n.get(SPEED).await;
    assert_eq!((&v["running"], &v["tests"]), (&json!(false), &json!([])));
    turns.done(Who::Satellite);
    assert_eq!(n.press(SPEED).await.0, 202);
}

#[tokio::test]
async fn hours() {
    let n = net(|_| {});
    let add = |hours_ago: i64, skipped: Option<&str>| {
        n.store
            .add_internet_speed(&InternetSpeed {
                id: 0,
                at: now() - hours_ago * 3600 + 60,
                down_mbps: skipped.is_none().then_some(912.5),
                up_mbps: skipped.is_none().then_some(41.5),
                ms: None,
                bytes: None,
                skipped: skipped.map(String::from),
                requested: false,
            })
            .unwrap();
    };
    add(700, None);
    add(24, Some("The internet was out."));
    add(1, None);
    let count = |v: Value| v["tests"].as_array().unwrap().len();
    let day = n.get(SPEED).await;
    // Oldest first, skipped ones included.
    assert_eq!(day["tests"][0]["skipped"], json!("The internet was out."));
    assert_eq!((&day["tests"][0]["up_mbps"], &day["tests"][1]["up_mbps"]), (&Value::Null, &json!(41.5)));
    assert_eq!(count(day), 2);
    assert_eq!(count(n.get(&format!("{SPEED}?hours=1")).await), 1);
    assert_eq!(count(n.get(&format!("{SPEED}?hours=720")).await), 3);
    for bad in ["0", "721", "x", ""] {
        Net::refused(n.send(&format!("GET {SPEED}?hours={bad}"), &[], "").await, 400, "1 to 720");
    }
}

#[tokio::test]
async fn a_scan() {
    let n = net(|_| {});
    let v = n.get(NEIGHBOURS).await;
    assert_eq!(keys(&v), "advice at enabled every_minutes networks next_at on running skipped");
    assert_eq!((&v["enabled"], &v["running"], &v["every_minutes"]), (&json!(true), &json!(false), &json!(60)));
    assert_eq!((v["next_at"].as_i64().unwrap() - v["at"].as_i64().unwrap(), &v["skipped"]), (3600, &Value::Null));
    let networks = v["networks"].as_array().unwrap();
    assert_eq!(
        keys(&networks[0]),
        "band bssid busy_pct channel mhz middle_mhz name own satellite security signal_dbm stations width_mhz"
    );
    assert!(networks.iter().any(|x| x["own"] == json!(true)) && networks.iter().any(|x| x["own"] == json!(false)));
    assert!(networks.iter().any(|x| x["name"].is_null()));
    let advice = &v["advice"];
    assert_eq!(
        (keys(advice).as_str(), &advice["present"], &advice["best"]),
        ("band best places present radar text", &json!(11), &json!(1))
    );

    assert_eq!(n.press(NEIGHBOURS).await, (202, json!({"ok": true})));
    Net::refused(n.press(NEIGHBOURS).await, 409, "already running");
    let after = n.when_done(NEIGHBOURS).await;
    assert!(after["at"].as_i64() >= v["at"].as_i64());

    // The names stay out of the history.
    let name = networks.iter().find_map(|x| x["name"].as_str()).unwrap();
    for path in ["/api/events?limit=500", "/api/state", "/api/timeline"] {
        assert!(!n.get(path).await.to_string().contains(name), "{path}");
    }
}

// ---------------------------------------------------------------------------
// Optimize channels
// ---------------------------------------------------------------------------

const PLAN: &str = "/api/neighbours/plan";
const APPLY: &str = "POST /api/actions/channels";

/// Takes every order, and answers them all the same.
struct Told {
    orders: Mutex<Vec<Order>>,
    answer: Result<(), NotDone>,
}

impl Told {
    fn new(answer: Result<(), NotDone>) -> Arc<Self> {
        Arc::new(Self { orders: Mutex::default(), answer })
    }
    fn orders(&self) -> Vec<Order> {
        self.orders.lock().unwrap().clone()
    }
}

impl Commander for Told {
    fn send(&self, order: Order) -> Sending<'_> {
        self.orders.lock().unwrap().push(order);
        Box::pin(async { self.answer.clone() })
    }
}

const SLOWER: Move = Move { band: Band::G24, from: 11, to: 1 };
const FASTER: Move = Move { band: Band::G5, from: 48, to: 64 };

fn changes(moves: &[Move]) -> Value {
    let all: Vec<Value> = moves.iter().map(|m| json!({"band": m.band, "from": m.from, "to": m.to})).collect();
    json!({"confirm": true, "changes": all})
}

impl Net {
    async fn apply(&self, body: Value) -> (u16, Value) {
        self.send(APPLY, &[JSON], &body.to_string()).await
    }
    /// The actions, oldest first, once all of them have ended.
    async fn ended(&self, how_many: usize) -> Vec<Action> {
        for _ in 0..500 {
            let mut all = self.store.actions(99).unwrap();
            if all.len() == how_many && all.iter().all(|a| a.finished_at.is_some()) {
                all.sort_by_key(|a| a.id);
                return all;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("{:?}", self.store.actions(99).unwrap());
    }
    async fn alerts(&self) -> Vec<Value> {
        let all = self.get("/api/alerts").await["alerts"].as_array().unwrap().clone();
        all.into_iter().filter(|a| a["kind"] == "channel_changed").collect()
    }
    /// The next poll shows the router there.
    fn arrives(&self, m: Move) {
        self.live.send_modify(|s| {
            let radios = &mut Arc::make_mut(s).router.radios;
            radios.iter_mut().find(|r| r.band == Some(m.band) && r.for_devices).unwrap().channel = Some(m.to);
        });
    }
}

#[tokio::test]
async fn a_proposal() {
    let n = net(|_| {});
    let v = n.get(PLAN).await;
    assert_eq!((keys(&v).as_str(), &v["dfs_channels"]), ("at bands dfs_channels", &json!(false)));
    assert_eq!(v["at"], n.get(NEIGHBOURS).await["at"]);
    let (slow, fast) = (&v["bands"][0], &v["bands"][1]);
    assert_eq!((&slow["band"], &slow["present"], &slow["best"]), (&json!("2.4"), &json!(11), &json!(1)));
    let channels = |a: &Value| a["places"].as_array().unwrap().iter().map(|p| p["channel"].clone()).collect::<Vec<_>>();
    assert_eq!(channels(slow), [1, 6, 11]);
    assert_eq!(keys(&slow["places"][0]), "channel first last loudest_dbm networks satellites score");
    assert_eq!((&fast["band"], &fast["present"], &fast["best"]), (&json!("5"), &json!(48), &json!(48)));
    assert!(fast["text"].as_str().unwrap().contains("radar"), "{fast}");

    let n = net(|c| c.controls.dfs_channels = true);
    let v = n.get(PLAN).await;
    let fast = &v["bands"][1];
    assert_eq!((&v["dfs_channels"], &fast["best"], &fast["radar"]), (&json!(true), &json!(64), &json!(true)));

    let nothing = json!({"at": null, "bands": [], "dfs_channels": false});
    assert_eq!(off().get(PLAN).await, nothing);
}

#[tokio::test]
async fn looking_changes_nothing() {
    let told = Told::new(Ok(()));
    let n = net_told(told.clone(), |c| c.controls.dfs_channels = true);
    n.get(PLAN).await;
    assert_eq!(n.press(NEIGHBOURS).await.0, 202);
    n.when_done(NEIGHBOURS).await;
    n.get(PLAN).await;
    assert!(told.orders().is_empty() && n.store.actions(9).unwrap().is_empty());
}

#[tokio::test]
async fn applying_both_bands() {
    let told = Told::new(Ok(()));
    let n = net_told(told.clone(), |c| c.controls.dfs_channels = true);
    let (status, v) = n.apply(changes(&[SLOWER, FASTER])).await;
    assert_eq!((status, v), (202, json!({"ok": true, "ids": [1, 2]})));
    let actions = n.ended(2).await;
    assert_eq!(told.orders(), [Order::Channel(SLOWER), Order::Channel(FASTER)]);
    for (a, name) in actions.iter().zip(["2.4 GHz from channel 11 to channel 1", "5 GHz from channel 48 to channel 64"])
    {
        assert_eq!((a.kind, a.name.as_str(), a.outcome), (ActionKind::Channel, name, ActionOutcome::Done));
    }
    // One entry for each band: when, from where and to where.
    let alerts = n.alerts().await;
    let mut texts: Vec<&str> = alerts.iter().map(|a| a["text"].as_str().unwrap()).collect();
    texts.sort();
    let wanted = [
        "The router moved 2.4 GHz from channel 11 to channel 1",
        "The router moved 5 GHz from channel 48 to channel 64",
    ];
    assert_eq!(texts, wanted);
    assert!(alerts.iter().all(|a| (now() - a["at"].as_i64().unwrap()).abs() < 10));
    Net::refused(n.apply(changes(&[SLOWER])).await, 409, "a moment ago");
    n.arrives(SLOWER);
    let v = n.get(PLAN).await;
    assert_eq!((&v["bands"][0]["present"], &v["bands"][0]["best"]), (&json!(1), &json!(1)));
    assert_eq!(told.orders().len(), 2);
}

#[tokio::test]
async fn only_what_was_proposed_is_applied() {
    let told = Told::new(Ok(()));
    let n = net_told(told.clone(), |_| {});
    let to = |band, from, to| changes(&[Move { band, from, to }]);
    for stale in [
        to(Band::G24, 6, 1),
        to(Band::G24, 11, 6),
        to(Band::G24, 11, 3),
        // The settings do not allow radar.
        changes(&[FASTER]),
        changes(&[SLOWER, FASTER]),
        // The link to the satellites.
        to(Band::G5, 157, 149),
    ] {
        Net::refused(n.apply(stale).await, 409, "out of date");
    }
    let body = changes(&[SLOWER]);
    for (bad, word) in [
        (json!([]), "JSON object"),
        (json!({"changes": body["changes"]}), "confirm"),
        (json!({"confirm": "yes", "changes": body["changes"]}), "confirm"),
        (json!({"confirm": true}), "changes"),
        (json!({"confirm": true, "changes": []}), "changes"),
        (changes(&[SLOWER, SLOWER]), "changes"),
        (to(Band::G24, 11, 11), "changes"),
        (json!({"confirm": true, "changes": [{"band": "6", "from": 1, "to": 5}]}), "changes"),
        (json!({"confirm": true, "changes": [{"band": "2.4", "from": 11, "to": "1;reboot"}]}), "changes"),
        (json!({"confirm": true, "changes": [{"band": "2.4", "from": 11, "to": 1, "radio": "ath2"}]}), "changes"),
    ] {
        Net::refused(n.apply(bad).await, 400, word);
    }
    // Another scan or a restart of the router came between.
    n.arrives(Move { band: Band::G24, from: 11, to: 6 });
    Net::refused(n.apply(body.clone()).await, 409, "out of date");
    assert!(told.orders().is_empty() && n.store.actions(9).unwrap().is_empty());

    Net::refused(n.send(APPLY, &[], &body.to_string()).await, 415, "JSON");
    let foreign = [JSON, ("origin", "http://attacker.example")];
    Net::refused(n.send(APPLY, &foreign, &body.to_string()).await, 403, "Another web page");
}

#[tokio::test]
async fn when_channels_cannot_be_changed() {
    let told = Told::new(Ok(()));
    let n = net_told(told.clone(), |c| c.controls.channels = false);
    Net::refused(n.apply(changes(&[SLOWER])).await, 403, "turned off");
    assert_eq!(n.get("/api/actions").await["enabled"]["channels"], json!(false));

    let n = net_told(told.clone(), |_| {});
    n.live.send_modify(|s| Arc::make_mut(s).router.radios.iter_mut().for_each(|r| r.channels = None));
    // The proposal is there all the same.
    assert_eq!(n.get(PLAN).await["bands"][0]["best"], json!(1));
    Net::refused(n.apply(changes(&[SLOWER])).await, 409, "script on the router is too old");
    n.live.send_modify(|s| Arc::make_mut(s).freshness.last_good_poll = Some(now() - 1000));
    Net::refused(n.apply(changes(&[SLOWER])).await, 409, "cannot be reached");
    assert!(told.orders().is_empty() && n.store.actions(9).unwrap().is_empty());
}

#[tokio::test]
async fn when_the_router_refuses_a_channel() {
    let told = Told::new(Err(NotDone::Refused("a satellite is connected through this radio right now".into())));
    let n = net_told(told.clone(), |_| {});
    for tries in 1..=2 {
        assert_eq!(n.apply(changes(&[SLOWER])).await.0, 202);
        let a = n.ended(tries).await.pop().unwrap();
        assert_eq!(a.outcome, ActionOutcome::Failed);
        assert!(a.detail.unwrap().contains("a satellite is connected"));
        // It may be tried again at once, but only by hand.
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert_eq!(told.orders().len(), tries);
    }
    assert!(n.alerts().await.is_empty());
}

#[tokio::test]
async fn without_an_answer_the_polls_tell() {
    let told = Told::new(Err(NotDone::Unclear("No answer.".into())));
    let n = net_told(told.clone(), |_| {});
    assert_eq!(n.apply(changes(&[SLOWER])).await.0, 202);
    tokio::time::sleep(Duration::from_millis(200)).await;
    let a = n.store.actions(9).unwrap().pop().unwrap();
    assert_eq!((a.outcome, a.finished_at), (ActionOutcome::Sent, None));
    assert!(a.detail.unwrap().contains("Waiting") && n.alerts().await.is_empty());
    n.arrives(SLOWER);
    assert_eq!(n.ended(1).await[0].outcome, ActionOutcome::Done);
    assert_eq!(n.alerts().await.len(), 1);
    assert_eq!(told.orders().len(), 1);
}

#[tokio::test(start_paused = true)]
async fn a_channel_that_never_shows() {
    let told = Told::new(Err(NotDone::Unclear("No answer.".into())));
    let n = net_told(told.clone(), |_| {});
    assert_eq!(n.apply(changes(&[SLOWER])).await.0, 202);
    for _ in 0..200 {
        tokio::time::sleep(Duration::from_secs(1)).await;
        // What it writes is on another thread, which knows nothing of the pause.
        std::thread::sleep(Duration::from_millis(5));
    }
    let a = n.store.actions(9).unwrap().pop().unwrap();
    assert_eq!(a.outcome, ActionOutcome::NoResponse, "{a:?}");
    assert!(a.detail.unwrap().contains("did not show up") && n.alerts().await.is_empty());
    assert_eq!(told.orders().len(), 1);
}

#[tokio::test]
async fn only_the_buttons() {
    let n = net(|c| {
        c.internet_speed = Some(InternetSpeedConfig { every_hours: 0, ..Default::default() });
        c.neighbours = Some(NeighboursConfig { every_minutes: 0, ..Default::default() });
    });
    let v = n.get(SPEED).await;
    assert_eq!((&v["enabled"], &v["every_hours"], &v["next_at"]), (&json!(true), &json!(0), &Value::Null));
    let v = n.get(NEIGHBOURS).await;
    assert_eq!((&v["enabled"], &v["every_minutes"], &v["next_at"]), (&json!(true), &json!(0), &Value::Null));
}

#[tokio::test]
async fn the_buttons_are_protected_writes() {
    let n = net(|_| {});
    for path in [SPEED, NEIGHBOURS] {
        let line = &format!("POST {path}");
        Net::refused(n.send(line, &[], "{}").await, 415, "JSON");
        Net::refused(n.send(line, &[("content-type", "text/plain")], "{}").await, 415, "JSON");
        let foreign = [JSON, ("origin", "http://attacker.example")];
        Net::refused(n.send(line, &foreign, "{}").await, 403, "Another web page");
        Net::refused(n.send(line, &[JSON, ("via", "1.1 x")], "{}").await, 421, "proxy");
        for bad in ["", "[]", "{", "1"] {
            Net::refused(n.send(line, &[JSON], bad).await, 400, "JSON");
        }
        for method in ["PUT", "DELETE"] {
            Net::refused(n.send(&format!("{method} {path}"), &[JSON], "{}").await, 405, "used that way");
        }
        assert_eq!(n.get(path).await["running"], json!(false));
    }
}
