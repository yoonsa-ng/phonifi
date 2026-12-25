//! `/api/speedtest`, request by request. The demo's test stands in for a real
//! one; what a real one can run into is tested in `src/speedtest`.

use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::Request;
use axum::Router;
use http_body_util::BodyExt;
use phoniquiti::api::{router, AppState};
use phoniquiti::config::{Config, SpeedtestConfig};
use phoniquiti::control::{Controls, Nobody};
use phoniquiti::demo::{DemoSource, Scene};
use phoniquiti::extras::Extras;
use phoniquiti::internet::InternetWatch;
use phoniquiti::model::*;
use phoniquiti::poll::Engine;
use phoniquiti::speedtest::SpeedTests;
use phoniquiti::store::Store;
use serde_json::{json, Value};
use std::net::SocketAddr;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::watch;
use tower::ServiceExt;

const JSON: (&str, &str) = ("content-type", "application/json");

fn now() -> Ts {
    chrono::Utc::now().timestamp()
}

struct Net {
    app: Router,
    store: Arc<Store>,
    live: watch::Sender<Arc<Snapshot>>,
}

/// The demo network, with this speed test.
fn net(speedtest: Option<SpeedtestConfig>) -> Net {
    let store = Arc::new(Store::open(Path::new(":memory:")).unwrap());
    let mut engine = Engine::new(&Config::demo(), Default::default(), store.clone(), true);
    let picture = engine.ingest(now(), DemoSource::with_scene(now(), Scene::Calm).at(now()));
    let (live, rx) = watch::channel(Arc::new(picture));
    let speed = SpeedTests::start(speedtest, store.clone(), rx.clone(), true);
    let internet = InternetWatch::start(None, store.clone(), rx.clone(), None);
    let controls = Controls::start(Default::default(), Arc::new(Nobody), store.clone(), rx.clone());
    let app = router(AppState {
        live: rx,
        store: store.clone(),
        server: Default::default(),
        speed,
        controls,
        internet,
        extras: Extras::new(Default::default(), Path::new(""), true),
        probes: Default::default(),
    })
    .unwrap();
    Net { app, store, live }
}

fn one_second() -> SpeedtestConfig {
    SpeedtestConfig { seconds: 1, ..Config::demo().speedtest.unwrap() }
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

    async fn get(&self, query: &str) -> Value {
        let (status, v) = self.send(&format!("GET /api/speedtest{query}"), &[], "").await;
        assert_eq!(status, 200, "{v}");
        v
    }

    async fn press(&self) -> (u16, Value) {
        self.send("POST /api/speedtest", &[JSON], "{}").await
    }

    #[track_caller]
    fn refused((status, v): (u16, Value), expected: u16, word: &str) {
        assert_eq!((status, &v["ok"]), (expected, &json!(false)), "{v}");
        assert!(v["error"].as_str().unwrap().contains(word), "{v}");
    }
}

#[tokio::test]
async fn without_a_speed_test_in_the_settings() {
    let n = net(None);
    let nothing = json!({"enabled": false, "running": false, "every_minutes": null, "wired_limit_mbps": null,
                         "next_at": null, "tests": []});
    assert_eq!(n.get("").await, nothing);
    Net::refused(n.press().await, 409, "settings");
}

#[tokio::test]
async fn pressing_the_button() {
    let n = net(Some(one_second()));
    let before = n.get("").await;
    assert_eq!((&before["enabled"], &before["running"], &before["tests"]), (&json!(true), &json!(false), &json!([])));
    assert_eq!((&before["every_minutes"], &before["wired_limit_mbps"]), (&json!(60), &json!(940)));
    assert!((55..=62).contains(&(before["next_at"].as_i64().unwrap() - now())), "{before}");

    let pressed_at = now();
    assert_eq!(n.press().await, (202, json!({"ok": true})));
    assert_eq!(n.get("").await["running"], json!(true));
    Net::refused(n.press().await, 409, "already running");

    let mut after = n.get("").await;
    for _ in 0..100 {
        if after["running"] == json!(false) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
        after = n.get("").await;
    }
    let tests = after["tests"].as_array().unwrap();
    assert_eq!(tests.len(), 1, "{after}");
    let t = &tests[0];
    let keys = t.as_object().unwrap().keys().cloned().collect::<Vec<_>>().join(" ");
    assert_eq!(keys, "at id mbps negotiated_mbps requested retransmits satellite seconds skipped");
    assert!((900.0..=940.0).contains(&t["mbps"].as_f64().unwrap()), "{t}");
    assert_eq!((&t["requested"], &t["skipped"], &t["seconds"]), (&json!(true), &Value::Null, &json!(1.0)));
    let satellite = n.live.borrow().satellites[0].clone();
    assert_eq!(t["satellite"], json!(satellite.mac));
    assert_eq!(t["negotiated_mbps"], json!(satellite.backhaul.unwrap().tx_mbps));
    assert!((t["at"].as_i64().unwrap() - pressed_at).abs() <= 1);
    assert_eq!(after["next_at"], json!(t["at"].as_i64().unwrap() + 3600));
}

