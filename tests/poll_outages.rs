//! Outages: what the polls see, and what the router's log adds.

mod poll_support;

use phoniquiti::history::{History, MemoryHistory};
use phoniquiti::model::*;
use poll_support::*;
use std::sync::Arc;
use SatState::*;

#[test]
fn a_hang() {
    let mut w = World::new();
    w.poll.link_events = vec![lost(T0 - 90_000), returned(T0 - 89_000)];
    w.history.save_outage(&outage(Down, T0 - 90_000, T0 - 89_000)).unwrap();
    w.until(T0 + 600);
    w.hung();
    let s = w.until(T0 + 620);
    assert_eq!((s.satellites[0].state, s.satellites[0].failing.clone()), (Hung, vec![Check::Ping, Check::Canary]));
    // The link is still there to show.
    assert!(s.satellites[0].backhaul.is_some());
    let open = Outage { ended_at: None, dark_s: 10, ..outage(Hung, T0 + 610, T0 + 620) };
    assert_eq!(w.outages()[1], open);
    // Saved while it lasts, at least every minute.
    for minute in 1..10 {
        w.until(T0 + 620 + minute * 60);
        assert!(w.outages()[1].dark_s >= minute * 60 - 50, "minute {minute}");
    }
    w.up();
    w.until(T0 + 1300);
    assert_eq!(w.outages()[1..], [outage(Hung, T0 + 610, T0 + 1170)]);
    assert_eq!(
        w.events(),
        ["Upstairs stopped answering (up for at least 10 min before)", "Upstairs is back after 9 min"]
    );
}

#[test]
fn a_drop_with_an_aftershock() {
    let mut w = World::new();
    w.until(T0 + 100);
    w.down();
    w.until(T0 + 400);
    w.up();
    w.until(T0 + 460);
    w.down();
    w.until(T0 + 500);
    w.up();
    // Five more minutes, then another drop: that is a new outage.
    w.until(T0 + 800);
    w.down();
    w.until(T0 + 900);
    w.up();
    w.until(T0 + 1000);
    let first = Outage { aftershocks: 1, dark_s: 300 + 40, ..outage(Down, T0 + 110, T0 + 510) };
    assert_eq!(w.outages(), [first, outage(Down, T0 + 810, T0 + 910)]);
    assert_eq!(w.memory().outages.len(), 2);
}

#[test]
fn a_hang_that_ends_in_a_drop_is_one_outage() {
    let mut w = World::new();
    w.step();
    w.hung();
    w.until(T0 + 300);
    w.down();
    w.until(T0 + 400);
    // The satellite takes a while to work again.
    w.poll.link_events = vec![lost(T0 + 304), returned(T0 + 396)];
    w.hung();
    w.until(T0 + 700);
    w.up();
    w.until(T0 + 800);
    // The log's drop is the middle of it, and changes neither end.
    assert_eq!(w.outages(), [outage(Down, T0 + 10, T0 + 710)]);
    assert_eq!(
        w.events(),
        [
            "Upstairs stopped answering (up for at least 10 s before)",
            "Upstairs disconnected (not answering for 5 min before)",
            "Upstairs stopped answering (disconnected for 2 min before)",
            "Upstairs is back after 12 min",
        ]
    );
}

#[test]
fn a_degraded_satellite_ends_the_outage() {
    let mut w = World::new();
    w.step();
    w.down();
    w.until(T0 + 200);
    w.deaf();
    w.until(T0 + 400);
    assert_eq!(w.outages(), [outage(Down, T0 + 10, T0 + 210)]);
    w.up();
    w.until(T0 + 500);
    let events = [
        "Upstairs disconnected (up for at least 10 s before)",
        "Upstairs answers only some checks (disconnected for 3 min before)",
        "Upstairs is back after 3 min",
    ];
    assert_eq!(w.events(), events);
}

