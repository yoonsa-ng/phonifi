//! Asks every few seconds whether the internet answers, so that a slow or
//! broken line can be told from a satellite that hangs.
//!
//! It opens a connection to two well-known servers and closes it again.
//! Nothing is sent and nothing is asked. If neither answers twice in a row,
//! the internet is out, and what the router says at that moment tells why.

use crate::api::{self, history, number, readable, step_for, Answer, AppState, Params};
use crate::config::InternetConfig;
use crate::history::History;
use crate::model::*;
use crate::poll::{words, Stat};
use crate::store::Store;
use axum::extract::State;
use axum::routing::get;
use axum::Json;
use serde::Serialize;
use serde_json::json;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};
use tokio::net::TcpStream;
use tokio::sync::watch;
use tokio::time::{timeout, MissedTickBehavior};

/// Longer than this is no answer.
const LIMIT: Duration = Duration::from_secs(2);
/// Failed rounds in a row that make an outage. One can be a lost packet.
const ROUNDS: u32 = 2;
/// The event about an outage waits this long: the poller needs a while to
/// notice that the router is gone, and only then the reason is right.
pub(crate) const TELL_AFTER_S: i64 = 60;
/// A verdict older than this many rounds is none.
const OLD_ROUNDS: i64 = 6;
/// Phoniquiti was off for longer than this: an outage it left open is not
/// taken to have lasted all the while.
const AWAY_S: i64 = 600;

/// Answers for the demo: how many milliseconds it took, if it did.
pub type MadeUp = Box<dyn Fn(Ts) -> Option<f32> + Send + Sync>;

/// The check as the API sees it.
pub struct InternetWatch {
    config: Option<InternetConfig>,
    /// The last verdict, and when it was given.
    verdict: Mutex<Option<(Ts, InternetView)>>,
}

impl InternetWatch {
    /// Starts asking. `None` in `config`: nobody asks. `made_up` replaces the
    /// internet.
    pub fn start(
        config: Option<InternetConfig>,
        store: Arc<Store>,
        live: watch::Receiver<Arc<Snapshot>>,
        made_up: Option<MadeUp>,
    ) -> Arc<Self> {
        let this = Arc::new(Self { config, verdict: Mutex::default() });
        if let Some(config) = this.config.clone() {
            tokio::spawn(this.clone().keep_asking(config, store, live, made_up));
        }
        this
    }

    /// Whether anybody is asked at all.
    pub fn is_on(&self) -> bool {
        self.config.is_some()
    }

    /// What the page shows. `None`: nobody knows.
    pub fn view(&self, now: Ts) -> Option<InternetView> {
        let every_s = self.config.as_ref()?.every_s as i64;
        let verdict = self.verdict.lock().unwrap_or_else(PoisonError::into_inner).clone();
        verdict.filter(|(at, _)| (now - at).abs() <= OLD_ROUNDS * every_s).map(|(_, view)| view)
    }

    async fn keep_asking(
        self: Arc<Self>,
        config: InternetConfig,
        store: Arc<Store>,
        live: watch::Receiver<Arc<Snapshot>>,
        made_up: Option<MadeUp>,
    ) {
        let mut tick = tokio::time::interval(Duration::from_secs(config.every_s));
        tick.set_missed_tick_behavior(MissedTickBehavior::Skip);
        let mut book = Book::load(&store, api::now(), config.every_s as i64);
        loop {
            tick.tick().await;
            let ms = match &made_up {
                Some(answer) => answer(api::now()),
                None => ask(&config.check).await,
            };
            let now = api::now();
            let fault = fault(&live.borrow(), now);
            let store = store.clone();
            // SQLite blocks.
            let work = tokio::task::spawn_blocking(move || {
                let view = book.round(now, ms, fault, store.as_ref());
                (book, view)
            });
            match work.await {
                Ok((back, view)) => {
                    book = back;
                    *self.verdict.lock().unwrap_or_else(PoisonError::into_inner) = view.map(|v| (now, v));
                }
                Err(e) => {
                    tracing::error!("the internet check stopped: {e}");
                    return;
                }
            }
        }
    }
}

/// The time the fastest answer took, in milliseconds. `None`: none came.
async fn ask(addresses: &[SocketAddr]) -> Option<f32> {
    let tries: Vec<_> = addresses
        .iter()
        .map(|&address| {
            tokio::spawn(async move {
                let started = Instant::now();
                let answer = timeout(LIMIT, TcpStream::connect(address)).await;
                matches!(answer, Ok(Ok(_))).then(|| started.elapsed().as_secs_f32() * 1000.0)
            })
        })
        .collect();
    let mut best: Option<f32> = None;
    for t in tries {
        if let Ok(Some(ms)) = t.await {
            best = Some(best.map_or(ms, |b| b.min(ms)));
        }
    }
    best
}

