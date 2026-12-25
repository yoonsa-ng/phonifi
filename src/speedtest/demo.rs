//! Results for the fictional network. Nothing is run.

use super::iperf::{tenths, Measured};
use super::not_up;
use crate::config::Config;
use crate::demo::{DemoSource, Scene};
use crate::history::MemoryHistory;
use crate::model::*;
use crate::poll::Engine;
use crate::store::Store;
use std::sync::Arc;

/// What a cable of 1 Gbit/s lets through at best.
const CABLE_MBPS: f64 = 938.0;
/// Of the speed that the radios claim, this much is left for data.
const USABLE: f64 = 0.62;
/// How long before the demo's start its last test was. With this, two of the
/// hourly tests of the past fall into an outage.
const LAST_TEST_AGO_S: i64 = 1600;
/// Hourly tests of the past that met a busy network, one in so many.
const BUSY_ONE_IN: u64 = 28;

/// A believable result for a link of this speed. The same moment always gives
/// the same one.
pub fn made_up(link_mbps: Option<u32>, seconds: u32, at: Ts) -> Measured {
    let link = link_mbps.map_or(CABLE_MBPS, |m| f64::from(m) * USABLE);
    let loss = 0.012 * chance(at, 1);
    Measured {
        mbps: tenths(link.min(CABLE_MBPS) * (1.0 - loss)),
        retransmits: Some((chance(at, 2) * 45.0) as u32),
        seconds: seconds as f32,
    }
}

/// Fill the demo's store with the results of the days before `now`. Runs after
/// `demo::seed_history`.
pub fn seed(store: &Store, now: Ts) -> anyhow::Result<()> {
    let config = Config::demo();
    let Some(test) = &config.speedtest else { return Ok(()) };
    // The satellite that the live demo will test.
    let poll = DemoSource::with_scene(now, Scene::Calm).at(now);
    let first = Engine::new(&config, Default::default(), Arc::new(MemoryHistory::default()), true).ingest(now, poll);
    let Some(satellite) = first.satellites.first() else { return Ok(()) };

    let minutes = store.minutes(&satellite.mac, 0, now)?;
    let outages = store.outages(0)?;
    let every_s = i64::from(test.every_minutes) * 60;
    let mut at = now - LAST_TEST_AGO_S;
    while minutes.first().is_some_and(|m| m.ts <= at) {
        // No minute: Phoniquiti itself was off.
        if let Ok(i) = minutes.binary_search_by_key(&at.div_euclid(60), |m| m.ts.div_euclid(60)) {
            let minute = &minutes[i];
            let dark = outages
                .iter()
                .any(|o| o.satellite == satellite.mac && o.started_at <= at && o.ended_at.is_none_or(|end| at < end));
            let link = minute.tx_mbps.map(|tx| tx.max as u32);
            let up = minute.state == SatState::Up && !dark;
            let mut result = made_up(link, test.seconds, at);
            if pick(at, 3) % BUSY_ONE_IN == 0 {
                result.mbps = tenths(f64::from(result.mbps) * (0.72 + 0.2 * chance(at, 4)));
                result.retransmits = Some(80 + (chance(at, 5) * 400.0) as u32);
            }
            store.add_speed_test(&SpeedTest {
                id: 0,
                at,
                satellite: Some(satellite.mac),
                mbps: up.then_some(result.mbps),
                retransmits: result.retransmits.filter(|_| up),
                seconds: up.then_some(result.seconds),
                negotiated_mbps: link,
                skipped: (!up).then(|| not_up(&satellite.name, minute.state, "was")),
                requested: false,
            })?;
        }
        at -= every_s;
    }
    Ok(())
}

/// SplitMix64: the same numbers always give the same answer.
fn pick(seed: Ts, salt: u64) -> u64 {
    let mut z = (seed as u64 ^ (salt << 48)).wrapping_add(0x9e37_79b9_7f4a_7c15);
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

/// 0 to 1.
pub(crate) fn chance(seed: Ts, salt: u64) -> f64 {
    (pick(seed, salt) >> 11) as f64 / (1u64 << 53) as f64
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    const NOW: Ts = 1_768_440_030;

    fn seeded(now: Ts) -> (Store, Vec<SpeedTest>) {
        let store = Store::open(Path::new(":memory:")).unwrap();
        crate::demo::seed_history(&store, now).unwrap();
        seed(&store, now).unwrap();
        let tests = store.speed_tests(0).unwrap();
        (store, tests)
    }

    #[test]
    fn a_result_fits_its_link() {
        for at in 0..500 {
            let healthy = made_up(Some(1921), 5, at);
            assert!((925.0..=938.0).contains(&healthy.mbps) && healthy.seconds == 5.0, "{healthy:?}");
            let slow = made_up(Some(1000), 5, at).mbps;
            assert!((600.0..=620.0).contains(&slow), "{slow}");
        }
        assert_eq!(made_up(Some(1921), 5, 7), made_up(Some(1921), 5, 7));
    }

    #[test]
    fn the_past_agrees_with_the_history() {
        let (store, tests) = seeded(NOW);
        assert!((700..=720).contains(&tests.len()), "{}", tests.len());
        assert_eq!(tests.last().unwrap().at, NOW - LAST_TEST_AGO_S);
        let satellite = tests[0].satellite.unwrap();
        let outages: Vec<Outage> = store.outages(0).unwrap().into_iter().filter(|o| o.satellite == satellite).collect();
        assert_eq!(outages.len(), 4);
        let mut skipped = 0;
        for t in &tests {
            let minutes = store.minutes(&satellite, t.at.div_euclid(60) * 60, t.at + 1).unwrap();
            let up = minutes[0].state == SatState::Up;
            assert_eq!((t.satellite, t.requested, t.mbps.is_some()), (Some(satellite), false, up), "{t:?}");
            assert_eq!(t.skipped.is_none(), up, "{t:?}");
            if outages.iter().any(|o| (o.started_at..o.ended_at.unwrap()).contains(&t.at)) {
                assert!(!up);
                skipped += 1;
            }
            if let Some(mbps) = t.mbps {
                assert!((640.0..=938.0).contains(&mbps), "{t:?}");
            }
        }
        assert_eq!(skipped, 2);
        assert!(tests.windows(2).all(|w| (w[1].at - w[0].at) % 3600 == 0));
        let slow = tests.iter().filter(|t| t.mbps.is_some_and(|m| m < 900.0)).count();
        assert!((10..50).contains(&slow), "{slow}");
    }

    #[test]
    fn the_past_is_fixed() {
        assert_eq!(seeded(NOW).1, seeded(NOW).1);
        // Whatever the time.
        for i in 1..4 {
            assert!(seeded(NOW + i * 98_765).1.len() > 700);
        }
    }
}
