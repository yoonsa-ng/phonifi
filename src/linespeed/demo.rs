//! Results for the fictional network. Nothing is measured.

use crate::config::Config;
use crate::model::*;
use crate::probe::speed::Speeds;
use crate::speedtest::chance;
use crate::store::Store;

/// The line as it was sold, in Mbit/s.
const DOWN: f64 = 800.0;
const UP: f64 = 90.0;
/// How long before the demo's start its last test was.
const LAST_TEST_AGO_S: i64 = 4_000;

/// A believable result. The same moment always gives the same one.
pub fn made_up(at: Ts, seconds: u32) -> Speeds {
    // Some evenings the whole street is online.
    let crowded = if chance(at, 11) > 0.8 { 0.72 + 0.15 * chance(at, 12) } else { 1.0 };
    let tenths = |n: f64| (n * 10.0).round() as f32 / 10.0;
    let down = DOWN * crowded * (1.03 - 0.08 * chance(at, 13));
    let up = UP * (1.02 - 0.06 * chance(at, 14));
    Speeds {
        down_mbps: tenths(down),
        up_mbps: tenths(up),
        ms: Some(tenths(9.0 + 4.0 * chance(at, 15))),
        bytes: ((down + up) * 1e6 / 8.0 * f64::from(seconds)) as u64,
    }
}

/// Fill the demo's store with the results of the days before `now`. Runs after
/// `demo::seed_history`.
pub fn seed(store: &Store, now: Ts) -> anyhow::Result<()> {
    let Some(test) = Config::demo().internet_speed else { return Ok(()) };
    let minutes = store.internet_minutes(0, now)?;
    let outages = store.internet_outages(0)?;
    let mut at = now - LAST_TEST_AGO_S;
    while minutes.first().is_some_and(|m| m.ts <= at) {
        // No minute: Phoniquiti itself was off.
        if minutes.binary_search_by_key(&at.div_euclid(60), |m| m.ts.div_euclid(60)).is_ok() {
            let out = outages.iter().any(|o| o.started_at <= at && o.ended_at.is_none_or(|end| at < end));
            let speeds = (!out).then(|| made_up(at, test.seconds));
            store.add_internet_speed(&InternetSpeed {
                id: 0,
                at,
                down_mbps: speeds.as_ref().map(|s| s.down_mbps),
                up_mbps: speeds.as_ref().map(|s| s.up_mbps),
                ms: speeds.as_ref().and_then(|s| s.ms),
                bytes: speeds.as_ref().map(|s| s.bytes),
                skipped: out.then(|| "The internet was out.".into()),
                requested: false,
            })?;
        }
        at -= i64::from(test.every_hours) * 3600;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    const NOW: Ts = 1_768_440_030;

    fn seeded() -> Vec<InternetSpeed> {
        let store = Store::open(Path::new(":memory:")).unwrap();
        crate::demo::seed_history(&store, NOW).unwrap();
        seed(&store, NOW).unwrap();
        store.internet_speeds(0).unwrap()
    }

    #[test]
    fn the_past_is_believable_and_fixed() {
        let tests = seeded();
        assert_eq!(tests, seeded());
        assert!((24..=121).contains(&tests.len()), "{}", tests.len());
        assert_eq!(tests.last().unwrap().at, NOW - LAST_TEST_AGO_S);
        for t in &tests {
            assert_eq!(t.skipped.is_none(), t.down_mbps.is_some(), "{t:?}");
            if let (Some(down), Some(up)) = (t.down_mbps, t.up_mbps) {
                assert!((500.0..=830.0).contains(&down) && (80.0..=95.0).contains(&up), "{t:?}");
            }
        }
        assert!(tests.iter().filter(|t| t.down_mbps.is_some_and(|m| m < 720.0)).count() > 3);
    }
}
