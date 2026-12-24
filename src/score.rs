//! The experience score: 100 minus reasons, each with its points and a
//! sentence, so that the owner can check the sum. The rules:
//!
//! - Link rate, up to 30: nothing off while a satellite links at 75% or more
//!   of the most it could, 30 off at 25% or less, evenly in between. Only the
//!   worst link counts.
//! - Weak signal, up to 10: nothing off at -65 dBm or better, 10 off at -75
//!   or worse, evenly in between. Only the worst satellite counts.
//! - Outages in the last 7 days, up to 40 in all: 5 for each, and 1 for every
//!   full 10 minutes that a satellite was dark in them. An outage that began
//!   earlier counts with its part inside the 7 days. One that the owner asked
//!   for costs nothing. When 40 is not enough, the worst satellite is charged
//!   first and the others share what is left.
//! - Dark right now: 20 off, however many satellites are hung or down, unless
//!   the owner asked for it.
//!
//! That makes 100 at the very most, so the score cannot fall below 0. What is
//! not known costs nothing. Only satellites that are part of the network now
//! count, so an old one that was taken away is forgiven.

use crate::api::{history, snapshot, Answer, AppState};
use crate::model::*;
use axum::extract::State;
use axum::routing::get;
use axum::{Json, Router};
use serde::Serialize;
use serde_json::json;
use std::cmp::Reverse;