#[test]
fn the_log_has_the_exact_times() {
    for late in [0, 60] {
        let mut w = World::new();
        w.until(T0 + 100);
        w.down();
        // The log may be a little behind the polls.
        w.until(T0 + 110 + late);
        w.poll.link_events = vec![lost(T0 + 103)];
        w.until(T0 + 180);
        let o = &w.outages()[0];
        assert_eq!((o.started_at, o.ended_at), (T0 + 103, None));
        assert!((10..=77).contains(&o.dark_s), "{}", o.dark_s);
        w.until(T0 + 400);
        w.up();
        w.until(T0 + 410 + late);
        w.poll.link_events.push(returned(T0 + 404));
        w.until(T0 + 600);
        assert_eq!(w.outages(), [outage(Down, T0 + 103, T0 + 404)], "late by {late}");
    }
}

/// The log can also be behind in its own clock.
#[test]
fn a_log_that_is_off_by_a_minute_still_means_the_same_outage() {
    for shift in [-110, -60, 60, 110] {
        let mut w = World::new();
        w.until(T0 + 200);
        w.down();
        w.poll.link_events = vec![lost(T0 + 205 + shift)];
        w.until(T0 + 230);
        w.up();
        w.poll.link_events.push(returned(T0 + 235 + shift));
        w.until(T0 + 900);
        // It was already gone in the poll at 210.
        let start = T0 + 205.min(210 - shift) + shift;
        assert_eq!(w.outages(), [outage(Down, start, T0 + 235 + shift)], "{shift}");
    }
}

#[test]
fn an_aftershock_too_short_for_the_polls() {
    let mut w = World::new();
    w.until(T0 + 100);
    w.down();
    w.poll.link_events = vec![lost(T0 + 103)];
    w.until(T0 + 400);
    w.up();
    w.poll.link_events.push(returned(T0 + 404));
    w.until(T0 + 440);
    w.poll.link_events.extend([lost(T0 + 442), returned(T0 + 449)]);
    w.until(T0 + 900);
    let both = Outage { aftershocks: 1, dark_s: 301 + 7, ..outage(Down, T0 + 103, T0 + 449) };
    assert_eq!(w.outages(), [both]);
}

#[test]
fn a_drop_too_short_for_the_polls() {
    let mut w = World::new();
    w.until(T0 + 100);
    w.poll.link_events = vec![lost(T0 + 102)];
    w.until(T0 + 110);
    assert_eq!(w.outages(), [], "a loss without a return is left to the polls");
    w.poll.link_events.push(returned(T0 + 113));
    w.until(T0 + 900);
    assert_eq!(w.outages(), [outage(Down, T0 + 102, T0 + 113)]);
}

/// The aftershock is a drop of its own by the polls, but not by the log.
#[test]
fn two_outages_never_overlap() {
    let mut w = World::new();
    w.until(T0 + 100);
    w.down();
    w.poll.link_events = vec![lost(T0 + 101)];
    w.until(T0 + 400);
    w.up();
    w.poll.link_events.push(returned(T0 + 401));
    w.until(T0 + 520);
    w.down();
    w.until(T0 + 550);
    w.poll.link_events.push(lost(T0 + 519));
    w.until(T0 + 700);
    w.up();
    w.poll.link_events.push(returned(T0 + 701));
    for _ in 0..3 {
        w.until(w.now + 100);
        assert_eq!(w.outages(), [outage(Down, T0 + 101, T0 + 401), outage(Down, T0 + 519, T0 + 701)]);
        w.restart();
    }
}

// ---------------------------------------------------------------------------
// Restarts
// ---------------------------------------------------------------------------

