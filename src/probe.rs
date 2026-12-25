//! Two jobs that the dashboard's own service must not do, because they need
//! what it is not allowed: the internet, and orders for a Wi-Fi card. Each has
//! a helper: this same program, started by systemd in a cage of its own.
//!
//! ```text
//! dashboard ──request file──> systemd ──stdin──> phoniquiti probe <job>
//!     ▲                                                  │ stdout
//!     └──────────────result file─────────────────────────┘
//! ```
//!
//! systemd opens both files, so a helper needs no folder: it reads one request,
//! writes one answer, and sees no settings, no history and no key. The
//! dashboard in turn can write only the request. It believes nothing it reads.

pub mod mail;
pub mod scan;
pub mod speed;

use crate::api;
use crate::config::Config;
use crate::internet::InternetWatch;
use crate::linespeed::LineSpeed;
use crate::model::{Snapshot, Ts};
use crate::neighbours::Neighbours;
use crate::speedtest::{due, SpeedTests};
use crate::store::Store;
use anyhow::{bail, Context};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::io::{Read, Write};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};
use tokio::sync::watch;

/// A request is a few words.
const MAX_REQUEST: u64 = 1024;

/// What a helper can be asked to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum Job {
    InternetSpeed,
    Neighbours,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request<A> {
    /// Comes back in the answer, so that an old one is not taken for the new.
    pub id: u64,
    pub ask: A,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Reply<T> {
    pub id: u64,
    pub at: Ts,
    pub result: T,
}

// ---------------------------------------------------------------------------
// The helper's side
// ---------------------------------------------------------------------------

/// Reads a request from stdin, does the job, and writes the answer to stdout.
pub fn run(job: Job) -> anyhow::Result<()> {
    match job {
        Job::InternetSpeed => answer(speed::measure),
        Job::Neighbours => answer(scan::look),
    }
}

fn answer<A: DeserializeOwned, T: Serialize>(work: impl FnOnce(A) -> T) -> anyhow::Result<()> {
    not_roots()?;
    let Request { id, ask } = read_request(std::io::stdin().lock())?;
    let reply = Reply { id, at: api::now(), result: work(ask) };
    // In one go: the dashboard may be reading already.
    let text = serde_json::to_vec(&reply)?;
    let mut out = std::io::stdout().lock();
    out.write_all(&text).and_then(|()| out.flush()).context("cannot write the answer")
}

/// What it was given is never repeated, not even in an error.
fn read_request<A: DeserializeOwned>(from: impl Read) -> anyhow::Result<Request<A>> {
    let mut text = Vec::new();
    from.take(MAX_REQUEST + 1).read_to_end(&mut text).context("cannot read the request")?;
    if text.len() as u64 > MAX_REQUEST {
        bail!("the request is too long");
    }
    serde_json::from_slice(&text).map_err(|_| anyhow::anyhow!("the request makes no sense"))
}

/// systemd opens the request as root, from a folder in which the dashboard can
/// do as it likes, such as put a link to somebody else's file. Root's files are
/// not even read: root never writes a request.
#[cfg(unix)]
fn not_roots() -> anyhow::Result<()> {
    use std::os::{fd::AsFd, unix::fs::MetadataExt};
    let given = std::fs::File::from(std::io::stdin().as_fd().try_clone_to_owned()?).metadata()?;
    if given.is_file() && given.uid() == 0 {
        bail!("the request does not come from Phoniquiti");
    }
    Ok(())
}

#[cfg(not(unix))]
fn not_roots() -> anyhow::Result<()> {
    Ok(())
}

// ---------------------------------------------------------------------------
// The dashboard's side
// ---------------------------------------------------------------------------

/// What the API sees of both. `None`: not in the settings.
#[derive(Clone, Default)]
pub struct Probes {
    pub speed: Option<Arc<LineSpeed>>,
    pub neighbours: Option<Arc<Neighbours>>,
}

impl Probes {
    /// Starts the schedules of what the settings name. `demo` makes results up.
    pub fn start(
        config: &Config,
        store: &Arc<Store>,
        live: &watch::Receiver<Arc<Snapshot>>,
        satellite: &Arc<SpeedTests>,
        internet: &Arc<InternetWatch>,
        demo: bool,
    ) -> Self {
        let speed = config.internet_speed.clone().map(|c| {
            LineSpeed::start(c, store.clone(), internet.clone(), satellite.turns(), (!demo).then(mail::Mail::for_speed))
        });
        let neighbours = config
            .neighbours
            .clone()
            .map(|c| Neighbours::start(c, live.clone(), (!demo).then(mail::Mail::for_neighbours)));
        Self { speed, neighbours }
    }
}

/// When a job ran last, when it is due, and whether it runs now.
pub(crate) struct Course {
    every_s: Option<i64>,
    started: Instant,
    now: Mutex<Now>,
}

#[derive(Default)]
struct Now {
    running: bool,
    /// The last try, and how long to wait after it.
    last: Option<(Ts, i64)>,
}

/// Held by the one run there may be. Dropping it makes room.
pub(crate) struct Slot(Arc<Course>);

impl Drop for Slot {
    fn drop(&mut self) {
        self.0.now().running = false;
    }
}

impl Course {
    /// `every_s` of 0: only when somebody asks.
    pub fn new(every_s: i64) -> Arc<Self> {
        let every_s = Some(every_s).filter(|s| *s > 0);
        Arc::new(Self { every_s, started: Instant::now(), now: Mutex::default() })
    }

    /// A panic elsewhere leaves nothing half done here.
    fn now(&self) -> MutexGuard<'_, Now> {
        self.now.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn running(&self) -> bool {
        self.now().running
    }

    /// `None`: it is running already.
    pub fn begin(self: &Arc<Self>) -> Option<Slot> {
        (!std::mem::replace(&mut self.now().running, true)).then(|| Slot(self.clone()))
    }

    /// It ran, or could not. After a failure the next try comes within
    /// `again_s`, if the schedule would take longer.
    pub fn ran(&self, at: Ts, again_s: Option<i64>) {
        let Some(every_s) = self.every_s else { return };
        self.now().last = Some((at, again_s.map_or(every_s, |s| s.min(every_s))));
    }

    /// When the schedule runs it next.
    pub fn next_at(&self) -> Option<Ts> {
        let every_s = self.every_s?;
        let now = api::now();
        let mut course = self.now();
        // The clock was set back. Waiting for it to catch up could take days.
        course.last = course.last.map(|(at, wait_s)| (at.min(now), wait_s));
        let wait_s = course.last.map_or(every_s, |l| l.1);
        Some(due(course.last.map(|l| l.0), now, self.started.elapsed().as_secs() as i64, wait_s))
    }

    /// Returns when the next run is due. `false`: there is no schedule.
    pub async fn until_due(&self) -> bool {
        while let Some(next) = self.next_at() {
            let wait = next - api::now();
            if wait <= 0 {
                return true;
            }
            // In short steps: the button puts the next one off, and the clock
            // may be set.
            tokio::time::sleep(Duration::from_secs(wait.min(15) as u64)).await;
        }
        false
    }

    /// As if it had been running for a while.
    #[cfg(test)]
    pub fn long_up(every_s: i64) -> Option<Arc<Self>> {
        let started = Instant::now().checked_sub(Duration::from_secs(100))?;
        Some(Arc::new(Self { every_s: Some(every_s), started, now: Mutex::default() }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests() {
        let read = |text: &str| read_request::<speed::Ask>(text.as_bytes()).map(|r| (r.id, r.ask.seconds));
        assert_eq!(read(r#"{"id": 7, "ask": {"seconds": 5}}"#).unwrap(), (7, 5));
        let long = format!(r#"{{"id": 7, "ask": {{"seconds": 5}}}}{}"#, " ".repeat(2000));
        for bad in [
            "",
            "{",
            "null",
            "[]",
            r#"{"id": 7}"#,
            r#"{"id": -7, "ask": {"seconds": 5}}"#,
            r#"{"id": 7, "ask": {"seconds": 5, "host": "example.com"}}"#,
            r#"{"id": 7, "ask": {"seconds": 5}} {}"#,
            "root:secret-of-another-file:0:0\n",
            &long,
        ] {
            let why = format!("{:#}", read(bad).unwrap_err());
            assert!(why.contains("request") && !why.contains("secret"), "{bad}: {why}");
        }
    }

    #[test]
    fn a_failed_run_is_tried_again_sooner() {
        let near = |a: Option<Ts>, b: Ts| assert!(a.is_some_and(|a| (a - b).abs() <= 2), "{a:?} is not {b}");
        let c = Course::new(12 * 3600);
        let now = api::now();
        near(c.next_at(), now + 60);
        c.ran(now - 600, None);
        near(c.next_at(), now + 12 * 3600 - 600);
        c.ran(now - 600, Some(3600));
        near(c.next_at(), now + 3000);
        // Never later than the schedule says.
        let c = Course::new(1800);
        c.ran(now - 600, Some(3600));
        near(c.next_at(), now + 1200);
        // Saved before the clock was set back.
        c.ran(now + 400_000, None);
        near(c.next_at(), now + 1800);
        let button = Course::new(0);
        button.ran(now, None);
        assert_eq!(button.next_at(), None);
    }

    #[test]
    fn one_at_a_time() {
        let c = Course::new(0);
        let slot = c.begin().unwrap();
        assert!(c.running() && c.begin().is_none());
        drop(slot);
        assert!(!c.running() && c.begin().is_some());
    }
}
