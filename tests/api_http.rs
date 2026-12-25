//! The web API, request by request.

use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{HeaderMap, Request, StatusCode};
use axum::Router;
use http_body_util::BodyExt;
use phoniquiti::api::{router, AppState};
use phoniquiti::config::ServerConfig;
use phoniquiti::control::{Controls, Nobody};
use phoniquiti::extras::Extras;
use phoniquiti::history::History;
use phoniquiti::internet::InternetWatch;
use phoniquiti::model::*;
use phoniquiti::speedtest::SpeedTests;
use phoniquiti::store::Store;
use serde_json::{json, Value};
use std::net::SocketAddr;
use std::path::Path;
use std::sync::Arc;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::watch;
use tower::ServiceExt;

const SATELLITE: &str = "00:00:5e:00:53:10";
const DAY: i64 = 86_400;

fn mac(n: u8) -> Mac {
    Mac([0x00, 0x00, 0x5e, 0x00, 0x53, n])
}

fn now() -> Ts {
    chrono::Utc::now().timestamp()
}

fn snapshot(last_good_poll: Option<Ts>) -> Snapshot {
    Snapshot {
        version: phoniquiti::version::VERSION,
        demo: false,
        // What a poller that got stuck right after a good poll left behind.
        freshness: Freshness {
            now: 1,
            last_good_poll,
            age_s: Some(0),
            stale: false,
            stale_after_s: 30,
            error: Some("The router did not answer.".into()),
            problems: vec!["ports".into()],
        },
        router: RouterView { reachable: true, internet: Some(true), load1: Some(2.4), ..Default::default() },
        internet: None,
        satellites: vec![SatelliteView {
            mac: mac(0x10),
            name: "Upstairs".into(),
            ip: Some("192.168.50.24".into()),
            model: None,
            firmware: None,
            state: SatState::Degraded,
            since: Some(1_700_000_000),
            failing: vec![Check::Canary],
            ping_ms: Some(1.7),
            backhaul: None,
            client_count: 1,
        }],
        clients: vec![ClientView {
            satellite: Some(mac(0x10)),
            band: Some(Band::G5),
            tx_mbps: Some(866),
            signal_score: Some(56),
            connected_s: Some(60),
            is_new: true,
            first_seen: Some(1_700_000_000),
            ..ClientView::new(mac(0x21), "<img src=x onerror=alert(1)>".into(), NameSource::Dhcp, Link::Wifi)
        }],
        missing: vec![],
    }
}

struct Net {
    app: Router,
    store: Arc<Store>,
    live: watch::Sender<Arc<Snapshot>>,
}

/// No speed test, and every button off.
fn app_state(live: watch::Receiver<Arc<Snapshot>>, store: Arc<Store>, server: ServerConfig) -> AppState {
    let speed = SpeedTests::start(None, store.clone(), live.clone(), false);
    let internet = InternetWatch::start(None, store.clone(), live.clone(), None);
    let controls = Controls::start(Default::default(), Arc::new(Nobody), store.clone(), live.clone());
    AppState {
        live,
        store,
        server: Arc::new(server),
        speed,
        controls,
        internet,
        extras: Extras::new(Default::default(), Path::new(""), true),
        probes: Default::default(),
    }
}

fn net_with(server: ServerConfig) -> Net {
    let store = Arc::new(Store::open(Path::new(":memory:")).unwrap());
    let (live, rx) = watch::channel(Arc::new(snapshot(Some(now() - 5))));
    let app = router(app_state(rx, store.clone(), server)).unwrap();
    Net { app, store, live }
}

fn net() -> Net {
    net_with(ServerConfig::default())
}

struct Reply {
    status: StatusCode,
    headers: HeaderMap,
    body: Vec<u8>,
}

impl Reply {
    fn json(&self) -> Value {
        assert_eq!(self.headers["content-type"], "application/json");
        serde_json::from_slice(&self.body).unwrap()
    }
    /// An error in the documented shape, saying `word`.
    #[track_caller]
    fn is_error(&self, status: u16, word: &str) {
        let v = self.json();
        assert_eq!((self.status.as_u16(), &v["ok"]), (status, &json!(false)), "{v}");
        assert!(v["error"].as_str().unwrap().contains(word), "{v}");
        assert_eq!(v.as_object().unwrap().len(), 2);
    }
}

impl Net {
    /// A request from a phone at home. It has a good Host unless `headers`
    /// say otherwise; an empty value leaves the header out.
    async fn send(&self, line: &str, headers: &[(&str, &str)], body: impl Into<Body>) -> Reply {
        self.send_from("192.168.50.77", line, headers, body).await
    }

    async fn send_from(&self, ip: &str, line: &str, headers: &[(&str, &str)], body: impl Into<Body>) -> Reply {
        let (method, uri) = line.split_once(' ').unwrap();
        let mut req = Request::builder().method(method).uri(uri);
        if !headers.iter().any(|h| h.0 == "host") {
            req = req.header("host", "192.168.50.2:8480");
        }
        for (k, v) in headers.iter().filter(|h| !h.1.is_empty()) {
            req = req.header(*k, *v);
        }
        let mut req = req.body(body.into()).unwrap();
        req.extensions_mut().insert(ConnectInfo(SocketAddr::new(ip.parse().unwrap(), 50_000)));
        self.finish(req).await
    }

    async fn finish(&self, req: Request<Body>) -> Reply {
        let res = self.app.clone().oneshot(req).await.unwrap();
        let (parts, body) = res.into_parts();
        let body = body.collect().await.unwrap().to_bytes().to_vec();
        // On every answer, whatever it is.
        let h = &parts.headers;
        assert_eq!(h["x-content-type-options"], "nosniff");
        assert_eq!(h["referrer-policy"], "no-referrer");
        assert_eq!(h["x-frame-options"], "DENY");
        let csp = h["content-security-policy"].to_str().unwrap();
        assert!(csp.starts_with("default-src 'none'") && !csp.contains("unsafe"), "{csp}");
        assert!(h.contains_key("cache-control"));
        assert!(!h.keys().any(|k| k.as_str().starts_with("access-control-")));
        Reply { status: parts.status, headers: parts.headers, body }
    }

    async fn get(&self, uri: &str) -> Reply {
        self.send(&format!("GET {uri}"), &[], "").await
    }
}

const JSON: (&str, &str) = ("content-type", "application/json");

fn ack(n: u8) -> String {
    format!("POST /api/devices/{}/acknowledge", mac(n))
}

// --- reading --------------------------------------------------------------

#[tokio::test]
async fn health() {
    let r = net().get("/health").await;
    assert_eq!(r.status, 200);
    assert_eq!(r.json(), json!({"ok": true, "version": phoniquiti::version::VERSION}));
    assert_eq!(r.headers["cache-control"], "no-store");
}

