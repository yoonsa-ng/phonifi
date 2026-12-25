//! Measures what really gets through to the device behind the satellite, with
//! `iperf3`: on a schedule, and when somebody presses the button.
//!
//! A test that cannot give an answer is skipped, never failed: it is no
//! verdict on the link. The reason is a sentence for the owner.

mod demo;
pub(crate) mod in_use;
mod iperf;
mod turns;

use crate::api::{self, history, number, readable, Answer, AppState, Params, Refusal};
use crate::config::SpeedtestConfig;
use crate::model::*;
use crate::store::Store;
use axum::body::Bytes;
use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::get;
use axum::Json;
pub(crate) use demo::chance;
pub use demo::seed as seed_demo;
use iperf::{Measured, Trouble};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};
use tokio::process::{Child, Command};
use tokio::sync::watch;
pub use turns::{Turns, Who};

/// The poller needs a moment to learn how the satellite is, and a program
/// that keeps restarting must not test each time.
const FIRST_WAIT_S: i64 = 60;
/// iperf3 also has to connect, and to collect the other end's figures.
const EXTRA_TIME: Duration = Duration::from_secs(5);

/// The speed test as the API sees it.
pub struct SpeedTests {
    config: Option<SpeedtestConfig>,
    store: Arc<Store>,
    live: watch::Receiver<Arc<Snapshot>>,
    means: Means,
    started: Instant,
    course: Mutex<Course>,
    /// Shared with the test of the internet.
    turns: Arc<Turns>,
}

/// How a result comes about.
enum Means {
    Iperf3 {
        command: fn(&SpeedtestConfig) -> Command,
        /// Where the system lists its connections.
        connections: Vec<PathBuf>,
    },
    /// The demo runs no program.
    MadeUp,
}

#[derive(Default)]
struct Course {
    running: bool,
    /// The last test, skipped ones included. Kept here too, so that a full
    /// disk cannot make every test look overdue.
    last: Option<Ts>,
}

/// Why no test started.
#[derive(Debug, PartialEq)]
pub(crate) enum No {
    AlreadyRunning,
    Because(String),
}

/// A test that is under way.
struct Test {
    record: SpeedTest,
    satellite: String,
    /// `None` in the demo.
    child: Option<Child>,
    slot: Slot,
}

/// Held by the one test that may run. Dropping it makes room, whatever
/// happened to the test.
struct Slot(Arc<SpeedTests>);

impl Drop for Slot {
    fn drop(&mut self) {
        // In this order: the next test may begin right after the second line.
        self.0.turns.done(Who::Satellite);
        self.0.course().running = false;
    }
}

impl SpeedTests {
    /// Starts the schedule. `None` in `config`: there is no speed test.
    /// `demo` makes results up instead of running `iperf3`.
    pub fn start(
        config: Option<SpeedtestConfig>,
        store: Arc<Store>,
        live: watch::Receiver<Arc<Snapshot>>,
        demo: bool,
    ) -> Arc<Self> {
        let means = if demo {
            Means::MadeUp
        } else {
            Means::Iperf3 { command: iperf::command, connections: in_use::TABLES.map(PathBuf::from).into() }
        };
        let this = Self::new(config, store, live, means);
        if this.every_s().is_some() {
            tokio::spawn(this.clone().keep_schedule());
        }
        this
    }

    fn new(
        config: Option<SpeedtestConfig>,
        store: Arc<Store>,
        live: watch::Receiver<Arc<Snapshot>>,
        means: Means,
    ) -> Arc<Self> {
        let this = Self {
            config,
            store,
            live,
            means,
            started: Instant::now(),
            course: Default::default(),
            turns: Default::default(),
        };
        if let Some(every_s) = this.every_s() {
            // Anything older makes no difference.
            match this.store.speed_tests(api::now() - every_s) {
                Ok(tests) => this.course().last = tests.last().map(|t| t.at),
                Err(e) => tracing::warn!("could not read the last speed test: {e:#}"),
            }
        }
        Arc::new(this)
    }

    /// A panic elsewhere leaves nothing half done here.
    fn course(&self) -> MutexGuard<'_, Course> {
        self.course.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Only one speed test at a time: whoever has the turn.
    pub fn turns(&self) -> Arc<Turns> {
        self.turns.clone()
    }

