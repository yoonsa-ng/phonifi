//! What the pages for a device, the Wi-Fi and the timeline draw.

use super::{
    badness, blend, history, mac, now, number, readable, step_for, Answer, AppState, Params, Refusal, NOT_A_MAC,
};
use crate::model::*;
use axum::extract::rejection::PathRejection;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::get;
use axum::{Json, Router};
use serde::Serialize;
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// The length of a device's slots.
const SLOT_S: i64 = 300;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/devices", get(devices))
        .route("/api/devices/{mac}/history", get(device))
        .route("/api/router", get(router))
        .route("/api/timeline", get(timeline))
        .route("/api/moment", get(moment))
        .route("/api/usage", get(usage))
}

/// Who moved the most data. Without those whose traffic nobody counts.
async fn usage(State(s): State<AppState>, params: Params) -> Answer {
    let hours = number(&readable(params)?, "hours", 24, 1..=720)?;
    let (used, known) = history(&s, move |store| Ok((store.usage(now() - hours * 3600)?, store.devices(0)?))).await?;
    let mut known: HashMap<Mac, KnownDevice> = known.into_iter().map(|d| (d.mac, d)).collect();
    let live = super::snapshot(&s);
    let devices: Vec<_> = used
        .into_iter()
        .map(|(mac, to, from)| {
            let (name, kind, owner) = called(&mac, &live, &mut known);
            json!({"mac": mac, "name": name, "kind": kind, "owner": owner, "tx_bytes": to, "rx_bytes": from})
        })
        .collect();
    Ok(Json(json!({"hours": hours, "devices": devices})))
}

/// Name, kind and owner of a device: as it is called now or, if it is away,
/// as it was called last.
pub(super) fn called(
    mac: &Mac,
    live: &Snapshot,
    known: &mut HashMap<Mac, KnownDevice>,
) -> (String, Option<Kind>, Option<String>) {
    if let Some(c) = live.clients.iter().find(|c| c.mac == *mac) {
        return (c.name.clone(), c.kind, c.owner.clone());
    }
    match known.remove(mac) {
        Some(d) => (d.name.unwrap_or_else(|| mac.to_string()), d.kind, d.owner),
        None => (mac.to_string(), None, None),
    }
}

async fn devices(State(s): State<AppState>, params: Params) -> Answer {
    let days = number(&readable(params)?, "days", 30, 1..=3650)?;
    let list = history(&s, move |store| store.devices(now() - days * 86_400)).await?;
    Ok(Json(json!({"devices": list})))
}

// ---------------------------------------------------------------------------
// One device
// ---------------------------------------------------------------------------

/// A stretch of a device's life.
#[derive(Debug, PartialEq, Serialize)]
struct Stretch {
    ts: Ts,
    /// From 0 to 1: how much of the time that was watched it was connected.
    online: f32,
    /// Where it was for most of it. `null`: on the router, or offline.
    satellite: Option<Mac>,
    /// How that place heard it: dBm on the router, 0 to 100 on a satellite.
    signal: Option<MinAvgMax>,
    tx_bytes: Option<u64>,
    rx_bytes: Option<u64>,
}

async fn device(State(s): State<AppState>, path: Result<Path<String>, PathRejection>, params: Params) -> Answer {
    let mac = mac(&path.map_err(|_| Refusal::bad(NOT_A_MAC))?)?;
    let hours = number(&readable(params)?, "hours", 24, 1..=720)?;
    let to = (now().div_euclid(SLOT_S) + 1) * SLOT_S;
    let from = to - hours * 3600;
    let (known, slots, watched) = history(&s, move |store| {
        let known = store.devices(0)?.into_iter().find(|d| d.mac == mac);
        Ok((known, store.device_slots(Some(&mac), from, to)?, store.watched_slots(from, to)?))
    })
    .await?;
    let Some(known) = known else {
        return Err(Refusal::new(StatusCode::NOT_FOUND, "Phoniquiti has never seen this device."));
    };
    let (step_s, points) = stretches(&slots, &watched);
    Ok(Json(json!({"device": known, "from": from, "to": to, "step_s": step_s, "points": points})))
}