#[tokio::test]
async fn state_is_as_documented() {
    let n = net();
    let r = n.get("/api/state").await;
    assert_eq!((r.status, r.headers["cache-control"].to_str().unwrap()), (StatusCode::OK, "no-store"));
    let v = r.json();
    let keys = |v: &Value| v.as_object().unwrap().keys().cloned().collect::<Vec<_>>().join(" ");
    assert_eq!(keys(&v), "clients demo freshness internet missing router satellites version");
    assert_eq!(keys(&v["freshness"]), "age_s error last_good_poll now problems stale stale_after_s");
    let s = &v["satellites"][0];
    assert_eq!((&s["mac"], &s["state"], &s["failing"]), (&json!(SATELLITE), &json!("degraded"), &json!(["canary"])));
    assert_eq!((&s["ping_ms"], &s["backhaul"]), (&json!(1.7), &Value::Null));
    let c = &v["clients"][0];
    assert_eq!((&c["satellite"], &c["link"], &c["band"]), (&json!(SATELLITE), &json!("wifi"), &json!("5")));
    assert_eq!((&c["name_source"], &c["signal_dbm"]), (&json!("dhcp"), &Value::Null));
}

#[tokio::test]
async fn freshness_does_not_trust_the_poller() {
    let n = net();
    let fresh = || async { n.get("/api/state").await.json()["freshness"].clone() };
    let f = fresh().await;
    assert!((now() - f["now"].as_i64().unwrap()).abs() <= 2);
    assert!((5..=7).contains(&f["age_s"].as_i64().unwrap()), "{f}");
    assert_eq!((&f["stale"], &f["problems"]), (&json!(false), &json!(["ports"])));

    // The same snapshot, still marked fresh by its maker, 100 seconds on.
    n.live.send_replace(Arc::new(snapshot(Some(now() - 100))));
    let f = fresh().await;
    assert!((100..=102).contains(&f["age_s"].as_i64().unwrap()), "{f}");
    assert_eq!((&f["stale"], &f["error"]), (&json!(true), &json!("The router did not answer.")));

    n.live.send_replace(Arc::new(snapshot(None)));
    let f = fresh().await;
    assert_eq!((&f["age_s"], &f["last_good_poll"], &f["stale"]), (&Value::Null, &Value::Null, &json!(true)));
}

fn minute(ts: Ts, avg: f32) -> BackhaulMinute {
    let v = Some(MinAvgMax { min: avg - 100.0, avg, max: avg + 100.0 });
    BackhaulMinute {
        ts,
        satellite: mac(0x10),
        state: SatState::Up,
        tx_mbps: v,
        rx_mbps: v,
        rssi_dbm: v,
        snr_db: None,
        samples: 6,
    }
}

#[tokio::test]
async fn backhaul_history() {
    let n = net();
    let this_minute = now() / 60 * 60;
    for ago in [0, 1, 30, 58, 200] {
        n.store.record_minute(&minute(this_minute - ago * 60, 1500.0)).unwrap();
    }
    let v = n.get(&format!("/api/history/backhaul?satellite={SATELLITE}&hours=1")).await.json();
    assert_eq!((&v["satellite"], &v["step_s"]), (&json!(SATELLITE), &json!(60)));
    let points = v["points"].as_array().unwrap();
    assert_eq!(points.len(), 4, "{v}");
    assert_eq!(points[3]["ts"], json!(this_minute));
    let first = &points[0];
    assert!(first.get("satellite").is_none());
    assert_eq!((&first["state"], &first["samples"], &first["snr_db"]), (&json!("up"), &json!(6), &Value::Null));
    assert_eq!(first["tx_mbps"], json!({"min": 1400.0, "avg": 1500.0, "max": 1600.0}));

    // The default is a day; capitals are fine; an unknown satellite is empty.
    let v = n.get("/api/history/backhaul?satellite=00:00:5E:00:53:10").await.json();
    assert_eq!((&v["satellite"], v["points"].as_array().unwrap().len()), (&json!(SATELLITE), 5));
    let v = n.get("/api/history/backhaul?satellite=00:00:5e:00:53:99&hours=720").await.json();
    assert_eq!(v["points"], json!([]));
}

#[tokio::test]
async fn a_month_is_merged_quickly() {
    let n = net();
    let this_minute = now() / 60 * 60;
    for ago in 0..43_200 {
        n.store.record_minute(&minute(this_minute - ago * 60, 1500.0)).unwrap();
    }
    let started = std::time::Instant::now();
    let r = n.get(&format!("/api/history/backhaul?satellite={SATELLITE}&hours=720")).await;
    let took = started.elapsed();
    println!("720 hours took {took:?}, {} bytes", r.body.len());
    let v = r.json();
    let points = v["points"].as_array().unwrap();
    assert_eq!(v["step_s"], 1800);
    assert!((1440..=1441).contains(&points.len()), "{}", points.len());
    assert!(points.iter().all(|p| p["ts"].as_i64().unwrap() % 1800 == 0));
    assert_eq!(points[700]["samples"], 180);
    if !cfg!(debug_assertions) {
        assert!(took.as_millis() < 500, "{took:?}");
    }
}

#[tokio::test]
async fn backhaul_history_refuses_nonsense() {
    let n = net();
    n.get("/api/history/backhaul").await.is_error(400, "satellite");
    n.get("/api/history/backhaul?hours=5").await.is_error(400, "satellite");
    for bad in ["", "Upstairs", "00:00:5e:00:53", "00-00-5e-00-53-10"] {
        n.get(&format!("/api/history/backhaul?satellite={bad}")).await.is_error(400, "MAC");
    }
    for bad in ["0", "721", "-1", "x", "", "1.5", "99999999999999999999"] {
        n.get(&format!("/api/history/backhaul?satellite={SATELLITE}&hours={bad}")).await.is_error(400, "1 to 720");
    }
}