    /// `None`: only the button starts a test.
    fn every_s(&self) -> Option<i64> {
        self.config.as_ref().map(|c| i64::from(c.every_minutes) * 60).filter(|s| *s > 0)
    }

    /// When the schedule starts the next test.
    fn next_at(&self) -> Option<Ts> {
        let every_s = self.every_s()?;
        let now = api::now();
        let mut course = self.course();
        // The clock was set back. Waiting for it to catch up could take days.
        course.last = course.last.map(|t| t.min(now));
        Some(due(course.last, now, self.started.elapsed().as_secs() as i64, every_s))
    }

    async fn keep_schedule(self: Arc<Self>) {
        while let Some(next) = self.next_at() {
            let wait = next - api::now();
            if wait > 0 {
                // In short steps: the button puts the next test off, and the
                // clock may be set.
                tokio::time::sleep(Duration::from_secs(wait.min(15) as u64)).await;
                continue;
            }
            match self.begin(false).await {
                Ok(test) => self.complete(test).await,
                Err(No::AlreadyRunning) => tokio::time::sleep(Duration::from_secs(1)).await,
                Err(No::Because(why)) => {
                    tracing::info!("no speed test: {why}");
                    let record = SpeedTest { skipped: Some(why), ..self.blank(false) };
                    self.course().last = Some(record.at);
                    self.save(record).await;
                }
            }
        }
    }

    /// A record without a result.
    fn blank(&self, requested: bool) -> SpeedTest {
        let satellite = self.live.borrow().satellites.first().cloned();
        SpeedTest {
            id: 0,
            at: api::now(),
            satellite: satellite.as_ref().map(|s| s.mac),
            mbps: None,
            retransmits: None,
            seconds: None,
            negotiated_mbps: satellite.and_then(|s| s.backhaul?.tx_mbps),
            skipped: None,
            requested,
        }
    }

    /// Starts a test unless something known beforehand speaks against it.
    async fn begin(self: &Arc<Self>, requested: bool) -> Result<Test, No> {
        let Some(config) = &self.config else {
            return Err(No::Because("There is no speed test in Phoniquiti's settings.".into()));
        };
        let slot = {
            let mut course = self.course();
            if std::mem::replace(&mut course.running, true) {
                return Err(No::AlreadyRunning);
            }
            Slot(self.clone())
        };
        if !self.turns.take(Who::Satellite) {
            // The schedule tries again in a second.
            return Err(if requested { No::Because(Who::Internet.is_testing()) } else { No::AlreadyRunning });
        }
        // The schedule's reasons are read later than the button's.
        let is = if requested { "is" } else { "was" };
        let satellite = ready(&self.live.borrow(), api::now(), is).map_err(No::Because)?;
        let child = match &self.means {
            Means::MadeUp => None,
            Means::Iperf3 { command, connections } => {
                if let Some(why) = in_use::reason(&config.skip_while_in_use, connections, is, "test").await {
                    return Err(No::Because(why));
                }
                // The other end is not tried first: iperf3 counts a visitor
                // who only knocks as a failed test.
                let child = iperf::spawn(command(config));
                Some(child.map_err(|t| No::Because(t.sentence(&satellite, &config.host)))?)
            }
        };
        let record = self.blank(requested);
        self.course().last = Some(record.at);
        Ok(Test { record, satellite, child, slot })
    }

    /// Waits for a test to end, and saves what came of it.
    async fn complete(&self, test: Test) {
        let Test { mut record, satellite, child, slot } = test;
        let Some(config) = &self.config else { return };
        let length = Duration::from_secs(config.seconds.into());
        let result = match child {
            Some(child) => iperf::finish(child, length + EXTRA_TIME).await,
            None => {
                tokio::time::sleep(length).await;
                match ready(&self.live.borrow(), api::now(), "is") {
                    Ok(_) => Ok(demo::made_up(record.negotiated_mbps, config.seconds, record.at)),
                    Err(_) => Err(Trouble::BrokeOff),
                }
            }
        };
        match result {
            Ok(Measured { mbps, retransmits, seconds }) => {
                tracing::info!("speed test: {mbps} Mbps");
                (record.mbps, record.retransmits, record.seconds) = (Some(mbps), retransmits, Some(seconds));
            }
            Err(trouble) => {
                let why = trouble.sentence(&satellite, &config.host);
                tracing::info!("no speed test: {why}");
                record.skipped = Some(why);
            }
        }
        // First saved, then over: whoever sees that no test is running must
        // find its result.
        self.save(record).await;
        drop(slot);
    }

