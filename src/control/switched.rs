//! What is switched off, and switching it off again after the router forgot.

use super::watch::{began, is_live};
use crate::model::*;
use std::collections::HashMap;

/// The router's own scripts set up its jacks and its filter until then.
const SETTLE_S: i64 = 120;
/// Something has to be missing from the polls for this long. An order that is
/// on its way right now is done sooner.
const MISSING_S: i64 = 30;
/// The same thing is not done again before this has passed.
const EVERY_S: i64 = 300;
/// And if it did not last so many times in a day, or since the router started,
/// somebody else is stronger.
pub const TRIES: usize = 3;
const DAY_S: i64 = 86_400;
/// A poll that ended this soon after an order may have read before it.
const IN_FLIGHT_S: i64 = 5;

/// What the router took, until a poll shows it: whether it is off now, and
/// since when.
pub type Taken = HashMap<Switch, (bool, Ts)>;

/// Whether the router has something switched off. `None`: it cannot say.
pub fn is_off(r: &RouterView, what: Switch) -> Option<bool> {
    let ports = r.ports_off.as_ref()?;
    match what {
        Switch::Lights => Some(r.lights == Some(false)),
        Switch::Port(n) => Some(ports.contains(&n)),
        Switch::Device(mac) => Some(r.kept_out.as_ref()?.contains(&mac)),
    }
}

/// Puts what the router took since the last poll into the picture, so that the
/// page need not wait for the next one. Then adds the owner's wishes.
pub fn show(s: &mut Snapshot, taken: &Taken, wanted: &[SwitchedOff], labels: &HashMap<Mac, Label>) {
    let r = &mut s.router;
    let polled = s.freshness.last_good_poll.unwrap_or(Ts::MIN);
    for (what, (off, _)) in taken.iter().filter(|(_, (_, at))| polled <= at + IN_FLIGHT_S) {
        match (what, &mut r.ports_off, &mut r.kept_out) {
            (Switch::Lights, ..) => r.lights = Some(!off),
            (Switch::Port(n), Some(all), _) => put(all, *n, *off),
            (Switch::Device(mac), _, Some(all)) => put(all, *mac, *off),
            _ => {}
        }
    }

    r.wanted_off = WantedOff::default();
    r.blocked.clear();
    for o in wanted {
        match o.what {
            Switch::Lights => r.wanted_off.lights = true,
            Switch::Port(n) => r.wanted_off.ports.push(n),
            Switch::Device(mac) => r.blocked.push(Blocked {
                mac,
                name: o.name.clone().unwrap_or_else(|| mac.to_string()),
                since: Some(o.since),
                wanted: true,
                in_place: r.kept_out.as_ref().map(|all| all.contains(&mac)),
                connected: false,
            }),
        }
    }
    for &mac in r.kept_out.iter().flatten() {
        if !r.blocked.iter().any(|b| b.mac == mac) {
            let name = mac.to_string();
            r.blocked.push(Blocked { mac, name, since: None, wanted: false, in_place: Some(true), connected: false });
        }
    }
    for c in &mut s.clients {
        c.blocked = r.kept_out.as_ref().is_some_and(|all| all.contains(&c.mac));
    }
    for b in &mut r.blocked {
        let client = s.clients.iter().find(|c| c.mac == b.mac);
        b.connected = client.is_some();
        let label = labels.get(&b.mac).and_then(|l| l.name.clone());
        // A client's name is its address if nothing better is known.
        let known = client.filter(|c| c.name_source != NameSource::Mac).map(|c| c.name.clone());
        if let Some(name) = label.or(known) {
            b.name = name;
        }
    }
}

fn put<T: PartialEq>(all: &mut Vec<T>, one: T, there: bool) {
    all.retain(|x| *x != one);
    if there {
        all.push(one);
    }
}

/// What to do about something that should be off and is not.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    Again(SwitchedOff),
    GiveUp(SwitchedOff),
}

/// Compares the polls with the owner's wishes. Holds no clock.
#[derive(Default)]
pub struct Keeper {
    items: HashMap<Switch, Item>,
    booted: Option<Ts>,
}

