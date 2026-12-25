//! Which Wi-Fi networks are around, and where they stand: a picture of the air
//! that the router itself does not give. The listening is the helper's job, see
//! `src/probe.rs`, with the Wi-Fi card of the computer Phoniquiti runs on.
//!
//! The names of the neighbours' networks are nobody's business: the last scan
//! is kept in memory and in the helper's own file, never in the history or the
//! log.

mod advice;
mod demo;

pub use advice::Advice;

use crate::api::{self, snapshot, Answer, AppState, Refusal};
use crate::config::NeighboursConfig;
use crate::model::*;
use crate::probe::mail::{Lost, Mail};
use crate::probe::scan::{channel, clean, Ask, Network, Scan, Trouble, MAX_NETWORKS};
use crate::probe::{Course, Reply, Slot};
use crate::speedtest::{in_use, No};
use axum::body::Bytes;
use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::get;
use axum::Json;
use serde::Serialize;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;
use tokio::sync::watch;

/// After a scan without a result, the schedule does not wait a day.
const AGAIN_S: i64 = 3600;
/// Longer than systemd lets the helper run, as in `src/linespeed.rs`.
const PATIENCE: Duration = Duration::from_secs(65);
const JOB: &str = "the Wi-Fi scan";

pub struct Neighbours {
    config: NeighboursConfig,
    live: watch::Receiver<Arc<Snapshot>>,
    /// `None`: the demo makes its networks up.
    helper: Option<Mail>,
    /// Where the system lists its connections.
    connections: Vec<PathBuf>,
    course: Arc<Course>,
    seen: Mutex<Seen>,
}

#[derive(Default)]
struct Seen {
    scan: Option<(Ts, Scan)>,
    /// Why the last try gave nothing. `None`: it did.
    skipped: Option<(Ts, String)>,
}

impl Neighbours {
    /// Starts the schedule.
    pub fn start(config: NeighboursConfig, live: watch::Receiver<Arc<Snapshot>>, helper: Option<Mail>) -> Arc<Self> {
        let this = Self::new(config, live, helper, in_use::TABLES.map(PathBuf::from).into());
        if this.helper.is_none() {
            this.keep(api::now(), Ok(demo::made_up(api::now(), &this.live.borrow().router.radios)));
        }
        tokio::spawn(this.clone().keep_schedule());
        this
    }

    fn new(
        config: NeighboursConfig,
        live: watch::Receiver<Arc<Snapshot>>,
        helper: Option<Mail>,
        connections: Vec<PathBuf>,
    ) -> Arc<Self> {
        let course = Course::new(i64::from(config.every_minutes) * 60);
        // From before a restart.
        let last: Option<Reply<Result<Scan, Trouble>>> = helper.as_ref().and_then(Mail::last);
        let this = Self { config, live, helper, connections, course, seen: Mutex::default() };
        if let Some((at, scan)) = last.and_then(|r| Some((r.at, fit(r.result.ok()?)?))) {
            if at <= api::now() {
                this.course.ran(at, None);
                this.keep(at, Ok(scan));
            }
        }
        Arc::new(this)
    }