/// One point per watched slot or, if there are too many, per few of them.
fn stretches(slots: &[DeviceSlot], watched: &[Ts]) -> (i64, Vec<Stretch>) {
    let step = step_for(watched, SLOT_S, |ts| *ts);
    let mut slots = slots.iter().peekable();
    let points = watched.chunk_by(|a, b| a.div_euclid(step) == b.div_euclid(step)).map(|group| {
        let ts = group[0].div_euclid(step) * step;
        let mut here: Vec<&DeviceSlot> = vec![];
        while let Some(slot) = slots.next_if(|s| s.ts < ts + step) {
            here.push(slot);
        }
        let mut places: Vec<(Option<Mac>, usize)> = vec![];
        for slot in &here {
            match places.iter_mut().find(|p| p.0 == slot.satellite) {
                Some(p) => p.1 += 1,
                None => places.push((slot.satellite, 1)),
            }
        }
        let satellite = places.iter().max_by_key(|p| p.1).and_then(|p| p.0);
        let sum = |pick: fn(&DeviceSlot) -> Option<u64>| {
            here.iter().filter_map(|s| pick(s)).fold(None, |sum: Option<u64>, n| Some(sum.unwrap_or(0) + n))
        };
        Stretch {
            ts,
            online: here.len() as f32 / group.len() as f32,
            satellite,
            // The two kinds of signal cannot be mixed.
            signal: blend(here.iter().filter(|s| s.satellite == satellite).map(|s| (s.signal, 1))),
            tx_bytes: sum(|s| s.tx_bytes),
            rx_bytes: sum(|s| s.rx_bytes),
        }
    });
    (step, points.collect())
}

// ---------------------------------------------------------------------------
// The router
// ---------------------------------------------------------------------------

/// Two digits after the point are more than anybody can see.
fn round(v: f32) -> f32 {
    (v * 100.0).round() / 100.0
}

/// The same as JSON shows it: without the noise of a short number made long.
fn neat(v: f32) -> f64 {
    (f64::from(v) * 100.0).round() / 100.0
}

fn tidy(v: Option<MinAvgMax>) -> Option<MinAvgMax> {
    v.map(|v| MinAvgMax { min: round(v.min), avg: round(v.avg), max: round(v.max) })
}

async fn router(State(s): State<AppState>, params: Params) -> Answer {
    let hours = number(&readable(params)?, "hours", 24, 1..=720)?;
    let to = (now().div_euclid(60) + 1) * 60;
    let from = to - hours * 3600;
    let (minutes, air) =
        history(&s, move |store| Ok((store.router_minutes(from, to)?, store.air_minutes(from, to)?))).await?;

    // Five minutes are as fine as a day can be drawn, and a tenth of the bytes.
    let finest = if hours > 6 { 300 } else { 60 };
    let step = step_for(&minutes, 60, |m| m.ts).max(finest);
    let points: Vec<_> = minutes
        .chunk_by(|a, b| a.ts.div_euclid(step) == b.ts.div_euclid(step))
        .map(|g| {
            let heat: Vec<f32> = g.iter().filter_map(|m| m.temperature_c).collect();
            json!({
                "ts": g[0].ts.div_euclid(step) * step,
                "down": tidy(blend(g.iter().map(|m| (m.down, 1)))),
                "up": tidy(blend(g.iter().map(|m| (m.up, 1)))),
                "temperature_c": (!heat.is_empty()).then(|| round(heat.iter().sum::<f32>() / heat.len() as f32)),
            })
        })
        .collect();

    let mut chips: BTreeMap<String, Vec<(Ts, AirMinute)>> = BTreeMap::new();
    for (ts, a) in air {
        chips.entry(a.chip.clone()).or_default().push((ts, a));
    }
    let air_step = chips.values().map(|rows| step_for(rows, 60, |r| r.0)).max().unwrap_or(60).max(finest);
    let air: Vec<_> = chips
        .into_iter()
        .map(|(chip, rows)| {
            let points: Vec<_> = rows
                .chunk_by(|a, b| a.0.div_euclid(air_step) == b.0.div_euclid(air_step))
                .map(|g| {
                    json!({
                        "ts": g[0].0.div_euclid(air_step) * air_step,
                        "own": tidy(blend(g.iter().map(|m| (Some(m.1.own), 1)))),
                        "others": tidy(blend(g.iter().map(|m| (Some(m.1.others), 1)))),
                    })
                })
                .collect();
            json!({"chip": chip, "points": points})
        })
        .collect();
    Ok(Json(json!({"from": from, "to": to, "step_s": step, "points": points, "air_step_s": air_step, "air": air})))
}

