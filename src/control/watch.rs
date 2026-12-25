//! Tells from the snapshots what became of a reboot.

use crate::model::*;

/// A unit that restarts is gone by then.
const GONE_BY_S: i64 = 180;
/// And back by then, or nobody waits for it any longer.
pub const BACK_BY_S: i64 = 600;
/// After a restart of Phoniquiti the first polls get this long, however old
/// the reboot is.
const FIRST_LOOK_S: i64 = 60;
/// The start of a link is only as exact as the poll that shows it, and no
/// satellite restarts faster than this.
const NEW_LINK_S: i64 = 15;
/// Some satellites never answer pings. If one stays "degraded" for this long,
/// that is as far as it comes back.
const SETTLED_S: i64 = 120;

/// The outcome, and more about it for the owner.
pub type Verdict = (ActionOutcome, Option<String>);

/// Waits for one reboot to show. Holds no clock.
pub struct Watch {
    /// When it was asked for.
    at: Ts,
    /// `None`: the router.
    satellite: Option<Mac>,
    name: String,
    gone: bool,
    gone_by: Ts,
    back_by: Ts,
}

impl Watch {
    /// `gone`: the satellite was hung or down already. `from`: when the
    /// watching begins, which is later than the reboot after a restart.
    pub fn new(reboot: &Action, gone: bool, from: Ts) -> Self {
        let limit = |s: i64| (reboot.at + s).max(from + FIRST_LOOK_S);
        Self {
            at: reboot.at,
            satellite: reboot.mac,
            name: reboot.name.clone(),
            gone,
            gone_by: limit(GONE_BY_S),
            back_by: limit(BACK_BY_S),
        }
    }

    pub fn look(&mut self, now: Ts, s: &Snapshot) -> Option<Verdict> {
        // Polls from before the button was pressed say nothing.
        let polled = s.freshness.last_good_poll.filter(|t| *t > self.at && is_live(s, now));
        match self.satellite {
            Some(mac) => self.satellite(now, polled, s.satellites.iter().find(|x| x.mac == mac)),
            None => self.router(now, polled, &s.router),
        }
    }

    fn satellite(&mut self, now: Ts, polled: Option<Ts>, unit: Option<&SatelliteView>) -> Option<Verdict> {
        if let (Some(polled), Some(unit)) = (polled, unit) {
            let linked = began(polled, unit.backhaul.as_ref().and_then(|b| b.connected_s));
            self.gone |= unit.state.is_dark() || linked.is_some_and(|t| t > self.at + NEW_LINK_S);
            if self.gone && unit.state == SatState::Up {
                return Some((ActionOutcome::Done, None));
            }
            if self.gone && unit.state == SatState::Degraded && unit.since.is_some_and(|t| now - t >= SETTLED_S) {
                return Some((ActionOutcome::Done, Some("It answers only some checks.".into())));
            }
            if !self.gone && now >= self.gone_by {
                return no_response(format!("{} never went away, so it probably did not reboot.", self.name));
            }
        }
        if now < self.back_by {
            None
        } else if self.gone {
            no_response(format!("{} was not back within 10 minutes.", self.name))
        } else {
            no_response(format!("Phoniquiti could not see whether {} rebooted.", self.name))
        }
    }

    fn router(&mut self, now: Ts, polled: Option<Ts>, router: &RouterView) -> Option<Verdict> {
        if let Some(polled) = polled {
            // Without an uptime, having been away has to do.
            if began(polled, router.uptime_s).map_or(self.gone, |t| t > self.at) {
                return Some((ActionOutcome::Done, None));
            }
            if now >= self.gone_by {
                return no_response("The router is still running as before, so it did not reboot.".into());
            }
        }
        self.gone |= !router.reachable;
        (now >= self.back_by).then_some(())?;
        no_response("Phoniquiti could not reach the router again within 10 minutes.".into())
    }
}

/// The last poll worked and is recent. The poller's own verdict is not enough:
/// it may be stuck.
pub fn is_live(s: &Snapshot, now: Ts) -> bool {
    let f = &s.freshness;
    s.router.reachable && f.last_good_poll.is_some_and(|t| (now - t).abs() < f.stale_after_s)
}

/// When something began that had lasted so long at the time of a poll.
pub fn began(polled: Ts, lasted_s: Option<u64>) -> Option<Ts> {
    polled.checked_sub(i64::try_from(lasted_s?).ok()?)
}