#[derive(Default)]
struct Item {
    missing_since: Option<Ts>,
    last_try: Option<Ts>,
    tries: Vec<Ts>,
    gave_up: bool,
}

impl Keeper {
    /// `may`: whether the owner's settings allow it.
    pub fn look(
        &mut self,
        now: Ts,
        s: &Snapshot,
        wanted: &[SwitchedOff],
        may: impl Fn(Switch) -> bool,
    ) -> Option<Step> {
        self.items.retain(|what, _| wanted.iter().any(|o| o.what == *what));
        let polled = s.freshness.last_good_poll.filter(|_| is_live(s, now))?;
        let booted = began(polled, s.router.uptime_s)?;
        // The start is only as exact as the poll that shows it.
        if self.booted.is_some_and(|b| booted > b + 60) {
            for item in self.items.values_mut() {
                (item.missing_since, item.gave_up) = (None, false);
                item.tries.clear();
            }
        }
        self.booted = Some(booted);
        if polled - booted < SETTLE_S {
            return None;
        }
        for o in wanted {
            let item = self.items.entry(o.what).or_default();
            if is_off(&s.router, o.what) != Some(false) || !may(o.what) {
                item.missing_since = None;
                continue;
            }
            let since = *item.missing_since.get_or_insert(polled);
            // `abs`: a clock that was set back must not stop this for hours.
            let waits = item.last_try.is_some_and(|t| (now - t).abs() < EVERY_S);
            if (0..MISSING_S).contains(&(polled - since)) || waits {
                continue;
            }
            item.tries.retain(|t| (now - t).abs() < DAY_S);
            if item.tries.len() < TRIES {
                item.tries.push(now);
                (item.last_try, item.missing_since, item.gave_up) = (Some(now), None, false);
                return Some(Step::Again(o.clone()));
            }
            if !item.gave_up {
                item.gave_up = true;
                return Some(Step::GiveUp(o.clone()));
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::poll::Engine;

    const T: Ts = 1_768_440_000;

    fn mac(last: u8) -> Mac {
        Mac([2, 0, 0x5e, 0, 0x53, last])
    }

    /// The router started at `boot` and has nothing switched off.
    fn polled(at: Ts, boot: Ts) -> Snapshot {
        let store = std::sync::Arc::new(crate::store::Store::open(std::path::Path::new(":memory:")).unwrap());
        let mut s = Engine::new(&crate::config::Config::demo(), Default::default(), store, false).empty(at);
        (s.freshness.last_good_poll, s.freshness.stale_after_s) = (Some(at), 30);
        s.router = RouterView {
            reachable: true,
            uptime_s: Some((at - boot) as u64),
            ports_off: Some(vec![]),
            kept_out: Some(vec![]),
            ..Default::default()
        };
        s
    }

    fn off(what: Switch) -> SwitchedOff {
        SwitchedOff { what, name: None, since: T - 9000 }
    }

    /// Everything it wants to do while it polls every five seconds.
    fn steps(k: &mut Keeper, from: Ts, to: Ts, boot: Ts, wanted: &[SwitchedOff]) -> Vec<(Ts, Step)> {
        let polls = (from..to).step_by(5);
        polls.filter_map(|t| k.look(t, &polled(t, boot), wanted, |_| true).map(|step| (t - T, step))).collect()
    }

    #[test]
    fn three_times_a_day_and_then_no_more() {
        let (mut k, port) = (Keeper::default(), off(Switch::Port(3)));
        let again = |at| (at, Step::Again(port.clone()));
        let all = steps(&mut k, T, T + 7200, T - 9000, std::slice::from_ref(&port));
        // It waits until something is missing for half a minute, then five
        // minutes between two tries.
        assert_eq!(all, [again(30), again(330), again(630), (930, Step::GiveUp(port.clone()))]);
        // The next day it tries again.
        let next = steps(&mut k, T + DAY_S, T + DAY_S + 100, T - 9000, std::slice::from_ref(&port));
        assert_eq!(next, [again(DAY_S + 30)]);
    }

    #[test]
    fn a_restart_of_the_router_starts_over() {
        let (mut k, port) = (Keeper::default(), off(Switch::Port(3)));
        let wanted = std::slice::from_ref(&port);
        assert_eq!(steps(&mut k, T, T + 1000, T - 9000, wanted).len(), 4);
        // It settles for two minutes first.
        let boot = T + 2000;
        let all = steps(&mut k, boot + 60, boot + 300, boot, wanted);
        assert_eq!(all, [(2150, Step::Again(port.clone()))]);
        // An uptime that is a little off is not another one.
        assert_eq!(steps(&mut k, boot + 300, boot + 400, boot + 5, wanted), []);
    }

    #[test]
    fn each_has_its_own_turn() {
        let (a, b) = (off(Switch::Lights), off(Switch::Device(mac(0x31))));
        let all = steps(&mut Keeper::default(), T, T + 100, T - 9000, &[a.clone(), b.clone()]);
        assert_eq!(all, [(30, Step::Again(a)), (35, Step::Again(b))]);
    }

    #[test]
    fn a_poll_that_shows_it_starts_the_count_again() {
        let (mut k, port) = (Keeper::default(), off(Switch::Port(3)));
        for t in (T..T + 600).step_by(5) {
            let mut s = polled(t, T - 9000);
            if t % 25 == 0 {
                s.router.ports_off = Some(vec![3]);
            }
            assert_eq!(k.look(t, &s, std::slice::from_ref(&port), |_| true), None);
        }
    }

    #[test]
    fn nothing_is_done_when_nobody_knows() {
        let wanted = [off(Switch::Lights), off(Switch::Port(3)), off(Switch::Device(mac(0x31)))];
        let changes: [fn(&mut Snapshot); 5] = [
            |s| s.router.ports_off = None,
            |s| s.router.uptime_s = None,
            |s| s.router.reachable = false,
            |s| s.freshness.last_good_poll = None,
            |s| s.freshness.last_good_poll = Some(s.freshness.last_good_poll.unwrap() - 30),
        ];
        for (i, change) in changes.into_iter().enumerate() {
            let mut k = Keeper::default();
            for t in (T..T + 600).step_by(5) {
                let mut s = polled(t, T - 9000);
                change(&mut s);
                assert_eq!(k.look(t, &s, &wanted, |_| true), None, "{i}");
            }
        }
        // The filter says nothing: only the other two.
        let mut k = Keeper::default();
        let mut done = vec![];
        for t in (T..T + 200).step_by(5) {
            let mut s = polled(t, T - 9000);
            s.router.kept_out = None;
            done.extend(k.look(t, &s, &wanted, |what| what != Switch::Lights));
        }
        assert_eq!(done, [Step::Again(wanted[1].clone())]);
    }

    #[test]
    fn names_of_what_is_blocked() {
        let mut s = polled(T, T - 9000);
        let here = |last, name: &str, source| ClientView::new(mac(last), name.into(), source, Link::Wifi);
        s.clients = vec![here(1, "Phone", NameSource::Router), here(2, &mac(2).to_string(), NameSource::Mac)];
        s.router.kept_out = Some((1..=5).map(mac).collect());
        let wanted: Vec<SwitchedOff> = (1..=4)
            .map(|n| SwitchedOff { what: Switch::Device(mac(n)), name: Some(format!("then {n}")), since: T - 5 })
            .collect();
        let label = Label { name: Some("The owner's".into()), ..Default::default() };
        show(&mut s, &Taken::new(), &wanted, &HashMap::from([(mac(3), label)]));
        let names: Vec<(&str, bool, bool)> =
            s.router.blocked.iter().map(|b| (b.name.as_str(), b.connected, b.wanted)).collect();
        let unknown = mac(5).to_string();
        assert_eq!(
            names,
            [
                ("Phone", true, true),
                ("then 2", true, true),
                ("The owner's", false, true),
                ("then 4", false, true),
                // Not by Phoniquiti, or by one that lost its history.
                (unknown.as_str(), false, false),
            ]
        );
        assert!(s.clients.iter().all(|c| c.blocked));
    }
}
