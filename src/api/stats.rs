//! `GET /api/usage/history`: how much moved, hour by hour or day by day.

use super::past::called;
use super::{history, now, number, readable, Answer, AppState, Params};
use crate::model::*;
use axum::extract::State;
use axum::routing::get;
use axum::{Json, Router};
use serde_json::json;
use std::collections::{BTreeMap, HashMap};

pub fn routes() -> Router<AppState> {
    Router::new().route("/api/usage/history", get(usage))
}

/// How long a step is, so that there are about 24 to 30 of them.
fn step(hours: i64) -> i64 {
    match hours {
        ..=24 => 3600,
        25..=168 => 6 * 3600,
        _ => 24 * 3600,
    }
}

/// The steps end with the one that `now` is in, and begin at full hours, or at
/// midnight, by a clock that is `offset` seconds ahead of UTC.
fn first_step(now: Ts, hours: i64, offset: i64) -> (Ts, i64) {
    let step = step(hours);
    let count = (hours * 3600 + step - 1) / step;
    ((now + offset).div_euclid(step) * step - offset - (count - 1) * step, count)
}

async fn usage(State(s): State<AppState>, params: Params) -> Answer {
    let q = readable(params)?;
    let hours = number(&q, "hours", 24, 1..=720)?;
    let offset = number(&q, "utc_offset_min", 0, -14 * 60..=14 * 60)? * 60;
    let step = step(hours);
    let (from, count) = first_step(now(), hours, offset);
    let (rows, internet, known) = history(&s, move |store| {
        Ok((store.usage_steps(from, step)?, store.internet_steps(from, step)?, store.devices(0)?))
    })
    .await?;

    let live = super::snapshot(&s);
    let mut known: HashMap<Mac, KnownDevice> = known.into_iter().map(|d| (d.mac, d)).collect();
    let mut lanes: BTreeMap<Mac, Vec<Option<[u64; 2]>>> = BTreeMap::new();
    for (mac, i, to, back) in rows {
        let lane = lanes.entry(mac).or_insert_with(|| vec![None; count as usize]);
        if let Some(cell) = lane.get_mut(i as usize) {
            *cell = Some([to, back]);
        }
    }
    let total = |lane: &[Option<[u64; 2]>], i: usize| lane.iter().flatten().map(|x| x[i]).sum::<u64>();
    let mut devices: Vec<_> = lanes
        .into_iter()
        .map(|(mac, lane)| {
            let (name, kind, owner) = called(&mac, &live, &mut known);
            let (to, back) = (total(&lane, 0), total(&lane, 1));
            let device = json!({"mac": mac, "name": name, "kind": kind, "owner": owner,
                                "tx_bytes": to, "rx_bytes": back, "steps": lane});
            (std::cmp::Reverse(to + back), mac, device)
        })
        .collect();
    devices.sort_by_key(|d| (d.0, d.1));
    let devices: Vec<_> = devices.into_iter().map(|d| d.2).collect();

    let mut line: Vec<Option<[u64; 2]>> = vec![None; count as usize];
    for (i, down, up) in internet {
        if let Some(cell) = line.get_mut(i as usize) {
            *cell = Some([down, up]);
        }
    }
    Ok(Json(json!({"hours": hours, "from": from, "step_s": step, "count": count,
                   "internet": {"down_bytes": total(&line, 0), "up_bytes": total(&line, 1), "steps": line},
                   "devices": devices})))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_begin_by_the_readers_clock() {
        let now = 1_768_440_030; // 2026-01-15 01:20:30 UTC
        assert_eq!(first_step(now, 24, 0), (1_768_438_800 - 23 * 3600, 24));
        // Half an hour ahead: their hour began at 01:30 UTC less an hour.
        assert_eq!(first_step(now, 1, 1800), (1_768_437_000, 1));
        // Six hours behind it is still the evening of the 14th.
        let (from, count) = first_step(now, 720, -6 * 3600);
        assert_eq!((from + 29 * 86_400, count), (1_768_370_400, 30));
        assert_eq!(first_step(now, 168, 0).1, 28);
    }
}
