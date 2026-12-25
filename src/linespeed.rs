//! Measures how fast the internet is, on a schedule and when somebody presses
//! the button. The measuring itself is the helper's job, see `src/probe.rs`:
//! this service may not even look at the internet.
//!
//! As with the satellite's speed test, a test without an answer is skipped,
//! not failed, and the reason is a sentence for the owner.

mod demo;

use crate::api::{self, history, number, readable, Answer, AppState, Params, Refusal};
use crate::config::InternetSpeedConfig;
use crate::internet::InternetWatch;
use crate::model::*;
use crate::probe::mail::{Lost, Mail};
use crate::probe::speed::{Ask, Speeds, Trouble};
use crate::probe::{Course, Reply, Slot};
use crate::speedtest::{in_use, No, Turns, Who};
use crate::store::Store;
use axum::body::Bytes;
use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::get;
use axum::Json;
pub use demo::seed as seed_demo;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

/// After a test without a result, the schedule does not wait half a day.
const AGAIN_S: i64 = 3600;
/// Beside the two ways themselves. Together they are longer than systemd lets
/// the helper run, see `TimeoutStartSec` in its service: so there is never an
/// old test on its way when a new one is asked for.
const EXTRA_TIME: Duration = Duration::from_secs(85);
/// No line at home is faster than this, in Mbit/s.
const MOST: f32 = 100_000.0;
const JOB: &str = "the internet speed test";

pub struct LineSpeed {
    config: InternetSpeedConfig,
    store: Arc<Store>,
    internet: Arc<InternetWatch>,
    turns: Arc<Turns>,
    /// `None`: the demo makes its results up.
    helper: Option<Mail>,
    /// Where the system lists its connections.
    connections: Vec<PathBuf>,
    course: Arc<Course>,
}

/// A test that is under way.
struct Test {
    record: InternetSpeed,
    /// Given back first: the next test may begin once the slot is free.
    _turn: Turn,
    _slot: Slot,
}

struct Turn(Arc<Turns>);

impl Drop for Turn {
    fn drop(&mut self) {
        self.0.done(Who::Internet);
    }
}

impl LineSpeed {
    /// Starts the schedule.
    pub fn start(
        config: InternetSpeedConfig,
        store: Arc<Store>,
        internet: Arc<InternetWatch>,
        turns: Arc<Turns>,
        helper: Option<Mail>,
    ) -> Arc<Self> {
        let this = Self::new(config, store, internet, turns, helper, in_use::TABLES.map(PathBuf::from).into());
        tokio::spawn(this.clone().keep_schedule());
        this
    }

    fn new(
        config: InternetSpeedConfig,
        store: Arc<Store>,
        internet: Arc<InternetWatch>,
        turns: Arc<Turns>,
        helper: Option<Mail>,
        connections: Vec<PathBuf>,
    ) -> Arc<Self> {
        let every_s = i64::from(config.every_hours) * 3600;
        let course = Course::new(every_s);
        // Anything older makes no difference.
        match store.internet_speeds(api::now() - every_s) {
            Ok(tests) => {
                if let Some(t) = tests.last() {
                    course.ran(t.at, t.skipped.as_ref().map(|_| AGAIN_S));
                }
            }
            Err(e) => tracing::warn!("could not read the last internet speed test: {e:#}"),
        }
        Arc::new(Self { config, store, internet, turns, helper, connections, course })
    }

    async fn keep_schedule(self: Arc<Self>) {
        while self.course.until_due().await {
            match self.begin(false).await {
                Ok(test) => self.complete(test).await,
                Err(No::AlreadyRunning) => tokio::time::sleep(Duration::from_secs(1)).await,
                Err(No::Because(why)) => self.skip(self.blank(false), why).await,
            }
        }
    }

    /// A record without a result.
    fn blank(&self, requested: bool) -> InternetSpeed {
        InternetSpeed {
            id: 0,
            at: api::now(),
            down_mbps: None,
            up_mbps: None,
            ms: None,
            bytes: None,
            skipped: None,
            requested,
        }
    }

    /// Starts a test unless something known beforehand speaks against it.
    async fn begin(self: &Arc<Self>, requested: bool) -> Result<Test, No> {
        let slot = self.course.begin().ok_or(No::AlreadyRunning)?;
        if !self.turns.take(Who::Internet) {
            // The schedule tries again in a second.
            return Err(if requested { No::Because(Who::Satellite.is_testing()) } else { No::AlreadyRunning });
        }
        let turn = Turn(self.turns.clone());
        // The schedule's reasons are read later than the button's.
        let is = if requested { "is" } else { "was" };
        if self.internet.view(api::now()).is_some_and(|i| !i.answers) {
            return Err(No::Because(format!("The internet {is} out.")));
        }
        if self.helper.is_some() {
            if let Some(why) = in_use::reason(&self.config.skip_while_in_use, &self.connections, is, "test").await {
                return Err(No::Because(why));
            }
        }
        let record = self.blank(requested);
        self.course.ran(record.at, None);
        Ok(Test { record, _slot: slot, _turn: turn })
    }