#[tokio::test]
async fn outages_and_events() {
    let n = net();
    assert_eq!(n.get("/api/outages").await.json(), json!({"outages": []}));
    assert_eq!(n.get("/api/events").await.json(), json!({"events": []}));

    let t = now();
    let o = |started_at, ended_at| Outage {
        id: 0,
        satellite: mac(0x10),
        kind: SatState::Hung,
        started_at,
        ended_at,
        aftershocks: 1,
        dark_s: 60,
        requested: false,
    };
    n.store.save_outage(&o(t - 40 * DAY, Some(t - 39 * DAY))).unwrap();
    n.store.save_outage(&o(t - 3 * DAY, Some(t - 3 * DAY + 60))).unwrap();
    n.store.save_outage(&o(t - 50, None)).unwrap();
    let ids = |v: Value| v["outages"].as_array().unwrap().iter().map(|o| o["id"].clone()).collect::<Vec<_>>();
    let v = n.get("/api/outages").await.json();
    assert_eq!(
        v["outages"][0],
        json!({"id": 3, "satellite": SATELLITE, "kind": "hung", "started_at": t - 50, "ended_at": null,
               "aftershocks": 1, "dark_s": 60, "requested": false})
    );
    assert_eq!(ids(v), [3, 2]);
    assert_eq!(ids(n.get("/api/outages?days=2").await.json()), [3]);
    assert_eq!(ids(n.get("/api/outages?days=60").await.json()), [3, 2, 1]);

    for i in 0..501 {
        let e = Event { at: t, kind: EventKind::SatelliteState, mac: None, text: i.to_string() };
        n.store.record_event(&e).unwrap();
    }
    let count = |v: Value| v["events"].as_array().unwrap().len();
    let v = n.get("/api/events?limit=2").await.json();
    assert_eq!(v["events"][0], json!({"at": t, "kind": "satellite_state", "mac": null, "text": "500"}));
    assert_eq!(count(v), 2);
    assert_eq!(count(n.get("/api/events").await.json()), 100);
    assert_eq!(count(n.get("/api/events?limit=500").await.json()), 500);

    for bad in ["days=0", "days=x", "days=3651"] {
        n.get(&format!("/api/outages?{bad}")).await.is_error(400, "days");
    }
    for bad in ["limit=0", "limit=2001", "limit=-5", "limit="] {
        n.get(&format!("/api/events?{bad}")).await.is_error(400, "limit");
    }
}

#[tokio::test]
async fn the_past_of_devices_and_the_router() {
    let n = net();
    let phone = "00:00:5e:00:53:21";
    let gone = "00:00:5e:00:53:33";
    for path in ["devices/x/history", "devices/00:00:5e:00:53:99/history"] {
        let r = n.get(&format!("/api/{path}")).await;
        assert!(r.status == 400 || r.status == 404, "{path}");
    }
    let slot_at = (now() - 1200).div_euclid(300) * 300;
    let slot = |ts, n, satellite| DeviceSlot {
        ts,
        mac: mac(n),
        satellite,
        link: Some(if n == 0x33 { Link::Wired } else { Link::Wifi }),
        band: None,
        port: (n == 0x33).then_some(3),
        signal: Some(MinAvgMax { min: 50.0, avg: 60.0, max: 70.0 }),
        tx_bytes: Some(1000),
        rx_bytes: Some(500),
    };
    n.store.note_devices(slot_at, &[mac(0x21), mac(0x33)]).unwrap();
    n.store.remember_names(&[(mac(0x33), "Old phone".into(), Some(Kind::Phone))]).unwrap();
    n.store.record_device_slots(&[slot(slot_at, 0x21, Some(mac(0x10))), slot(slot_at, 0x33, None)]).unwrap();
    n.store.record_device_slots(&[slot(slot_at + 300, 0x21, None)]).unwrap();

    let v = n.get("/api/devices").await.json();
    assert_eq!(v["devices"].as_array().unwrap().len(), 2);
    let old = v["devices"].as_array().unwrap().iter().find(|d| d["mac"] == gone).unwrap();
    assert_eq!(
        (&old["name"], &old["kind"], &old["last_seen"]),
        (&json!("Old phone"), &json!("phone"), &json!(slot_at))
    );

    let v = n.get(&format!("/api/devices/{gone}/history?hours=2")).await.json();
    assert_eq!((&v["device"]["name"], &v["step_s"]), (&json!("Old phone"), &json!(300)));
    assert_eq!(v["to"].as_i64().unwrap() - v["from"].as_i64().unwrap(), 7200);
    let points: Vec<_> = v["points"].as_array().unwrap().iter().map(|p| (&p["ts"], &p["online"])).collect();
    assert_eq!(points, [(&json!(slot_at), &json!(1.0)), (&json!(slot_at + 300), &json!(0.0))]);

    let v = n.get("/api/timeline?hours=1").await.json();
    let lane = v["devices"].as_array().unwrap().iter().find(|d| d["mac"] == phone).unwrap().clone();
    let spans = lane["spans"].as_array().unwrap();
    assert_eq!(spans[0], json!({"from": slot_at, "to": slot_at + 300, "satellite": SATELLITE}));
    assert_eq!(spans[1]["satellite"], Value::Null);
    let old = v["devices"].as_array().unwrap().iter().find(|d| d["mac"] == gone).unwrap().clone();
    let jack = json!({"from": slot_at, "to": slot_at + 300, "satellite": null, "port": 3});
    assert_eq!((&lane["jacks"], &old["jacks"]), (&json!([]), &json!([jack])));
    assert_eq!(
        (&v["satellites"][0]["mac"], &v["internet"], &v["router"]),
        (&json!(SATELLITE), &Value::Null, &json!([]))
    );
    assert_eq!(v["unwatched"]["devices"][0]["to"], json!(slot_at));
    // The satellite's link says that the router was asked before that.
    n.store.record_minute(&minute(slot_at - 240, 1500.0)).unwrap();
    let v = n.get("/api/timeline?hours=1").await.json();
    assert_eq!(v["unwatched"]["router"][0]["to"], json!(slot_at - 300));
    assert_eq!(v["unwatched"]["devices"][0]["to"], json!(slot_at));

    // Who moved how much, the busiest first.
    let v = n.get("/api/usage?hours=1").await.json();
    let used: Vec<_> = v["devices"].as_array().unwrap().iter().map(|d| (&d["mac"], &d["tx_bytes"])).collect();
    assert_eq!(used, [(&json!(phone), &json!(2000)), (&json!(gone), &json!(1000))]);
    assert_eq!(v["devices"][1]["name"], "Old phone");

    // One moment, as the map shows it.
    n.store.record_minute(&minute(slot_at + 60, 1200.0)).unwrap();
    let v = n.get(&format!("/api/moment?at={}", slot_at + 299)).await.json();
    assert_eq!((&v["from"], &v["to"], &v["watched"]), (&json!(slot_at), &json!(slot_at + 300), &json!(true)));
    let of = |v: &Value, mac: &str| v["clients"].as_array().unwrap().iter().find(|c| c["mac"] == mac).unwrap().clone();
    let c = of(&v, phone);
    assert_eq!((&c["satellite"], &c["link"], &c["signal_score"]), (&json!(SATELLITE), &json!("wifi"), &json!(60)));
    assert_eq!(c["signal_dbm"], Value::Null);
    let c = of(&v, gone);
    assert_eq!((&c["name"], &c["link"], &c["port"]), (&json!("Old phone"), &json!("wired"), &json!(3)));
    let s = &v["satellites"][0];
    assert_eq!((&s["mac"], &s["state"], &s["backhaul"]["tx_mbps"]), (&json!(SATELLITE), &json!("up"), &json!(1200.0)));
    assert_eq!((&v["router"]["reachable"], &v["internet"]), (&json!(true), &Value::Null));
    let v = n.get(&format!("/api/moment?at={}", slot_at - 3600)).await.json();
    assert_eq!((&v["watched"], &v["clients"], &v["router"]["reachable"]), (&json!(false), &json!([]), &json!(false)));
    // From before devices were saved: the router answered all the same.
    n.store.record_minute(&minute(slot_at - 7200, 900.0)).unwrap();
    let v = n.get(&format!("/api/moment?at={}", slot_at - 7200)).await.json();
    assert_eq!((&v["watched"], &v["devices_known"]), (&json!(true), &json!(false)));
    assert_eq!((&v["router"]["reachable"], &v["satellites"][0]["state"]), (&json!(true), &json!("up")));

    let air = AirMinute {
        chip: "wifi1".into(),
        own: MinAvgMax { min: 1.0, avg: 2.0, max: 3.0 },
        others: MinAvgMax { min: 10.0, avg: 20.0, max: 30.0 },
    };
    let ts = now().div_euclid(60) * 60 - 60;
    let m = RouterMinute { ts, down: Some(air.own), up: None, temperature_c: Some(61.0), air: vec![air] };
    n.store.record_router_minute(&m).unwrap();
    let v = n.get("/api/router?hours=1").await.json();
    let down = json!({"min": 1.0, "avg": 2.0, "max": 3.0});
    assert_eq!(v["points"], json!([{"ts": ts, "down": down, "up": null, "temperature_c": 61.0}]));
    let others = json!({"min": 10.0, "avg": 20.0, "max": 30.0});
    assert_eq!(v["air"], json!([{"chip": "wifi1", "points": [{"ts": ts, "own": down, "others": others}]}]));

    // The same step by step, and what went through the internet jack. The
    // offset puts the devices' time into a step of its own.
    let offset = 60 - (slot_at.div_euclid(60) % 60);
    let v = n.get(&format!("/api/usage/history?hours=24&utc_offset_min={offset}")).await.json();
    assert_eq!((&v["step_s"], &v["count"]), (&json!(3600), &json!(24)));
    let i = ((slot_at - v["from"].as_i64().unwrap()) / 3600) as usize;
    assert_eq!((slot_at - v["from"].as_i64().unwrap()) % 3600, 0);
    let first = &v["devices"][0];
    assert_eq!((&first["mac"], &first["tx_bytes"]), (&json!(phone), &json!(2000)));
    assert_eq!(first["steps"].as_array().unwrap().len(), 24);
    assert_eq!((&first["steps"][i][0], &first["steps"][0]), (&json!(2000), &Value::Null));
    // 2 Mbit/s for a minute.
    assert_eq!((&v["internet"]["down_bytes"], &v["internet"]["up_bytes"]), (&json!(15_000_000), &json!(0)));

    for (path, word) in [
        ("devices?days=0".to_string(), "days"),
        (format!("devices/{phone}/history?hours=721"), "hours"),
        ("router?hours=x".into(), "hours"),
        ("timeline?hours=169".into(), "hours"),
        (format!("timeline?to={}", now() + 900), "to"),
        ("internet?hours=0".into(), "hours"),
        ("events?mac=x".into(), "MAC"),
        ("usage/history?hours=721".into(), "hours"),
        ("usage/history?utc_offset_min=900".into(), "utc_offset_min"),
        ("alerts?days=0".into(), "days"),
    ] {
        n.get(&format!("/api/{path}")).await.is_error(400, word);
    }
}

