//! `GET /api/alerts`: what the owner would want to have been told, one entry
//! for each trouble with its beginning and its end. `/api/events` has every
//! single step instead, and all the comings and goings.

use super::past::called;
use super::{history, now, number, readable, Answer, AppState, Params};
use crate::internet::{went_out, TELL_AFTER_S};
use crate::model::*;
use axum::extract::State;
use axum::routing::get;
use axum::{Json, Router};
use serde::Serialize;
use serde_json::json;
use std::collections::HashMap;

/// A watched device that is back this soon was only reconnecting.
const BLINK_S: i64 = 120;
/// What happens this close to the router's silence belongs to it.
const SAME_S: i64 = 300;

pub fn routes() -> Router<AppState> {
    Router::new().route("/api/alerts", get(alerts))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum About {
    SatelliteOut,
    InternetOut,
    RouterUnreachable,
    RouterRestarted,
    RouterHot,
    WatchedGone,
    NewDevice,
    ChannelChanged,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Level {
    Critical,
    Warning,
    Info,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
struct Alert {
    at: Ts,
    kind: About,
    level: Level,
    /// `null` for what has no length, while it lasts, and if nobody saw the end.
    ended_at: Option<Ts>,
    ongoing: bool,
    /// The device or satellite.
    mac: Option<Mac>,
    text: String,
    more: Option<&'static str>,
}

impl Alert {
    fn new(at: Ts, kind: About, level: Level, text: String) -> Self {
        Alert { at, kind, level, ended_at: None, ongoing: false, mac: None, text, more: None }
    }
}

async fn alerts(State(s): State<AppState>, params: Params) -> Answer {
    let days = number(&readable(params)?, "days", 30, 1..=365)?;
    let now = now();
    let from = now - days * 86_400;
    let (outages, internet, events, missing, known) = history(&s, move |store| {
        Ok((
            store.outages(from)?,
            store.internet_outages(from)?,
            store.alert_events(from)?,
            store.missing(now)?,
            store.devices(0)?,
        ))
    })
    .await?;
    let live = super::snapshot(&s);
    let mut known: HashMap<Mac, KnownDevice> = known.into_iter().map(|d| (d.mac, d)).collect();
    let watching = !live.freshness.stale;

    let mut all: Vec<Alert> = outages.iter().map(|o| satellite(o, &live)).collect();
    let long = |o: &&InternetOutage| o.ended_at.unwrap_or(now) - o.started_at >= TELL_AFTER_S;
    all.extend(internet.iter().filter(long).map(|o| Alert {
        ended_at: o.ended_at,
        ongoing: o.ended_at.is_none(),
        ..Alert::new(o.started_at, About::InternetOut, Level::Critical, went_out(o.fault).into())
    }));

    use EventKind::*;
    all.extend(lasting(&events, RouterUnreachable, RouterBack, live.freshness.stale).map(|(e, ended_at, ongoing)| {
        Alert {
            ended_at,
            ongoing,
            ..Alert::new(e.at, About::RouterUnreachable, Level::Critical, "The router did not answer".into())
        }
    }));
    all.extend(lasting(&events, RouterHot, RouterCooled, watching && live.router.hot).map(|(e, ended_at, ongoing)| {
        Alert {
            ended_at,
            ongoing,
            more: Some("From 95 °C on, its chip slows itself down. Give it air, or a cooler place."),
            ..Alert::new(e.at, About::RouterHot, Level::Warning, e.text.clone())
        }
    }));
    for e in events.iter().filter(|e| e.kind == RouterRestarted) {
        all.push(Alert::new(e.at, About::RouterRestarted, Level::Warning, e.text.clone()));
    }
    for e in events.iter().filter(|e| e.kind == ChannelChanged) {
        let more = Some("Somebody pressed Apply on this page.");
        all.push(Alert { more, ..Alert::new(e.at, About::ChannelChanged, Level::Info, e.text.clone()) });
    }
    for e in events.iter().filter(|e| e.kind == NewDevice) {
        let mut a = Alert::new(e.at, About::NewDevice, Level::Info, e.text.clone());
        if e.mac.is_some_and(|m| m.is_private()) {
            a.more = Some("It uses a private address, so it can be a phone that you already know.");
        }
        all.push(Alert { mac: e.mac, ..a });
    }

    let mut watched: HashMap<Mac, Vec<Event>> = HashMap::new();
    for e in events.iter().filter(|e| matches!(e.kind, Joined | Left | Moved)) {
        watched.entry(e.mac.unwrap_or(Mac([0; 6]))).or_default().push(e.clone());
    }
    for (mac, mut steps) in watched {
        // To have moved, it must have come back.
        steps.iter_mut().filter(|e| e.kind == Moved).for_each(|e| e.kind = Joined);
        let gone = watching && missing.iter().any(|m| m.mac == mac) && !live.clients.iter().any(|c| c.mac == mac);
        let name = called(&mac, &live, &mut known).0;
        for (e, ended_at, ongoing) in lasting(&steps, Left, Joined, gone) {
            if ended_at.unwrap_or(now) - e.at >= BLINK_S {
                let new = Alert::new(e.at, About::WatchedGone, Level::Warning, format!("{name} was not connected"));
                all.push(Alert { ended_at, ongoing, mac: Some(mac), ..new });
            }
        }
    }

    one_for_the_router(&mut all);
    all.sort_by_key(|a| (std::cmp::Reverse(a.at), a.mac));
    Ok(Json(json!({"days": days, "alerts": all})))
}

/// A router that restarts is silent for a while, and the internet is gone with
/// it. That is one trouble, not three.
fn one_for_the_router(all: &mut Vec<Alert>) {
    let silences: Vec<(Ts, Ts)> = all
        .iter()
        .filter(|a| a.kind == About::RouterUnreachable)
        .map(|a| (a.at - SAME_S, a.ended_at.unwrap_or(if a.ongoing { Ts::MAX - SAME_S } else { a.at }) + SAME_S))
        .collect();
    let during = |at: Ts| silences.iter().position(|(from, to)| (*from..=*to).contains(&at));
    let restarts: Vec<usize> =
        all.iter().filter(|a| a.kind == About::RouterRestarted).filter_map(|a| during(a.at)).collect();
    all.retain(|a| match a.kind {
        About::RouterRestarted => during(a.at).is_none(),
        About::InternetOut => !(a.text == went_out(Fault::Router) && during(a.at).is_some()),
        _ => true,
    });
    for (i, a) in all.iter_mut().filter(|a| a.kind == About::RouterUnreachable).enumerate() {
        if restarts.contains(&i) {
            a.more = Some("It restarted.");
        }
    }
}

fn satellite(o: &Outage, live: &Snapshot) -> Alert {
    let unit = live.satellites.iter().find(|s| s.mac == o.satellite);
    let name = unit.map_or_else(|| format!("Satellite {}", o.satellite), |s| s.name.clone());
    let (what, more) = match o.kind {
        SatState::Hung => ("stopped answering", "Its radio link was still there, but nothing behind it answered."),
        _ => ("lost its link", "Everything behind it was cut off."),
    };
    let level = if o.requested { Level::Info } else { Level::Critical };
    Alert {
        ended_at: o.ended_at,
        ongoing: o.ended_at.is_none(),
        mac: Some(o.satellite),
        more: Some(if o.requested { "You asked for this restart." } else { more }),
        ..Alert::new(o.started_at, About::SatelliteOut, level, format!("{name} {what}"))
    }
}

/// Each `start` among the events, oldest first, with the `end` that followed.
/// Only the last can still be going on, and `now` says whether it is. One
/// whose end nobody saw stays open without going on.
fn lasting<'a>(
    events: &'a [Event],
    start: EventKind,
    end: EventKind,
    now: bool,
) -> impl Iterator<Item = (&'a Event, Option<Ts>, bool)> {
    let mut out: Vec<(&Event, Option<Ts>, bool)> = vec![];
    for e in events {
        if e.kind == start {
            out.push((e, None, false));
        } else if e.kind == end {
            if let Some(last) = out.last_mut().filter(|x| x.1.is_none()) {
                last.1 = Some(e.at);
            }
        }
    }
    if let Some(last) = out.last_mut() {
        last.2 = now && last.1.is_none();
    }
    out.into_iter()
}