    fn seen(&self) -> MutexGuard<'_, Seen> {
        self.seen.lock().unwrap_or_else(PoisonError::into_inner)
    }

    async fn keep_schedule(self: Arc<Self>) {
        while self.course.until_due().await {
            match self.begin(false).await {
                Ok(slot) => self.complete(slot).await,
                Err(No::AlreadyRunning) => tokio::time::sleep(Duration::from_secs(1)).await,
                Err(No::Because(why)) => self.keep(api::now(), Err(why)),
            }
        }
    }

    /// Starts a scan unless something known beforehand speaks against it.
    async fn begin(self: &Arc<Self>, requested: bool) -> Result<Slot, No> {
        let slot = self.course.begin().ok_or(No::AlreadyRunning)?;
        let is = if requested { "is" } else { "was" };
        if self.helper.is_some() {
            if let Some(why) = in_use::reason(&self.config.skip_while_in_use, &self.connections, is, "scan").await {
                return Err(No::Because(why));
            }
        }
        Ok(slot)
    }

    /// Waits for a scan to end, and keeps what came of it.
    async fn complete(&self, slot: Slot) {
        let result = self.look().await;
        self.keep(api::now(), result);
        drop(slot);
    }

    async fn look(&self) -> Result<Scan, String> {
        let Some(helper) = &self.helper else {
            tokio::time::sleep(Duration::from_secs(4)).await;
            return Ok(demo::made_up(api::now(), &self.live.borrow().router.radios));
        };
        let ask = Ask { interface: self.config.interface.clone() };
        let reply: Result<Reply<Result<Scan, Trouble>>, Lost> = helper.send(ask, PATIENCE).await;
        let scan = reply.map_err(|lost| lost.sentence(JOB))?.result.map_err(|t| self.sentence(t))?;
        fit(scan).ok_or_else(|| Lost::Nonsense.sentence(JOB))
    }

    /// The log gets a number and no names.
    fn keep(&self, at: Ts, result: Result<Scan, String>) {
        self.course.ran(at, result.is_err().then_some(AGAIN_S));
        let mut seen = self.seen();
        match result {
            Ok(scan) => {
                tracing::info!("Wi-Fi scan: {} networks", scan.networks.len());
                *seen = Seen { scan: Some((at, scan)), skipped: None };
            }
            Err(why) => {
                tracing::info!("no Wi-Fi scan: {why}");
                seen.skipped = Some((at, why));
            }
        }
    }

    fn sentence(&self, trouble: Trouble) -> String {
        let card = &self.config.interface;
        match trouble {
            Trouble::NoProgram => "The program iw is not installed on the machine Phoniquiti runs on.".into(),
            Trouble::NoInterface => format!("The machine Phoniquiti runs on has no Wi-Fi card called {card}."),
            Trouble::TurnedOff => format!("The Wi-Fi card {card} is turned off."),
            Trouble::NotAllowed => format!("The helper for the Wi-Fi scan may not use the card {card}."),
            Trouble::Busy => format!("The Wi-Fi card {card} was busy with something else."),
            Trouble::Failed => "The Wi-Fi scan failed. The log says why.".into(),
        }
    }
}

/// The helper has listened to strangers. Only what can be true is believed,
/// and names are cleaned once more.
fn fit(scan: Scan) -> Option<Scan> {
    let fine = |n: &Network| {
        channel(n.mhz).is_some()
            && [20, 40, 80, 160].contains(&n.width_mhz)
            && n.middle_mhz.abs_diff(n.mhz) <= n.width_mhz / 2 - 10
            && (-120..=20).contains(&n.signal_dbm)
            && n.busy_pct.is_none_or(|p| p <= 100)
    };
    if scan.networks.len() > MAX_NETWORKS || !scan.networks.iter().all(fine) {
        return None;
    }
    let tidy = |name: Option<String>| name.and_then(|n| clean(&n));
    let networks = scan.networks.into_iter().map(|n| Network { name: tidy(n.name.clone()), ..n }).collect();
    Some(Scan { on: tidy(scan.on), networks })
}

// ---------------------------------------------------------------------------
// The API
// ---------------------------------------------------------------------------

/// A network as the page gets it.
#[derive(Debug, Clone, PartialEq, Serialize)]
struct Shown {
    #[serde(flatten)]
    network: Network,
    /// `2.4`, `5` or `6`
    band: &'static str,
    channel: u32,
    /// It belongs to the owner's router or satellites.
    own: bool,
    /// Which satellite it comes from.
    satellite: Option<Mac>,
}

/// `GET` and `POST /api/neighbours`, and what follows from them.
pub fn routes() -> axum::Router<AppState> {
    axum::Router::new().route("/api/neighbours", get(results).post(run)).route("/api/neighbours/plan", get(proposal))
}

