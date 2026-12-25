//! The web server: JSON API and the embedded page. `docs/api.md` is the
//! contract.

mod alerts;
mod past;
mod stats;

use crate::config::ServerConfig;
use crate::control::{self, Controls};
use crate::extras::{self, Extras};
use crate::history::History;
use crate::identify::put_label;
use crate::internet::{self, InternetWatch};
use crate::linespeed;
use crate::model::*;
use crate::neighbours;
use crate::netguard::{is_proxy_header, Guard};
use crate::parse::text;
use crate::probe::Probes;
use crate::score;
use crate::speedtest::{self, SpeedTests};
use crate::store::Store;
use crate::version::VERSION;
use axum::body::{to_bytes, Body, HttpBody};
use axum::extract::rejection::{PathRejection, QueryRejection};
use axum::extract::{ConnectInfo, Path, Query, Request, State};
use axum::http::header::{self, HeaderMap, HeaderName, HeaderValue};
use axum::http::{Method, StatusCode};
use axum::middleware::{from_fn_with_state, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, MethodRouter};
use axum::{Json, Router};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::net::SocketAddr;
use std::ops::RangeInclusive;
use std::sync::Arc;
use tokio::sync::watch;

/// The largest request body accepted. Every body here is a few bytes of JSON.
const MAX_BODY: usize = 16 * 1024;
/// More points than this are merged: no screen shows more.
const MAX_POINTS: usize = 1500;
/// Merged steps, in minutes. All fit an hour, so charts get round times.
const STEPS_MIN: [i64; 11] = [2, 3, 4, 5, 6, 10, 12, 15, 20, 30, 60];

/// Scripts, styles, pictures and data from this server only; nothing inline,
/// nothing framed, nothing sent elsewhere.
const CSP: &str = "default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self'; connect-src 'self'; \
                   base-uri 'none'; form-action 'none'; frame-ancestors 'none'";

#[derive(Clone)]
pub struct AppState {
    pub live: watch::Receiver<Arc<Snapshot>>,
    pub store: Arc<Store>,
    pub server: Arc<ServerConfig>,
    pub speed: Arc<SpeedTests>,
    pub internet: Arc<InternetWatch>,
    pub controls: Arc<Controls>,
    pub extras: Arc<Extras>,
    pub probes: Probes,
}

/// Needs `into_make_service_with_connect_info::<SocketAddr>()`: a request
/// whose source address is unknown is refused.
pub fn router(state: AppState) -> anyhow::Result<Router> {
    let guard = Arc::new(Guard::new(&state.server)?);
    Ok(Router::new()
        .merge(web_page())
        .route("/health", get(|| async { Json(json!({"ok": true, "version": VERSION})) }))
        .route("/api/state", get(current_state))
        .route("/api/history/backhaul", get(backhaul))
        .route("/api/outages", get(outages))
        .route("/api/events", get(events))
        .route("/api/devices/{mac}/acknowledge", post(acknowledge))
        .route("/api/devices/{mac}/label", post(label))
        .merge(past::routes())
        .merge(alerts::routes())
        .merge(stats::routes())
        .merge(speedtest::routes())
        .merge(internet::routes())
        .merge(linespeed::routes())
        .merge(neighbours::routes())
        .merge(control::routes())
        .merge(score::routes())
        .merge(extras::routes())
        .fallback(|| async { Refusal::new(StatusCode::NOT_FOUND, "There is nothing at this address.") })
        .method_not_allowed_fallback(|| async { wrong_method() })
        .layer(from_fn_with_state(guard, gate))
        .with_state(state))
}