    async fn save(&self, record: SpeedTest) {
        let store = self.store.clone();
        let saved = tokio::task::spawn_blocking(move || store.add_speed_test(&record)).await;
        if let Err(e) = saved.map_err(anyhow::Error::from).and_then(|r| r) {
            tracing::warn!("could not save a speed test: {e:#}");
        }
    }
}

/// When the next scheduled test is due. In the past never: then it is now.
pub(crate) fn due(last: Option<Ts>, now: Ts, up_for_s: i64, every_s: i64) -> Ts {
    let earliest = now + (FIRST_WAIT_S - up_for_s).max(0);
    last.map_or(earliest, |t| (t + every_s).max(earliest))
}

/// The name of the satellite to test. `Err`: why there is nothing to test,
/// with `is` or `was`.
fn ready(live: &Snapshot, now: Ts, is: &str) -> Result<String, String> {
    let f = &live.freshness;
    let first = live.satellites.first();
    // The picture's own `stale` is as old as the picture.
    if f.last_good_poll.is_none_or(|t| (now - t).abs() >= f.stale_after_s) {
        return Err(not_up(first.map_or("the satellite", |s| &s.name), SatState::Unknown, is));
    }
    match first {
        None => Err("The router knows no satellite.".into()),
        Some(s) if s.state != SatState::Up => Err(not_up(&s.name, s.state, is)),
        Some(s) => Ok(s.name.clone()),
    }
}

/// Why a satellite in this state is not tested.
fn not_up(name: &str, state: SatState, is: &str) -> String {
    match state {
        SatState::Up | SatState::Degraded => format!("{name} {is} only partly working."),
        SatState::Hung => format!("{name} {is} not answering."),
        SatState::Down => format!("{name} {is} disconnected."),
        SatState::Unknown => format!("The router {is} not answering, so nobody knows how {name} {is} doing."),
    }
}

// ---------------------------------------------------------------------------
// The API
// ---------------------------------------------------------------------------

/// `GET` and `POST /api/speedtest`.
pub fn routes() -> axum::Router<AppState> {
    axum::Router::new().route("/api/speedtest", get(results).post(run))
}

async fn results(State(s): State<AppState>, params: Params) -> Answer {
    let hours = number(&readable(params)?, "hours", 24, 1..=720)?;
    let Some(config) = &s.speed.config else {
        return Ok(Json(json!({"enabled": false, "running": false, "every_minutes": null,
                              "wired_limit_mbps": null, "next_at": null, "tests": []})));
    };
    // Before the list is read: a test that ends in between is then in the
    // list and still called running, never neither.
    let running = s.speed.course().running;
    let next_at = s.speed.next_at();
    let tests = history(&s, move |store| store.speed_tests(api::now() - hours * 3600)).await?;
    Ok(Json(json!({"enabled": true, "running": running, "every_minutes": config.every_minutes,
                   "wired_limit_mbps": config.wired_limit_mbps, "next_at": next_at, "tests": tests})))
}

async fn run(State(s): State<AppState>, body: Bytes) -> Result<(StatusCode, Json<Value>), Refusal> {
    if !serde_json::from_slice::<Value>(&body).is_ok_and(|v| v.is_object()) {
        return Err(Refusal::bad("The body must be a JSON object: {}."));
    }
    let test = s.speed.begin(true).await.map_err(|no| {
        let why = match no {
            No::AlreadyRunning => "A speed test is already running.".into(),
            No::Because(why) => why,
        };
        Refusal::new(StatusCode::CONFLICT, why)
    })?;
    let speed = s.speed.clone();
    tokio::spawn(async move { speed.complete(test).await });
    Ok((StatusCode::ACCEPTED, Json(json!({"ok": true}))))
}

#[cfg(test)]
mod tests;