#[tokio::test]
async fn whether_the_internet_answered() {
    let n = net();
    let v = n.get("/api/internet").await.json();
    assert_eq!((&v["enabled"], &v["points"], &v["checks"]), (&json!(false), &json!([]), &json!([])));
    assert_eq!(n.get("/api/state").await.json()["internet"], Value::Null);

    // The demo asks nobody: the answers are made up.
    let answers: phoniquiti::internet::MadeUp = Box::new(|_| Some(12.5));
    let config = phoniquiti::config::Config::demo().internet;
    let state = app_state(n.live.subscribe(), n.store.clone(), ServerConfig::default());
    let internet = InternetWatch::start(config, n.store.clone(), n.live.subscribe(), Some(answers));
    let app = router(AppState { internet: internet.clone(), ..state }).unwrap();
    let t = now().div_euclid(60) * 60 - 600;
    let ms = Some(MinAvgMax { min: 9.0, avg: 10.0, max: 11.0 });
    n.store.record_internet_minute(&InternetMinute { ts: t, tries: 12, failed: 3, ms }).unwrap();
    let o = InternetOutage { id: 0, started_at: t + 10, ended_at: Some(t + 25), fault: Fault::Provider };
    n.store.save_internet_outage(&o).unwrap();
    let n = Net { app, ..n };
    while internet.view(now()).is_none() {
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    let live = n.get("/api/state").await.json()["internet"].clone();
    assert_eq!(live, json!({"answers": true, "ms": 12.5, "since": null, "fault": null}));
    let v = n.get("/api/internet?hours=1").await.json();
    assert_eq!((&v["enabled"], &v["checks"], &v["every_s"]), (&json!(true), &json!(["1.1.1.1", "8.8.8.8"]), &json!(5)));
    let ms = json!({"min": 9.0, "avg": 10.0, "max": 11.0});
    assert_eq!(v["points"], json!([{"ts": t, "tries": 12, "failed": 3, "ms": ms}]));
    let outage = json!({"id": 1, "started_at": t + 10, "ended_at": t + 25, "fault": "provider",
                        "ms_before": null, "ms_after": null});
    assert_eq!(v["outages"], json!([outage]));
    assert_eq!(v["summary"], json!({"watched_s": 60, "out_s": 15, "ms": 10.0}));
    // Only full minutes on either side count, not the one it began in.
    for (at, ms) in [(-60, 20.0), (60, 30.0), (420, 90.0)] {
        let ms = Some(MinAvgMax { min: ms, avg: ms, max: ms });
        n.store.record_internet_minute(&InternetMinute { ts: t + at, tries: 12, failed: 0, ms }).unwrap();
    }
    let v = n.get("/api/internet?hours=1").await.json();
    assert_eq!((&v["outages"][0]["ms_before"], &v["outages"][0]["ms_after"]), (&json!(20.0), &json!(30.0)));
    let v = n.get("/api/timeline?hours=1").await.json();
    assert_eq!(v["internet"], json!([{"from": t + 10, "to": t + 25, "fault": "provider"}]));
    // The first minute that was watched is the one before `t`.
    assert_eq!(v["unwatched"]["internet"][0]["to"], json!((t - 60).div_euclid(300) * 300));
}

#[tokio::test]
async fn the_page_and_its_files() {
    let n = net();
    const JS: &str = "text/javascript; charset=utf-8";
    const CSS: &str = "text/css; charset=utf-8";
    let mut files = vec![
        ("/".to_string(), "text/html; charset=utf-8"),
        ("/icon.svg".into(), "image/svg+xml"),
        ("/app.js".into(), JS),
        ("/app.css".into(), CSS),
        ("/core.js".into(), JS),
        ("/kinds.js".into(), JS),
        ("/pages.css".into(), CSS),
        ("/device.js".into(), JS),
        ("/path.js".into(), JS),
        ("/people.js".into(), JS),
        ("/blocked.js".into(), JS),
        ("/active.js".into(), JS),
        ("/alerts.js".into(), JS),
        ("/stats.js".into(), JS),
        ("/stats.css".into(), CSS),
        ("/internet.js".into(), JS),
        ("/router.js".into(), JS),
        ("/timeline.js".into(), JS),
        ("/wifi.js".into(), JS),
        ("/linespeed.js".into(), JS),
        ("/neighbours.js".into(), JS),
        ("/optimize.js".into(), JS),
        ("/probes.css".into(), CSS),
    ];
    for panel in ["chart", "header", "topology", "rail", "backhaul", "clients", "outages", "controls", "extras"] {
        files.extend([(format!("/{panel}.js"), JS), (format!("/{panel}.css"), CSS)]);
    }
    for (path, kind) in &files {
        let r = n.get(path).await;
        assert_eq!((r.status, r.headers["content-type"].to_str().unwrap()), (StatusCode::OK, *kind), "{path}");
        // Nothing from elsewhere, nothing the policy would block, and no way
        // for a device's name to become markup.
        let text = String::from_utf8(r.body).unwrap().replace("http://www.w3.org/2000/svg", "");
        // The logo's own colour gradient, inside the same file.
        let text = if path == "/icon.svg" { text.replace("url(#g)", "") } else { text };
        for bad in
            ["http:", "https:", "url(", "@import", " style=", "innerHTML", "outerHTML", "insertAdjacent", "eval("]
        {
            assert!(!text.contains(bad), "{path} has {bad}");
        }
    }
    let r = n.get("/icon-180.png").await;
    assert_eq!((r.status, r.headers["content-type"].to_str().unwrap()), (StatusCode::OK, "image/png"));
    assert!(r.body.starts_with(b"\x89PNG"));
}

#[tokio::test]
async fn head_works_and_other_methods_do_not() {
    let n = net();
    for path in ["/", "/health", "/api/state", "/api/events"] {
        let r = n.send(&format!("HEAD {path}"), &[], "").await;
        assert_eq!((r.status, r.body.len()), (StatusCode::OK, 0), "{path}");
    }
    for method in ["PUT", "DELETE", "PATCH", "OPTIONS", "TRACE", "BREW"] {
        n.send(&format!("{method} /api/state"), &[JSON], "{}").await.is_error(405, "used that way");
    }
    n.send("POST /api/state", &[JSON], "{}").await.is_error(405, "used that way");
    n.get(&format!("/api/devices/{SATELLITE}/acknowledge")).await.is_error(405, "used that way");
    for path in ["/nothing", "/api", "/api/", "/api/state/", "/../Cargo.toml", "/%ff", "//"] {
        n.get(path).await.is_error(404, "nothing");
    }
    n.send("POST /nothing", &[JSON], "{}").await.is_error(404, "nothing");
}

#[tokio::test]
async fn a_broken_history_is_an_error_not_an_empty_answer() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("h.db");
    let store = Arc::new(Store::open(&path).unwrap());
    rusqlite::Connection::open(&path).unwrap().execute_batch("DROP TABLE events").unwrap();
    let (live, rx) = watch::channel(Arc::new(snapshot(None)));
    let app = router(app_state(rx, store.clone(), ServerConfig::default())).unwrap();
    let n = Net { app, store, live };
    n.get("/api/events").await.is_error(500, "history");
    assert_eq!(n.get("/api/state").await.status, 200);
}