const WINDOW_S: i64 = 7 * 86_400;
const OUTAGES_AT_MOST: i64 = 40;
/// From here on the sentence says what everyone is thinking.
const BAD_WEEK: i64 = 20;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Score {
    /// `None` while the state of the network is not known.
    pub score: Option<i64>,
    /// Largest first. Their points are exactly what is missing to 100.
    pub deductions: Vec<Deduction>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Deduction {
    pub points: i64,
    pub kind: Reason,
    /// The satellite it is about. If several are dark, the first of them.
    pub satellite: Mac,
    pub text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    LinkRate,
    Signal,
    Outages,
    DarkNow,
}

/// `GET /api/score`.
pub fn routes() -> Router<AppState> {
    Router::new().route("/api/score", get(score))
}

async fn score(State(s): State<AppState>) -> Answer {
    // In this order: an outage is saved before the snapshot shows it.
    let snapshot = snapshot(&s);
    let now = snapshot.freshness.now;
    let outages = history(&s, move |store| store.outages(now - WINDOW_S)).await?;
    Ok(Json(json!(judge(&snapshot, &outages, now))))
}

/// The whole arithmetic. `outages` may hold more than the last 7 days.
pub fn judge(s: &Snapshot, outages: &[Outage], now: Ts) -> Score {
    let blind = !s.satellites.is_empty() && s.satellites.iter().all(|x| x.state == SatState::Unknown);
    if s.freshness.stale || blind {
        return Score { score: None, deductions: vec![] };
    }
    let mut deductions = past_outages(s, outages, now);
    deductions.extend(dark_now(s, outages, now));
    deductions.extend(link_rate(s));
    deductions.extend(signal(s));
    deductions.retain(|d| d.points > 0);
    deductions.sort_by_key(|d| Reverse(d.points));
    Score { score: Some(100 - deductions.iter().map(|d| d.points).sum::<i64>()), deductions }
}

fn link_rate(s: &Snapshot) -> Option<Deduction> {
    let links = s.satellites.iter().filter_map(|x| {
        let b = x.backhaul.as_ref()?;
        let (rate, ceiling) = (b.tx_mbps?, b.ceiling_mbps.filter(|c| *c > 0)?);
        Some((x, rate, ceiling, f64::from(rate) / f64::from(ceiling)))
    });
    let (x, rate, ceiling, share) = links.min_by(|a, b| a.3.total_cmp(&b.3))?;
    Some(Deduction {
        points: (30.0 * (0.75 - share) / 0.5).clamp(0.0, 30.0).round() as i64,
        kind: Reason::LinkRate,
        satellite: x.mac,
        text: format!("{} links at {} of {} Mbps", x.name, thousands(rate), thousands(ceiling)),
    })
}

fn signal(s: &Snapshot) -> Option<Deduction> {
    let signals = s.satellites.iter().filter_map(|x| Some((x, x.backhaul.as_ref()?.rssi_dbm?)));
    let (x, dbm) = signals.min_by_key(|(_, dbm)| *dbm)?;
    Some(Deduction {
        points: i64::from(-65 - dbm.clamp(-75, -65)),
        kind: Reason::Signal,
        satellite: x.mac,
        text: format!("The signal to {} is {dbm} dBm; -65 or better costs nothing", x.name),
    })
}

/// One line per satellite, the worst first.
fn past_outages(s: &Snapshot, outages: &[Outage], now: Ts) -> Vec<Deduction> {
    let from = now - WINDOW_S;
    let mut all = vec![];
    for x in &s.satellites {
        let own = outages.iter().filter(|o| o.satellite == x.mac && !o.requested);
        let dark: Vec<i64> = own.filter_map(|o| dark_within(o, from, now)).collect();
        let (times, dark_s) = (dark.len() as i64, dark.iter().sum::<i64>());
        all.push((5 * times + dark_s / 600, x, times, dark_s));
    }
    all.sort_by_key(|(cost, ..)| Reverse(*cost));

    let mut left = OUTAGES_AT_MOST;
    let line = |(cost, x, times, dark_s): (i64, &SatelliteView, i64, i64)| {
        let points = cost.min(left);
        left -= points;
        let mut text = match times {
            1 => format!("{} was out once in the last 7 days, for {}", x.name, duration(dark_s)),
            n => format!("{} was out {n} times in the last 7 days, {} in all", x.name, duration(dark_s)),
        };
        if cost >= BAD_WEEK {
            text += ": not its best week";
        }
        if points < cost {
            text += &format!(" (all outages together cost {OUTAGES_AT_MOST} at most)");
        }
        Deduction { points, kind: Reason::Outages, satellite: x.mac, text }
    };
    all.into_iter().map(line).collect()
}

/// Seconds dark since `from`, or `None` if it was over by then.
fn dark_within(o: &Outage, from: Ts, now: Ts) -> Option<i64> {
    if o.ended_at.is_some_and(|end| end <= from) {
        return None;
    }
    // `dark_s` leaves out short returns. When those were is not saved, so an
    // outage across the edge counts as dark for all of its part inside.
    let inside = o.ended_at.unwrap_or(now) - o.started_at.max(from);
    Some(o.dark_s.min(inside).max(0))
}

fn dark_now(s: &Snapshot, outages: &[Outage], now: Ts) -> Option<Deduction> {
    let asked_for = |mac| outages.iter().any(|o| o.satellite == mac && o.ended_at.is_none() && o.requested);
    let dark: Vec<_> = s.satellites.iter().filter(|x| x.state.is_dark() && !asked_for(x.mac)).collect();
    let words = |x: &&SatelliteView| match x.since {
        Some(t) => format!("{} has been {} for {}", x.name, x.state.as_str(), duration(now - t)),
        None => format!("{} is {} right now", x.name, x.state.as_str()),
    };
    Some(Deduction {
        points: 20,
        kind: Reason::DarkNow,
        satellite: dark.first()?.mac,
        text: dark.iter().map(words).collect::<Vec<_>>().join(" and "),
    })
}

/// In the page's words, see `fmt.duration` in `core.js`.
fn duration(seconds: i64) -> String {
    let s = seconds.max(0);
    let (minutes, hours) = (s / 60, s / 3600);
    match s {
        0..60 => format!("{s} s"),
        60..3600 => format!("{minutes} min"),
        3600..172_800 if minutes % 60 > 0 => format!("{hours} h {} min", minutes % 60),
        3600..172_800 => format!("{hours} h"),
        _ => format!("{} days", hours / 24),
    }
}

/// `2,402`
fn thousands(n: u32) -> String {
    if n < 1000 {
        return n.to_string();
    }
    format!("{},{:03}", thousands(n / 1000), n % 1000)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_read_as_on_the_page() {
        let all = [0, 59, 60, 3599, 3600, 3660, 7500, 172_799, 172_800, 604_800].map(duration);
        let page =
            ["0 s", "59 s", "1 min", "59 min", "1 h", "1 h 1 min", "2 h 5 min", "47 h 59 min", "2 days", "7 days"];
        assert_eq!(all, page);
        assert_eq!([0, 999, 1000, 2402, 1_020_003].map(thousands), ["0", "999", "1,000", "2,402", "1,020,003"]);
    }
}