#[test]
fn a_restart_during_an_outage() {
    // Still dark afterwards: the same outage goes on.
    let mut w = World::new();
    w.step();
    w.hung();
    w.until(T0 + 200);
    w.new_events();
    w.restart();
    w.now += 300;
    assert_eq!(w.step().satellites[0].state, Unknown);
    let s = w.step();
    assert_eq!((s.satellites[0].state, s.satellites[0].since), (Hung, Some(T0 + 10)));
    assert_eq!(w.outages().len(), 1);
    w.until(T0 + 600);
    w.up();
    w.until(T0 + 700);
    assert_eq!(w.outages(), [outage(Hung, T0 + 10, T0 + 610)]);
    assert_eq!(w.new_events(), ["Upstairs is back after 10 min"]);
    // How long it has been up is known now, but not after another restart.
    w.down();
    w.until(T0 + 910);
    assert_eq!(w.new_events(), ["Upstairs disconnected (up for 2 min before)"]);
    w.up();
    w.until(T0 + 2000);
    w.restart();
    w.until(T0 + 2300);
    w.new_events();
    w.down();
    w.until(T0 + 2400);
    assert_eq!(w.new_events(), ["Upstairs disconnected (up for at least 5 min before)"]);

    // Working again afterwards: it is over, but nobody watched it to the end.
    let mut w = World::new();
    w.step();
    w.hung();
    w.until(T0 + 200);
    w.restart();
    w.up();
    w.now += 300;
    w.new_events();
    assert_eq!(w.step().satellites[0].state, Up);
    let o = &w.outages()[0];
    assert_eq!((o.started_at, o.ended_at, o.kind), (T0 + 10, Some(T0 + 510), Hung));
    assert!((130..=190).contains(&o.dark_s), "{}", o.dark_s);
    assert_eq!(w.events(), ["Upstairs is back"]);
}

#[test]
fn a_restart_during_a_drop_that_the_log_saw_end() {
    let mut w = World::new();
    w.until(T0 + 100);
    w.down();
    w.poll.link_events = vec![lost(T0 + 103)];
    w.until(T0 + 200);
    // Down for good at 300; back, and gone once more, while nobody watched.
    w.restart();
    w.poll.link_events.extend([returned(T0 + 317), lost(T0 + 2000), returned(T0 + 2050)]);
    w.up();
    w.now = T0 + 4990;
    let expected = [outage(Down, T0 + 103, T0 + 317), outage(Down, T0 + 2000, T0 + 2050)];
    assert_eq!(w.step().satellites[0].state, Up);
    assert_eq!(w.outages(), expected);
    w.until(T0 + 6000);
    assert_eq!(w.outages(), expected);

    // The same, but it is gone a third time when Phoniquiti returns.
    w.restart();
    w.down();
    w.poll.link_events.push(lost(T0 + 7001));
    w.now = T0 + 8990;
    w.steps(3);
    let open = Outage { ended_at: None, ..outage(Down, T0 + 7001, T0 + 9010) };
    assert_eq!(w.outages()[2], open);
    assert_eq!(w.outages()[..2], expected);
}

#[test]
fn the_log_does_not_end_a_hang() {
    // While running,
    let mut w = World::new();
    w.step();
    w.hung();
    w.until(T0 + 300);
    w.poll.link_events = vec![lost(T0 + 200), returned(T0 + 210)];
    w.until(T0 + 400);
    let o = &w.outages()[0];
    assert_eq!((w.outages().len(), o.started_at, o.ended_at, o.aftershocks), (1, T0 + 10, None, 0));
    // and after a restart.
    w.restart();
    w.poll.link_events.extend([lost(T0 + 500), returned(T0 + 510)]);
    w.now = T0 + 990;
    w.steps(5);
    assert_eq!((w.outages().len(), w.outages()[0].ended_at), (1, None));
    w.up();
    w.steps(5);
    assert_eq!(w.outages(), [outage(Hung, T0 + 10, T0 + 1050)]);
}

// ---------------------------------------------------------------------------
// Drops from before
// ---------------------------------------------------------------------------

/// Five drops: three apart, two that belong together.
fn old_log() -> Vec<LinkEvent> {
    let at = |s| T0 - 300_000 + s;
    vec![
        // Its beginning has already left the log.
        returned(at(-50_000)),
        lost(at(0)),
        returned(at(997)),
        lost(at(20_000)),
        returned(at(20_030)),
        lost(at(20_100)),
        returned(at(20_107)),
        lost(at(90_000)),
        returned(at(90_020)),
        lost(at(200_000)),
        returned(at(203_600)),
    ]
}
fn old_outages() -> Vec<Outage> {
    let at = |s| T0 - 300_000 + s;
    vec![
        outage(Down, at(0), at(997)),
        Outage { aftershocks: 1, dark_s: 37, ..outage(Down, at(20_000), at(20_107)) },
        outage(Down, at(90_000), at(90_020)),
        outage(Down, at(200_000), at(203_600)),
    ]
}

