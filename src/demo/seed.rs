//! The days before the demo: what a Phoniquiti that ran all along would have
//! saved.

use super::net::*;
use super::story::{Scene, Story};
use crate::history::History;
use crate::model::*;
use std::collections::HashMap;

/// Garage ignored pings for a while.
const DEAF: [(i64, i64); 4] = [
    (-(23 * DAY + 4 * HOUR + 1931), 130),
    (-(14 * DAY + 22 * HOUR + 744), 5 * MIN),
    (-(6 * DAY + HOUR + 2870), 95),
    (-(3 * DAY + 2 * HOUR + 407), 3 * MIN),
];
/// Phoniquiti itself was off, so there is no data at all.
const GAPS: [(i64, i64); 3] = [
    (-(25 * DAY + 1260), 47 * MIN),
    (-(13 * DAY + 8 * HOUR + 2515), 12 * MIN),
    (-(2 * DAY + 3 * HOUR + 333), 26 * MIN),
];
/// Somebody put a blanket over the router: when, for how long, how hot.
const HOT: (i64, i64, f64) = (-(4 * DAY + 5 * HOUR + 1204), 74 * MIN, 93.4);
/// Seen once, then gone: when, for how long.
const VISITORS: [(u8, u8, &str, i64, i64); 2] = [
    (0x00, 0x5e, "GUEST-LAPTOP", -(19 * DAY + 5 * HOUR + 1702), 4 * HOUR + 700),
    (0x02, 0x5f, "Violet phone", -(6 * DAY + 6 * HOUR + 958), 2 * HOUR + 95),
];
/// Devices and radios are remembered for fewer days: that is plenty to look
/// at, and the demo starts sooner.
const RECENT: i64 = 8 * DAY;
/// Good polls in a full minute.
const SAMPLES: i64 = 12;

/// What was wrong with a satellite, oldest first.
fn troubles(unit: Unit) -> Vec<Spell> {
    let mut out: Vec<Spell> = PAST.iter().filter(|o| o.unit == unit).flat_map(|o| o.spells()).collect();
    if unit == Unit::Garage {
        out.extend(DEAF.map(|(from, len)| Spell { state: SatState::Degraded, from, to: from + len }));
    }
    out.sort_by_key(|s| s.from);
    out
}

/// `utc_offset` in seconds: the days have a rhythm, and it is a local one.
pub fn seed(history: &dyn History, now: Ts, days: i64, utc_offset: i64) -> anyhow::Result<()> {
    let from = -days * DAY;
    let regulars: Vec<Mac> = DEVICES.iter().map(|d| d.mac).collect();
    history.note_devices(now + from, &regulars)?;
    minutes(history, now, from, utc_offset)?;
    for o in PAST.iter().filter(|o| o.from >= from) {
        history.save_outage(&outage(o, now))?;
    }
    let mut events = events(now, utc_offset);
    events.retain(|e| e.at >= now + from);
    events.sort_by_key(|e| e.at);
    for e in &events {
        if let (EventKind::NewDevice, Some(mac)) = (e.kind, e.mac) {
            history.note_devices(e.at, &[mac])?;
        }
        history.record_event(e)?;
    }
    for (at, len, fault) in internet_outages().filter(|o| o.0 >= from) {
        let o = InternetOutage { id: 0, started_at: now + at, ended_at: Some(now + at + len), fault };
        history.save_internet_outage(&o)?;
    }
    slots(history, now, from.max(-RECENT), utc_offset, &events)?;

    // Phoniquiti ran until a moment ago and knows since when they are here.
    history.note_devices(now - MIN, &regulars)?;
    let here = Story { scene: Scene::Calm, orders: vec![] }.present(0);
    let here = here.iter().map(|s| (s.dev.mac, Some(Here { since: now + s.since, witnessed: true })));
    history.save_here(&here.collect::<Vec<_>>())?;
    history.remember_names(&VISITORS.map(|(first, last, name, ..)| (mac(first, last), name.to_string(), None)))
}

/// Start, length and reason, oldest first.
fn internet_outages() -> impl Iterator<Item = (i64, i64, Fault)> {
    let mut all: Vec<_> = LINE_DEAD.iter().map(|(from, len)| (*from, *len, Fault::Provider)).collect();
    all.push((BOOT, BOOTED - BOOT, Fault::Router));
    all.sort_by_key(|o| o.0);
    all.into_iter()
}