/// The page, built into the program.
fn web_page() -> Router<AppState> {
    const JS: &str = "text/javascript; charset=utf-8";
    const CSS: &str = "text/css; charset=utf-8";
    macro_rules! files {
        ($($path:literal, $kind:expr, $file:literal;)*) => {
            Router::new()$(.route($path, page($kind, include_bytes!(concat!("web/", $file)))))*
        };
    }
    files! {
        "/", "text/html; charset=utf-8", "index.html";
        "/icon.svg", "image/svg+xml", "icon.svg";
        "/icon-180.png", "image/png", "icon-180.png";
        "/app.css", CSS, "app.css";
        "/app.js", JS, "app.js";
        "/core.js", JS, "core.js";
        "/kinds.js", JS, "kinds.js";
        "/chart.css", CSS, "chart.css";
        "/chart.js", JS, "chart.js";
        "/device.js", JS, "device.js";
        "/pages.css", CSS, "pages.css";
        "/internet.js", JS, "internet.js";
        "/linespeed.js", JS, "linespeed.js";
        "/neighbours.js", JS, "neighbours.js";
        "/optimize.js", JS, "optimize.js";
        "/probes.css", CSS, "probes.css";
        "/router.js", JS, "router.js";
        "/timeline.js", JS, "timeline.js";
        "/wifi.js", JS, "wifi.js";
        "/header.css", CSS, "header.css";
        "/header.js", JS, "header.js";
        "/topology.css", CSS, "topology.css";
        "/topology.js", JS, "topology.js";
        "/rail.css", CSS, "rail.css";
        "/rail.js", JS, "rail.js";
        "/path.js", JS, "path.js";
        "/people.js", JS, "people.js";
        "/blocked.js", JS, "blocked.js";
        "/active.js", JS, "active.js";
        "/alerts.js", JS, "alerts.js";
        "/stats.js", JS, "stats.js";
        "/stats.css", CSS, "stats.css";
        "/backhaul.css", CSS, "backhaul.css";
        "/backhaul.js", JS, "backhaul.js";
        "/clients.css", CSS, "clients.css";
        "/clients.js", JS, "clients.js";
        "/outages.css", CSS, "outages.css";
        "/outages.js", JS, "outages.js";
        "/controls.css", CSS, "controls.css";
        "/controls.js", JS, "controls.js";
        "/extras.css", CSS, "extras.css";
        "/extras.js", JS, "extras.js";
    }
}

fn page(content_type: &'static str, body: &'static [u8]) -> MethodRouter<AppState> {
    // no-cache: an updated Phoniquiti must not meet an old page.
    get(move || async move { ([(header::CONTENT_TYPE, content_type), (header::CACHE_CONTROL, "no-cache")], body) })
}

// ---------------------------------------------------------------------------
// Refusals and the gate
// ---------------------------------------------------------------------------

/// An error answer: a status and a sentence for the owner.
#[derive(Debug)]
pub(crate) struct Refusal(StatusCode, String);

impl Refusal {
    pub(crate) fn new(status: StatusCode, why: impl Into<String>) -> Self {
        Refusal(status, why.into())
    }
    pub(crate) fn bad(why: impl Into<String>) -> Self {
        Refusal::new(StatusCode::BAD_REQUEST, why)
    }
}

impl IntoResponse for Refusal {
    fn into_response(self) -> Response {
        (self.0, Json(json!({"ok": false, "error": self.1}))).into_response()
    }
}

fn wrong_method() -> Refusal {
    Refusal::new(StatusCode::METHOD_NOT_ALLOWED, "This address cannot be used that way.")
}

/// Every request comes through here first, and every answer leaves with the
/// same protective headers.
async fn gate(State(guard): State<Arc<Guard>>, req: Request, next: Next) -> Response {
    let mut res = match admit(&guard, req).await {
        Ok(req) => next.run(req).await,
        Err(refusal) => refusal.into_response(),
    };
    let h = res.headers_mut();
    h.entry(header::CACHE_CONTROL).or_insert(HeaderValue::from_static("no-store"));
    h.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    h.insert(header::REFERRER_POLICY, HeaderValue::from_static("no-referrer"));
    h.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    h.insert(header::CONTENT_SECURITY_POLICY, HeaderValue::from_static(CSP));
    res
}

async fn admit(guard: &Guard, req: Request) -> Result<Request, Refusal> {
    check_sender(guard, &req)?;
    if matches!(*req.method(), Method::GET | Method::HEAD) {
        return Ok(req);
    }
    if req.method() != Method::POST {
        return Err(wrong_method());
    }
    check_write(req.headers())?;
    let (parts, body) = req.into_parts();
    let too_large = || Refusal::new(StatusCode::PAYLOAD_TOO_LARGE, "This request is too large.");
    // Announced as too large: no need to wait for it.
    if body.size_hint().lower() > MAX_BODY as u64 {
        return Err(too_large());
    }
    let body = to_bytes(body, MAX_BODY).await.map_err(|_| too_large())?;
    Ok(Request::from_parts(parts, Body::from(body)))
}