#[test]
fn drops_from_before_are_stored_once() {
    let mut w = World::new();
    w.poll.link_events = old_log();
    w.step();
    assert_eq!(w.outages(), old_outages());
    for _ in 0..3 {
        w.steps(10);
        w.restart();
        w.steps(10);
        assert_eq!(w.outages(), old_outages());
    }
    assert_eq!(w.memory().outages.len(), 4);
    assert_eq!(w.events(), [] as [&str; 0]);

    // The log moves on: its oldest lines disappear one by one.
    while !w.poll.link_events.is_empty() {
        w.restart();
        w.steps(3);
        assert_eq!(w.outages(), old_outages(), "{} lines left", w.poll.link_events.len());
        w.poll.link_events.remove(0);
    }
}

#[test]
fn only_the_drops_after_the_last_outage_are_new() {
    // Two of them were stored by an earlier run, one of those by its polls
    // alone, some seconds off. Older ones it never knew stay unknown.
    let all = old_outages();
    let history = Arc::new(MemoryHistory::default());
    history.save_outage(&all[1]).unwrap();
    let seen = Outage {
        ended_at: Some(all[2].started_at + 28),
        dark_s: 21,
        started_at: all[2].started_at + 7,
        ..all[2].clone()
    };
    history.save_outage(&seen).unwrap();
    let mut w = World::with(history);
    w.poll.link_events = old_log();
    let expected = [all[1].clone(), seen, all[3].clone()];
    for _ in 0..3 {
        w.steps(5);
        assert_eq!(w.outages(), expected);
        w.restart();
    }
    // A new one is added to the old.
    w.poll.link_events.extend([lost(w.now + 3), returned(w.now + 9)]);
    let newest = outage(Down, w.now + 3, w.now + 9);
    for _ in 0..3 {
        w.steps(5);
        assert_eq!(w.outages()[..3], expected);
        assert_eq!(w.outages()[3..], [newest.clone()]);
        w.restart();
    }
}

/// An aftershock that came while Phoniquiti was not running, and one whose
/// first drop has left the log.
#[test]
fn a_late_aftershock_joins_its_outage() {
    let first = outage(Hung, T0 - 5000, T0 - 4000);
    let history = Arc::new(MemoryHistory::default());
    history.save_outage(&first).unwrap();
    let mut w = World::with(history);
    w.poll.link_events = vec![lost(T0 - 3920), returned(T0 - 3900)];
    let both = Outage { kind: Down, aftershocks: 1, dark_s: 1020, ended_at: Some(T0 - 3900), ..first };
    for _ in 0..3 {
        w.steps(2);
        assert_eq!(w.outages(), [both.clone()]);
        w.restart();
    }
}

#[test]
fn a_first_start_during_a_drop() {
    let mut w = World::new();
    w.down();
    w.poll.link_events = vec![lost(T0 - 9000), returned(T0 - 8000), lost(T0 - 555)];
    let s = w.steps(2);
    assert_eq!(s.satellites[0].since, Some(T0 - 555));
    let open = Outage { ended_at: None, dark_s: 565, ..outage(Down, T0 - 555, T0) };
    assert_eq!(w.outages(), [outage(Down, T0 - 9000, T0 - 8000), open]);
    w.up();
    w.poll.link_events.push(returned(T0 + 12));
    w.steps(3);
    assert_eq!(w.outages()[1], outage(Down, T0 - 555, T0 + 12));
}

/// Some lines cannot be true: the clock was not set yet, or is ahead. The log
/// starts empty when the router boots.
#[test]
fn lines_from_before_the_boot_are_not_believed() {
    let mut w = World::new();
    w.poll.system.uptime_s = Some(5000);
    w.poll.link_events = vec![lost(1_600_000_000), returned(T0 - 4000), lost(T0 + 9000), returned(T0 + 9100)];
    w.steps(5);
    assert_eq!(w.outages(), []);
    // An old loss without a return says nothing about a drop now.
    w.poll.system.uptime_s = None;
    w.poll.link_events = vec![lost(T0 - 50_000)];
    w.steps(5);
    w.down();
    let start = w.now + 10;
    w.steps(5);
    assert_eq!(w.outages()[0].started_at, start);
}