fn outage(o: &PastOutage, now: Ts) -> Outage {
    let spells = o.spells();
    Outage {
        id: 0,
        satellite: o.unit.mac(),
        kind: if o.down > 0 { SatState::Down } else { SatState::Hung },
        started_at: now + o.from,
        ended_at: spells.last().map(|s| now + s.to),
        aftershocks: o.aftershocks.len() as u32,
        dark_s: spells.iter().map(|s| s.to - s.from).sum(),
        requested: o.requested,
    }
}

// ---------------------------------------------------------------------------
// Minutes
// ---------------------------------------------------------------------------

fn overlap(a: (i64, i64), b: (i64, i64)) -> i64 {
    (a.1.min(b.1) - a.0.max(b.0)).max(0)
}

fn minutes(history: &dyn History, now: Ts, from: i64, utc_offset: i64) -> anyhow::Result<()> {
    let troubles = Unit::SATELLITES.map(|u| (u, troubles(u)));
    let end = now.div_euclid(MIN) * MIN;
    let mut ts = (now + from).div_euclid(MIN) * MIN + MIN;
    while ts < end {
        // Relative to the start, as everything in `net` is.
        let minute = (ts - now, ts - now + MIN);
        if GAPS.iter().all(|(from, len)| overlap(minute, (*from, from + len)) == 0) {
            let unreachable = overlap(minute, (BOOT, BOOTED));
            let evening = evening((ts + utc_offset).rem_euclid(DAY));
            for (unit, troubles) in &troubles {
                history.record_minute(&one_minute(*unit, ts, minute, troubles, unreachable, evening))?;
            }
            let dead = internet_outages().map(|(from, len, _)| overlap(minute, (from, from + len))).sum::<i64>();
            history.record_internet_minute(&internet_minute(ts, dead, evening))?;
            if minute.0 >= -RECENT {
                history.record_router_minute(&router_minute(ts, minute.0, dead, evening))?;
            }
        }
        ts += MIN;
    }
    Ok(())
}

/// `dead`: seconds without internet.
fn internet_minute(ts: Ts, dead: i64, evening: f64) -> InternetMinute {
    let ms = answer_ms(ts, evening);
    let failed = SAMPLES * dead / MIN;
    let one = |v: f64| (v * 10.0).round() as f32 / 10.0;
    let slowest = ms * (1.05 + 0.5 * chance(0xe001, ts).powi(4));
    InternetMinute {
        ts,
        tries: SAMPLES as u32,
        failed: failed as u32,
        ms: (failed < SAMPLES).then(|| MinAvgMax { min: one(ms * 0.93), avg: one(ms), max: one(slowest) }),
    }
}

/// It warms up slowly, and cools down slowly again.
fn hotter(at: i64, usual: f64) -> f64 {
    let (from, len, most) = HOT;
    let away = (from + 15 * MIN - at).max(at - (from + len)).max(0) as f64 / HOUR as f64;
    usual + (most - usual) * (-3.0 * away).exp()
}

/// `minute`: when it begins, relative to the start of the demo.
fn router_minute(ts: Ts, minute: i64, dead: i64, evening: f64) -> RouterMinute {
    let span = |avg: f64, low: f64, high: f64| {
        let one = |v: f64| (v * 10.0).round() as f32 / 10.0;
        MinAvgMax { min: one(avg * low), avg: one(avg), max: one(avg * high) }
    };
    let flows = (MIN - dead) as f64 / MIN as f64;
    let burst = 1.0 + 14.0 * chance(0xe002, ts.div_euclid(4 * MIN)).powi(6);
    let traffic = |per_s: f64, salt: u64| {
        per_s * 8.0 / 1e6 * flows * (0.25 + 1.6 * evening) * burst * (1.0 + 0.5 * noise(0xe003 + salt, ts, 1200))
    };
    let (down, up) = (traffic(INTERNET_PER_S.0, 0), traffic(INTERNET_PER_S.1, 1));
    RouterMinute {
        ts,
        down: Some(span(down, 0.4, 1.9)),
        up: Some(span(up, 0.5, 1.7)),
        temperature_c: Some(hotter(minute, temperature(ts, evening)) as f32),
        air: CHIPS
            .iter()
            .map(|c| {
                let (own, others) = c.busy(ts, evening);
                AirMinute { chip: c.name.into(), own: span(own, 0.6, 1.6), others: span(others, 0.7, 1.35) }
            })
            .collect(),
    }
}