// --- who may ask ----------------------------------------------------------

#[tokio::test]
async fn source_addresses() {
    let vpn = ServerConfig { allow_ranges: vec!["100.64.0.0/10".into()], ..Default::default() };
    let (n, with_vpn) = (net(), net_with(vpn));
    for ip in ["127.0.0.1", "10.1.2.3", "192.168.50.9", "::1", "fd00::9", "fe80::9", "::ffff:192.168.50.9"] {
        assert_eq!(n.send_from(ip, "GET /api/state", &[], "").await.status, 200, "{ip}");
    }
    for ip in ["203.0.113.9", "::ffff:203.0.113.9", "2001:db8::9", "100.64.0.9", "::ffff:100.64.0.9"] {
        for line in ["GET /", "GET /health", "GET /api/state", "GET /nothing", "PUT /", &ack(0x21)] {
            n.send_from(ip, line, &[], "").await.is_error(403, "home network");
        }
    }
    assert_eq!(with_vpn.send_from("100.64.0.9", "GET /", &[("host", "100.64.0.2:8480")], "").await.status, 200);
    with_vpn.send_from("203.0.113.9", "GET /", &[], "").await.is_error(403, "home network");

    // Not knowing who asks is a no.
    let anonymous = Request::builder().uri("/health").header("host", "localhost").body(Body::empty()).unwrap();
    n.finish(anonymous).await.is_error(403, "home network");
}

#[tokio::test]
async fn anything_through_a_proxy_is_refused() {
    let n = net();
    for name in [
        "Forwarded",
        "X-Forwarded-For",
        "X-Forwarded-Host",
        "X-Forwarded-Proto",
        "X-Real-IP",
        "Via",
        "CF-Connecting-IP",
        "Cf-Ray",
        "cf-visitor",
        "Cdn-Loop",
    ] {
        // From this machine, for a private name, even with a blank value.
        for value in ["192.168.50.9", " "] {
            let headers = [("host", "localhost:8480"), (name, value)];
            for line in ["GET /", "GET /health", "GET /api/state", "GET /nothing"] {
                n.send_from("127.0.0.1", line, &headers, "").await.is_error(421, "proxy");
            }
        }
        n.send(&ack(0x21), &[JSON, (name, "x")], "{}").await.is_error(421, "proxy");
    }
}