#[test]
fn each_satellite_has_its_own_outages() {
    let mut w = World::new();
    w.poll.satellites.push(report(GARAGE, "192.168.50.25"));
    w.poll.stations.push(link(GARAGE_RADIO));
    let garage = |e: LinkEvent| LinkEvent { satellite: GARAGE, ..e };
    // Their lines alternate.
    w.poll.link_events = vec![lost(T0 - 900), garage(lost(T0 - 890)), returned(T0 - 700), garage(returned(T0 - 500))];
    w.steps(3);
    let theirs = Outage { satellite: GARAGE, ..outage(Down, T0 - 890, T0 - 500) };
    assert_eq!(w.outages(), [outage(Down, T0 - 900, T0 - 700), theirs]);
}

// ---------------------------------------------------------------------------
// The router out of reach
// ---------------------------------------------------------------------------

#[test]
fn an_hour_without_the_router_is_no_outage() {
    let mut w = World::new();
    w.step();
    w.fails(360);
    w.steps(5);
    assert_eq!(w.outages(), []);
    // Not even if the satellite is gone at first.
    w.fails(360);
    w.down();
    w.step();
    w.up();
    w.steps(5);
    assert_eq!(w.outages(), []);
}

#[test]
fn an_hour_without_the_router_during_an_outage() {
    // Back up when the router is.
    let mut w = World::new();
    w.step();
    w.down();
    w.until(T0 + 300);
    w.fails(3);
    let before = w.outages();
    w.fails(357);
    assert_eq!(w.outages(), before, "nothing is known, so nothing changes");
    assert_eq!(before[0].ended_at, None);
    w.up();
    w.step();
    let o = &w.outages()[0];
    assert_eq!((o.started_at, o.ended_at), (T0 + 10, Some(w.now)));
    // Only what was seen counts as dark.
    assert_eq!(o.dark_s, 290);
    let events = w.events();
    assert_eq!(events[0], "Upstairs disconnected (up for at least 10 s before)");
    assert_eq!(events[1..], ["The router did not answer", "The router answers again after 60 min", "Upstairs is back"]);

    // If the log knows when, that is better.
    let mut w = World::new();
    w.step();
    w.down();
    w.poll.link_events = vec![lost(T0 + 4)];
    w.until(T0 + 300);
    w.fails(360);
    w.up();
    w.poll.link_events.push(returned(T0 + 1004));
    w.steps(3);
    assert_eq!(w.outages(), [outage(Down, T0 + 4, T0 + 1004)]);

    // Still gone: the same outage.
    let mut w = World::new();
    w.step();
    w.down();
    w.until(T0 + 300);
    w.fails(360);
    w.steps(3);
    let events = w.events().len();
    assert_eq!(events, 3, "it was down before and still is: {:?}", w.events());
    w.up();
    w.steps(3);
    assert_eq!(w.outages(), [outage(Down, T0 + 10, w.now - 20)]);
}

/// The database is gone for a while; the poller goes on.
#[test]
fn a_failing_history_stops_nothing() {
    struct Broken;
    impl History for Broken {
        fn record_minute(&self, _: &BackhaulMinute) -> anyhow::Result<()> {
            anyhow::bail!("disk full")
        }
        fn save_outage(&self, _: &Outage) -> anyhow::Result<i64> {
            anyhow::bail!("disk full")
        }
        fn last_outage(&self, _: &Mac) -> anyhow::Result<Option<Outage>> {
            anyhow::bail!("disk full")
        }
        fn record_event(&self, _: &Event) -> anyhow::Result<()> {
            anyhow::bail!("disk full")
        }
        fn note_devices(&self, _: Ts, _: &[Mac]) -> anyhow::Result<std::collections::HashMap<Mac, DeviceMemory>> {
            anyhow::bail!("disk full")
        }
        fn prune(&self, _: Ts, _: u32) -> anyhow::Result<()> {
            anyhow::bail!("disk full")
        }
    }
    let mut w = World::new();
    w.poll.stations.push(station("ath0", phone(0x31)));
    w.engine = phoniquiti::poll::Engine::new(&config(""), Default::default(), Arc::new(Broken), false);
    w.poll.link_events = old_log();
    w.steps(10);
    w.down();
    assert_eq!(w.steps(10).satellites[0].state, Down);
    w.up();
    let s = w.steps(10);
    assert_eq!((s.satellites[0].state, s.clients.len()), (Up, 1));
}