// ---------------------------------------------------------------------------
// Where the devices were
// ---------------------------------------------------------------------------

/// Plays the events to know who was where, in steps of five minutes.
fn slots(history: &dyn History, now: Ts, from: i64, utc_offset: i64, events: &[Event]) -> anyhow::Result<()> {
    const SLOT: i64 = 5 * MIN;
    let down: Vec<(Unit, Spell)> = Unit::SATELLITES
        .into_iter()
        .flat_map(|u| troubles(u).into_iter().map(move |s| (u, s)))
        .filter(|(_, s)| s.state == SatState::Down)
        .collect();
    // The visitors come with their events.
    let mut place: HashMap<Mac, Unit> = DEVICES.iter().map(|d| (d.mac, d.home)).collect();
    place.insert(GHOST, Unit::Router);
    let mut events = events.iter().peekable();
    let mut ts = (now + from).div_euclid(SLOT) * SLOT;
    while ts + SLOT <= now {
        let slot = (ts - now, ts - now + SLOT);
        while let Some(e) = events.next_if(|e| e.at < ts + SLOT / 2) {
            let Some(mac) = e.mac else { continue };
            match e.kind {
                EventKind::Left => {
                    place.remove(&mac);
                }
                EventKind::Joined => {
                    place.insert(mac, DEVICES.iter().find(|d| d.mac == mac).map_or(Unit::Router, |d| d.home));
                }
                EventKind::NewDevice => {
                    place.insert(mac, Unit::Router);
                }
                EventKind::Moved => {
                    let to = Unit::SATELLITES.into_iter().find(|u| e.text.ends_with(&format!("to {}", u.name())));
                    place.insert(mac, to.unwrap_or(Unit::Router));
                }
                _ => {}
            }
        }
        if GAPS.iter().all(|(from, len)| overlap(slot, (*from, from + len)) == 0) {
            let evening = evening((ts + utc_offset).rem_euclid(DAY));
            let cut = |unit: Unit| down.iter().any(|(u, s)| *u == unit && overlap(slot, (s.from, s.to)) > SLOT / 2);
            let here = place.iter().filter(|(_, unit)| !cut(**unit));
            let here: Vec<DeviceSlot> = here.map(|(mac, unit)| device_slot(*mac, *unit, ts, evening)).collect();
            history.record_device_slots(&here)?;
        }
        ts += SLOT;
    }
    Ok(())
}

fn device_slot(mac: Mac, unit: Unit, ts: Ts, evening: f64) -> DeviceSlot {
    let dev = DEVICES.iter().find(|d| d.mac == mac);
    let (via, per_s) = dev.map_or((Via::Wifi(&AX5, -59), 40e3), |d| (d.via, d.per_s));
    let seed = u64::from(mac.0[5]) << 8;
    let on_router = unit == Unit::Router;
    let signal = match via {
        Via::Wired(..) => None,
        Via::Wifi(_, dbm) => {
            let dbm = f64::from(dbm) + 2.5 * noise(seed + 11, ts, 3 * HOUR) + 1.5 * noise(seed + 12, ts, 20 * MIN);
            let (usual, swing) = if on_router { (dbm, 3.0) } else { ((dbm + 100.0) * 1.5, 4.0) };
            let (low, high) = (swing * (0.4 + chance(seed + 13, ts)), swing * (0.4 + chance(seed + 14, ts)));
            Some(MinAvgMax { min: (usual - low) as f32, avg: usual as f32, max: (usual + high) as f32 })
        }
    };
    let burst = 0.15 + 5.0 * chance(seed + 15, ts).powi(5) + 1.4 * evening;
    let bytes = |share: f64| {
        (on_router && matches!(via, Via::Wifi(..))).then_some((per_s.max(20.0) * share * 300.0 * burst) as u64)
    };
    DeviceSlot {
        ts,
        mac,
        satellite: (!on_router).then(|| unit.mac()),
        link: Some(if matches!(via, Via::Wired(..)) { Link::Wired } else { Link::Wifi }),
        band: match via {
            Via::Wired(..) => None,
            Via::Wifi(phy, _) => Some(if phy.band == "5G" { Band::G5 } else { Band::G24 }),
        },
        port: match via {
            Via::Wired(port, _) => Some(port),
            Via::Wifi(..) => None,
        },
        signal,
        tx_bytes: bytes(1.0),
        rx_bytes: bytes(0.15),
    }
}