fn no_response(why: String) -> Option<Verdict> {
    Some((ActionOutcome::NoResponse, Some(why)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;
    use crate::control::Order;
    use crate::demo::{DemoCommander, DemoSource, Scene};
    use crate::history::MemoryHistory;
    use crate::poll::Engine;
    use std::sync::Arc;
    use ActionOutcome::*;
    use SatState::*;

    /// When the button is pressed.
    const T: Ts = 1_768_440_000;
    const UPSTAIRS: Mac = Mac([0, 0, 0x5e, 0, 0x53, 0x14]);

    fn reboot(satellite: Option<Mac>) -> Action {
        Action {
            id: 1,
            at: T,
            kind: if satellite.is_some() { ActionKind::RebootSatellite } else { ActionKind::RebootRouter },
            mac: satellite,
            name: "Upstairs".into(),
            outcome: Sent,
            detail: None,
            finished_at: None,
            walk_saved: false,
        }
    }

    /// The demo network, watched every five seconds.
    struct World {
        source: DemoSource,
        commander: DemoCommander,
        engine: Engine,
    }

    impl World {
        /// It has been running for 100 seconds.
        fn new(scene: Scene) -> Self {
            let source = DemoSource::with_scene(T - 100, scene);
            let engine = Engine::new(&Config::demo(), Default::default(), Arc::new(MemoryHistory::default()), true);
            let mut w = Self { commander: source.commander(), source, engine };
            for ago in (0..20).rev() {
                w.look(-ago * 5);
            }
            w
        }
        fn look(&mut self, t: i64) -> Snapshot {
            let poll = self.source.at(T + t);
            self.engine.ingest(T + t, poll)
        }
        /// Until there is a verdict: when, and which.
        fn follow(&mut self, mut watch: Watch) -> (i64, Verdict) {
            for t in (5..).step_by(5) {
                let snapshot = self.look(t);
                if let Some(verdict) = watch.look(T + t, &snapshot) {
                    return (t, verdict);
                }
                assert!(t < 5000, "no verdict");
            }
            unreachable!()
        }
    }

    fn says(verdict: Verdict, word: &str) {
        assert_eq!(verdict.0, NoResponse);
        assert!(verdict.1.as_ref().unwrap().contains(word), "{verdict:?}");
    }

    #[test]
    fn a_satellite_that_reboots() {
        for (scene, state) in [(Scene::Calm, Up), (Scene::Hung, Hung)] {
            let mut w = World::new(scene);
            assert_eq!(w.look(0).satellites[0].state, state);
            w.commander.at(T, Order::RebootSatellite(UPSTAIRS)).unwrap();
            let (when, verdict) = w.follow(Watch::new(&reboot(Some(UPSTAIRS)), state.is_dark(), T));
            assert_eq!(verdict, (Done, None));
            // Not before it has really been away.
            assert!((95..=110).contains(&when), "{when}");
        }
    }

    #[test]
    fn a_satellite_that_never_goes_away() {
        let (when, verdict) = World::new(Scene::Calm).follow(Watch::new(&reboot(Some(UPSTAIRS)), false, T));
        assert_eq!(when, 180);
        says(verdict, "never went away");
    }

    #[test]
    fn a_satellite_that_does_not_come_back() {
        for (scene, gone) in [(Scene::Down, true), (Scene::Hung, true), (Scene::Hung, false)] {
            let (when, verdict) = World::new(scene).follow(Watch::new(&reboot(Some(UPSTAIRS)), gone, T));
            assert_eq!(when, 600);
            says(verdict, "not back");
        }
    }

    /// Phoniquiti did not see it go, but its link is a new one.
    #[test]
    fn a_new_link_after_a_gap() {
        let mut w = World::new(Scene::Calm);
        w.commander.at(T, Order::RebootSatellite(UPSTAIRS)).unwrap();
        w.engine = Engine::new(&Config::demo(), Default::default(), Arc::new(MemoryHistory::default()), true);
        let mut watch = Watch::new(&reboot(Some(UPSTAIRS)), false, T + 200);
        let snapshot = w.look(200);
        assert_eq!(snapshot.satellites[0].state, Up);
        assert_eq!(watch.look(T + 200, &snapshot), Some((Done, None)));
        // A link from a few seconds before the button is not that.
        let mut s = w.look(205);
        s.satellites[0].backhaul.as_mut().unwrap().connected_s = Some(203);
        assert_eq!(Watch::new(&reboot(Some(UPSTAIRS)), false, T).look(T + 205, &s).unwrap().0, NoResponse);
    }

    /// One that never answers pings cannot do better than "degraded".
    #[test]
    fn a_satellite_that_returns_with_less() {
        let mut w = World::new(Scene::Calm);
        let mut s = w.look(300);
        (s.satellites[0].state, s.satellites[0].since) = (Degraded, Some(T + 200));
        let mut watch = Watch::new(&reboot(Some(UPSTAIRS)), true, T);
        assert_eq!(watch.look(T + 300, &s), None);
        s.satellites[0].since = Some(T + 180);
        let verdict = watch.look(T + 300, &s).unwrap();
        assert!(verdict.0 == Done && verdict.1.unwrap().contains("only some checks"));
    }

    #[test]
    fn polls_from_before_the_button_say_nothing() {
        let mut w = World::new(Scene::Calm);
        let before = w.look(0);
        let mut watch = Watch::new(&reboot(Some(UPSTAIRS)), true, T);
        assert_eq!(watch.look(T + 1, &before), None);
        // Nor does a poller that got stuck.
        let stuck = w.look(5);
        assert_eq!(watch.look(T + 40, &stuck), None);
        says(watch.look(T + 600, &stuck).unwrap(), "not back");
    }

    #[test]
    fn a_router_that_reboots() {
        let mut w = World::new(Scene::Calm);
        w.commander.at(T, Order::RebootRouter).unwrap();
        let (when, verdict) = w.follow(Watch::new(&reboot(None), false, T));
        assert_eq!((when, verdict), (125, (Done, None)));
    }

    #[test]
    fn a_router_that_does_not() {
        let (when, verdict) = World::new(Scene::Calm).follow(Watch::new(&reboot(None), false, T));
        assert_eq!(when, 180);
        says(verdict, "still running");
        // It was out of reach for a while, but its uptime went on.
        let mut w = World::new(Scene::Calm);
        let mut watch = Watch::new(&reboot(None), false, T);
        let away = w.engine.ingest(T + 170, Err(crate::source::SourceError::Unreachable));
        assert_eq!(watch.look(T + 170, &away), None);
        assert_eq!(watch.look(T + 200, &away), None);
        says(watch.look(T + 300, &w.look(300)).unwrap(), "still running");
    }

    #[test]
    fn a_router_that_is_never_reached_again() {
        let (when, verdict) = World::new(Scene::Unreachable).follow(Watch::new(&reboot(None), false, T));
        assert_eq!(when, 600);
        says(verdict, "could not reach the router");
        // Then nothing is known about a satellite either.
        let (when, verdict) = World::new(Scene::Unreachable).follow(Watch::new(&reboot(Some(UPSTAIRS)), false, T));
        assert_eq!(when, 600);
        says(verdict, "could not see");
    }

    #[test]
    fn without_an_uptime_the_absence_counts() {
        let mut w = World::new(Scene::Calm);
        let mut watch = Watch::new(&reboot(None), false, T);
        let mut s = w.look(5);
        s.router.uptime_s = None;
        assert_eq!(watch.look(T + 5, &s), None);
        let away = w.engine.ingest(T + 10, Err(crate::source::SourceError::Timeout));
        assert_eq!(watch.look(T + 10, &away), None);
        let mut s = w.look(150);
        s.router.uptime_s = None;
        assert_eq!(watch.look(T + 150, &s), Some((Done, None)));
    }

    /// Phoniquiti was off for an hour: it takes a look before it judges.
    #[test]
    fn an_old_reboot_gets_a_first_look() {
        let mut w = World::new(Scene::Calm);
        let mut watch = Watch::new(&reboot(Some(UPSTAIRS)), false, T + 3600);
        let nothing_yet = w.engine.empty(T + 3600);
        assert_eq!(watch.look(T + 3600, &nothing_yet), None);
        assert_eq!(watch.look(T + 3659, &nothing_yet), None);
        says(watch.look(T + 3660, &nothing_yet).unwrap(), "could not see");
        w.commander.at(T, Order::RebootSatellite(UPSTAIRS)).unwrap();
        let mut watch = Watch::new(&reboot(Some(UPSTAIRS)), false, T + 3600);
        assert_eq!(watch.look(T + 3605, &w.look(3605)), Some((Done, None)));
    }
}