fn check_sender(guard: &Guard, req: &Request) -> Result<(), Refusal> {
    let from = req.extensions().get::<ConnectInfo<SocketAddr>>().map(|c| c.0.ip());
    if !from.is_some_and(|ip| guard.ip_allowed(&ip)) {
        return Err(Refusal::new(
            StatusCode::FORBIDDEN,
            "This page only answers devices on the home network. For a VPN, add its range to server.allow_ranges.",
        ));
    }
    if req.headers().keys().any(|k| is_proxy_header(k.as_str())) {
        return Err(Refusal::new(
            StatusCode::MISDIRECTED_REQUEST,
            "This page cannot be opened through a proxy or a tunnel.",
        ));
    }
    // A request line can name a host too, and must not disagree.
    let line = req.uri().authority().is_none_or(|a| guard.host_allowed(a.as_str()));
    if !line || !the_only(req.headers(), header::HOST).is_some_and(|h| guard.host_allowed(h)) {
        return Err(Refusal::new(
            StatusCode::MISDIRECTED_REQUEST,
            "Phoniquiti does not know this name as its own. Open the page by its address, or add the name to \
             server.allow_hosts.",
        ));
    }
    Ok(())
}

/// Keeps other web pages from changing anything. A browser lets any page
/// send a plain POST here, but asks first before sending JSON, and this
/// server never agrees.
fn check_write(h: &HeaderMap) -> Result<(), Refusal> {
    let kind = the_only(h, header::CONTENT_TYPE).and_then(|v| v.split(';').next()).unwrap_or("");
    if !kind.trim().eq_ignore_ascii_case("application/json") {
        return Err(Refusal::new(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "Changes must be sent as JSON (Content-Type: application/json).",
        ));
    }
    // Only http: this server speaks nothing else, so https on the same name
    // is some other program's page.
    let own = |origin: &str| {
        let host = the_only(h, header::HOST).unwrap_or("");
        origin.strip_prefix("http://").is_some_and(|o| o.eq_ignore_ascii_case(host))
    };
    if h.contains_key(header::ORIGIN) && !the_only(h, header::ORIGIN).is_some_and(own) {
        return Err(Refusal::new(StatusCode::FORBIDDEN, "Another web page may not change anything here."));
    }
    Ok(())
}

