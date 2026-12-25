//! The buttons, from the request to what became of it. Nothing here can reach
//! a router: a fake takes the orders.

use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::Request;
use axum::Router;
use http_body_util::BodyExt;
use phoniquiti::api::{router, AppState};
use phoniquiti::config::{Config, ControlsConfig, ServerConfig};
use phoniquiti::control::{Commander, Controls, NotDone, Order, Sending};
use phoniquiti::demo::{DemoSource, Scene};
use phoniquiti::extras::Extras;
use phoniquiti::history::History;
use phoniquiti::internet::InternetWatch;
use phoniquiti::model::*;
use phoniquiti::poll::Engine;
use phoniquiti::speedtest::SpeedTests;
use phoniquiti::store::Store;
use serde_json::{json, Value};
use std::future::Future;
use std::net::SocketAddr;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::task::Poll;
use std::time::Duration;
use tokio::sync::{watch, Semaphore};
use tower::ServiceExt;

const UPSTAIRS: &str = "00:00:5e:00:53:10";
const GARAGE: &str = "00:00:5e:00:53:90";
const TV: &str = "00:00:5e:00:53:21";
const NAS: &str = "00:00:5e:00:53:22";
const PHONE_UPSTAIRS: &str = "02:00:5e:00:53:23";
const NEVER_SEEN: &str = "00:00:5e:00:53:99";
const ALL_ON: ControlsConfig = ControlsConfig {
    disconnect: true,
    reboot_satellite: true,
    reboot_router: true,
    lights: true,
    ports: true,
    block: true,
    channels: true,
    dfs_channels: false,
};
const ALL_OFF: ControlsConfig = ControlsConfig {
    disconnect: false,
    reboot_satellite: false,
    reboot_router: false,
    lights: false,
    ports: false,
    block: false,
    channels: false,
    dfs_channels: false,
};

fn mac(s: &str) -> Mac {
    s.parse().unwrap()
}
fn now() -> Ts {
    chrono::Utc::now().timestamp()
}

// ---------------------------------------------------------------------------
// A network and a router that only listens
// ---------------------------------------------------------------------------

fn satellite(address: &str, name: &str, state: SatState) -> SatelliteView {
    SatelliteView {
        mac: mac(address),
        name: name.into(),
        ip: None,
        model: None,
        firmware: None,
        state,
        since: Some(1_700_000_000),
        failing: vec![],
        ping_ms: None,
        backhaul: None,
        client_count: 0,
    }
}

fn client(address: &str, name: &str, link: Link, satellite: Option<&str>) -> ClientView {
    let c = ClientView::new(mac(address), name.into(), NameSource::Router, link);
    ClientView { satellite: satellite.map(mac), ..c }
}

fn port(port: u8) -> PortView {
    PortView { port, internet: port == 1, link_mbps: Some(1000), from_mbps: None, to_mbps: None }
}

/// The last poll is always newer than any button.
fn snapshot(upstairs: SatState) -> Snapshot {
    Snapshot {
        version: phoniquiti::version::VERSION,
        demo: false,
        freshness: Freshness {
            now: now(),
            last_good_poll: Some(now() + 2),
            age_s: Some(0),
            stale: false,
            stale_after_s: 30,
            error: None,
            problems: vec![],
        },
        router: RouterView {
            reachable: true,
            uptime_s: Some(400_000),
            ports: (1..=5).map(port).collect(),
            ports_off: Some(vec![]),
            kept_out: Some(vec![]),
            ..Default::default()
        },
        internet: None,
        satellites: vec![satellite(UPSTAIRS, "Upstairs", upstairs), satellite(GARAGE, "Garage", SatState::Up)],
        clients: vec![
            client(TV, "Living room TV", Link::Wifi, None),
            client(NAS, "NAS", Link::Wired, None),
            client(PHONE_UPSTAIRS, "Green phone", Link::Wifi, Some(UPSTAIRS)),
        ],
        missing: vec![],
    }
}

struct Fake {
    store: Arc<Store>,
    answer: Mutex<Result<(), NotDone>>,
    /// Every order, with what the store knew at that moment.
    sent: Mutex<Vec<(Order, Vec<Action>)>>,
    /// The router answers only when there is a permit.
    permits: Semaphore,
}

impl Commander for Fake {
    fn send(&self, order: Order) -> Sending<'_> {
        self.sent.lock().unwrap().push((order, self.store.actions(100).unwrap()));
        Box::pin(async move {
            self.permits.acquire().await.unwrap().forget();
            self.answer.lock().unwrap().clone()
        })
    }
}

struct Net {
    app: Router,
    store: Arc<Store>,
    live: watch::Sender<Arc<Snapshot>>,
    fake: Arc<Fake>,
}

fn net_with(config: ControlsConfig, store: Store, snapshot: Snapshot) -> Net {
    let store = Arc::new(store);
    let fake = Arc::new(Fake {
        store: store.clone(),
        answer: Mutex::new(Ok(())),
        sent: Mutex::default(),
        permits: Semaphore::new(1000),
    });
    let (live, rx) = watch::channel(Arc::new(snapshot));
    let app = app(config, &store, &fake, rx);
    Net { app, store, live, fake }
}

fn app(config: ControlsConfig, store: &Arc<Store>, fake: &Arc<Fake>, live: watch::Receiver<Arc<Snapshot>>) -> Router {
    let speed = SpeedTests::start(None, store.clone(), live.clone(), false);
    let internet = InternetWatch::start(None, store.clone(), live.clone(), None);
    let controls = Controls::start(config, fake.clone(), store.clone(), live.clone());
    let server = Arc::new(ServerConfig::default());
    router(AppState {
        live,
        store: store.clone(),
        server,
        speed,
        controls,
        internet,
        extras: Extras::new(Default::default(), Path::new(""), true),
        probes: Default::default(),
    })
    .unwrap()
}

fn memory() -> Store {
    Store::open(Path::new(":memory:")).unwrap()
}
fn net() -> Net {
    net_with(ALL_ON, memory(), snapshot(SatState::Up))
}

const JSON: (&str, &str) = ("content-type", "application/json");

