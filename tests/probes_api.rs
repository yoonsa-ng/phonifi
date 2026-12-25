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
use phoniquiti::control::{Controls, Nobody};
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
use std::sync::Arc;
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
}

/// The demo network with these settings.
fn net(change: impl FnOnce(&mut Config)) -> Net {
    let mut config = Config::demo();
    change(&mut config);
    let store = Arc::new(Store::open(Path::new(":memory:")).unwrap());
    let mut engine = Engine::new(&config, Default::default(), store.clone(), true);
    let picture = engine.ingest(now(), DemoSource::with_scene(now(), Scene::Calm).at(now()));
    let (_, live) = watch::channel(Arc::new(picture));
    let satellite = SpeedTests::start(config.speedtest.clone(), store.clone(), live.clone(), true);
    let internet = InternetWatch::start(None, store.clone(), live.clone(), None);
    let app = router(AppState {
        store: store.clone(),
        server: Default::default(),
        speed: satellite.clone(),
        controls: Controls::start(Default::default(), Arc::new(Nobody), store.clone(), live.clone()),
        probes: Probes::start(&config, &store, &live, &satellite, &internet, true),
        internet,
        extras: Extras::new(Default::default(), Path::new(""), true),
        live,
    })
    .unwrap();
    Net { app, store, satellite }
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
        "band bssid busy_pct channel mhz middle_mhz name own security signal_dbm stations width_mhz"
    );
    assert!(networks.iter().any(|x| x["own"] == json!(true)) && networks.iter().any(|x| x["own"] == json!(false)));
    assert!(networks.iter().any(|x| x["name"].is_null()));
    let advice = &v["advice"];
    assert_eq!(
        (keys(advice).as_str(), &advice["present"], &advice["best"]),
        ("best present text", &json!(11), &json!(1))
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