// ---------------------------------------------------------------------------
// Anything can happen
// ---------------------------------------------------------------------------

/// Repeatable random numbers.
struct Dice(u64);
impl Dice {
    fn roll(&mut self, from: i64, to: i64) -> i64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        from + (self.0 % (to - from + 1) as u64) as i64
    }
    fn one_in(&mut self, n: i64) -> bool {
        self.roll(1, n) == 1
    }
}

/// Half a day of random hangs, drops, lost polls and restarts. Whatever
/// happens, the outages have to be possible, and close to the truth.
#[test]
fn random_histories() {
    for seed in 1..=40 {
        let mut dice = Dice(seed * 0x9e37_79b9);
        // The truth: (state, from, to), without a gap.
        let mut truth: Vec<(SatState, Ts, Ts)> = vec![];
        let mut t = T0 - 20_000;
        while t < T0 + 40_000 {
            let up = if dice.one_in(4) { dice.roll(5, 200) } else { dice.roll(200, 8000) };
            truth.push((Up, t, t + up));
            t += up;
            for state in [Hung, Down] {
                if dice.one_in(2) {
                    let dark = if dice.one_in(3) { dice.roll(3, 30) } else { dice.roll(30, 1500) };
                    truth.push((state, t, t + dark));
                    t += dark;
                }
            }
        }
        truth.push((Up, t, Ts::MAX));
        let log: Vec<LinkEvent> = truth
            .iter()
            .filter(|(state, ..)| *state == Down)
            .flat_map(|(_, from, to)| [lost(*from), returned(*to)])
            .collect();

        let mut w = World::new();
        let mut absent_until = 0;
        while w.now < t + 600 {
            match truth.iter().find(|(_, _, to)| w.now + 10 < *to).unwrap().0 {
                Hung => w.hung(),
                Down => w.down(),
                _ => w.up(),
            }
            let past: Vec<LinkEvent> = log.iter().filter(|e| e.at <= w.now + 10).copied().collect();
            w.poll.link_events = past[past.len().saturating_sub(20)..].to_vec();
            if dice.one_in(700) {
                absent_until = w.now + dice.roll(10, 2000);
            }
            if dice.one_in(700) {
                w.restart();
                w.now += dice.roll(0, 200) * 10;
                continue;
            }
            if w.now < absent_until || dice.one_in(30) {
                w.fail();
            } else {
                w.step();
            }

            let all = w.outages();
            for (i, o) in all.iter().enumerate() {
                let end = o.ended_at.unwrap_or(w.now);
                let what = format!("seed {seed}, at {}: {o:?}", w.now - T0);
                assert!(o.started_at <= end && (0..=end - o.started_at).contains(&o.dark_s), "{what}");
                assert!(o.ended_at.is_some() || i + 1 == all.len(), "{what}");
                assert!(i == 0 || all[i - 1].ended_at.unwrap() < o.started_at, "{what} overlaps");
                let real = |&&(state, from, to): &&(SatState, Ts, Ts)| state != Up && from <= end && to >= o.started_at;
                assert!(truth.iter().any(|x| real(&x)), "{what} never happened");
                if o.kind == Hung {
                    assert!(truth.iter().filter(real).any(|x| x.0 == Hung), "{what} is no hang");
                }
            }
        }
        w.poll.link_events = log[log.len().saturating_sub(20)..].to_vec();
        w.up();
        w.steps(5);
        // Every drop is there: seen, or read from the log. The log is short, so
        // the oldest ones may have left it before the first poll.
        let all = w.outages();
        for (state, from, to) in truth.iter().filter(|x| x.2 >= T0) {
            let covered = all.iter().filter(|o| o.started_at <= *from && o.ended_at.unwrap() >= *to).count();
            assert!(*state != Down || covered == 1, "seed {seed}: a drop at {}..{} in {all:#?}", from - T0, to - T0);
        }
        // And nothing changes when nothing happens.
        w.restart();
        w.steps(20);
        assert_eq!(w.outages(), all, "seed {seed}");
    }
}