// ---------------------------------------------------------------------------
// The timeline
// ---------------------------------------------------------------------------

/// A time in which `what` was so.
#[derive(Debug, Clone, PartialEq, Serialize)]
struct Span<T> {
    from: Ts,
    to: Ts,
    #[serde(flatten)]
    what: T,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
struct Nothing {}
#[derive(Debug, Clone, PartialEq, Serialize)]
struct InState {
    state: SatState,
}
#[derive(Debug, Clone, PartialEq, Serialize)]
struct At {
    satellite: Option<Mac>,
}
#[derive(Debug, Clone, PartialEq, Serialize)]
struct InJack {
    satellite: Option<Mac>,
    port: u8,
}
#[derive(Debug, Clone, PartialEq, Serialize)]
struct Broken {
    fault: Fault,
}

/// Joins what follows each other without a gap and is the same.
fn spans<T: PartialEq>(rows: impl Iterator<Item = (Ts, T)>, length: i64) -> Vec<Span<T>> {
    let mut out: Vec<Span<T>> = vec![];
    for (ts, what) in rows {
        match out.last_mut() {
            Some(last) if last.to == ts && last.what == what => last.to = ts + length,
            _ => out.push(Span { from: ts, to: ts + length, what }),
        }
    }
    out
}

/// Nothing lasts longer than until `end`.
fn until<T>(mut spans: Vec<Span<T>>, end: Ts) -> Vec<Span<T>> {
    spans.iter_mut().for_each(|x| x.to = x.to.min(end));
    spans
}

/// The slots these times are in, in order.
fn slots_of(times: impl Iterator<Item = Ts>) -> Vec<Ts> {
    times.map(|ts| ts.div_euclid(SLOT_S) * SLOT_S).collect::<BTreeSet<_>>().into_iter().collect()
}

/// The times between `from` and `to` that no slot covers.
fn gaps(watched: &[Ts], from: Ts, to: Ts) -> Vec<Span<Nothing>> {
    let mut out = vec![];
    let mut at = from;
    for ts in watched.iter().copied().chain([to]) {
        if ts > at {
            out.push(Span { from: at, to: ts, what: Nothing {} });
        }
        at = at.max(ts + SLOT_S);
    }
    out
}

/// When the router did not answer, by the events about it, oldest first.
fn silent(events: &[Event], from: Ts, to: Ts) -> Vec<Span<Nothing>> {
    let mut out = vec![];
    let mut since = None;
    for e in events {
        match e.kind {
            EventKind::RouterUnreachable => since = Some(e.at),
            EventKind::RouterBack => {
                let start: Ts = since.take().unwrap_or(from);
                out.push(Span { from: start.max(from), to: e.at, what: Nothing {} });
            }
            _ => {}
        }
    }
    out.extend(since.map(|start| Span { from: start.max(from), to, what: Nothing {} }));
    out.retain(|s| s.from < s.to);
    out
}

async fn timeline(State(s): State<AppState>, params: Params) -> Answer {
    let q = readable(params)?;
    let hours = number(&q, "hours", 24, 1..=168)?;
    let now = now();
    let end = number(&q, "to", now, 0..=now)?;
    let from = (end - hours * 3600).div_euclid(SLOT_S) * SLOT_S;
    let live = super::snapshot(&s);
    let satellites: Vec<(Mac, String)> = live.satellites.iter().map(|x| (x.mac, x.name.clone())).collect();
    let macs: Vec<Mac> = satellites.iter().map(|x| x.0).collect();
    let checks = s.internet.is_on();
    let (mut slots, minutes, checked, outages, events, known) = history(&s, move |store| {
        let minutes = macs.iter().map(|m| store.minutes(m, from, end)).collect::<anyhow::Result<Vec<_>>>()?;
        Ok((
            store.device_slots(None, from, end)?,
            minutes,
            if checks { store.internet_minutes(from, end)? } else { vec![] },
            store.internet_outages(from)?,
            store.events(from, end, None, 5000)?,
            store.devices(from)?,
        ))
    })
    .await?;

    // The slot that is being filled is not saved yet.
    let current = now.div_euclid(SLOT_S) * SLOT_S;
    if current < end && !live.freshness.stale {
        slots.extend(live.clients.iter().map(|c| DeviceSlot {
            ts: current,
            mac: c.mac,
            satellite: c.satellite,
            link: Some(c.link),
            band: c.band,
            port: c.port,
            signal: None,
            tx_bytes: None,
            rx_bytes: None,
        }));
    }
    // Each was watched by itself: an older version kept no devices, and the
    // internet is not always checked.
    let devices_at = slots_of(slots.iter().map(|x| x.ts));
    let router_at = slots_of(devices_at.iter().copied().chain(minutes.iter().flatten().map(|m| m.ts)));
    let answering = (current < end && s.internet.view(now).is_some()).then_some(current);
    let internet_at = slots_of(checked.iter().map(|m| m.ts).chain(answering));
    let jacks_at = slots_of(slots.iter().filter(|x| x.link.is_some()).map(|x| x.ts));
    let unwatched = json!({
        "internet": gaps(&internet_at, from, end),
        "router": gaps(&router_at, from, end),
        "devices": gaps(&devices_at, from, end),
        "jacks": gaps(&jacks_at, from, end),
    });

    let mut known: HashMap<Mac, KnownDevice> = known.into_iter().map(|d| (d.mac, d)).collect();
    let mut lanes: BTreeMap<Mac, Vec<&DeviceSlot>> = BTreeMap::new();
    for x in &slots {
        lanes.entry(x.mac).or_default().push(x);
    }
    let mut devices: Vec<_> = lanes
        .into_iter()
        .map(|(mac, rows)| {
            let (name, kind, owner) = called(&mac, &live, &mut known);
            let places = rows.iter().map(|x| (x.ts, At { satellite: x.satellite }));
            let jacks = rows.iter().filter(|x| x.link == Some(Link::Wired));
            let jacks = jacks.filter_map(|x| Some((x.ts, InJack { satellite: x.satellite, port: x.port? })));
            let (places, jacks) = (until(spans(places, SLOT_S), end), until(spans(jacks, SLOT_S), end));
            let device =
                json!({"mac": mac, "name": name, "kind": kind, "owner": owner, "spans": places, "jacks": jacks});
            (name.to_lowercase(), mac, device)
        })
        .collect();
    devices.sort_by(|a, b| (&a.0, a.1).cmp(&(&b.0, b.1)));
    let devices: Vec<_> = devices.into_iter().map(|d| d.2).collect();

    let satellites: Vec<_> = satellites
        .into_iter()
        .zip(minutes)
        .map(|((mac, name), minutes)| {
            let spans = spans(minutes.iter().map(|m| (m.ts, InState { state: m.state })), 60);
            json!({"mac": mac, "name": name, "spans": spans})
        })
        .collect();
    let internet: Vec<_> = outages
        .iter()
        .rev()
        .map(|o| Span {
            from: o.started_at.max(from),
            to: o.ended_at.unwrap_or(end).min(end),
            what: Broken { fault: o.fault },
        })
        .filter(|x| x.from < x.to)
        .collect();
    let events: Vec<Event> = events.into_iter().rev().collect();
    Ok(Json(json!({
        "from": from, "to": end,
        "internet": checks.then_some(internet),
        "router": silent(&events, from, end),
        "satellites": satellites,
        "devices": devices,
        "unwatched": unwatched,
    })))
}

// ---------------------------------------------------------------------------
// One moment
// ---------------------------------------------------------------------------

/// The network as it was in the five minutes around `at`, in the words of
/// `/api/state`, but only with what is saved.
async fn moment(State(s): State<AppState>, params: Params) -> Answer {
    let now = now();
    let at = number(&readable(params)?, "at", now, 0..=now)?;
    let from = at.div_euclid(SLOT_S) * SLOT_S;
    let to = from + SLOT_S;
    let live = super::snapshot(&s);
    let macs: Vec<Mac> = live.satellites.iter().map(|x| x.mac).collect();
    let checks = s.internet.is_on();
    let (slots, minutes, router, checked, outages, known) = history(&s, move |store| {
        let minutes = macs.iter().map(|m| store.minutes(m, from, to)).collect::<anyhow::Result<Vec<_>>>()?;
        Ok((
            store.device_slots(None, from, to)?,
            minutes,
            store.router_minutes(from, to)?,
            if checks { store.internet_minutes(from, to)? } else { vec![] },
            if checks { store.internet_outages(from)? } else { vec![] },
            store.devices(0)?,
        ))
    })
    .await?;

    let mut known: HashMap<Mac, KnownDevice> = known.into_iter().map(|d| (d.mac, d)).collect();
    let mut clients: Vec<_> = slots
        .iter()
        .map(|x| {
            // An older version did not save how. A signal means Wi-Fi, and
            // hardly any device changes from one to the other.
            let same = live.clients.iter().find(|c| c.mac == x.mac);
            let guess = if x.signal.is_some() { Link::Wifi } else { same.map_or(Link::Wired, |c| c.link) };
            let signal = x.signal.map(|v| v.avg.round() as i32);
            let mbps = |bytes: Option<u64>| bytes.map(|b| neat((b as f64 * 8.0 / 1e6 / SLOT_S as f64) as f32));
            let (name, kind, owner) = called(&x.mac, &live, &mut known);
            let device = json!({
                "mac": x.mac, "name": name, "kind": kind, "owner": owner,
                "satellite": x.satellite, "link": x.link.unwrap_or(guess), "band": x.band, "port": x.port,
                "signal_dbm": signal.filter(|_| x.satellite.is_none()),
                "signal_score": signal.filter(|_| x.satellite.is_some()),
                "to_mbps": mbps(x.tx_bytes), "from_mbps": mbps(x.rx_bytes),
            });
            (name.to_lowercase(), x.mac, device)
        })
        .collect();
    clients.sort_by(|a, b| (&a.0, a.1).cmp(&(&b.0, b.1)));
    let clients: Vec<_> = clients.into_iter().map(|c| c.2).collect();

    let satellites: Vec<_> = live
        .satellites
        .iter()
        .zip(&minutes)
        .map(|(x, minutes)| {
            let average = |pick: fn(&BackhaulMinute) -> Option<MinAvgMax>| {
                blend(minutes.iter().map(|m| (pick(m), 1))).map(|v| v.avg.round())
            };
            let speed = average(|m| m.tx_mbps);
            let link = speed.map(|mbps| json!({"tx_mbps": mbps, "rssi_dbm": average(|m| m.rssi_dbm)}));
            // The worst it was in these minutes.
            let state = minutes.iter().map(|m| m.state).max_by_key(|s| badness(*s)).unwrap_or(SatState::Unknown);
            json!({"mac": x.mac, "name": x.name, "state": state, "since": null, "backhaul": link})
        })
        .collect();
    let average =
        |pick: fn(&RouterMinute) -> Option<MinAvgMax>| blend(router.iter().map(|m| (pick(m), 1))).map(|v| neat(v.avg));
    let heat: Vec<f32> = router.iter().filter_map(|m| m.temperature_c).collect();
    let heat = (!heat.is_empty()).then(|| neat(heat.iter().sum::<f32>() / heat.len() as f32));
    // The longest one, if there were several.
    let lasted = |o: &InternetOutage| o.ended_at.unwrap_or(to).min(to) - o.started_at.max(from);
    let out = outages.iter().filter(|o| lasted(o) > 0).max_by_key(|o| lasted(o));
    let internet = match out {
        Some(o) => json!({"answers": false, "fault": o.fault, "ms": null}),
        None if checked.is_empty() => json!(null),
        None => {
            let ms = blend(checked.iter().map(|m| (m.ms, 1))).map(|v| neat(v.avg));
            json!({"answers": true, "fault": null, "ms": ms})
        }
    };
    // Whatever is saved here came from the router. Satellites were saved long
    // before devices were, so no devices does not mean no router.
    let reachable =
        !slots.is_empty() || !router.is_empty() || minutes.iter().flatten().any(|m| m.state != SatState::Unknown);
    Ok(Json(json!({
        "from": from, "to": to,
        "watched": reachable || minutes.iter().any(|m| !m.is_empty()),
        "devices_known": !slots.is_empty(),
        "router": {
            "reachable": reachable, "internet": null, "temperature_c": heat,
            "down_mbps": average(|m| m.down), "up_mbps": average(|m| m.up),
        },
        "internet": internet,
        "satellites": satellites,
        "clients": clients,
    })))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mac(n: u8) -> Mac {
        Mac([0, 0, 0x5e, 0, 0x53, n])
    }

    fn slot(n: i64, satellite: Option<Mac>, signal: f32, bytes: Option<u64>) -> DeviceSlot {
        DeviceSlot {
            ts: n * SLOT_S,
            mac: mac(0x21),
            satellite,
            link: Some(Link::Wifi),
            band: None,
            port: None,
            signal: Some(MinAvgMax { min: signal - 1.0, avg: signal, max: signal + 1.0 }),
            tx_bytes: bytes,
            rx_bytes: bytes,
        }
    }

    #[test]
    fn a_device_is_offline_only_while_somebody_watches() {
        let sat = Some(mac(0x10));
        let watched: Vec<Ts> = [0, 1, 2, 5].map(|n| n * SLOT_S).into();
        let (step, points) = stretches(&[slot(0, None, -50.0, Some(7)), slot(5, sat, 80.0, None)], &watched);
        assert_eq!(step, SLOT_S);
        let seen: Vec<_> = points.iter().map(|p| (p.ts / SLOT_S, p.online, p.satellite, p.tx_bytes)).collect();
        assert_eq!(seen, [(0, 1.0, None, Some(7)), (1, 0.0, None, None), (2, 0.0, None, None), (5, 1.0, sat, None)]);
        assert_eq!(points[1].signal, None);
    }

    #[test]
    fn many_slots_are_merged_without_mixing_signals() {
        let watched: Vec<Ts> = (0..8640).map(|n| n * SLOT_S).collect();
        let slots = [
            slot(0, Some(mac(0x10)), 90.0, None),
            slot(1, None, -50.0, Some(5)),
            slot(2, None, -60.0, Some(6)),
            slot(6, None, -40.0, Some(1)),
        ];
        let (step, points) = stretches(&slots, &watched);
        assert_eq!((step, points.len()), (1800, 1440));
        assert_eq!((points[0].online, points[0].satellite, points[0].tx_bytes), (0.5, None, Some(11)));
        assert_eq!(points[0].signal, Some(MinAvgMax { min: -61.0, avg: -55.0, max: -49.0 }));
        assert_eq!(points[1].tx_bytes, Some(1));
        assert_eq!((points[2].online, points[2].tx_bytes), (0.0, None));
    }

    #[test]
    fn spans_and_gaps() {
        let at = |n: i64, s| (n * SLOT_S, At { satellite: s });
        let sat = Some(mac(0x10));
        let got = spans([at(1, None), at(2, None), at(3, sat), at(5, sat), at(6, sat)].into_iter(), SLOT_S);
        let got: Vec<_> = got.iter().map(|s| (s.from / SLOT_S, s.to / SLOT_S, s.what.satellite)).collect();
        assert_eq!(got, [(1, 3, None), (3, 4, sat), (5, 7, sat)]);

        let of = |watched: &[i64], from, to| {
            let watched: Vec<Ts> = watched.iter().map(|n| n * SLOT_S).collect();
            let gaps = gaps(&watched, from * SLOT_S, to * SLOT_S);
            gaps.iter().map(|g| (g.from / SLOT_S, g.to / SLOT_S)).collect::<Vec<_>>()
        };
        assert_eq!(of(&[], 2, 9), [(2, 9)]);
        assert_eq!(of(&[2, 3, 6, 8], 2, 9), [(4, 6), (7, 8)]);
        assert_eq!(of(&[2, 3], 0, 6), [(0, 2), (4, 6)]);
    }

    #[test]
    fn when_the_router_was_silent() {
        let e = |at, kind| Event { at, kind, mac: None, text: String::new() };
        use EventKind::{Joined, RouterBack, RouterUnreachable};
        let of = |events: &[Event]| silent(events, 100, 900).iter().map(|s| (s.from, s.to)).collect::<Vec<_>>();
        assert_eq!(of(&[]), []);
        assert_eq!(of(&[e(200, RouterUnreachable), e(250, Joined), e(300, RouterBack)]), [(200, 300)]);
        // It began before, or has not ended.
        assert_eq!(of(&[e(300, RouterBack), e(800, RouterUnreachable)]), [(100, 300), (800, 900)]);
    }
}