impl Net {
    async fn send_from(&self, ip: &str, line: &str, headers: &[(&str, &str)], body: &str) -> (u16, Value) {
        let (method, uri) = line.split_once(' ').unwrap();
        let mut req = Request::builder().method(method).uri(uri);
        if !headers.iter().any(|h| h.0 == "host") {
            req = req.header("host", "192.168.50.2:8480");
        }
        for (k, v) in headers {
            req = req.header(*k, *v);
        }
        let mut req = req.body(Body::from(body.to_string())).unwrap();
        req.extensions_mut().insert(ConnectInfo(SocketAddr::new(ip.parse().unwrap(), 50_000)));
        let res = self.app.clone().oneshot(req).await.unwrap();
        let status = res.status().as_u16();
        (status, serde_json::from_slice(&res.into_body().collect().await.unwrap().to_bytes()).unwrap())
    }
    async fn post(&self, what: &str, body: Value) -> (u16, Value) {
        self.send_from("192.168.50.77", &format!("POST /api/actions/{what}"), &[JSON], &body.to_string()).await
    }
    async fn press(&self, what: &str, target: Option<&str>) -> (u16, Value) {
        match target {
            Some(mac) => self.post(what, json!({"mac": mac, "confirm": true})).await,
            None => self.post(what, json!({"confirm": true})).await,
        }
    }
    /// Presses, and gets the action's id.
    async fn pressed(&self, what: &str, target: Option<&str>) -> i64 {
        let (status, v) = self.press(what, target).await;
        assert_eq!((status, &v["ok"]), (202, &json!(true)), "{v}");
        v["id"].as_i64().unwrap()
    }
    async fn list(&self) -> Value {
        let (status, v) = self.send_from("192.168.50.77", "GET /api/actions", &[], "").await;
        assert_eq!(status, 200);
        v
    }
    fn action(&self, id: i64) -> Action {
        self.store.actions(100).unwrap().into_iter().find(|a| a.id == id).unwrap()
    }
    /// The action, as soon as it looks like this.
    async fn wait_for(&self, id: i64, wanted: impl Fn(&Action) -> bool) -> Action {
        for _ in 0..500 {
            let a = self.action(id);
            if wanted(&a) {
                return a;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("still {:?}", self.action(id));
    }
    async fn ended(&self, id: i64) -> Action {
        self.wait_for(id, |a| a.finished_at.is_some()).await
    }
    /// The router has taken the request, and the reboot is being watched.
    async fn taken(&self, id: i64) -> Action {
        let asking = |a: &Action| a.detail.as_deref().is_some_and(|d| d.contains("not answered yet"));
        self.wait_for(id, |a| !asking(a)).await
    }
    fn orders(&self) -> Vec<Order> {
        self.fake.sent.lock().unwrap().iter().map(|s| s.0).collect()
    }
    fn answers(&self, answer: Result<(), NotDone>) {
        *self.fake.answer.lock().unwrap() = answer;
    }
    fn shows(&self, s: Snapshot) {
        self.live.send_replace(Arc::new(s));
    }
    /// PhoniFi starts again with the same history.
    fn restart(&mut self) {
        self.restart_with(ALL_ON);
    }
    fn restart_with(&mut self, config: ControlsConfig) {
        self.app = app(config, &self.store, &self.fake, self.live.subscribe());
    }
    /// The router as the page sees it.
    async fn router(&self) -> Value {
        self.send_from("192.168.50.77", "GET /api/state", &[], "").await.1["router"].clone()
    }
    fn events(&self) -> Vec<String> {
        self.store.events(0, i64::MAX, None, 99).unwrap().into_iter().map(|e| e.text).collect()
    }
    fn wanted(&self) -> Vec<Switch> {
        self.store.switched_off().iter().map(|o| o.what).collect()
    }
}

#[track_caller]
fn is_error((status, v): (u16, Value), wanted: u16, word: &str) {
    assert_eq!((status, &v["ok"]), (wanted, &json!(false)), "{v}");
    assert!(v["error"].as_str().unwrap().contains(word), "{v}");
}

fn old(kind: ActionKind, target: Option<&str>, ago: i64, outcome: ActionOutcome) -> Action {
    Action {
        id: 0,
        at: now() - ago,
        kind,
        mac: target.map(mac),
        name: "Upstairs".into(),
        outcome,
        detail: None,
        finished_at: None,
        walk_saved: false,
    }
}

const REBOOT: &str = "reboot-satellite";
const ROUTER: &str = "reboot-router";

// ---------------------------------------------------------------------------
// What is checked, and in which order
// ---------------------------------------------------------------------------

#[tokio::test]
async fn a_button_that_is_off_does_nothing() {
    for (config, what, target) in [
        (ControlsConfig { disconnect: false, ..ALL_ON }, "disconnect", Some(TV)),
        (ControlsConfig { reboot_satellite: false, ..ALL_ON }, REBOOT, Some(UPSTAIRS)),
        (ControlsConfig { reboot_router: false, ..ALL_ON }, ROUTER, None),
    ] {
        let n = net_with(config, memory(), snapshot(SatState::Up));
        is_error(n.press(what, target).await, 403, "turned off");
        // Before anything else is looked at.
        is_error(n.post(what, json!([])).await, 403, "turned off");
        assert!(n.orders().is_empty() && n.store.actions(9).unwrap().is_empty());
        let enabled = n.list().await["enabled"].clone();
        assert_eq!(
            enabled,
            json!({"disconnect": config.disconnect, "reboot_satellite": config.reboot_satellite,
                   "reboot_router": config.reboot_router, "lights": true, "ports": true, "block": true, "channels": true})
        );
    }
}

#[tokio::test]
async fn the_order_of_the_checks() {
    let n = net();
    let nowhere = "00:00:5e:00:53:99";
    // Not confirmed comes before a bad address,
    for confirm in [json!(false), json!("true"), json!(1), Value::Null] {
        for what in ["disconnect", REBOOT, ROUTER] {
            is_error(n.post(what, json!({"mac": "x", "confirm": confirm})).await, 400, "confirm");
        }
    }
    for body in [json!([]), json!("x"), json!(true)] {
        is_error(n.post("disconnect", body).await, 400, "JSON object");
    }
    // which comes before an unknown one,
    for bad in [json!("x"), json!(7), Value::Null, json!("00:00:5e:00:53:21; reboot")] {
        is_error(n.post("disconnect", json!({"mac": bad, "confirm": true})).await, 400, "MAC");
        is_error(n.post(REBOOT, json!({"mac": bad, "confirm": true})).await, 400, "MAC");
    }
    // which comes before a router that cannot be reached.
    let mut gone = snapshot(SatState::Up);
    gone.freshness.last_good_poll = Some(now() - 100);
    n.shows(gone);
    is_error(n.press("disconnect", Some(nowhere)).await, 404, "not connected");
    is_error(n.press(REBOOT, Some(nowhere)).await, 404, "satellite");
    // A satellite is no device, and a device is no satellite.
    is_error(n.press("disconnect", Some(UPSTAIRS)).await, 404, "not connected");
    is_error(n.press(REBOOT, Some(TV)).await, 404, "satellite");
    for (what, target) in [("disconnect", Some(TV)), (REBOOT, Some(UPSTAIRS)), (ROUTER, None)] {
        is_error(n.press(what, target).await, 409, "cannot be reached");
    }
    // Whoever names a satellite does not mean the router.
    is_error(n.press(ROUTER, Some(UPSTAIRS)).await, 400, "router");
    assert!(n.orders().is_empty() && n.store.actions(9).unwrap().is_empty());
}

#[tokio::test]
async fn only_wifi_devices_on_the_router_can_be_disconnected() {
    let n = net();
    is_error(n.press("disconnect", Some(PHONE_UPSTAIRS)).await, 409, "Green phone is connected to Upstairs");
    is_error(n.press("disconnect", Some(NAS)).await, 409, "cable");
    assert!(n.orders().is_empty());
}

#[tokio::test]
async fn nothing_is_known_before_the_first_poll() {
    let mut empty = snapshot(SatState::Up);
    empty.freshness.last_good_poll = None;
    let n = net_with(ALL_ON, memory(), empty);
    for (what, target) in [("disconnect", Some(TV)), (REBOOT, Some(UPSTAIRS)), (ROUTER, None)] {
        is_error(n.press(what, target).await, 409, "no data");
    }
}

/// What protects every write, proved for these.
#[tokio::test]
async fn other_pages_and_strangers_cannot_press() {
    for (what, body) in [
        ("disconnect", json!({"mac": TV, "confirm": true})),
        (REBOOT, json!({"mac": UPSTAIRS, "confirm": true})),
        (ROUTER, json!({"confirm": true})),
        ("lights", json!({"on": false, "confirm": true})),
        ("port", json!({"port": 3, "on": false, "confirm": true})),
        ("block", json!({"mac": TV, "blocked": true, "confirm": true})),
    ] {
        let n = net();
        let line = format!("POST /api/actions/{what}");
        let body = body.to_string();
        let home = "192.168.50.77";
        is_error(n.send_from("203.0.113.9", &line, &[JSON], &body).await, 403, "home network");
        is_error(n.send_from(home, &line, &[], &body).await, 415, "JSON");
        for kind in ["text/plain", "application/x-www-form-urlencoded"] {
            is_error(n.send_from(home, &line, &[("content-type", kind)], &body).await, 415, "JSON");
        }
        for origin in ["http://attacker.example", "null", "https://192.168.50.2:8480", "http://192.168.50.2:81"] {
            is_error(n.send_from(home, &line, &[JSON, ("origin", origin)], &body).await, 403, "Another web page");
        }
        let rebound = [JSON, ("host", "attacker.example"), ("origin", "http://attacker.example")];
        is_error(n.send_from(home, &line, &rebound, &body).await, 421, "name");
        is_error(n.send_from(home, &line, &[JSON, ("cf-ray", "1")], &body).await, 421, "proxy");
        is_error(n.send_from(home, &line, &[JSON], &" ".repeat(20_000)).await, 413, "too large");
        for method in ["GET", "PUT", "DELETE", "OPTIONS"] {
            let line = format!("{method} /api/actions/{what}");
            is_error(n.send_from(home, &line, &[JSON], &body).await, 405, "used that way");
        }
        assert!(n.orders().is_empty() && n.store.actions(9).unwrap().is_empty(), "{what}");
        // The page itself can.
        let own = [JSON, ("origin", "http://192.168.50.2:8480")];
        assert_eq!(n.send_from(home, &line, &own, &body).await.0, 202, "{what}");
    }
}

// ---------------------------------------------------------------------------
// Written down, sent, and what became of it
// ---------------------------------------------------------------------------

#[tokio::test]
async fn an_action_is_written_down_before_it_is_sent() {
    for (what, target, order, kind, name) in [
        ("disconnect", Some(TV), Order::Disconnect(mac(TV)), ActionKind::Disconnect, "Living room TV"),
        (REBOOT, Some(UPSTAIRS), Order::RebootSatellite(mac(UPSTAIRS)), ActionKind::RebootSatellite, "Upstairs"),
        (ROUTER, None, Order::RebootRouter, ActionKind::RebootRouter, "Router"),
    ] {
        let n = net();
        // The answer does not wait for the router.
        n.fake.permits.forget_permits(1000);
        let id = n.pressed(what, target).await;
        let a = n.action(id);
        assert_eq!((a.kind, a.mac, a.name.as_str()), (kind, target.map(mac), name));
        assert_eq!((a.outcome, a.finished_at, a.walk_saved), (ActionOutcome::Sent, None, false));
        n.fake.permits.add_permits(1);
        n.taken(id).await;
        let sent = n.fake.sent.lock().unwrap();
        assert_eq!(sent.len(), 1);
        assert_eq!((sent[0].0, sent[0].1.iter().map(|a| a.id).collect::<Vec<_>>()), (order, vec![id]));
    }
}

#[tokio::test]
async fn what_cannot_be_written_down_is_not_sent() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("h.db");
    let n = net_with(ALL_ON, Store::open(&path).unwrap(), snapshot(SatState::Up));
    let other = rusqlite::Connection::open(&path).unwrap();
    other.execute_batch("ALTER TABLE actions RENAME TO away").unwrap();
    for (what, target) in [("disconnect", Some(TV)), (REBOOT, Some(UPSTAIRS)), (ROUTER, None)] {
        is_error(n.press(what, target).await, 500, "nothing was sent");
    }
    is_error(n.send_from("127.0.0.1", "GET /api/actions", &[], "").await, 500, "history");
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(n.fake.sent.lock().unwrap().is_empty());
    // And it leaves no wait behind.
    other.execute_batch("ALTER TABLE away RENAME TO actions").unwrap();
    n.pressed(REBOOT, Some(UPSTAIRS)).await;
}

/// A phone that is locked at once closes its connection.
#[tokio::test]
async fn a_page_that_closes_stops_nothing_halfway() {
    let n = net();
    // It gets as far as it can in one go, and is then dropped. Nothing else
    // runs in between, so this is always the same moment.
    let mut request = Box::pin(n.press(REBOOT, Some(UPSTAIRS)));
    let first_step = std::future::poll_fn(|cx| Poll::Ready(request.as_mut().poll(cx).is_pending()));
    assert!(first_step.await);
    drop(request);
    assert!(n.orders().is_empty() && n.store.actions(9).unwrap().is_empty());
    for _ in 0..500 {
        if n.orders().len() == 1 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!((n.orders().len(), n.taken(1).await.outcome), (1, ActionOutcome::Sent));
}

#[tokio::test]
async fn disconnecting_a_device() {
    let n = net();
    let id = n.pressed("disconnect", Some(TV)).await;
    let a = n.ended(id).await;
    assert_eq!((a.outcome, a.detail, a.walk_saved), (ActionOutcome::Done, None, false));
    assert_eq!(n.list().await["counts"]["disconnects"], 1);
    let events = n.store.events(0, i64::MAX, None, 9).unwrap();
    assert_eq!((events.len(), events[0].kind, events[0].mac), (1, EventKind::Action, Some(mac(TV))));
    assert!(events[0].text.starts_with("Somebody disconnected "), "{events:?}");
}

#[tokio::test]
async fn two_presses_at_once_send_one_request() {
    for (what, target) in [("disconnect", Some(TV)), (REBOOT, Some(UPSTAIRS)), (ROUTER, None)] {
        let n = net();
        let (a, b, c) = tokio::join!(n.press(what, target), n.press(what, target), n.press(what, target));
        let mut answers = [a, b, c];
        answers.sort_by_key(|a| a.0);
        assert_eq!(answers.each_ref().map(|a| a.0), [202, 409, 409], "{what}");
        assert!(answers[1].1["error"].as_str().unwrap().contains("a moment ago"));
        n.taken(1).await;
        assert_eq!((n.orders().len(), n.store.actions(9).unwrap().len()), (1, 1));
    }
}

#[tokio::test]
async fn a_refusal_reaches_the_owner_and_may_be_tried_again() {
    let n = net();
    for (what, target) in [("disconnect", Some(TV)), (REBOOT, Some(UPSTAIRS)), (ROUTER, None)] {
        let why = "reboots are turned off on this router";
        n.answers(Err(NotDone::Refused(why.into())));
        let a = n.ended(n.pressed(what, target).await).await;
        assert_eq!((a.outcome, a.detail.as_deref()), (ActionOutcome::Failed, Some(why)));
        let v = n.list().await;
        assert_eq!((&v["actions"][0]["outcome"], &v["actions"][0]["detail"]), (&json!("failed"), &json!(why)));
        assert_eq!(v["wait_until"], json!({"router": null, "satellites": {}}));
        assert_eq!(
            v["counts"],
            json!({"satellite_reboots": 0, "router_reboots": 0, "disconnects": 0, "walks_saved": 0})
        );
        let again = n.ended(n.pressed(what, target).await).await;
        assert_eq!(again.outcome, ActionOutcome::Failed);
    }
    // Nothing happened, so there is nothing to tell.
    assert_eq!(n.store.events(0, i64::MAX, None, 9).unwrap(), []);
}

#[tokio::test]
async fn without_an_answer_a_reboot_is_watched_all_the_same() {
    let n = net_with(ALL_ON, memory(), snapshot(SatState::Hung));
    n.answers(Err(NotDone::Unclear("No answer.".into())));
    let a = n.ended(n.pressed("disconnect", Some(TV)).await).await;
    assert_eq!((a.outcome, a.detail.as_deref()), (ActionOutcome::NoResponse, Some("No answer.")));

    let id = n.pressed(REBOOT, Some(UPSTAIRS)).await;
    let a = n.taken(id).await;
    assert_eq!((a.outcome, a.detail.as_deref()), (ActionOutcome::Sent, Some("No answer.")));
    is_error(n.press(REBOOT, Some(UPSTAIRS)).await, 409, "a moment ago");
    n.shows(snapshot(SatState::Up));
    let a = n.ended(id).await;
    // It is back, but nobody knows whether the router had a part in it.
    assert_eq!((a.outcome, a.walk_saved), (ActionOutcome::Done, false));
}

#[tokio::test]
async fn a_satellite_goes_away_and_comes_back() {
    for (before, saved) in [(SatState::Up, false), (SatState::Hung, true), (SatState::Down, true)] {
        let n = net_with(ALL_ON, memory(), snapshot(before));
        let id = n.pressed(REBOOT, Some(UPSTAIRS)).await;
        n.taken(id).await;
        n.shows(snapshot(SatState::Down));
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert_eq!(n.action(id).outcome, ActionOutcome::Sent);
        n.shows(snapshot(SatState::Up));
        let a = n.ended(id).await;
        assert_eq!((a.outcome, a.detail, a.walk_saved), (ActionOutcome::Done, None, saved), "{before:?}");
        let counts = n.list().await["counts"].clone();
        assert_eq!((&counts["satellite_reboots"], &counts["walks_saved"]), (&json!(1), &json!(u8::from(saved))));
        // The wait goes on.
        is_error(n.press(REBOOT, Some(UPSTAIRS)).await, 409, "Upstairs was asked to reboot a moment ago");
    }
}

#[tokio::test]
async fn the_router_goes_away_and_comes_back() {
    let n = net_with(ALL_ON, memory(), snapshot(SatState::Hung));
    let id = n.pressed(ROUTER, None).await;
    n.taken(id).await;
    let mut away = snapshot(SatState::Unknown);
    away.router.reachable = false;
    n.shows(away);
    is_error(n.press("disconnect", Some(TV)).await, 409, "router is rebooting");
    let mut back = snapshot(SatState::Up);
    back.router.uptime_s = Some(0);
    back.freshness.last_good_poll = Some(now() + 5);
    n.shows(back);
    let a = n.ended(id).await;
    // Only the reboot of a satellite saves a walk to it.
    assert_eq!((a.outcome, a.walk_saved), (ActionOutcome::Done, false));
    n.pressed(REBOOT, Some(UPSTAIRS)).await;
}

// ---------------------------------------------------------------------------
// The wait
// ---------------------------------------------------------------------------

#[tokio::test]
async fn five_minutes_between_two_reboots() {
    let mut n = net();
    let id = n.pressed(REBOOT, Some(UPSTAIRS)).await;
    n.taken(id).await;
    let at = n.action(id).at;
    assert_eq!(n.list().await["wait_until"], json!({"router": null, "satellites": {UPSTAIRS: at + 300}}));
    for _ in 0..2 {
        is_error(n.press(REBOOT, Some(UPSTAIRS)).await, 409, "Try again in 5 min");
        // It survives a restart.
        n.restart();
    }
    // The others need not wait.
    n.pressed(REBOOT, Some(GARAGE)).await;
    n.pressed(ROUTER, None).await;
}

#[tokio::test]
async fn no_satellite_reboots_while_the_router_does() {
    let mut n = net();
    let id = n.pressed(ROUTER, None).await;
    n.taken(id).await;
    for _ in 0..2 {
        for satellite in [UPSTAIRS, GARAGE] {
            is_error(n.press(REBOOT, Some(satellite)).await, 409, "The router is rebooting");
        }
        is_error(n.press(ROUTER, None).await, 409, "The router was asked to reboot a moment ago");
        let at = n.action(id).at;
        let latest = at + 600;
        assert_eq!(
            n.list().await["wait_until"],
            json!({"router": at + 300, "satellites": {UPSTAIRS: latest, GARAGE: latest}})
        );
        n.restart();
    }
    assert_eq!(n.orders(), [Order::RebootRouter]);
}

#[tokio::test]
async fn the_wait_ends() {
    let store = memory();
    let done = |ago| Action {
        finished_at: Some(now() - ago + 100),
        ..old(ActionKind::RebootSatellite, Some(UPSTAIRS), ago, ActionOutcome::Done)
    };
    store.save_action(&done(301)).unwrap();
    let mut n = net_with(ALL_ON, store, snapshot(SatState::Up));
    assert_eq!(n.list().await["wait_until"]["satellites"], json!({}));
    let id = n.pressed(REBOOT, Some(UPSTAIRS)).await;
    n.taken(id).await;
    n.restart();
    is_error(n.press(REBOOT, Some(UPSTAIRS)).await, 409, "a moment ago");
    // A time far ahead comes from a clock that was wrong. It locks nothing.
    n.store.save_action(&done(-90_000)).unwrap();
    n.restart();
    n.pressed(REBOOT, Some(UPSTAIRS)).await;
}

// ---------------------------------------------------------------------------
// A restart in the middle
// ---------------------------------------------------------------------------

#[tokio::test]
async fn reboots_are_followed_after_a_restart() {
    for (before, saved) in [(SatState::Hung, true), (SatState::Up, false)] {
        let mut n = net_with(ALL_ON, memory(), snapshot(before));
        let id = n.pressed(REBOOT, Some(UPSTAIRS)).await;
        n.taken(id).await;
        // The one that was stopped must not have a say.
        n.live = watch::channel(Arc::new(snapshot(SatState::Down))).0;
        n.restart();
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert_eq!(n.action(id).outcome, ActionOutcome::Sent);
        n.shows(snapshot(SatState::Up));
        let a = n.ended(id).await;
        assert_eq!((a.outcome, a.walk_saved), (ActionOutcome::Done, saved));
        assert_eq!(n.orders().len(), 1, "nothing is sent twice");
    }
}

#[tokio::test]
async fn what_a_restart_cut_short() {
    let store = memory();
    let asking = Some("The router has not answered yet.".to_string());
    let add = |a: Action| store.save_action(&Action { detail: asking.clone(), ..a }).unwrap();
    let kick = add(old(ActionKind::Disconnect, Some(TV), 20, ActionOutcome::Sent));
    // Never went away; the time for that has passed.
    let deaf = add(old(ActionKind::RebootSatellite, Some(GARAGE), 5000, ActionOutcome::Sent));
    // Hung when it was asked, but nobody knows whether the router was told.
    let unsure = add(old(ActionKind::RebootSatellite, Some(UPSTAIRS), 30, ActionOutcome::Sent));
    let block = add(old(ActionKind::Block, Some(TV), 20, ActionOutcome::Sent));
    let n = net_with(ALL_ON, store, snapshot(SatState::Hung));
    for id in [kick, block] {
        let a = n.ended(id).await;
        assert_eq!(a.outcome, ActionOutcome::NoResponse);
        assert!(a.detail.unwrap().contains("nobody knows"));
    }
    // The first look has a minute, so this one is still open.
    assert_eq!(n.action(deaf).outcome, ActionOutcome::Sent);
    // Once the others have looked.
    tokio::time::sleep(Duration::from_millis(50)).await;
    n.shows(snapshot(SatState::Up));
    let a = n.ended(unsure).await;
    assert_eq!((a.outcome, a.walk_saved), (ActionOutcome::Done, false));
    assert!(n.orders().is_empty());
}

// ---------------------------------------------------------------------------
// Lights, ports, and devices that are blocked
// ---------------------------------------------------------------------------

/// The request that switches something, or lets a device back in.
fn switch(what: Switch, on: bool) -> (&'static str, Value) {
    match what {
        Switch::Lights => ("lights", json!({"on": on, "confirm": true})),
        Switch::Port(n) => ("port", json!({"port": n, "on": on, "confirm": true})),
        Switch::Device(mac) => ("block", json!({"mac": mac, "blocked": !on, "confirm": true})),
    }
}

impl Net {
    async fn switch(&self, what: Switch, on: bool) -> (u16, Value) {
        let (path, body) = switch(what, on);
        self.post(path, body).await
    }
    /// Switches, and waits for the end of it.
    async fn switched(&self, what: Switch, on: bool) -> Action {
        let (status, v) = self.switch(what, on).await;
        assert_eq!((status, &v["ok"]), (202, &json!(true)), "{v}");
        self.ended(v["id"].as_i64().unwrap()).await
    }
}

fn all_three() -> [Switch; 3] {
    [Switch::Lights, Switch::Port(3), Switch::Device(mac(TV))]
}

/// This poll came so long ago and shows nothing switched off.
fn forgotten(ago: i64) -> Snapshot {
    let mut s = snapshot(SatState::Up);
    s.freshness.last_good_poll = Some(now() - ago);
    s
}

#[tokio::test]
async fn switching_off_and_on_again() {
    let texts = [
        [
            "Somebody switched the router's lights off on this page",
            "Somebody switched the router's lights on again on this page",
        ],
        ["Somebody switched port 3 off on this page", "Somebody switched port 3 on again on this page"],
        ["Somebody blocked Living room TV on this page", "Somebody let Living room TV back in on this page"],
    ];
    let kinds = [
        (ActionKind::LightsOff, ActionKind::LightsOn, "Lights"),
        (ActionKind::PortOff, ActionKind::PortOn, "Port 3"),
        (ActionKind::Block, ActionKind::Unblock, "Living room TV"),
    ];
    for ((what, (off, on, name)), texts) in all_three().into_iter().zip(kinds).zip(texts) {
        let n = net();
        // The answer does not wait for the router. By the time it is asked,
        // everything is written down.
        n.fake.permits.forget_permits(1000);
        let (status, v) = n.switch(what, false).await;
        assert_eq!(status, 202, "{v}");
        let a = n.action(v["id"].as_i64().unwrap());
        assert_eq!((a.kind, a.name.as_str(), a.outcome), (off, name, ActionOutcome::Sent));
        assert_eq!(a.mac, if let Switch::Device(mac) = what { Some(mac) } else { None });
        assert_eq!(n.wanted(), [what]);
        n.fake.permits.add_permits(1000);
        let a = n.ended(a.id).await;
        assert_eq!((a.outcome, a.detail), (ActionOutcome::Done, None));
        assert_eq!(n.fake.sent.lock().unwrap()[0].1.iter().map(|a| a.id).collect::<Vec<_>>(), [a.id]);

        let a = n.switched(what, true).await;
        assert_eq!((a.kind, a.name.as_str(), a.outcome, a.detail), (on, name, ActionOutcome::Done, None));
        assert_eq!((n.wanted(), n.orders()), (vec![], vec![Order::Off(what), Order::On(what)]));
        let mut events = n.events();
        events.reverse();
        assert_eq!(events, texts);
    }
}

/// The page need not wait for the next poll.
#[tokio::test]
async fn what_the_router_took_shows_at_once() {
    let n = net();
    let seen = |r: &Value| json!([r["lights"], r["ports_off"], r["wanted_off"], r["blocked"]]);
    let nothing = json!([null, [], {"lights": false, "ports": []}, []]);
    assert_eq!(seen(&n.router().await), nothing);
    for what in all_three() {
        n.switched(what, false).await;
    }
    let v = n.router().await;
    let since = v["blocked"][0]["since"].as_i64().unwrap();
    assert!((now() - since).abs() < 5);
    let blocked = json!([{"mac": TV, "name": "Living room TV", "since": since, "wanted": true, "in_place": true,
                          "connected": true}]);
    assert_eq!(seen(&v), json!([false, [3], {"lights": true, "ports": [3]}, blocked]));
    let clients = n.send_from("192.168.50.77", "GET /api/state", &[], "").await.1["clients"].clone();
    let is_blocked: Vec<bool> = clients.as_array().unwrap().iter().map(|c| c["blocked"] == true).collect();
    assert_eq!(is_blocked.iter().filter(|b| **b).count(), 1);
    for what in all_three() {
        n.switched(what, true).await;
    }
    assert_eq!(seen(&n.router().await), json!([true, [], {"lights": false, "ports": []}, []]));

    // What a later poll says is the truth.
    n.switched(Switch::Port(3), false).await;
    let mut later = snapshot(SatState::Up);
    later.freshness.last_good_poll = Some(now() + 10);
    n.shows(later);
    let v = n.router().await;
    assert_eq!((&v["ports_off"], &v["wanted_off"]["ports"]), (&json!([]), &json!([3])));
}

#[tokio::test]
async fn what_can_be_switched() {
    let n = net();
    for what in ["lights", "port", "block"] {
        let full = json!({"on": false, "port": 3, "mac": TV, "blocked": true});
        is_error(n.post(what, full).await, 400, "confirm");
        is_error(n.post(what, json!([])).await, 400, "JSON object");
    }
    for bad in [Value::Null, json!("off"), json!(0)] {
        is_error(n.post("lights", json!({"on": bad, "confirm": true})).await, 400, "\"on\"");
        is_error(n.post("port", json!({"port": 3, "on": bad, "confirm": true})).await, 400, "\"on\"");
        is_error(n.post("block", json!({"mac": TV, "blocked": bad, "confirm": true})).await, 400, "\"blocked\"");
    }
    for bad in [Value::Null, json!("3"), json!(0), json!(10), json!(-3), json!(2.5), json!(259), json!([3])] {
        is_error(n.post("port", json!({"port": bad, "on": false, "confirm": true})).await, 400, "\"port\"");
    }
    for bad in [Value::Null, json!("x"), json!("00:00:5e:00:53:21; reboot"), json!(7)] {
        is_error(n.post("block", json!({"mac": bad, "blocked": true, "confirm": true})).await, 400, "MAC");
    }

    is_error(n.switch(Switch::Port(6), false).await, 404, "no port 6");
    is_error(n.switch(Switch::Port(1), false).await, 409, "the one to the internet");
    is_error(n.switch(Switch::Device(mac(NEVER_SEEN)), false).await, 404, "never seen");
    // A satellite, by its own address and by that of its radio.
    for own in [UPSTAIRS, "06:00:5e:00:53:13"] {
        is_error(n.switch(Switch::Device(mac(own)), false).await, 409, "Upstairs is a satellite");
    }
    // Nothing is off yet.
    is_error(n.switch(Switch::Lights, true).await, 409, "The router's lights are on already");
    is_error(n.switch(Switch::Port(3), true).await, 409, "Port 3 is on already");
    is_error(n.switch(Switch::Device(mac(TV)), true).await, 409, "Living room TV is not blocked");
    assert!(n.orders().is_empty() && n.store.actions(9).unwrap().is_empty() && n.wanted().is_empty());

    let mut off = snapshot(SatState::Up);
    (off.router.ports_off, off.router.kept_out) = (Some(vec![3]), Some(vec![mac(TV)]));
    n.shows(off.clone());
    // Somebody else did that. The owner can want it too, so that it stays.
    for what in [Switch::Port(3), Switch::Device(mac(TV))] {
        n.switched(what, false).await;
        is_error(n.switch(what, false).await, 409, "already");
    }
    // The lights can come back by themselves, so again is fine, but not twice
    // in a row.
    n.switched(Switch::Lights, false).await;
    is_error(n.switch(Switch::Lights, false).await, 409, "a moment ago");
    n.switched(Switch::Lights, true).await;
}

#[tokio::test]
async fn nothing_is_switched_in_the_dark() {
    let mut blank = snapshot(SatState::Up);
    blank.freshness.last_good_poll = None;
    let n = net_with(ALL_ON, memory(), blank);
    for what in all_three() {
        is_error(n.switch(what, false).await, 409, "no data");
    }
    assert_eq!(n.list().await["needs_script"], false, "nobody knows yet");
    n.shows(forgotten(100));
    for what in all_three() {
        is_error(n.switch(what, false).await, 409, "cannot be reached");
    }
    n.shows(snapshot(SatState::Up));
    n.pressed(ROUTER, None).await;
    for what in all_three() {
        is_error(n.switch(what, false).await, 409, "The router is rebooting");
    }
    assert!(n.wanted().is_empty());
}

#[tokio::test]
async fn an_undo_works_even_when_the_button_is_off() {
    let mut n = net();
    for what in all_three() {
        n.switched(what, false).await;
    }
    n.restart_with(ALL_OFF);
    for what in [Switch::Lights, Switch::Port(4), Switch::Device(mac(NAS))] {
        is_error(n.switch(what, false).await, 403, "turned off");
    }
    // Neither of these is off, so there is nothing to undo.
    is_error(n.switch(Switch::Port(4), true).await, 403, "turned off");
    is_error(n.switch(Switch::Device(mac(NAS)), true).await, 403, "turned off");
    for what in all_three() {
        assert_eq!(n.switched(what, true).await.outcome, ActionOutcome::Done);
    }
    assert!(n.wanted().is_empty());
    is_error(n.switch(Switch::Port(3), true).await, 403, "turned off");
}

#[tokio::test]
async fn an_old_script_on_the_router_cannot_switch() {
    let mut old = snapshot(SatState::Up);
    (old.router.ports_off, old.router.kept_out) = (None, None);
    let mut n = net_with(ALL_ON, memory(), old.clone());
    for what in all_three() {
        is_error(n.switch(what, false).await, 409, "script");
    }
    assert_eq!(n.list().await["needs_script"], true);
    assert_eq!(n.router().await["ports_off"], Value::Null);
    // The others work as before.
    n.pressed("disconnect", Some(TV)).await;

    // It was replaced after something was blocked: nothing is off any more,
    // so only the wish has to go.
    n.shows(snapshot(SatState::Up));
    n.switched(Switch::Device(mac(TV)), false).await;
    n.shows(old);
    n.restart();
    let v = n.router().await;
    assert_eq!((&v["blocked"][0]["name"], &v["blocked"][0]["in_place"]), (&json!("Living room TV"), &Value::Null));
    let a = n.switched(Switch::Device(mac(TV)), true).await;
    assert_eq!((a.outcome, a.detail.as_deref()), (ActionOutcome::Done, Some("The router had forgotten it already.")));
    assert!(n.wanted().is_empty() && !n.orders().contains(&Order::On(Switch::Device(mac(TV)))));
}

#[tokio::test]
async fn what_the_router_refuses_to_switch() {
    let n = net();
    let why = "PhoniFi itself is connected through this port";
    let port = Switch::Port(3);
    n.answers(Err(NotDone::Refused(why.into())));
    for _ in 0..2 {
        let a = n.switched(port, false).await;
        assert_eq!((a.outcome, a.detail.as_deref()), (ActionOutcome::Failed, Some(why)));
        // It would be refused again and again.
        assert!(n.wanted().is_empty() && n.events().is_empty());
    }
    // Without an answer it may have worked, and the owner still wants it.
    n.answers(Err(NotDone::Unclear("No answer.".into())));
    let a = n.switched(port, false).await;
    assert_eq!((a.outcome, a.detail.as_deref()), (ActionOutcome::NoResponse, Some("No answer.")));
    assert_eq!((n.wanted(), n.events().len()), (vec![port], 1));
    // Letting it be on again needs no answer to be meant.
    n.answers(Err(NotDone::Refused("the router did not switch this port".into())));
    let a = n.switched(port, true).await;
    assert_eq!(a.outcome, ActionOutcome::Failed);
    assert!(n.wanted().is_empty());
}

#[tokio::test]
async fn a_device_that_is_not_here_can_be_blocked_and_let_back_in() {
    let mut n = net();
    let (laptop, away) = (mac("02:00:5e:00:53:44"), mac("02:00:5e:00:53:45"));
    let label = LabelChange { name: Some(Some("Old laptop".into())), ..Default::default() };
    n.store.note_devices(now() - 9000, &[laptop, away]).unwrap();
    n.store.set_label(&laptop, label, now()).unwrap();
    assert_eq!(n.switched(Switch::Device(laptop), false).await.name, "Old laptop");
    assert_eq!(n.switched(Switch::Device(away), false).await.name, away.to_string());
    n.restart();
    let v = n.router().await["blocked"].clone();
    assert_eq!(v.as_array().unwrap().len(), 2);
    let of = |mac: Mac| v.as_array().unwrap().iter().find(|b| b["mac"] == json!(mac)).unwrap().clone();
    assert_eq!((&of(laptop)["name"], &of(laptop)["connected"]), (&json!("Old laptop"), &json!(false)));
    n.switched(Switch::Device(laptop), true).await;
    assert_eq!(n.wanted(), [Switch::Device(away)]);
}

/// The owner wants to know when it is gone, but not when that was on purpose.
#[tokio::test]
async fn a_blocked_device_is_not_missing() {
    let n = net();
    let phone = mac("02:00:5e:00:53:44");
    n.store.note_devices(now() - 9000, &[phone]).unwrap();
    n.store.set_label(&phone, LabelChange { watched: Some(true), ..Default::default() }, now()).unwrap();
    let missing = || async {
        n.send_from("192.168.50.77", "GET /api/state", &[], "").await.1["missing"].as_array().unwrap().len()
    };
    assert_eq!(missing().await, 1);
    n.switched(Switch::Device(phone), false).await;
    assert_eq!(missing().await, 0);
    n.switched(Switch::Device(phone), true).await;
    assert_eq!(missing().await, 1);
}

#[tokio::test]
async fn what_cannot_be_remembered_is_not_switched() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("h.db");
    let n = net_with(ALL_ON, Store::open(&path).unwrap(), snapshot(SatState::Up));
    let other = rusqlite::Connection::open(&path).unwrap();
    for table in ["actions", "switched_off"] {
        other.execute_batch(&format!("ALTER TABLE {table} RENAME TO away")).unwrap();
        for what in all_three() {
            is_error(n.switch(what, false).await, 500, "nothing was sent");
        }
        other.execute_batch(&format!("ALTER TABLE away RENAME TO {table}")).unwrap();
    }
    assert!(n.orders().is_empty() && n.wanted().is_empty());
    n.switched(Switch::Lights, false).await;
}

#[tokio::test]
async fn two_presses_of_a_switch_send_one_request() {
    for what in all_three() {
        let n = net();
        let (a, b) = tokio::join!(n.switch(what, false), n.switch(what, false));
        let mut answers = [a.0, b.0];
        answers.sort();
        assert_eq!(answers, [202, 409], "{what}");
        n.ended(1).await;
        assert_eq!(n.orders(), [Order::Off(what)]);
    }
}

/// The router restarted, and everything is on again.
#[tokio::test]
async fn what_the_router_forgot_is_switched_off_again() {
    for what in all_three() {
        let mut n = net();
        n.switched(what, false).await;
        n.restart();
        // One poll is not enough: an order may be on its way.
        n.shows(forgotten(20));
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert_eq!(n.orders().len(), 1);
        n.shows(forgotten(-11));
        let a = n.wait_for(2, |a| a.finished_at.is_some());
        tokio::time::sleep(Duration::from_millis(50)).await;
        let a = a.await;
        assert_eq!(a.outcome, ActionOutcome::Done);
        assert!(a.detail.unwrap().ends_with("PhoniFi did it again by itself."));
        assert_eq!(n.orders(), [Order::Off(what), Order::Off(what)]);
        let events = n.events();
        assert!(
            events[0].starts_with("PhoniFi ") && events[0].ends_with(" again, because the router had forgotten it")
        );
        assert_eq!((events.len(), n.wanted()), (2, vec![what]));
        // The next poll is as bad, and still nothing is sent for a while.
        n.shows(forgotten(20));
        n.shows(forgotten(-12));
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert_eq!(n.orders().len(), 2);
    }
}

#[tokio::test]
async fn nothing_is_switched_off_again_without_a_reason() {
    let with = |change: fn(&mut Snapshot)| {
        [20, -11].map(|ago| {
            let mut s = forgotten(ago);
            change(&mut s);
            s
        })
    };
    let still_off = with(|s| {
        (s.router.lights, s.router.ports_off, s.router.kept_out) = (Some(false), Some(vec![3]), Some(vec![mac(TV)]))
    });
    let just_started = with(|s| s.router.uptime_s = Some(60));
    let old_script = with(|s| (s.router.ports_off, s.router.kept_out) = (None, None));
    let stale = [200, 100].map(forgotten);
    let gone = with(|s| s.router.reachable = false);
    let normal = with(|_| {});
    for (config, polls) in [
        (ALL_ON, still_off),
        (ALL_ON, just_started),
        (ALL_ON, old_script),
        (ALL_ON, stale),
        (ALL_ON, gone),
        // The owner turned the buttons off.
        (ALL_OFF, normal),
    ] {
        let mut n = net();
        for what in all_three() {
            n.switched(what, false).await;
        }
        n.restart_with(config);
        for s in polls {
            n.shows(s);
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert_eq!((n.orders().len(), n.wanted().len()), (3, 3));
    }
}

// ---------------------------------------------------------------------------
// The list
// ---------------------------------------------------------------------------

#[tokio::test]
async fn the_list_is_as_documented() {
    let n = net();
    let v = n.list().await;
    assert_eq!(
        v,
        json!({
            "enabled": {"disconnect": true, "reboot_satellite": true, "reboot_router": true,
                        "lights": true, "ports": true, "block": true, "channels": true},
            "needs_script": false,
            "tested": {"disconnect": false, "reboot_satellite": false, "reboot_router": false,
                       "lights": true, "ports": true, "block": false, "channels": false},
            "wait_until": {"router": null, "satellites": {}},
            "counts": {"satellite_reboots": 0, "router_reboots": 0, "disconnects": 0, "walks_saved": 0},
            "actions": []
        })
    );
    for ago in 0..60 {
        n.store.save_action(&old(ActionKind::Disconnect, Some(TV), 1000 + ago, ActionOutcome::Done)).unwrap();
    }
    let v = n.list().await;
    assert_eq!((v["actions"].as_array().unwrap().len(), &v["counts"]["disconnects"]), (50, &json!(60)));
    assert_eq!(
        v["actions"][0],
        json!({"id": 1, "at": n.action(1).at, "kind": "disconnect", "mac": TV, "name": "Upstairs", "outcome": "done",
               "detail": null, "finished_at": null, "walk_saved": false})
    );
    // It has worked here, so it is no longer new. One that failed still is.
    n.store.save_action(&old(ActionKind::Block, Some(TV), 900, ActionOutcome::Failed)).unwrap();
    let tested = n.list().await["tested"].clone();
    assert_eq!((&tested["disconnect"], &tested["block"]), (&json!(true), &json!(false)));
    let get = |q: &'static str| n.send_from("127.0.0.1", q, &[], "");
    assert_eq!(get("GET /api/actions?limit=2").await.1["actions"].as_array().unwrap().len(), 2);
    for bad in ["GET /api/actions?limit=0", "GET /api/actions?limit=501", "GET /api/actions?limit=x"] {
        is_error(get(bad).await, 400, "limit");
    }
}

// ---------------------------------------------------------------------------
// The demo reacts
// ---------------------------------------------------------------------------

const START: Ts = 1_768_440_000;

/// The demo's network, polled every five seconds, with a real history.
struct Demo {
    source: DemoSource,
    engine: Engine,
    store: Arc<Store>,
}

impl Demo {
    fn new(scene: Scene) -> Self {
        let store = Arc::new(memory());
        let engine = Engine::new(&Config::demo(), Default::default(), store.clone() as Arc<dyn History>, true);
        Self { source: DemoSource::with_scene(START, scene), engine, store }
    }
    fn at(&mut self, t: i64) -> Snapshot {
        self.engine.ingest(START + t, self.source.at(START + t))
    }
    /// The snapshots of this time, by the second.
    fn during(&mut self, from: i64, to: i64) -> Vec<(i64, Snapshot)> {
        (from..to).step_by(5).map(|t| (t, self.at(t))).collect()
    }
    fn press(&self, t: i64, kind: ActionKind, order: Order) -> Result<(), NotDone> {
        let target = match order {
            Order::Disconnect(mac) | Order::RebootSatellite(mac) => Some(mac),
            Order::Off(Switch::Device(mac)) | Order::On(Switch::Device(mac)) => Some(mac),
            _ => None,
        };
        let action = Action { at: START + t, mac: target, ..old(kind, None, 0, ActionOutcome::Sent) };
        self.store.save_action(&action).unwrap();
        self.source.commander().at(START + t, order)
    }
    fn outages(&self) -> Vec<(i64, Option<i64>, bool)> {
        let all = self.store.outages(0).unwrap();
        let recent = all.iter().rev().filter(|o| o.started_at >= START);
        recent.map(|o| (o.started_at - START, o.ended_at.map(|t| t - START), o.requested)).collect()
    }
}

const DEMO_UPSTAIRS: &str = "00:00:5e:00:53:14";
const DEMO_GARAGE: &str = "00:00:5e:00:53:28";

#[test]
fn a_satellite_of_the_demo_reboots() {
    let mut d = Demo::new(Scene::Calm);
    d.during(0, 100);
    d.press(100, ActionKind::RebootSatellite, Order::RebootSatellite(mac(DEMO_GARAGE))).unwrap();
    let dark: Vec<i64> =
        d.during(100, 300).iter().filter(|(_, s)| s.satellites[1].state == SatState::Down).map(|(t, _)| *t).collect();
    assert_eq!((dark.first(), dark.last()), (Some(&110), Some(&195)));
    let s = d.at(300);
    assert_eq!((s.satellites[0].state, s.satellites[1].state), (SatState::Up, SatState::Up));
    assert_eq!(s.satellites[1].client_count, 5, "its devices are back");
    assert_eq!(d.outages(), [(104, Some(194), true)]);
}

#[test]
fn a_reboot_cures_the_demos_hang() {
    for (scene, hung_since, pressed) in [(Scene::Hung, 30, 200), (Scene::Story, 360, 400)] {
        let mut d = Demo::new(scene);
        d.during(0, pressed);
        assert_eq!(d.at(pressed).satellites[0].state, SatState::Hung);
        d.press(pressed, ActionKind::RebootSatellite, Order::RebootSatellite(mac(DEMO_UPSTAIRS))).unwrap();
        d.during(pressed, pressed + 100);
        // The rest of the story's trouble does not happen either.
        for (t, s) in d.during(pressed + 105, 800) {
            assert_eq!(s.satellites[0].state, SatState::Up, "{scene:?} at {t}");
        }
        let outages = d.outages();
        assert_eq!(outages.len(), 1);
        // It was going on before the button was pressed.
        assert!(outages[0].0 <= hung_since + 5 && !outages[0].2, "{outages:?}");
        // The next loop has its own.
        if scene == Scene::Story {
            d.during(800, 1800 + 370);
            assert_eq!(d.at(1800 + 375).satellites[0].state, SatState::Hung);
        }
    }
}

#[test]
fn a_device_of_the_demo_is_gone_for_a_moment() {
    let mut d = Demo::new(Scene::Calm);
    d.during(0, 100);
    let tv = mac("00:00:5e:00:53:42");
    assert!(d.at(100).clients.iter().any(|c| c.mac == tv));
    d.press(100, ActionKind::Disconnect, Order::Disconnect(tv)).unwrap();
    for (t, s) in d.during(105, 200) {
        let entry = s.clients.iter().find(|c| c.mac == tv);
        assert_eq!(entry.is_some(), t >= 120, "at {t}");
        assert!(entry.is_none_or(|c| c.connected_s == Some((t - 120) as u64)));
        assert_eq!(s.clients.len(), 23 + usize::from(t >= 120));
    }
}

#[test]
fn the_router_of_the_demo_reboots() {
    for scene in [Scene::Calm, Scene::Hung] {
        let mut d = Demo::new(scene);
        d.during(0, 200);
        let before = d.at(200).router.uptime_s.unwrap();
        d.press(200, ActionKind::RebootRouter, Order::RebootRouter).unwrap();
        let polls = d.during(205, 500);
        let away: Vec<i64> = polls.iter().filter(|(_, s)| !s.router.reachable).map(|(t, _)| *t).collect();
        assert_eq!((away[0], away.len(), away[away.len() - 1]), (205, 24, 320));
        let first = &polls.iter().find(|(t, _)| *t == 325).unwrap().1;
        assert!(before > 1_000_000 && first.router.uptime_s == Some(95));
        // Nothing can be sent in the meantime.
        let refused = d.source.commander().at(START + 300, Order::RebootRouter);
        assert_eq!(refused, Err(NotDone::Refused("The router did not answer.".into())));
        let s = d.at(500);
        assert!(s.satellites.iter().all(|x| x.state == SatState::Up));
        assert_eq!((s.clients.len(), s.router.uptime_s), (24, Some(270)));
        let requested: Vec<bool> = d.outages().iter().map(|o| o.2).collect();
        // The hang was there before; both satellites lost the router.
        assert_eq!(requested.iter().filter(|r| **r).count(), if scene == Scene::Hung { 1 } else { 2 });
    }
}

#[test]
fn a_port_of_the_demo_is_switched_off() {
    let mut d = Demo::new(Scene::Calm);
    d.during(0, 100);
    let on = |s: &Snapshot| s.clients.iter().filter(|c| c.satellite.is_none() && c.port == Some(3)).count();
    assert_eq!(on(&d.at(100)), 1);
    d.press(101, ActionKind::PortOff, Order::Off(Switch::Port(3))).unwrap();
    let s = d.at(105);
    assert_eq!((on(&s), s.router.ports_off.as_deref()), (0, Some(&[3][..])));
    assert_eq!(s.router.ports.iter().find(|p| p.port == 3).unwrap().link_mbps, None);
    d.press(150, ActionKind::PortOn, Order::On(Switch::Port(3))).unwrap();
    let s = d.at(160);
    assert_eq!((on(&s), s.router.ports_off.as_deref()), (1, Some(&[][..])));
}

#[test]
fn a_device_of_the_demo_is_blocked() {
    // One on the router's Wi-Fi, one on a satellite.
    let (tv, upstairs) = (mac("00:00:5e:00:53:42"), Demo::new(Scene::Calm).at(100));
    let far = upstairs.clients.iter().find(|c| c.satellite == Some(mac(DEMO_UPSTAIRS))).unwrap().mac;
    let mut d = Demo::new(Scene::Calm);
    d.during(0, 100);
    for device in [tv, far] {
        d.press(101, ActionKind::Block, Order::Off(Switch::Device(device))).unwrap();
    }
    let s = d.at(110);
    assert_eq!(s.router.kept_out, Some(vec![tv, far]));
    let here = |s: &Snapshot, mac| s.clients.iter().any(|c| c.mac == mac);
    assert_eq!((here(&s, tv), here(&s, far)), (false, true), "the satellite keeps it on its Wi-Fi");
    d.press(150, ActionKind::Unblock, Order::On(Switch::Device(tv))).unwrap();
    assert!(!here(&d.at(155), tv) && here(&d.at(175), tv));
    assert_eq!(d.at(180).router.kept_out, Some(vec![far]));
}

#[test]
fn the_router_of_the_demo_changes_channels() {
    let mut d = Demo::new(Scene::Calm);
    d.during(0, 100);
    let on = |s: &Snapshot| s.router.radios.iter().map(|r| r.channel.unwrap()).collect::<Vec<_>>();
    // The last one is the link to the satellites.
    assert_eq!(on(&d.at(100)), [11, 48, 157]);
    for m in [Move { band: Band::G24, from: 11, to: 1 }, Move { band: Band::G5, from: 48, to: 64 }] {
        d.press(101, ActionKind::Channel, Order::Channel(m)).unwrap();
    }
    let (before, after) = (d.at(100), d.at(110));
    assert_eq!(on(&after), [1, 64, 157]);
    assert_eq!(after.clients.len(), before.clients.len());
    d.press(120, ActionKind::RebootRouter, Order::RebootRouter).unwrap();
    assert_eq!(on(&d.during(120, 420).pop().unwrap().1), [11, 48, 157]);
}

#[test]
fn the_router_of_the_demo_forgets_when_it_restarts() {
    let mut d = Demo::new(Scene::Calm);
    d.during(0, 100);
    assert_eq!(d.at(100).router.lights, None);
    d.press(101, ActionKind::LightsOff, Order::Off(Switch::Lights)).unwrap();
    d.press(101, ActionKind::PortOff, Order::Off(Switch::Port(2))).unwrap();
    assert_eq!(d.at(105).router.lights, Some(false));
    d.press(110, ActionKind::RebootRouter, Order::RebootRouter).unwrap();
    let s = d.during(110, 400).pop().unwrap().1;
    assert_eq!((s.router.lights, s.router.ports_off), (None, Some(vec![])));
    d.press(401, ActionKind::LightsOff, Order::Off(Switch::Lights)).unwrap();
    d.press(405, ActionKind::LightsOn, Order::On(Switch::Lights)).unwrap();
    assert_eq!(d.at(410).router.lights, Some(true));
}

#[test]
fn the_demos_router_refuses_like_the_real_one() {
    let d = Demo::new(Scene::Down);
    let commander = d.source.commander();
    let why = |order| match commander.at(START + 100, order) {
        Err(NotDone::Refused(why)) => why,
        other => panic!("{other:?}"),
    };
    let gate = include_str!("../router/phoniquiti-gate");
    for (order, wanted) in [
        (Order::RebootSatellite(mac(DEMO_UPSTAIRS)), "the satellite did not take the request"),
        (Order::RebootSatellite(mac(TV)), "the router has no such satellite"),
        (Order::Disconnect(mac("00:00:5e:00:53:4c")), "this device is not on the router's own Wi-Fi"),
        (Order::Disconnect(mac("00:00:5e:00:53:43")), "this device is not on the router's own Wi-Fi"),
        (Order::Off(Switch::Port(1)), "this port is the one to the internet"),
        (Order::On(Switch::Port(1)), "this port is the one to the internet"),
        (Order::Off(Switch::Port(6)), "the router has no such port"),
        (Order::Off(Switch::Device(mac("00:00:5e:00:53:01"))), "this is the router itself"),
        (Order::Off(Switch::Device(mac(DEMO_GARAGE))), "this is a satellite"),
        (Order::Channel(Move { band: Band::G24, from: 6, to: 11 }), "the router is not on this channel any more"),
        (Order::Channel(Move { band: Band::G5, from: 48, to: 100 }), "this radio does not offer this channel"),
    ] {
        assert_eq!(why(order), wanted);
        assert!(gate.contains(&format!("fail \"{wanted}\"")), "{wanted}");
    }
}