fn one_minute(
    unit: Unit,
    ts: Ts,
    minute: (i64, i64),
    troubles: &[Spell],
    unreachable: i64,
    evening: f64,
) -> BackhaulMinute {
    let mut state = SatState::Up;
    let mut gone = unreachable;
    for s in troubles {
        let secs = overlap(minute, (s.from, s.to));
        if secs == 0 {
            continue;
        }
        if s.state == SatState::Down {
            gone += secs;
        }
        let rank = |s| [SatState::Up, SatState::Degraded, SatState::Hung, SatState::Down].iter().position(|x| *x == s);
        if rank(s.state) > rank(state) {
            state = s.state;
        }
    }
    if unreachable >= MIN {
        state = SatState::Unknown;
    }
    let seed = unit.seed() << 8;
    let wave = |salt: u64, period: i64| noise(seed + salt, ts, period);
    let span = |avg: f64, below: f64, above: f64| {
        let (min, max) = ((avg - below).round() as f32, (avg + above).round() as f32);
        Some(MinAvgMax { min, avg: (avg * 10.0).round() as f32 / 10.0, max })
    };
    let (rate, spread, dbm, swing) = match unit {
        Unit::Garage => (1125.0 - 235.0 * evening, 120.0, -67.0 - 3.5 * evening, 2.5),
        _ => (1900.0 - 60.0 * evening, 90.0, -51.5 - evening, 1.5),
    };
    let dips = |salt| spread * (0.2 + chance(seed + salt, ts) * (1.0 + evening));
    let tx = rate + 0.4 * spread * wave(1, HOUR) + 0.2 * spread * wave(2, 5 * MIN);
    let rx = rate + 0.4 * spread * wave(3, HOUR) + 0.2 * spread * wave(4, 5 * MIN);
    let dbm = dbm + swing * 0.6 * wave(5, 3 * HOUR) + swing * 0.4 * wave(6, 4 * MIN);
    let linked = gone < MIN;
    BackhaulMinute {
        ts,
        satellite: unit.mac(),
        state,
        tx_mbps: span(tx, dips(7), 0.3 * spread).filter(|_| linked),
        rx_mbps: span(rx, dips(8), 0.3 * spread).filter(|_| linked),
        rssi_dbm: span(dbm, swing, swing).filter(|_| linked),
        snr_db: span(dbm + 92.0, swing, swing).filter(|_| linked),
        samples: (SAMPLES * (MIN - unreachable) / MIN) as u32,
    }
}

// ---------------------------------------------------------------------------
// Events
// ---------------------------------------------------------------------------

