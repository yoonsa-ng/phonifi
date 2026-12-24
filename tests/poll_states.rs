//! How a satellite's state follows from the checks.

mod poll_support;

use phoniquiti::config::Aliases;
use phoniquiti::health::Checks;
use phoniquiti::history::MemoryHistory;
use phoniquiti::model::*;
use phoniquiti::poll::Engine;
use phoniquiti::source::{RawPoll, SourceError};
use poll_support::*;
use std::sync::Arc;
use SatState::*;

fn state(s: &Snapshot) -> SatState {
    s.satellites[0].state
}

#[test]
fn every_row_of_the_table() {
    const Y: Option<bool> = Some(true);
    const N: Option<bool> = Some(false);
    const X: Option<bool> = None;
    for (backhaul, ping, canary, verdict) in [
        (Y, Y, Y, Some(Up)),
        (Y, Y, X, Some(Up)),
        (Y, X, Y, Some(Up)),
        (Y, X, X, Some(Up)),
        (Y, N, N, Some(Hung)),
        // Some units ignore pings.
        (Y, N, X, Some(Degraded)),
        (Y, N, Y, Some(Degraded)),
        (Y, Y, N, Some(Degraded)),
        (Y, X, N, Some(Degraded)),
        (N, N, N, Some(Down)),
        (N, N, X, Some(Down)),
        (N, X, N, Some(Down)),
        (N, X, X, Some(Down)),
        (N, Y, Y, Some(Degraded)),
        (N, Y, N, Some(Degraded)),
        (N, N, Y, Some(Degraded)),
        (N, Y, X, Some(Degraded)),
        (N, X, Y, Some(Degraded)),
        // Without a word about the link, silence proves nothing.
        (X, X, X, None),
        (X, N, X, None),
        (X, X, N, None),
        (X, N, N, None),
        (X, Y, Y, Some(Up)),
        (X, Y, X, Some(Up)),
        (X, X, Y, Some(Up)),
        (X, Y, N, Some(Degraded)),
        (X, N, Y, Some(Degraded)),
    ] {
        let checks = Checks { backhaul, ping, canary };
        assert_eq!(checks.verdict(), verdict, "{checks:?}");
        if verdict == Some(Up) {
            assert!(checks.failing().is_empty());
        }
    }
    let all = Checks { backhaul: N, ping: N, canary: N };
    assert_eq!(all.failing(), [Check::Backhaul, Check::Ping, Check::Canary]);
}

#[test]
fn a_change_takes_two_polls_in_a_row() {
    let mut w = World::new();
    let s = w.step();
    assert_eq!((state(&s), s.satellites[0].since), (Up, Some(T0)));
    w.down();
    let s = w.step();
    assert_eq!((state(&s), s.satellites[0].failing.len()), (Up, 0));
    let s = w.step();
    assert_eq!((state(&s), s.satellites[0].since), (Down, Some(T0 + 10)));
    assert_eq!(s.satellites[0].failing, [Check::Backhaul, Check::Ping, Check::Canary]);
    assert_eq!(s.satellites[0].backhaul, None);
    w.up();
    assert_eq!(state(&w.step()), Down);
    let s = w.step();
    assert_eq!((state(&s), s.satellites[0].since), (Up, Some(T0 + 30)));
}

#[test]
fn flapping_changes_nothing() {
    let mut w = World::new();
    w.step();
    for _ in 0..50 {
        w.down();
        assert_eq!(state(&w.step()), Up);
        w.up();
        assert_eq!(state(&w.step()), Up);
        w.hung();
        assert_eq!(state(&w.step()), Up);
        w.deaf();
        assert_eq!(state(&w.step()), Up);
    }
    assert_eq!((w.outages(), w.events()), (vec![], vec![]));
    // A failed poll in between breaks the row, too.
    for _ in 0..10 {
        w.down();
        assert_eq!(state(&w.step()), Up);
        assert_eq!(state(&w.fail()), Up);
    }
    assert_eq!(w.outages(), []);
}

#[test]
fn the_first_poll_counts_unless_it_is_bad_news() {
    let mut w = World::new();
    w.deaf();
    let s = w.step();
    assert_eq!((state(&s), s.satellites[0].failing.clone()), (Degraded, vec![Check::Ping]));
    for (bad, set) in [(Hung, World::hung as fn(&mut World)), (Down, World::down)] {
        let mut w = World::new();
        set(&mut w);
        assert_eq!(state(&w.step()), Unknown);
        assert_eq!(w.outages(), []);
        let s = w.step();
        assert_eq!((state(&s), s.satellites[0].since), (bad, Some(T0)));
        assert_eq!(w.outages()[0].started_at, T0);
    }
}

#[test]
fn without_a_canary_silence_is_not_a_hang() {
    let mut w = World::new();
    w.canary = None;
    w.step();
    w.hung();
    let s = w.steps(30);
    assert_eq!((state(&s), s.satellites[0].failing.clone()), (Degraded, vec![Check::Ping]));
    assert_eq!(w.outages(), []);
    w.down();
    assert_eq!(state(&w.steps(2)), Down);
}