/// Where it is broken, if it is.
fn fault(live: &Snapshot, now: Ts) -> Fault {
    let f = &live.freshness;
    let old = f.last_good_poll.is_none_or(|t| (now - t).abs() >= f.stale_after_s);
    if old || !live.router.reachable {
        Fault::Router
    } else if live.router.ports.iter().any(|p| p.internet && p.link_mbps.is_none()) {
        Fault::Cable
    } else {
        Fault::Provider
    }
}

fn rank(fault: Fault) -> u8 {
    match fault {
        Fault::Provider => 0,
        Fault::Cable => 1,
        Fault::Router => 2,
    }
}

pub(crate) fn went_out(fault: Fault) -> &'static str {
    match fault {
        Fault::Router => "The internet went out: the router did not answer",
        Fault::Cable => "The internet went out: no signal on the cable to the modem",
        Fault::Provider => "The internet went out beyond the router: the modem or the provider",
    }
}

/// Turns rounds into minutes, outages and events.
struct Book {
    every_s: i64,
    /// It has answered before. Without that, silence can also mean that this
    /// computer is not allowed to ask.
    proven: bool,
    warned: bool,
    failed: u32,
    first_failed: Ts,
    outage: Option<InternetOutage>,
    told: bool,
    since: Option<Ts>,
    minute: Minute,
}

#[derive(Default)]
struct Minute {
    ts: Ts,
    tries: u32,
    failed: u32,
    ms: Stat,
}

impl Book {
    /// Carries on after a restart.
    fn load(store: &Store, now: Ts, every_s: i64) -> Self {
        let read = || -> anyhow::Result<_> {
            let last = store.internet_minutes(now - 86_400, now + 60)?;
            let mut outage = store.internet_outages(now)?.into_iter().find(|o| o.ended_at.is_none());
            // Nobody saw it end while Phoniquiti was off.
            let seen_until = last.last().map(|m| m.ts + 60);
            if let Some(o) = &mut outage {
                let until = seen_until.unwrap_or(o.started_at).max(o.started_at);
                if now - until > AWAY_S {
                    o.ended_at = Some(until);
                    store.save_internet_outage(o)?;
                }
            }
            Ok((outage.filter(|o| o.ended_at.is_none()), last.iter().any(|m| m.failed < m.tries)))
        };
        let (outage, proven) = read().unwrap_or_else(|e| {
            tracing::warn!("could not read the last internet checks: {e:#}");
            (None, false)
        });
        Self {
            every_s,
            proven: proven || outage.is_some(),
            warned: false,
            failed: 0,
            first_failed: now,
            told: true,
            since: outage.as_ref().map(|o| o.started_at),
            outage,
            minute: Minute::default(),
        }
    }

    /// One round: `ms` is how long the answer took, and `fault` what would be
    /// to blame for none. `None`: no verdict yet.
    fn round(&mut self, now: Ts, ms: Option<f32>, fault: Fault, history: &dyn History) -> Option<InternetView> {
        self.proven |= ms.is_some();
        if !self.proven {
            self.failed = self.failed.saturating_add(1);
            if !self.warned && i64::from(self.failed) * self.every_s >= 60 {
                self.warned = true;
                tracing::warn!(
                    "The internet has not answered once. If it works otherwise, this computer keeps Phoniquiti from \
                     asking: see IPAddressAllow in phoniquiti.service."
                );
            }
            return None;
        }
        self.count(now, ms, history);
        if ms.is_some() {
            self.failed = 0;
            if let Some(o) = self.outage.take() {
                self.end(now, o, history);
            }
        } else {
            self.failed = self.failed.saturating_add(1);
            if self.failed == 1 {
                self.first_failed = now;
            }
            self.go_on(now, fault, history);
        }
        let fault = self.outage.as_ref().map(|o| o.fault);
        Some(InternetView { answers: fault.is_none(), ms, since: self.since, fault })
    }

    fn end(&mut self, now: Ts, mut o: InternetOutage, history: &dyn History) {
        self.tell(&o, history);
        o.ended_at = Some(now);
        save(&mut o, history);
        let text = format!("The internet is back after {}", words::duration(now - o.started_at));
        event(now, EventKind::InternetBack, text, history);
        self.since = Some(now);
    }

    /// No answer, once more.
    fn go_on(&mut self, now: Ts, fault: Fault, history: &dyn History) {
        match &mut self.outage {
            Some(o) if rank(fault) > rank(o.fault) => {
                o.fault = fault;
                save(o, history);
            }
            None if self.failed >= ROUNDS => {
                let mut o = InternetOutage { id: 0, started_at: self.first_failed, ended_at: None, fault };
                save(&mut o, history);
                self.since = Some(o.started_at);
                self.told = false;
                self.outage = Some(o);
            }
            _ => {}
        }
        if let Some(o) = self.outage.clone().filter(|o| now - o.started_at >= TELL_AFTER_S) {
            self.tell(&o, history);
        }
    }

    fn tell(&mut self, o: &InternetOutage, history: &dyn History) {
        if !std::mem::replace(&mut self.told, true) {
            event(o.started_at, EventKind::InternetOut, went_out(o.fault).into(), history);
        }
    }