/// The best channels for the router, going by the last scan, and when that was.
/// Reads only: `src/control.rs` compares what somebody wants to apply with it.
pub fn plan(s: &AppState) -> (Option<Ts>, Vec<Advice>) {
    let Some(n) = &s.probes.neighbours else { return (None, vec![]) };
    let live = snapshot(s);
    let seen = n.seen();
    let Some((at, scan)) = &seen.scan else { return (None, vec![]) };
    let networks = shown(scan, &live.satellites);
    (Some(*at), advice::plan(&networks, &live.router.radios, s.controls.may_use_radar()))
}

async fn proposal(State(s): State<AppState>) -> Answer {
    let (at, bands) = plan(&s);
    Ok(Json(json!({"at": at, "dfs_channels": s.controls.may_use_radar(), "bands": bands})))
}

/// Tells the owner's own networks from the others: by name, and by address,
/// since one box can send out several networks, some without a name.
fn shown(scan: &Scan, satellites: &[SatelliteView]) -> Vec<Shown> {
    let named = |n: &Network| n.name.is_some() && n.name == scan.on;
    let boxes: Vec<Mac> =
        satellites.iter().map(|s| s.mac).chain(scan.networks.iter().filter(|n| named(n)).map(|n| n.bssid)).collect();
    let show = |n: &Network| {
        let (band, channel) = channel(n.mhz)?;
        let own = named(n) || boxes.iter().any(|b| b.same_unit(&n.bssid));
        let satellite = satellites.iter().map(|s| s.mac).find(|mac| mac.same_unit(&n.bssid));
        Some(Shown { network: n.clone(), band, channel, own, satellite })
    };
    scan.networks.iter().filter_map(show).collect()
}

async fn results(State(s): State<AppState>) -> Answer {
    let Some(n) = &s.probes.neighbours else {
        return Ok(Json(
            json!({"enabled": false, "running": false, "every_minutes": null, "next_at": null, "at": null,
                              "skipped": null, "on": null, "networks": [], "advice": null}),
        ));
    };
    let running = n.course.running();
    let next_at = n.course.next_at();
    let (at, on, networks, skipped) = {
        let seen = n.seen();
        let (at, scan) = seen.scan.as_ref().map_or((None, None), |(at, scan)| (Some(*at), Some(scan)));
        let networks = scan.map_or(vec![], |scan| shown(scan, &n.live.borrow().satellites));
        (at, scan.and_then(|s| s.on.clone()), networks, seen.skipped.clone())
    };
    let advice = at.and_then(|_| advice::on_2g(&networks, &snapshot(&s).router.radios));
    let skipped = skipped.map(|(at, why)| json!({"at": at, "why": why}));
    Ok(Json(json!({"enabled": true, "running": running, "every_minutes": n.config.every_minutes, "next_at": next_at,
                   "at": at, "skipped": skipped, "on": on, "networks": networks, "advice": advice})))
}

async fn run(State(s): State<AppState>, body: Bytes) -> Result<(StatusCode, Json<Value>), Refusal> {
    if !serde_json::from_slice::<Value>(&body).is_ok_and(|v| v.is_object()) {
        return Err(Refusal::bad("The body must be a JSON object: {}."));
    }
    let conflict = |why: String| Refusal::new(StatusCode::CONFLICT, why);
    let neighbours = s.probes.neighbours.clone();
    let neighbours = neighbours.ok_or_else(|| conflict("There is no Wi-Fi scan in Phoniquiti's settings.".into()))?;
    let slot = neighbours.begin(true).await.map_err(|no| match no {
        No::AlreadyRunning => conflict("A scan is already running.".into()),
        No::Because(why) => conflict(why),
    })?;
    tokio::spawn(async move { neighbours.complete(slot).await });
    Ok((StatusCode::ACCEPTED, Json(json!({"ok": true}))))
}

#[cfg(test)]
mod tests;
