//! The days before the demo: what a Phoniquiti that ran all along would have
//! saved.

use super::net::*;
use crate::history::History;
use crate::model::*;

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
/// Seen once, then gone: when, for how long.
const VISITORS: [(u8, u8, &str, i64, i64); 2] = [
    (0x00, 0x5e, "GUEST-LAPTOP", -(19 * DAY + 5 * HOUR + 1702), 4 * HOUR + 700),
    (0x02, 0x5f, "Violet phone", -(6 * DAY + 6 * HOUR + 958), 2 * HOUR + 95),
];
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
    Ok(())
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
        }
        ts += MIN;
    }
    Ok(())
}

/// 0 to 1: how busy the air is. It peaks at half past eight in the evening.
fn evening(second_of_day: i64) -> f64 {
    let off = (second_of_day - (20 * HOUR + 1800)).abs();
    let off = off.min(DAY - off);
    (1.0 - off as f64 / (4 * HOUR) as f64).max(0.0)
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
    ];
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