#[tokio::test]
async fn a_reason_not_to_start_is_a_409_and_leaves_no_trace() {
    let n = net(Some(one_second()));
    let mut picture = Snapshot::clone(&n.live.borrow());
    picture.satellites[0].state = SatState::Hung;
    n.live.send_replace(Arc::new(picture.clone()));
    Net::refused(n.press().await, 409, "not answering");
    picture.satellites[0].state = SatState::Up;
    picture.freshness.last_good_poll = Some(now() - 300);
    n.live.send_replace(Arc::new(picture));
    Net::refused(n.press().await, 409, "router is not answering");
    let v = n.get("").await;
    assert_eq!((&v["running"], &v["tests"]), (&json!(false), &json!([])));
}

#[tokio::test]
async fn only_the_button() {
    let n = net(Some(SpeedtestConfig { every_minutes: 0, ..one_second() }));
    let v = n.get("").await;
    assert_eq!((&v["enabled"], &v["every_minutes"], &v["next_at"]), (&json!(true), &json!(0), &Value::Null));
}

#[tokio::test]
async fn hours() {
    let n = net(Some(one_second()));
    let add = |hours_ago: i64, skipped: Option<&str>| {
        n.store
            .add_speed_test(&SpeedTest {
                id: 0,
                at: now() - hours_ago * 3600 + 60,
                satellite: None,
                mbps: skipped.is_none().then_some(930.5),
                retransmits: None,
                seconds: None,
                negotiated_mbps: None,
                skipped: skipped.map(String::from),
                requested: false,
            })
            .unwrap();
    };
    add(700, None);
    add(24, Some("Upstairs was disconnected."));
    add(1, None);
    let count = |v: Value| v["tests"].as_array().unwrap().len();
    let day = n.get("").await;
    // Oldest first, skipped ones included.
    assert_eq!(day["tests"][0]["skipped"], json!("Upstairs was disconnected."));
    assert_eq!((&day["tests"][0]["mbps"], &day["tests"][1]["mbps"]), (&Value::Null, &json!(930.5)));
    assert_eq!(count(day), 2);
    assert_eq!((count(n.get("?hours=1").await), count(n.get("?hours=720").await)), (1, 3));
    for bad in ["0", "721", "x", ""] {
        Net::refused(n.send(&format!("GET /api/speedtest?hours={bad}"), &[], "").await, 400, "1 to 720");
    }
}

#[tokio::test]
async fn the_button_is_a_protected_write() {
    let n = net(Some(one_second()));
    let line = "POST /api/speedtest";
    Net::refused(n.send(line, &[], "{}").await, 415, "JSON");
    Net::refused(n.send(line, &[("content-type", "text/plain")], "{}").await, 415, "JSON");
    let foreign = [JSON, ("origin", "http://attacker.example")];
    Net::refused(n.send(line, &foreign, "{}").await, 403, "Another web page");
    Net::refused(n.send(line, &[JSON, ("via", "1.1 x")], "{}").await, 421, "proxy");
    for bad in ["", "[]", "{", "1"] {
        Net::refused(n.send(line, &[JSON], bad).await, 400, "JSON");
    }
    for method in ["PUT", "DELETE"] {
        Net::refused(n.send(&format!("{method} /api/speedtest"), &[JSON], "{}").await, 405, "used that way");
    }
    assert_eq!(n.get("").await["running"], json!(false));
}