    fn count(&mut self, now: Ts, ms: Option<f32>, history: &dyn History) {
        let ts = now.div_euclid(60) * 60;
        if self.minute.ts != ts {
            let m = std::mem::replace(&mut self.minute, Minute { ts, ..Minute::default() });
            if m.tries > 0 {
                let m = InternetMinute { ts: m.ts, tries: m.tries, failed: m.failed, ms: m.ms.result() };
                if let Err(e) = history.record_internet_minute(&m) {
                    tracing::warn!("could not save a minute of internet checks: {e:#}");
                }
            }
        }
        self.minute.tries += 1;
        self.minute.failed += u32::from(ms.is_none());
        self.minute.ms.add(ms);
    }
}

fn save(o: &mut InternetOutage, history: &dyn History) {
    match history.save_internet_outage(o) {
        Ok(id) => o.id = id,
        Err(e) => tracing::warn!("could not save an internet outage: {e:#}"),
    }
}

fn event(at: Ts, kind: EventKind, text: String, history: &dyn History) {
    if let Err(e) = history.record_event(&Event { at, kind, mac: None, text }) {
        tracing::warn!("could not save an event: {e:#}");
    }
}

// ---------------------------------------------------------------------------
// The API
// ---------------------------------------------------------------------------

/// `GET /api/internet`.
pub fn routes() -> axum::Router<AppState> {
    axum::Router::new().route("/api/internet", get(past))
}

#[derive(Debug, Default, PartialEq, Serialize)]
struct Summary {
    /// How long somebody watched, and how much of it the internet was out.
    watched_s: i64,
    out_s: i64,
    /// Average time an answer took.
    ms: Option<f32>,
}

async fn past(State(s): State<AppState>, params: Params) -> Answer {
    let hours = number(&readable(params)?, "hours", 24, 1..=720)?;
    let now = api::now();
    let to = (now.div_euclid(60) + 1) * 60;
    let from = to - hours * 3600;
    let Some(config) = &s.internet.config else {
        return Ok(Json(json!({"enabled": false, "checks": [], "every_s": null, "from": from, "to": to, "step_s": 60,
                              "points": [], "outages": [], "summary": Summary::default()})));
    };
    let (minutes, outages) =
        history(&s, move |store| Ok((store.internet_minutes(from, to)?, store.internet_outages(from)?))).await?;
    let summary = summary(&minutes, &outages, from, now);
    let outages: Vec<_> = outages.into_iter().map(|o| around(o, &minutes)).collect();
    let (step_s, points) = merge(minutes);
    let checks: Vec<String> = config.check.iter().map(|a| a.ip().to_string()).collect();
    Ok(Json(json!({"enabled": true, "checks": checks, "every_s": config.every_s, "from": from, "to": to,
                   "step_s": step_s, "points": points, "outages": outages, "summary": summary})))
}

/// An outage, and how fast the internet answered around it.
#[derive(Debug, PartialEq, Serialize)]
struct Around {
    #[serde(flatten)]
    outage: InternetOutage,
    ms_before: Option<f32>,
    ms_after: Option<f32>,
}

/// The averages of the full minutes in the five before and after it.
fn around(outage: InternetOutage, minutes: &[InternetMinute]) -> Around {
    let average = |from: Ts, to: Ts| {
        let first = minutes.partition_point(|m| m.ts < from);
        let near = minutes[first..].iter().take_while(|m| m.ts + 60 <= to);
        api::blend(near.map(answers)).map(|v| v.avg)
    };
    Around {
        ms_before: average(outage.started_at - 300, outage.started_at),
        ms_after: outage.ended_at.and_then(|t| average(t, t + 360)),
        outage,
    }
}

fn answers(m: &InternetMinute) -> (Option<MinAvgMax>, u32) {
    (m.ms, m.tries.saturating_sub(m.failed))
}

fn summary(minutes: &[InternetMinute], outages: &[InternetOutage], from: Ts, now: Ts) -> Summary {
    let out = |o: &InternetOutage| (o.ended_at.unwrap_or(now).min(now) - o.started_at.max(from)).max(0);
    Summary {
        watched_s: minutes.len() as i64 * 60,
        out_s: outages.iter().map(out).sum(),
        ms: api::blend(minutes.iter().map(answers)).map(|v| v.avg),
    }
}

fn merge(minutes: Vec<InternetMinute>) -> (i64, Vec<InternetMinute>) {
    let step = step_for(&minutes, 60, |m| m.ts);
    let points = minutes.chunk_by(|a, b| a.ts.div_euclid(step) == b.ts.div_euclid(step)).map(|g| InternetMinute {
        ts: g[0].ts.div_euclid(step) * step,
        tries: g.iter().map(|m| m.tries).sum(),
        failed: g.iter().map(|m| m.failed).sum(),
        ms: api::blend(g.iter().map(answers)),
    });
    (step, points.collect())
}

#[cfg(test)]
mod tests;