    /// Waits for a test to end, and saves what came of it.
    async fn complete(&self, test: Test) {
        let mut record = test.record.clone();
        match self.measure().await {
            Ok(Speeds { down_mbps, up_mbps, ms, bytes }) => {
                tracing::info!("internet speed test: {down_mbps} Mbps down, {up_mbps} up");
                (record.down_mbps, record.up_mbps) = (Some(down_mbps), Some(up_mbps));
                (record.ms, record.bytes) = (ms, Some(bytes));
                self.save(record).await;
            }
            Err(why) => self.skip(record, why).await,
        }
        // First saved, then over: whoever sees that no test is running must
        // find its result.
        drop(test);
    }

    /// Or why there is no result.
    async fn measure(&self) -> Result<Speeds, String> {
        let seconds = self.config.seconds;
        let both = Duration::from_secs(2 * u64::from(seconds));
        let Some(helper) = &self.helper else {
            tokio::time::sleep(both).await;
            return Ok(demo::made_up(api::now(), seconds));
        };
        let reply: Result<Reply<Result<Speeds, Trouble>>, Lost> = helper.send(Ask { seconds }, both + EXTRA_TIME).await;
        let speeds = reply.map_err(|lost| lost.sentence(JOB))?.result.map_err(sentence)?;
        fit(speeds).ok_or_else(|| Lost::Nonsense.sentence(JOB))
    }

    async fn skip(&self, record: InternetSpeed, why: String) {
        tracing::info!("no internet speed test: {why}");
        self.course.ran(record.at, Some(AGAIN_S));
        self.save(InternetSpeed { skipped: Some(why), ..record }).await;
    }

    async fn save(&self, record: InternetSpeed) {
        let store = self.store.clone();
        let saved = tokio::task::spawn_blocking(move || store.add_internet_speed(&record)).await;
        if let Err(e) = saved.map_err(anyhow::Error::from).and_then(|r| r) {
            tracing::warn!("could not save an internet speed test: {e:#}");
        }
    }
}

/// The helper has talked to the internet. Only what can be true is believed.
fn fit(s: Speeds) -> Option<Speeds> {
    let speed = |v: f32| v.is_finite() && v > 0.0 && v <= MOST;
    let time = s.ms.is_none_or(|ms| (0.0..=10_000.0).contains(&ms));
    (speed(s.down_mbps) && speed(s.up_mbps) && time && s.bytes <= 1 << 40).then_some(s)
}

fn sentence(trouble: Trouble) -> String {
    match trouble {
        Trouble::NoProgram => "curl is missing on the machine Phoniquiti runs on, or too old.",
        Trouble::NoAnswer => "Cloudflare's speed test did not answer.",
        Trouble::Refused => "Cloudflare's speed test refused. It does that after several tests within an hour.",
        Trouble::BrokeOff => "The connection broke off during the test.",
        Trouble::BadRequest => "The helper for the internet speed test is from another version of Phoniquiti.",
    }
    .into()
}

// ---------------------------------------------------------------------------
// The API
// ---------------------------------------------------------------------------

/// `GET` and `POST /api/internet-speed`.
pub fn routes() -> axum::Router<AppState> {
    axum::Router::new().route("/api/internet-speed", get(results).post(run))
}

async fn results(State(s): State<AppState>, params: Params) -> Answer {
    let hours = number(&readable(params)?, "hours", 24, 1..=720)?;
    let Some(speed) = &s.probes.speed else {
        return Ok(Json(json!({"enabled": false, "running": false, "every_hours": null, "seconds": null,
                              "wired_limit_mbps": null, "next_at": null, "tests": []})));
    };
    // Before the list is read, as in `/api/speedtest`.
    let running = speed.course.running();
    let next_at = speed.course.next_at();
    let tests = history(&s, move |store| store.internet_speeds(api::now() - hours * 3600)).await?;
    let c = &speed.config;
    Ok(Json(json!({"enabled": true, "running": running, "every_hours": c.every_hours, "seconds": c.seconds,
                   "wired_limit_mbps": c.wired_limit_mbps, "next_at": next_at, "tests": tests})))
}

async fn run(State(s): State<AppState>, body: Bytes) -> Result<(StatusCode, Json<Value>), Refusal> {
    if !serde_json::from_slice::<Value>(&body).is_ok_and(|v| v.is_object()) {
        return Err(Refusal::bad("The body must be a JSON object: {}."));
    }
    let conflict = |why: String| Refusal::new(StatusCode::CONFLICT, why);
    let speed = s.probes.speed.clone();
    let speed = speed.ok_or_else(|| conflict("There is no internet speed test in Phoniquiti's settings.".into()))?;
    let test = speed.begin(true).await.map_err(|no| match no {
        No::AlreadyRunning => conflict("An internet speed test is already running.".into()),
        No::Because(why) => conflict(why),
    })?;
    tokio::spawn(async move { speed.complete(test).await });
    Ok((StatusCode::ACCEPTED, Json(json!({"ok": true}))))
}

#[cfg(test)]
mod tests;