#[tokio::test]
async fn host_names() {
    let n = net_with(ServerConfig { allow_hosts: vec!["dash.example.com".into()], ..Default::default() });
    for ok in ["192.168.50.2", "[fd00::2]:8480", "localhost:8480", "PI", "pi.local:8480", "dash.EXAMPLE.com:8480"] {
        assert_eq!(n.send("GET /api/state", &[("host", ok)], "").await.status, 200, "{ok}");
    }
    for no in [
        "attacker.example",
        "attacker.example:8480",
        "192.168.50.2.attacker.example:8480",
        "203.0.113.5",
        "100.64.0.2",
        "example.com",
        "user@pi",
    ] {
        for line in ["GET /", "GET /health", "GET /api/state", &ack(0x21)] {
            n.send(line, &[JSON, ("host", no)], "{}").await.is_error(421, "name");
        }
    }
    // None at all, two of them, or another one in the request line.
    n.send("GET /", &[("host", "")], "").await.is_error(421, "name");
    n.send("GET /", &[("host", "pi"), ("host", "attacker.example")], "").await.is_error(421, "name");
    n.send("GET http://attacker.example/", &[("host", "pi")], "").await.is_error(421, "name");
}

/// The attacker's page is loaded from `attacker.example`, whose name then
/// moves to this server's address. To the browser both are one site, so the
/// Origin check alone would pass.
#[tokio::test]
async fn dns_rebinding_gets_nothing() {
    let n = net();
    n.store.note_devices(1_700_000_000, &[]).unwrap();
    n.store.note_devices(now(), &[mac(0x21)]).unwrap();
    let theirs = [("host", "attacker.example:8480"), ("origin", "http://attacker.example:8480"), JSON];
    n.send("GET /api/state", &theirs, "").await.is_error(421, "name");
    n.send(&ack(0x21), &theirs, "{}").await.is_error(421, "name");
    assert!(n.store.note_devices(now(), &[mac(0x21)]).unwrap()[&mac(0x21)].is_new);
}

#[tokio::test]
async fn bad_settings_stop_the_start() {
    let start = |server| {
        let (_, live) = watch::channel(Arc::new(snapshot(None)));
        let store = Arc::new(Store::open(Path::new(":memory:")).unwrap());
        router(app_state(live, store, server))
    };
    let e = start(ServerConfig { allow_ranges: vec!["100.64.0.0".into()], ..Default::default() }).unwrap_err();
    assert!(format!("{e:#}").contains("server.allow_ranges"), "{e:#}");
    let e = start(ServerConfig { allow_hosts: vec!["*".into()], ..Default::default() }).unwrap_err();
    assert!(format!("{e:#}").contains("server.allow_hosts"), "{e:#}");
}

// --- changing -------------------------------------------------------------

#[tokio::test]
async fn acknowledging_a_device() {
    let n = net();
    n.store.note_devices(1_700_000_000, &[]).unwrap();
    let is_new = || n.store.note_devices(now(), &[mac(0x21)]).unwrap()[&mac(0x21)].is_new;
    assert!(is_new());
    let r = n.send(&ack(0x21), &[JSON], "{}").await;
    assert_eq!((r.status, r.json()), (StatusCode::OK, json!({"ok": true})));
    assert!(!is_new());
    // Again, as a browser may escape it.
    let line = "POST /api/devices/00%3A00%3A5E%3A00%3A53%3A21/acknowledge";
    assert_eq!(n.send(line, &[JSON], "{}").await.status, 200);

    n.send(&ack(0x99), &[JSON], "{}").await.is_error(404, "never seen");
    for bad in ["x", "%ff", "00:00:5e:00:53"] {
        n.send(&format!("POST /api/devices/{bad}/acknowledge"), &[JSON], "{}").await.is_error(400, "MAC");
    }
    for bad in ["", "[]", "{", "1", "{} x"] {
        n.send(&ack(0x21), &[JSON], bad).await.is_error(400, "JSON");
    }
}

#[tokio::test]
async fn writes_must_be_json() {
    let n = net();
    n.store.note_devices(now(), &[mac(0x21)]).unwrap();
    for bad in
        ["", "text/plain", "application/x-www-form-urlencoded", "application/jsonp", "text/plain; application/json"]
    {
        n.send(&ack(0x21), &[("content-type", bad)], "{}").await.is_error(415, "JSON");
    }
    n.send(&ack(0x21), &[JSON, ("content-type", "text/plain")], "{}").await.is_error(415, "JSON");
    for ok in ["application/json; charset=utf-8", "Application/JSON"] {
        assert_eq!(n.send(&ack(0x21), &[("content-type", ok)], "{}").await.status, 200, "{ok}");
    }
}

#[tokio::test]
async fn writes_from_other_pages_are_refused() {
    let n = net();
    n.store.note_devices(now(), &[mac(0x21)]).unwrap();
    for (host, origin) in [
        ("192.168.50.2:8480", "http://192.168.50.2:8480"),
        ("Pi.local:8480", "http://pi.local:8480"),
        ("[fd00::2]:8480", "http://[fd00::2]:8480"),
        ("pi", "http://pi"),
    ] {
        let r = n.send(&ack(0x21), &[JSON, ("host", host), ("origin", origin)], "{}").await;
        assert_eq!(r.status, 200, "{origin}");
    }
    for origin in [
        "null",
        " ",
        "http://attacker.example",
        "http://192.168.50.2",
        "http://192.168.50.2:8481",
        "https://192.168.50.2:8480",
        "192.168.50.2:8480",
        "http://192.168.50.2:8480/",
        "http://192.168.50.2:8480.attacker.example",
    ] {
        n.send(&ack(0x21), &[JSON, ("origin", origin)], "{}").await.is_error(403, "Another web page");
    }
    let twice = [JSON, ("origin", "http://192.168.50.2:8480"), ("origin", "http://attacker.example")];
    n.send(&ack(0x21), &twice, "{}").await.is_error(403, "Another web page");
    // Reading is harmless: without CORS headers the other page sees nothing.
    assert_eq!(n.send("GET /api/state", &[("origin", "http://attacker.example")], "").await.status, 200);
}

#[tokio::test]
async fn bodies_have_a_limit() {
    let n = net();
    n.store.note_devices(now(), &[mac(0x21)]).unwrap();
    let padded = |size: usize| format!("{{{}}}", " ".repeat(size - 2));
    assert_eq!(n.send(&ack(0x21), &[JSON], padded(16 * 1024)).await.status, 200);
    n.send(&ack(0x21), &[JSON], padded(16 * 1024 + 1)).await.is_error(413, "too large");
    n.send("POST /nothing", &[JSON], padded(1024 * 1024)).await.is_error(413, "too large");
}