#[test]
fn the_canary_speaks_for_the_first_satellite_only() {
    let mut w = World::new();
    w.poll.satellites.push(report(GARAGE, "192.168.50.25"));
    w.poll.stations.push(link(GARAGE_RADIO));
    w.canary = Some(false);
    let s = w.steps(2);
    assert_eq!((s.satellites[0].state, s.satellites[1].state), (Degraded, Up));
}

#[test]
fn without_a_backhaul_list_the_status_decides() {
    // The router removes the radio while the satellite is gone.
    let mut w = World::new();
    w.step();
    w.down();
    w.poll.radios.retain(|r| r.role != RadioRole::Backhaul);
    assert_eq!(state(&w.steps(2)), Down);

    // Gone from the list, although the status lags behind.
    let mut w = World::new();
    w.step();
    w.down();
    w.poll.satellites[0].status = Some(2);
    assert_eq!(state(&w.steps(2)), Down);
    // Without the list, that status is all there is.
    w.poll.radios.retain(|r| r.role != RadioRole::Backhaul);
    assert_eq!(state(&w.steps(2)), Hung);

    // One backhaul radio went, the other is empty.
    let mut w = World::new();
    w.poll.radios.push(radio("ath11", RadioRole::Backhaul, 2462));
    w.step();
    w.down();
    w.poll.radios.retain(|r| r.name != "ath2");
    assert_eq!(state(&w.steps(2)), Down);
}

/// Without a topology no radio has a role.
#[test]
fn without_roles_any_list_will_do() {
    let mut w = World::new();
    for r in &mut w.poll.radios {
        r.role = RadioRole::Unknown;
    }
    w.poll.stations.push(station("ath0", phone(0x31)));
    w.poll.satellites[0].status = None;
    let s = w.step();
    assert_eq!(state(&s), Up);
    assert_eq!(s.satellites[0].backhaul.as_ref().unwrap().tx_mbps, Some(1921));
    // Its radio is not a device, whichever list it is on.
    assert_eq!(s.clients.iter().map(|c| c.mac).collect::<Vec<_>>(), [phone(0x31)]);
    w.poll.stations[0].radio = "ath0".into();
    let s = w.step();
    assert_eq!((state(&s), s.clients.len()), (Up, 1));

    // Not on any list: the status decides.
    w.poll.stations.remove(0);
    w.poll.satellites[0].status = Some(3);
    assert_eq!(state(&w.steps(3)), Up);
    w.poll.satellites[0].status = Some(0);
    w.poll.satellites[0].ping_ok = Some(false);
    w.canary = Some(false);
    assert_eq!(state(&w.steps(2)), Down);
}

#[test]
fn a_poll_that_was_cut_off_says_nothing_bad() {
    // Cut before the satellites, and at the ping.
    for keep_report in [false, true] {
        let mut w = World::new();
        w.poll.stations.push(station("ath0", phone(0x31)));
        w.poll.satellite_clients = vec![on_satellite(UPSTAIRS, phone(0x71))];
        w.step();
        let whole = w.poll.clone();
        w.poll.complete = false;
        w.poll.satellite_clients.clear();
        if keep_report {
            w.poll.satellites[0].ping_ok = None;
        } else {
            w.poll.satellites.clear();
            w.poll.stations.clear();
        }
        w.canary = None;
        let s = w.steps(20);
        assert_eq!((state(&s), s.satellites.len(), s.clients.len()), (Up, 1, 2));
        assert_eq!(s.satellites[0].backhaul.as_ref().unwrap().tx_mbps, Some(1921));
        assert_eq!((w.events(), w.outages()), (vec![], vec![]));

        // Nor does it end an outage.
        (w.poll, w.canary) = (whole.clone(), Some(true));
        w.step();
        w.down();
        w.steps(2);
        w.poll = RouterPoll { complete: false, ..RouterPoll::default() };
        w.canary = None;
        assert_eq!(state(&w.steps(20)), Down);
        assert_eq!(w.outages()[0].ended_at, None);
    }
}

#[test]
fn a_missing_ping_result_is_no_failed_ping() {
    let mut w = World::new();
    w.poll.satellites[0].ping_ok = None;
    assert_eq!(state(&w.steps(3)), Up);
}

#[test]
fn a_silent_router_makes_the_state_unknown() {
    let mut w = World::new();
    w.poll.stations.push(station("ath0", phone(0x31)));
    w.step();
    let s = w.fails(2);
    assert_eq!((state(&s), s.freshness.stale, s.freshness.age_s), (Up, false, Some(20)));
    assert!(!s.router.reachable);
    let s = w.fail();
    assert_eq!((state(&s), s.freshness.stale, s.freshness.last_good_poll), (Unknown, true, Some(T0)));
    assert_eq!(s.freshness.error.as_deref(), Some("The router did not answer."));
    // The last known data stays.
    assert_eq!((s.clients.len(), s.satellites[0].name.as_str()), (1, "Upstairs"));
    let s = w.fails(300);
    assert_eq!(state(&s), Unknown);
    let s = w.step();
    assert_eq!((state(&s), s.freshness.stale, s.freshness.error), (Up, false, None));
    // Nothing happened to the satellite, as far as anybody knows.
    assert_eq!(s.satellites[0].since, Some(T0));
    assert_eq!(w.events(), ["The router did not answer", "The router answers again after 51 min"]);
    assert_eq!(w.outages(), []);
}