/// A header's value, if it was sent exactly once.
fn the_only(h: &HeaderMap, name: HeaderName) -> Option<&str> {
    let mut all = h.get_all(name).iter();
    match (all.next(), all.next()) {
        (Some(v), None) => v.to_str().ok(),
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// Endpoints
// ---------------------------------------------------------------------------

pub(crate) type Answer = Result<Json<Value>, Refusal>;
pub(crate) type Params = Result<Query<HashMap<String, String>>, QueryRejection>;

pub(crate) fn now() -> Ts {
    chrono::Utc::now().timestamp()
}

async fn current_state(State(s): State<AppState>) -> Result<Json<Snapshot>, Refusal> {
    let mut picture = snapshot(&s);
    let connected: HashSet<Mac> = picture.clients.iter().map(|c| c.mac).collect();
    let gone = s.store.labels().iter().any(|(mac, l)| l.watched && !connected.contains(mac));
    // While the router is silent, nobody knows who is missing.
    if gone && !picture.freshness.stale {
        picture.missing = history(&s, move |store| store.missing(now())).await?;
        // Whoever is blocked is gone on purpose.
        let blocked = |mac| picture.router.blocked.iter().any(|b| b.mac == mac);
        picture.missing.retain(|m| !connected.contains(&m.mac) && !blocked(m.mac));
    }
    Ok(Json(picture))
}

/// The current picture, with its age worked out for this moment.
pub(crate) fn snapshot(s: &AppState) -> Snapshot {
    let mut snapshot = Snapshot::clone(&s.live.borrow());
    refresh(&mut snapshot.freshness, now());
    snapshot.internet = s.internet.view(now());
    // The poller does the same, but a new name should not wait for it.
    let labels = s.store.labels();
    for c in &mut snapshot.clients {
        put_label(c, labels.get(&c.mac));
    }
    s.controls.show(&mut snapshot, &labels);
    sort_clients(&mut snapshot.clients);
    snapshot
}

/// Ages the freshness to `now`. The poller's own verdict is not trusted: it
/// may have been stuck since.
fn refresh(f: &mut Freshness, now: Ts) {
    let age = f.last_good_poll.map(|t| now - t);
    f.now = now;
    f.age_s = age.map(|a| a.max(0));
    // A poll far in the future means the clock was set back: its real age is
    // unknown.
    f.stale = !age.is_some_and(|a| a.abs() < f.stale_after_s);
}

async fn backhaul(State(s): State<AppState>, params: Params) -> Answer {
    let q = readable(params)?;
    let satellite = mac(q.get("satellite").ok_or_else(|| Refusal::bad("Say which satellite: ?satellite=<MAC>."))?)?;
    let hours = number(&q, "hours", 24, 1..=720)?;
    // Whole minutes, ending with the current one.
    let to = (now().div_euclid(60) + 1) * 60;
    let points = history(&s, move |store| store.minutes(&satellite, to - hours * 3600, to)).await?;
    let (step_s, points) = merge(points);
    Ok(Json(json!({"satellite": satellite, "step_s": step_s, "points": points})))
}

async fn outages(State(s): State<AppState>, params: Params) -> Answer {
    let days = number(&readable(params)?, "days", 30, 1..=3650)?;
    let list = history(&s, move |store| store.outages(now() - days * 86_400)).await?;
    Ok(Json(json!({"outages": list})))
}

async fn events(State(s): State<AppState>, params: Params) -> Answer {
    let q = readable(params)?;
    let limit = number(&q, "limit", 100, 1..=2000)?;
    let from = number(&q, "from", 0, 0..=Ts::MAX)?;
    let to = number(&q, "to", Ts::MAX, 0..=Ts::MAX)?;
    let mac = q.get("mac").map(|m| mac(m)).transpose()?;
    let list = history(&s, move |store| store.events(from, to, mac.as_ref(), limit as u32)).await?;
    Ok(Json(json!({"events": list})))
}

async fn acknowledge(State(s): State<AppState>, path: Result<Path<String>, PathRejection>, body: Body) -> Answer {
    let mac = mac(&path.map_err(|_| Refusal::bad(NOT_A_MAC))?)?;
    let body = to_bytes(body, MAX_BODY).await.unwrap_or_default();
    if !serde_json::from_slice::<Value>(&body).is_ok_and(|v| v.is_object()) {
        return Err(Refusal::bad("The body must be a JSON object: {}."));
    }
    if !history(&s, move |store| store.acknowledge(&mac, now())).await? {
        return Err(Refusal::new(StatusCode::NOT_FOUND, "Phoniquiti has never seen this device."));
    }
    Ok(Json(json!({"ok": true})))
}

/// What the owner says about a device. What is not mentioned stays as it is;
/// `null` or an empty text brings back what Phoniquiti says by itself.
async fn label(State(s): State<AppState>, path: Result<Path<String>, PathRejection>, body: Body) -> Answer {
    let mac = mac(&path.map_err(|_| Refusal::bad(NOT_A_MAC))?)?;
    let body = to_bytes(body, MAX_BODY).await.unwrap_or_default();
    let Ok(Value::Object(mut body)) = serde_json::from_slice(&body) else {
        return Err(Refusal::bad("The body must be a JSON object that says what to change."));
    };
    let mut words = |key: &str| match body.remove(key) {
        None => Ok(None),
        Some(Value::Null) => Ok(Some(None)),
        Some(Value::String(text)) => Ok(Some(text::name(&text))),
        Some(_) => Err(Refusal::bad(format!("The {key} must be text."))),
    };
    let (name, owner) = (words("name")?, words("owner")?);
    let kind = match body.remove("kind") {
        None => None,
        Some(Value::Null) => Some(None),
        Some(Value::String(kind)) if kind.is_empty() => Some(None),
        Some(kind) => Some(Some(
            serde_json::from_value(kind).map_err(|_| Refusal::bad("Phoniquiti does not know this type of device."))?,
        )),
    };
    let watched = match body.remove("watched") {
        None => None,
        Some(Value::Bool(watched)) => Some(watched),
        Some(_) => return Err(Refusal::bad("The word watched needs true or false.")),
    };
    let change = LabelChange { name, kind, owner, watched };
    if !body.is_empty() || change == LabelChange::default() {
        return Err(Refusal::bad("Only a name, a kind, an owner and watched can be set, and at least one of them."));
    }
    if !history(&s, move |store| store.set_label(&mac, change, now())).await? {
        return Err(Refusal::new(StatusCode::NOT_FOUND, "Phoniquiti has never seen this device."));
    }
    Ok(Json(json!({"ok": true})))
}

const NOT_A_MAC: &str = "This is not a MAC address like 00:00:5e:00:53:10.";

pub(crate) fn mac(s: &str) -> Result<Mac, Refusal> {
    s.parse().map_err(|_| Refusal::bad(NOT_A_MAC))
}

pub(crate) fn readable(params: Params) -> Result<HashMap<String, String>, Refusal> {
    match params {
        Ok(Query(q)) => Ok(q),
        Err(_) => Err(Refusal::bad("The part of the address after the question mark makes no sense.")),
    }
}

pub(crate) fn number(
    q: &HashMap<String, String>,
    name: &str,
    default: i64,
    allowed: RangeInclusive<i64>,
) -> Result<i64, Refusal> {
    let Some(text) = q.get(name) else { return Ok(default) };
    text.parse().ok().filter(|n| allowed.contains(n)).ok_or_else(|| {
        Refusal::bad(format!("\"{name}\" must be a number from {} to {}.", allowed.start(), allowed.end()))
    })
}

/// Database work, off the threads that serve everyone else.
pub(crate) async fn history<T: Send + 'static>(
    s: &AppState,
    work: impl FnOnce(&Store) -> anyhow::Result<T> + Send + 'static,
) -> Result<T, Refusal> {
    let store = s.store.clone();
    let result = tokio::task::spawn_blocking(move || work(&store)).await;
    result.map_err(anyhow::Error::from).and_then(|r| r).map_err(|e| {
        tracing::error!("history: {e:#}");
        Refusal::new(StatusCode::INTERNAL_SERVER_ERROR, "Phoniquiti could not use its history. Its log says why.")
    })
}

/// Minutes, oldest first, to at most `MAX_POINTS` points of `step_s` seconds
/// each, starting at whole multiples of the step.
fn merge(minutes: Vec<BackhaulMinute>) -> (i64, Vec<BackhaulMinute>) {
    let step = step_for(&minutes, 60, |m| m.ts);
    if step == 60 {
        return (step, minutes);
    }
    let points = minutes.chunk_by(|a, b| a.ts.div_euclid(step) == b.ts.div_euclid(step)).map(|group| BackhaulMinute {
        ts: group[0].ts.div_euclid(step) * step,
        satellite: group[0].satellite,
        state: group.iter().map(|m| m.state).max_by_key(|s| badness(*s)).unwrap_or(SatState::Unknown),
        tx_mbps: blend(group.iter().map(|m| (m.tx_mbps, m.samples))),
        rx_mbps: blend(group.iter().map(|m| (m.rx_mbps, m.samples))),
        rssi_dbm: blend(group.iter().map(|m| (m.rssi_dbm, m.samples))),
        snr_db: blend(group.iter().map(|m| (m.snr_db, m.samples))),
        samples: group.iter().fold(0, |n, m| n.saturating_add(m.samples)),
    });
    (step, points.collect())
}

fn badness(s: SatState) -> u8 {
    match s {
        SatState::Up => 0,
        SatState::Degraded => 1,
        SatState::Unknown => 2,
        SatState::Hung => 3,
        SatState::Down => 4,
    }
}

/// How many seconds a point has to cover so that there are no more than
/// `MAX_POINTS`: `base`, as recorded, or a multiple of it.
pub(crate) fn step_for<T>(rows: &[T], base: i64, ts: fn(&T) -> Ts) -> i64 {
    let (Some(first), Some(last)) = (rows.first().map(ts), rows.last().map(ts)) else { return base };
    if rows.len() <= MAX_POINTS {
        return base;
    }
    let fits = |step: &i64| step % base == 0 && last.div_euclid(*step) - first.div_euclid(*step) < MAX_POINTS as i64;
    STEPS_MIN.iter().map(|m| m * 60).find(fits).unwrap_or(3600)
}

/// One range out of many, each with the number of readings behind it.
pub(crate) fn blend(values: impl Iterator<Item = (Option<MinAvgMax>, u32)>) -> Option<MinAvgMax> {
    let mut all: Option<MinAvgMax> = None;
    let (mut sum, mut weight) = (0.0, 0.0);
    for (v, samples) in values.filter_map(|(v, n)| Some((v?, n))) {
        let n = f64::from(samples.max(1));
        sum += f64::from(v.avg) * n;
        weight += n;
        let so_far = all.get_or_insert(v);
        so_far.min = so_far.min.min(v.min);
        so_far.max = so_far.max.max(v.max);
        so_far.avg = (sum / weight) as f32;
    }
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    fn minute(n: i64, state: SatState, rate: Option<(f32, f32, f32)>, samples: u32) -> BackhaulMinute {
        let rate = rate.map(|(min, avg, max)| MinAvgMax { min, avg, max });
        BackhaulMinute {
            ts: n * 60,
            satellite: "00:00:5e:00:53:10".parse().unwrap(),
            state,
            tx_mbps: rate,
            rx_mbps: None,
            rssi_dbm: rate,
            snr_db: None,
            samples,
        }
    }

    #[test]
    fn up_to_1500_minutes_stay_as_they_are() {
        let all: Vec<_> = (7..1507).map(|n| minute(n, SatState::Up, None, 6)).collect();
        assert_eq!(merge(all.clone()), (60, all));
        assert_eq!(merge(vec![]), (60, vec![]));
    }

    #[test]
    fn merged_steps_are_aligned_and_few_enough() {
        for (count, step) in [(1501, 120), (2880, 120), (3001, 180), (10_080, 600), (43_200, 1800)] {
            for start in [0, 1, 29_000_017] {
                let all = (start..start + count).map(|n| minute(n, SatState::Up, None, 6)).collect();
                let (got, points) = merge(all);
                assert_eq!(got, step, "{count}");
                assert!(points.len() <= MAX_POINTS && points.len() as i64 >= count * 60 / got);
                assert!(points.iter().all(|p| p.ts % got == 0));
                assert!(points.windows(2).all(|w| w[1].ts - w[0].ts == got));
                assert_eq!(points.iter().map(|p| i64::from(p.samples)).sum::<i64>(), count * 6);
            }
        }
    }

    #[test]
    fn merging_keeps_extremes_weighs_averages_and_shows_the_worst() {
        let mut all: Vec<_> = (0..1600).map(|n| minute(n, SatState::Up, Some((90.0, 100.0, 110.0)), 6)).collect();
        all[10] = minute(10, SatState::Degraded, Some((10.0, 50.0, 60.0)), 1);
        all[11] = minute(11, SatState::Up, Some((80.0, 200.0, 900.0)), 3);
        all[20] = minute(20, SatState::Down, None, 6);
        all[22] = minute(22, SatState::Hung, None, 6);
        all[23] = minute(23, SatState::Unknown, None, 0);
        all[24] = minute(24, SatState::Unknown, None, 0);
        all[25] = minute(25, SatState::Degraded, Some((1.0, 1.0, 1.0)), 0);
        // 30 and 31 are missing altogether.
        all.drain(30..32);
        let (step, points) = merge(all);
        assert_eq!(step, 120);
        let at = |minute: i64| points.iter().find(|p| p.ts == minute * 60);
        let p = at(10).unwrap();
        assert_eq!(p.state, SatState::Degraded);
        assert_eq!(p.tx_mbps, Some(MinAvgMax { min: 10.0, avg: 162.5, max: 900.0 }));
        assert_eq!(p.rssi_dbm, p.tx_mbps);
        assert_eq!((p.rx_mbps, p.samples), (None, 4));
        // A minute without readings does not pull the average down.
        assert_eq!(at(20).unwrap().tx_mbps, Some(MinAvgMax { min: 90.0, avg: 100.0, max: 110.0 }));
        assert_eq!(at(20).unwrap().state, SatState::Down);
        assert_eq!((at(22).unwrap().state, at(22).unwrap().tx_mbps), (SatState::Hung, None));
        assert_eq!(at(24).unwrap().state, SatState::Unknown);
        assert!(at(30).is_none());
    }

    #[test]
    fn freshness_ages_with_the_clock() {
        let fresh = |last_good_poll, now| {
            let mut f = Freshness {
                now: 0,
                last_good_poll,
                age_s: Some(1),
                stale: false,
                stale_after_s: 30,
                error: None,
                problems: vec![],
            };
            refresh(&mut f, now);
            (f.now, f.age_s, f.stale)
        };
        assert_eq!(fresh(Some(1000), 1005), (1005, Some(5), false));
        assert_eq!(fresh(Some(1000), 1029), (1029, Some(29), false));
        assert_eq!(fresh(Some(1000), 1030), (1030, Some(30), true));
        assert_eq!(fresh(None, 1000), (1000, None, true));
        assert_eq!(fresh(Some(1000), 998), (998, Some(0), false));
        assert_eq!(fresh(Some(1000), 500), (500, Some(0), true));
    }
}