/// Each check comes before the next.
#[tokio::test]
async fn the_order_of_the_checks() {
    let n = net();
    let big = "x".repeat(20_000);
    let mut headers = vec![
        ("content-type", "text/plain"),
        ("origin", "http://attacker.example"),
        ("host", "attacker.example"),
        ("via", "1.1 x"),
    ];
    n.send_from("203.0.113.9", &ack(0x99), &headers, big.clone()).await.is_error(403, "home network");
    n.send(&ack(0x99), &headers, big.clone()).await.is_error(421, "proxy");
    headers.pop();
    n.send(&ack(0x99), &headers, big.clone()).await.is_error(421, "name");
    headers.pop();
    n.send(&ack(0x99), &headers, big.clone()).await.is_error(415, "JSON");
    headers[0] = JSON;
    n.send(&ack(0x99), &headers, big.clone()).await.is_error(403, "Another web page");
    headers.pop();
    n.send(&ack(0x99), &headers, big).await.is_error(413, "too large");
    n.send(&ack(0x99), &headers, "x").await.is_error(400, "JSON");
    n.send(&ack(0x99), &headers, "{}").await.is_error(404, "never seen");
}

// --- for real -------------------------------------------------------------

#[tokio::test]
async fn over_a_real_connection() {
    let n = net();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let service = n.app.clone().into_make_service_with_connect_info::<SocketAddr>();
    let server = tokio::spawn(async move { axum::serve(listener, service).await });

    let talk = |request: String| async move {
        let mut c = tokio::net::TcpStream::connect(addr).await.unwrap();
        c.write_all(request.as_bytes()).await.unwrap();
        let mut answer = vec![];
        c.read_to_end(&mut answer).await.unwrap();
        String::from_utf8(answer).unwrap()
    };
    let get = |head: &str| format!("{head}\r\nConnection: close\r\n\r\n");

    let a = talk(get(&format!("GET /api/state HTTP/1.1\r\nHost: {addr}"))).await;
    assert!(a.starts_with("HTTP/1.1 200 OK\r\n") && a.contains("\"satellites\":[{"), "{a}");
    let a = talk(get(&format!("HEAD / HTTP/1.1\r\nHost: {addr}"))).await;
    assert!(a.starts_with("HTTP/1.1 200 OK\r\n") && a.ends_with("\r\n\r\n"), "{a}");
    assert!(a.contains("content-length: ") && !a.contains("content-length: 0"), "{a}");
    let a = talk(get("GET /api/state HTTP/1.1\r\nHost: attacker.example")).await;
    assert!(a.starts_with("HTTP/1.1 421 "), "{a}");
    let a = talk(get(&format!("GET /api/state HTTP/1.1\r\nHost: {addr}\r\nHost: attacker.example"))).await;
    assert!(a.starts_with("HTTP/1.1 4"), "{a}");
    let a = talk(get(&format!("GET http://attacker.example/ HTTP/1.1\r\nHost: {addr}"))).await;
    assert!(a.starts_with("HTTP/1.1 421 "), "{a}");
    let a = talk(get(&format!("GET / HTTP/1.1\r\nHost: {addr}\r\nCf-Ray: 1"))).await;
    assert!(a.starts_with("HTTP/1.1 421 "), "{a}");
    let post = format!("POST /api/devices/{SATELLITE}/acknowledge HTTP/1.1\r\nHost: {addr}");
    let a = talk(get(&format!("{post}\r\nContent-Type: application/json\r\nContent-Length: 2")) + "{}").await;
    assert!(a.starts_with("HTTP/1.1 404 ") && a.contains("never seen"), "{a}");
    let a = talk(get(&format!("{post}\r\nContent-Type: application/json\r\nContent-Length: 99999"))).await;
    assert!(a.starts_with("HTTP/1.1 413 "), "{a}");

    server.abort();
}

// --- names and types --------------------------------------------------------