#[test]
fn one_failed_poll_is_no_event() {
    let mut w = World::new();
    for _ in 0..5 {
        w.step();
        w.fail();
    }
    w.step();
    assert_eq!(w.events(), [] as [&str; 0]);
    w.engine.fail(w.now + 10, &SourceError::KeyRefused);
    w.engine.fail(w.now + 20, &SourceError::KeyRefused);
    assert_eq!(w.events(), ["The router refused Phoniquiti's key"]);
}

#[test]
fn before_the_first_good_poll() {
    let mut w = World::new();
    let s = w.engine.empty(T0);
    assert!(s.freshness.stale && !s.router.reachable && s.satellites.is_empty());
    let s = w.fails(3);
    assert!(s.freshness.stale && s.freshness.last_good_poll.is_none() && s.satellites.is_empty());
    assert_eq!(s.freshness.error.as_deref(), Some("The router did not answer."));
}

#[test]
fn a_raw_poll_without_anything_in_it_is_a_failure() {
    let mut w = World::new();
    w.step();
    let raw = RawPoll { taken_at: T0 + 10, text: b"@@phoniquiti 1\n".to_vec(), canary_ok: Some(false) };
    let s = w.engine.ingest(T0 + 10, Ok(raw));
    assert!(!s.router.reachable);
    assert!(s.freshness.error.unwrap().starts_with("The router's answer made no sense"));
    assert_eq!(s.satellites[0].state, Up);
}

#[test]
fn problems_are_passed_on() {
    let mut w = World::new();
    w.poll.problems = vec!["The router's answer was cut off.".into()];
    w.poll.complete = false;
    assert_eq!(w.step().freshness.problems, w.poll.problems);
}

#[test]
fn satellites_have_names() {
    let names = |config_extra: &str, aliases: Aliases, device_name: &str| {
        let history = Arc::new(MemoryHistory::default());
        let mut engine = Engine::new(&config(config_extra), aliases, history, false);
        let mut poll = World::new().poll;
        poll.satellites.push(report(GARAGE, "192.168.50.25"));
        poll.devices = vec![device(UPSTAIRS, device_name, Link::Wifi, ROUTER)];
        let first: Vec<String> = engine.apply(T0, &poll, None).satellites.into_iter().map(|s| s.name).collect();
        // A shorter poll does not take the name away.
        poll.devices.clear();
        let second: Vec<String> = engine.apply(T0 + 10, &poll, None).satellites.into_iter().map(|s| s.name).collect();
        assert_eq!(first, second);
        first
    };
    let alias = Aliases::from([(UPSTAIRS, "From the aliases".to_string())]);
    let configured = "[satellite_names]\n'00:00:5e:00:53:10' = 'Configured'\n";
    assert_eq!(names(configured, alias.clone(), "Named"), ["Configured", "Satellite 2"]);
    assert_eq!(names("", alias, "Named"), ["From the aliases", "Satellite 2"]);
    assert_eq!(names("", Aliases::new(), "Named"), ["Named", "Satellite 2"]);
    assert_eq!(names("", Aliases::new(), "sxs80"), ["Satellite", "Satellite 2"]);
}

#[test]
fn a_satellite_that_was_removed_is_forgotten() {
    let mut w = World::new();
    w.poll.satellites.push(report(GARAGE, "192.168.50.25"));
    w.poll.stations.push(link(GARAGE_RADIO));
    w.step();
    w.poll.satellites.pop();
    w.poll.stations.pop();
    let s = w.steps(30);
    assert_eq!((s.satellites.len(), s.satellites[1].state), (2, Up));
    assert_eq!(w.steps(31).satellites.len(), 1);
    assert_eq!(w.outages(), []);
}

/// The clock is set, or jumps back an hour, while everything goes on.
#[test]
fn a_jumping_clock_does_no_harm() {
    for jump in [-3600, 3600, -86_400 * 400, -T0] {
        let mut w = World::new();
        w.poll.stations.push(station("ath0", phone(0x31)));
        w.poll.link_events = vec![lost(T0 - 5000), returned(T0 - 4000)];
        w.steps(5);
        w.down();
        w.steps(4);
        w.now += jump;
        assert_eq!(state(&w.steps(4)), Down);
        w.fails(2);
        w.now -= jump;
        w.fails(5);
        w.up();
        assert_eq!(state(&w.steps(3)), Up);
        assert!(w.outages().iter().all(|o| o.ended_at.is_some_and(|end| end >= o.started_at) && o.dark_s >= 0));
    }
}