fn events(now: Ts, utc_offset: i64) -> Vec<Event> {
    use EventKind::*;
    let event = |at: i64, kind: EventKind, mac: Option<Mac>, text: String| Event { at: now + at, kind, mac, text };
    let mut out = vec![
        event(BOOT, RouterUnreachable, None, "The router did not answer".into()),
        event(BOOTED, RouterBack, None, "The router answers again".into()),
        event(BOOT, RouterRestarted, None, "The router restarted".into()),
        event(HOT.0, RouterHot, None, "The router is hot: 90 °C".into()),
        event(
            HOT.0 + HOT.1 + 8 * MIN,
            RouterCooled,
            None,
            "The router has cooled down to 84 °C. It was up to 93 °C".into(),
        ),
    ];
    for (from, len, fault) in internet_outages() {
        let after = crate::poll::words::duration(len);
        out.push(event(from, InternetOut, None, crate::internet::went_out(fault).into()));
        out.push(event(from + len, InternetBack, None, format!("The internet is back after {after}")));
    }
    let mut quiet: Vec<(i64, i64)> = GAPS.iter().map(|(from, len)| (*from, from + len)).collect();
    quiet.push((BOOT, BOOTED));

    for unit in Unit::SATELLITES {
        let (name, mac) = (unit.name(), Some(unit.mac()));
        let troubles = troubles(unit);
        for (i, s) in troubles.iter().enumerate() {
            let what = match s.state {
                SatState::Hung => "stopped answering",
                SatState::Down => "disconnected",
                _ => "answers only some checks",
            };
            out.push(event(s.from, SatelliteState, mac, format!("{name} {what}")));
            if troubles.get(i + 1).is_none_or(|next| next.from > s.to) {
                out.push(event(s.to, SatelliteState, mac, format!("{name} is back")));
            }
            quiet.push((s.from, s.to));
        }
    }

    for (first, last, name, from, stay) in VISITORS {
        let mac = Some(mac(first, last));
        out.push(event(from, NewDevice, mac, format!("New device: {name}")));
        out.push(event(from + stay, Left, mac, format!("{name} left")));
    }

    // Comings and goings, until the days that the devices' present
    // connections reach back to.
    let named = |mac: Mac| DEVICES.iter().find(|d| d.mac == mac).map_or("", |d| d.name);
    let midnight = -(now + utc_offset).rem_euclid(DAY);
    let mut pair = |day: i64, mac: Mac, odds: f64, hours: (f64, f64), kinds: [(EventKind, &str); 2]| {
        let seed = u64::from(mac.0[5]) << 8;
        if chance(seed, day) > odds {
            return;
        }
        let at = |hour: f64, salt| {
            midnight - day * DAY + (hour * HOUR as f64 + 2400.0 * (chance(seed + salt, day) - 0.5)) as i64
        };
        let times = [at(hours.0, 1), at(hours.1, 2)];
        // Nobody was watching, or nobody could move, during trouble.
        if times.iter().any(|t| quiet.iter().any(|q| (q.0 - 2 * MIN..q.1 + 2 * MIN).contains(t))) {
            return;
        }
        for (t, (kind, text)) in times.into_iter().zip(kinds) {
            out.push(event(t, kind, Some(mac), format!("{} {text}", named(mac))));
        }
    };
    for day in 3..29 {
        for last in COMMUTERS {
            let mac = DEVICES.iter().find(|d| d.mac.0[5] == last).expect("in the table").mac;
            pair(day, mac, 0.72, (8.5, 17.6), [(Left, "left"), (Joined, "joined")]);
        }
        let moves = [(Moved, "moved from Upstairs to the router"), (Moved, "moved from the router to Upstairs")];
        pair(day, WANDERER, 0.55, (7.4, 22.2), moves);
    }
    for d in &DEVICES {
        let Some(joined) = d.joined else { continue };
        if d.mac == GHOST {
            out.push(event(joined, Moved, Some(d.mac), format!("{} moved from the router to Garage", d.name)));
            continue;
        }
        let away = 2 * HOUR + (hash(d.seed(), 9) % (8 * HOUR as u64)) as i64;
        out.push(event(joined - away, Left, Some(d.mac), format!("{} left", d.name)));
        out.push(event(joined, Joined, Some(d.mac), format!("{} joined", d.name)));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::MemoryHistory;

    #[test]
    fn a_short_past_fits_the_plain_memory_history() {
        let h = MemoryHistory::default();
        let now = 1_768_440_030;
        seed(&h, now, 5, 3 * HOUR).unwrap();
        let m = h.inner.into_inner().unwrap();
        assert!((14_000..14_400).contains(&m.minutes.len()), "{}", m.minutes.len());
        assert_eq!(m.outages.len(), 1);
        assert!(m.devices.len() == DEVICES.len() && m.devices.values().all(|d| !d.is_new));
        assert!(m.events.iter().all(|e| e.at >= now - 5 * DAY));
        // The newest minute ends before the live story begins.
        assert_eq!(m.minutes.iter().map(|m| m.ts).max(), Some(now - 30 - 60));
    }

    /// Whatever the time of day and the time zone.
    #[test]
    fn nobody_leaves_twice() {
        for i in 0..300 {
            let (now, utc_offset) = (1_768_440_000 + i * 98_765, (i % 27 - 12) * HOUR);
            let mut all = events(now, utc_offset);
            all.sort_by_key(|e| e.at);
            assert!((110..190).contains(&all.len()), "{}", all.len());
            assert!(all[0].at > now - 30 * DAY && all[all.len() - 1].at < now - MIN);
            let mut gone = std::collections::HashSet::new();
            for e in all {
                match e.kind {
                    EventKind::Left => assert!(gone.insert(e.mac), "{e:?}"),
                    EventKind::Joined => assert!(gone.remove(&e.mac), "{e:?}"),
                    EventKind::Moved => assert!(!gone.contains(&e.mac), "{e:?}"),
                    _ => {}
                }
            }
        }
    }

    #[test]
    fn evenings_are_the_busy_time() {
        assert_eq!(evening(20 * HOUR + 1800), 1.0);
        assert!(evening(12 * HOUR) == 0.0 && evening(0) > 0.0 && evening(4 * HOUR) == 0.0);
    }
}