#[tokio::test]
async fn devices_can_be_named_on_the_page() {
    let n = net();
    n.store.note_devices(now(), &[mac(0x21)]).unwrap();
    let line = format!("POST /api/devices/{}/label", mac(0x21));
    let set = |body: Value| n.send(&line, &[JSON], body.to_string());
    let device = || async { n.get("/api/state").await.json()["clients"][0].clone() };

    // At once, without waiting for the next poll.
    assert_eq!(set(json!({"name": "  Desk\u{202e} lamp ", "kind": "3d_printer"})).await.json(), json!({"ok": true}));
    let c = device().await;
    assert_eq!((&c["name"], &c["name_source"]), (&json!("Desk lamp"), &json!("owner")));
    assert_eq!((&c["kind"], &c["kind_source"]), (&json!("3d_printer"), &json!("owner")));
    assert_eq!(c["automatic"]["name"], json!("<img src=x onerror=alert(1)>"));

    // What is not mentioned stays.
    set(json!({"kind": null})).await;
    let c = device().await;
    assert_eq!((&c["name"], &c["kind"], &c["kind_source"]), (&json!("Desk lamp"), &json!("light"), &json!("name")));
    set(json!({"name": ""})).await;
    let c = device().await;
    assert_eq!((&c["name_source"], &c["kind"], &c["kind_source"]), (&json!("dhcp"), &Value::Null, &Value::Null));

    set(json!({"owner": " Sam ", "watched": true})).await;
    let c = device().await;
    assert_eq!((&c["owner"], &c["watched"], &c["name_source"]), (&json!("Sam"), &json!(true), &json!("dhcp")));
    set(json!({"owner": null, "watched": false})).await;
    let c = device().await;
    assert_eq!((&c["owner"], &c["watched"]), (&Value::Null, &json!(false)));

    for bad in [
        "{\"watched\": 1}",
        "{\"owner\": 5}",
        "",
        "[]",
        "{}",
        "{\"name\": 5}",
        "{\"kind\": \"spaceship\"}",
        "{\"kind\": 5}",
        "{\"nmae\": \"x\"}",
    ] {
        assert_eq!(n.send(&line, &[JSON], bad).await.status, 400, "{bad}");
    }
    let stranger = format!("POST /api/devices/{}/label", mac(0x99));
    n.send(&stranger, &[JSON], r#"{"name": "x"}"#).await.is_error(404, "never seen");
    n.send("POST /api/devices/lamp/label", &[JSON], "{}").await.is_error(400, "MAC");
    // Another web page may not do it.
    let foreign = [JSON, ("origin", "http://example.com")];
    n.send(&line, &foreign, r#"{"name": "x"}"#).await.is_error(403, "Another web page");
    n.send(&line, &[("content-type", "text/plain")], r#"{"name": "x"}"#).await.is_error(415, "JSON");
    assert!(n.store.labels().is_empty());
}

#[tokio::test]
async fn a_watched_device_that_is_gone() {
    let n = net();
    let missing = || async { n.get("/api/state").await.json()["missing"].clone() };
    let left_at = now() - 7200;
    n.store.note_devices(left_at, &[mac(0x21), mac(0x44)]).unwrap();
    n.store.remember_names(&[(mac(0x44), "NAS".into(), None)]).unwrap();
    assert_eq!(missing().await, json!([]));
    for last in [0x21, 0x44] {
        let watch = LabelChange { watched: Some(true), ..Default::default() };
        assert!(n.store.set_label(&mac(last), watch, now()).unwrap());
    }
    // The other one is connected. Without an event, the time is when it was
    // last seen.
    assert_eq!(missing().await, json!([{"mac": mac(0x44), "name": "NAS", "since": left_at}]));
    let e = Event { at: left_at + 60, kind: EventKind::Left, mac: Some(mac(0x44)), text: "NAS left".into() };
    n.store.record_event(&e).unwrap();
    assert_eq!(missing().await[0]["since"], json!(left_at + 60));
    // Its satellite is out, say: it has an excuse, but not for ever.
    n.store.save_here(&[(mac(0x44), Some(Here { since: left_at, witnessed: true }))]).unwrap();
    assert_eq!(missing().await[0]["name"], "NAS");
    n.store.note_devices(now() - 60, &[mac(0x44)]).unwrap();
    assert_eq!(missing().await, json!([]));
}

#[tokio::test]
async fn what_the_owner_should_have_been_told() {
    let n = net();
    let alerts = || async { n.get("/api/alerts").await.json()["alerts"].as_array().unwrap().clone() };
    assert!(alerts().await.is_empty());
    let t = now() - 20_000;
    let outage = |at: Ts, ended_at, kind, requested| Outage {
        id: 0,
        satellite: mac(0x10),
        kind,
        started_at: at,
        ended_at,
        aftershocks: 0,
        dark_s: 60,
        requested,
    };
    n.store.save_outage(&outage(t, Some(t + 600), SatState::Hung, false)).unwrap();
    n.store.save_outage(&outage(t + 700, Some(t + 800), SatState::Down, true)).unwrap();
    // The second one was too short to tell anybody about.
    for (from, len, fault) in [(1000, 90, Fault::Cable), (1200, 30, Fault::Cable), (1995, 100, Fault::Router)] {
        let (started_at, ended_at) = (t + from, Some(t + from + len));
        n.store.save_internet_outage(&InternetOutage { id: 0, started_at, ended_at, fault }).unwrap();
    }
    n.store.note_devices(t, &[mac(0x44), mac(0x45)]).unwrap();
    n.store.remember_names(&[(mac(0x44), "NAS".into(), None)]).unwrap();
    n.store.set_label(&mac(0x44), LabelChange { watched: Some(true), ..Default::default() }, now()).unwrap();
    use EventKind::*;
    for (at, kind, who, text) in [
        (2000, RouterUnreachable, None, "The router did not answer"),
        (2010, RouterRestarted, None, "The router restarted"), // that is why
        (2100, RouterBack, None, "The router answers again"),
        (2900, RouterRestarted, None, "The router restarted"),
        // PhoniFi restarted, so nobody saw the end of this one.
        (2200, RouterUnreachable, None, "The router did not answer"),
        (3000, RouterHot, None, "The router is hot: 91 °C"),
        (4000, NewDevice, Some(0x46), "New device: Tablet"),
        (4500, ChannelChanged, None, "The router moved 2.4 GHz from channel 6 to channel 11"),
        (4600, Action, None, "Somebody pressed another button"),
        (5000, Left, Some(0x44), "NAS left"),
        (5030, Joined, Some(0x44), "NAS joined"), // only a blink
        (6000, Left, Some(0x44), "NAS left"),
        (6300, Joined, Some(0x44), "NAS joined"),
        (7000, Left, Some(0x44), "NAS left"),
        (7000, Left, Some(0x45), "nobody watches this one"),
    ] {
        n.store.record_event(&Event { at: t + at, kind, mac: who.map(mac), text: text.into() }).unwrap();
    }

    let list = alerts().await;
    let seen: Vec<_> = list
        .iter()
        .map(|a| {
            let end = a["ended_at"].as_i64().map(|e| e - t);
            (
                a["at"].as_i64().unwrap() - t,
                a["kind"].as_str().unwrap(),
                a["level"].as_str().unwrap(),
                end,
                a["ongoing"] == true,
            )
        })
        .collect();
    assert_eq!(
        seen,
        [
            (7000, "watched_gone", "warning", None, true),
            (6000, "watched_gone", "warning", Some(6300), false),
            (4500, "channel_changed", "info", None, false),
            (4000, "new_device", "info", None, false),
            // The router is not hot now, and nobody saw it cool down.
            (3000, "router_hot", "warning", None, false),
            (2900, "router_restarted", "warning", None, false),
            (2200, "router_unreachable", "critical", None, false),
            (2000, "router_unreachable", "critical", Some(2100), false),
            (1000, "internet_out", "critical", Some(1090), false),
            (700, "satellite_out", "info", Some(800), false),
            (0, "satellite_out", "critical", Some(600), false),
        ]
    );
    assert_eq!((&list[0]["text"], &list[0]["mac"]), (&json!("NAS was not connected"), &json!(mac(0x44))));
    assert_eq!(list[2]["text"], json!("The router moved 2.4 GHz from channel 6 to channel 11"));
    assert_eq!((&list[6]["more"], &list[7]["more"]), (&Value::Null, &json!("It restarted.")));
    assert_eq!((&list[10]["text"], &list[10]["mac"]), (&json!("Upstairs stopped answering"), &json!(SATELLITE)));

    n.live.send_modify(|s| Arc::make_mut(s).router.hot = true);
    assert_eq!(alerts().await[4]["ongoing"], json!(true));
    // While the router is silent, nobody knows about the rest.
    n.live.send_modify(|s| Arc::make_mut(s).freshness.last_good_poll = Some(now() - 100));
    let list = alerts().await;
    assert_eq!((&list[0]["ongoing"], &list[4]["ongoing"]), (&json!(false), &json!(false)));
    // The restart is now part of the silence that goes on.
    assert_eq!((&list[5]["kind"], &list[5]["ongoing"]), (&json!("router_unreachable"), &json!(true)));
    assert_eq!((&list[5]["more"], list.len()), (&json!("It restarted."), 10));
}

/// The page has a word and a drawing for everything a device can be.
#[tokio::test]
async fn the_page_knows_every_type() {
    let script = String::from_utf8(net().get("/kinds.js").await.body).unwrap();
    let table = script.split_once("const KINDS = {").unwrap().1.split_once("\n};").unwrap().0;
    let on_page: Vec<&str> =
        table.lines().filter_map(|l| Some(l.strip_prefix("  ")?.split_once(": [")?.0.trim_matches('"'))).collect();
    let mut in_code: Vec<Value> = Kind::ALL.iter().map(|k| json!(k)).collect();
    assert_eq!(on_page.len(), in_code.len());
    in_code.retain(|k| !on_page.contains(&k.as_str().unwrap()));
    assert!(in_code.is_empty(), "{in_code:?}");
}
