//! Satellite states and outages.

use crate::history::History;
use crate::model::*;

/// A drop this soon after a return belongs to the same outage. The router's
/// log may also be this far off what the polls saw.
pub const SLACK_S: i64 = 120;
/// An open outage is saved at least this often.
const SAVE_EVERY_S: i64 = 60;
/// A satellite that was working for longer than this after a reboot was asked
/// for did not go dark because of it.
const REBOOT_S: i64 = 300;
/// The same, if nobody was watching: the router alone can take this long.
const UNWATCHED_REBOOT_S: i64 = 600;

/// One poll's findings about a satellite. `None`: could not be checked.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Checks {
    pub backhaul: Option<bool>,
    pub ping: Option<bool>,
    pub canary: Option<bool>,
}

impl Checks {
    pub fn failing(&self) -> Vec<Check> {
        [(Check::Backhaul, self.backhaul), (Check::Ping, self.ping), (Check::Canary, self.canary)]
            .into_iter()
            .filter(|(_, ok)| *ok == Some(false))
            .map(|(check, _)| check)
            .collect()
    }

    /// `None`: too little is known to say anything.
    pub fn verdict(&self) -> Option<SatState> {
        let any = |result| [self.ping, self.canary].contains(&Some(result));
        Some(match self.backhaul {
            Some(false) if !any(true) => SatState::Down,
            // It could be hung or down, or its checks were just cut off.
            None if !any(true) => return None,
            _ if self.failing().is_empty() => SatState::Up,
            // Some units ignore pings, so a hang takes a second witness.
            Some(true) if self.ping == Some(false) && self.canary == Some(false) => SatState::Hung,
            _ => SatState::Degraded,
        })
    }
}

/// A satellite's state, which only changes when two polls in a row agree.
#[derive(Debug)]
pub struct Tracker {
    pub state: SatState,
    pub since: Option<Ts>,
    /// Whether Phoniquiti saw it begin.
    seen: bool,
    pub failing: Vec<Check>,
    /// A different state, seen by the last poll only.
    candidate: Option<(SatState, Ts)>,
    /// What it was before the router went out of reach, and since when.
    before: Option<(SatState, Option<Ts>)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Change {
    /// `Unknown` only at the start; a time without the router is skipped.
    pub from: SatState,
    pub from_since: Option<Ts>,
    /// `false`: it was already so when Phoniquiti first looked.
    pub from_seen: bool,
    pub to: SatState,
    /// The first of the two polls.
    pub at: Ts,
}

impl Default for Tracker {
    fn default() -> Self {
        Self { state: SatState::Unknown, since: None, seen: false, failing: vec![], candidate: None, before: None }
    }
}

impl Tracker {
    pub fn read(&mut self, now: Ts, checks: &Checks) -> Option<Change> {
        let candidate = self.candidate.take();
        let to = checks.verdict()?;
        if to == self.state {
            self.failing = checks.failing();
            return None;
        }
        let at = match candidate {
            Some((state, at)) if state == to => at,
            _ if self.state == SatState::Unknown && !to.is_dark() => now,
            _ => {
                self.candidate = Some((to, now));
                return None;
            }
        };
        let (from, from_since) = self.before.take().unwrap_or((self.state, self.since));
        let from_seen = self.seen;
        self.state = to;
        if from == to {
            self.since = from_since;
        } else {
            self.since = Some(at);
            self.seen = from != SatState::Unknown;
        }
        self.failing = checks.failing();
        Some(Change { from, from_since, from_seen, to, at })
    }

    /// The first state was found to have begun earlier.
    pub fn backdate(&mut self, since: Ts) {
        self.since = Some(since);
        self.seen = true;
    }

    /// A failed poll: the next one is not "in a row" with the last.
    pub fn interrupted(&mut self) {
        self.candidate = None;
    }

    /// The router has been out of reach for too long.
    pub fn lose_sight(&mut self, now: Ts) {
        self.candidate = None;
        if self.state != SatState::Unknown {
            self.before = Some((self.state, self.since));
            self.state = SatState::Unknown;
            self.since = Some(now);
            self.failing.clear();
        }
    }
}

/// One satellite's drops in the router's log: lost, and back if it is.
pub type Drop = (Ts, Option<Ts>);

/// Pairs up the log's lines, which are oldest first.
pub fn drops(satellite: Mac, events: &[LinkEvent]) -> Vec<Drop> {
    let mut out: Vec<Drop> = Vec::new();
    for e in events.iter().filter(|e| e.satellite == satellite) {
        match (e.kind, out.last_mut()) {
            (LinkEventKind::Lost, Some((_, None))) => {}
            (LinkEventKind::Lost, _) => out.push((e.at, None)),
            (LinkEventKind::Returned, Some((lost, back @ None))) if e.at >= *lost => *back = Some(e.at),
            // The line about the drop is no longer in the log.
            (LinkEventKind::Returned, _) => {}
        }
    }
    out.retain(|(lost, back)| *back != Some(*lost));
    out
}

/// What following the state did to the outages.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Turn {
    Nothing,
    /// A new outage, or a new drop within the last one.
    Dark,
    /// Over, after this many seconds of darkness if somebody watched them all.
    Light(Option<i64>),
}

/// Keeps one satellite's newest outage, and saves it as it develops.
///
/// Two sources: the polls, which see every kind of outage while Phoniquiti
/// runs, and the router's log, which has the exact times of lost links and
/// remembers those that nobody was watching.
#[derive(Debug)]
pub struct OutageBook {
    satellite: Mac,
    /// The newest one, over or not.
    last: Option<Outage>,
    /// Since when it has been dark without a break, and the dark seconds
    /// before that. `None` while it is not dark, or if nobody was watching.
    stretch: Option<(Ts, i64)>,
    /// The start or end is only as exact as the polls, and the link was gone
    /// at that moment, so the log knows better. Never after a restart: by then
    /// the log may have lost the lines that belong to it.
    rough_start: bool,
    rough_end: bool,
    /// The outage cannot have begun before this.
    floor: Ts,
    /// Last poll that saw the satellite working.
    last_light: Option<Ts>,
    last_dark: SatState,
    saved_at: Ts,
}

impl OutageBook {
    pub fn load(satellite: Mac, history: &dyn History) -> Self {
        let last = history.last_outage(&satellite).unwrap_or_else(|e| {
            tracing::warn!("could not read the last outage: {e:#}");
            None
        });
        Self {
            satellite,
            last,
            stretch: None,
            rough_start: false,
            rough_end: false,
            floor: Ts::MIN,
            last_light: None,
            last_dark: SatState::Down,
            saved_at: 0,
        }
    }

    /// When the satellite went into this dark state, if the outage consists of
    /// nothing else.
    pub fn dark_since(&self, state: SatState) -> Option<Ts> {
        self.last
            .as_ref()
            .filter(|o| o.ended_at.is_none() && o.kind == state && o.aftershocks == 0)
            .map(|o| o.started_at)
    }

    fn save(&mut self, now: Ts, history: &dyn History) {
        let Some(o) = &mut self.last else { return };
        match history.save_outage(o) {
            Ok(id) => o.id = id,
            Err(e) => tracing::warn!("could not save an outage: {e:#}"),
        }
        self.saved_at = now;
    }

    /// Nobody is watching any more: time from now on may not be counted.
    pub fn pause(&mut self) {
        self.stretch = None;
    }

    /// The satellite is no longer the router's.
    pub fn abandon(&mut self, now: Ts, at: Ts, history: &dyn History) {
        if self.last.as_ref().is_some_and(|o| o.ended_at.is_none()) {
            self.light(now, at, history);
        }
    }

    /// Follow the satellite's state after a good poll. `at` is when the state
    /// began, if it is new.
    pub fn follow(&mut self, now: Ts, state: SatState, at: Option<Ts>, log: &[Drop], history: &dyn History) -> Turn {
        match state {
            SatState::Unknown => Turn::Nothing,
            SatState::Hung | SatState::Down => self.dark(now, state, at.unwrap_or(now), log, history),
            SatState::Up | SatState::Degraded => {
                let turn = self.light(now, at.unwrap_or(now), history);
                self.last_light = Some(now);
                turn
            }
        }
    }

    fn dark(&mut self, now: Ts, state: SatState, at: Ts, log: &[Drop], history: &dyn History) -> Turn {
        self.last_dark = state;
        let mut turn = Turn::Nothing;
        let mut changed = false;
        match &mut self.last {
            Some(o) if o.ended_at.is_none() => {
                if o.kind == SatState::Hung && state == SatState::Down {
                    o.kind = SatState::Down;
                    changed = true;
                }
                let since = if o.aftershocks == 0 { (o.started_at, 0) } else { (at, o.dark_s) };
                self.stretch.get_or_insert(since);
            }
            last => {
                let end = last.as_ref().and_then(|o| o.ended_at);
                self.floor = end.unwrap_or(Ts::MIN).max(self.last_light.map_or(Ts::MIN, |t| t - SLACK_S));
                let exact = still_lost(log, self.floor, at).filter(|_| state == SatState::Down);
                let start = exact.unwrap_or(at);
                match last {
                    Some(o) if end.is_some_and(|end| (start - end).abs() <= SLACK_S) => {
                        o.started_at = o.started_at.min(start);
                        o.ended_at = None;
                        o.aftershocks += 1;
                        if state == SatState::Down {
                            o.kind = state;
                        }
                        // No second is counted twice, should the clocks differ.
                        self.stretch = Some((start.max(end.unwrap_or(start)), o.dark_s));
                    }
                    _ => {
                        // Counted back from when it was last seen working, not
                        // from now: a reboot of the router hides the satellite
                        // for minutes. Up to `at`, by this machine's clock: a
                        // button pressed later was the answer to the outage.
                        let since = self.last_light.map_or(at - UNWATCHED_REBOOT_S, |t| t - REBOOT_S);
                        *last = Some(Outage {
                            id: 0,
                            satellite: self.satellite,
                            kind: state,
                            started_at: start,
                            ended_at: None,
                            aftershocks: 0,
                            dark_s: 0,
                            requested: asked_for(history, &self.satellite, end, since, at.min(start + SLACK_S)),
                        });
                        self.stretch = Some((start, 0));
                        self.rough_start = state == SatState::Down && exact.is_none();
                    }
                }
                self.rough_end = false;
                (turn, changed) = (Turn::Dark, true);
            }
        }
        // The log can be a little late.
        if self.rough_start {
            if let (Some(o), Some(lost)) = (&mut self.last, still_lost(log, self.floor, at)) {
                if o.aftershocks == 0 {
                    o.started_at = lost;
                    self.stretch = Some((lost, 0));
                }
                self.rough_start = false;
                changed = true;
            }
        }
        if let (Some(o), Some((since, before))) = (&mut self.last, self.stretch) {
            o.dark_s = before + (now - since).max(0);
        }
        if changed || (now - self.saved_at).abs() >= SAVE_EVERY_S {
            self.save(now, history);
        }
        turn
    }

    fn light(&mut self, now: Ts, at: Ts, history: &dyn History) -> Turn {
        let Some(o) = self.last.as_mut().filter(|o| o.ended_at.is_none()) else { return Turn::Nothing };
        let end = at.max(o.started_at);
        o.ended_at = Some(end);
        let watched = self.stretch.take().map(|(since, before)| {
            let length = (at - since).max(0);
            o.dark_s = (before + length).min(end - o.started_at);
            length
        });
        self.rough_end = o.kind == SatState::Down && self.last_dark == SatState::Down;
        self.save(now, history);
        Turn::Light(watched)
    }

    /// After a time without polls: an open outage may have ended in it, and
    /// the log knows when. Not a hang, which never shows there.
    pub fn catch_up(&mut self, now: Ts, log: &[Drop], history: &dyn History) {
        let Some(o) = self.last.as_mut().filter(|o| o.ended_at.is_none() && o.kind == SatState::Down) else { return };
        // It was dark until then at least, not counting the breaks.
        let seen_dark = o.started_at + o.dark_s;
        let again = o.aftershocks as usize;
        let latest = seen_dark + SLACK_S * (again as i64 + 1);
        let own: Vec<(Ts, Ts)> = log
            .iter()
            .filter_map(|&(lost, back)| Some((lost, back?)))
            .filter(|(lost, _)| (o.started_at - SLACK_S..=latest).contains(lost))
            .collect();
        // With fewer drops in the log than in the outage, its last part was a
        // hang.
        let away = |(lost, back): (Ts, Ts)| (seen_dark - back).max(lost - seen_dark).max(0);
        let Some(this) = (again..own.len()).min_by_key(|i| away(own[*i])) else { return };
        let back = own[this].1;
        if back < seen_dark - SLACK_S {
            return;
        }
        let end = back.max(o.started_at);
        let all = end - o.started_at;
        let lost: i64 = own[..=this].iter().map(|d| d.1 - d.0).sum();
        o.dark_s = if again == 0 { all } else { o.dark_s.max(lost).min(all) };
        o.ended_at = Some(end);
        self.stretch = None;
        self.rough_end = false;
        self.save(now, history);
    }

    /// Correct the last outage from the log, and add the drops after it that
    /// nobody saw. Does nothing the second time.
    pub fn consult(&mut self, now: Ts, log: &[Drop], history: &dyn History) {
        let over: Vec<(Ts, Ts)> = log.iter().filter_map(|&(lost, back)| Some((lost, back?))).collect();
        match &self.last {
            Some(o) if o.ended_at.is_none() => return,
            Some(o) if o.kind == SatState::Down && (self.rough_start || self.rough_end) => {
                self.refine(now, &over, history)
            }
            _ => {}
        }
        for (lost, back) in over {
            match &mut self.last {
                Some(o) if o.ended_at.is_some_and(|end| lost <= end) => continue,
                Some(o) if o.ended_at.is_some_and(|end| lost - end <= SLACK_S) => {
                    o.kind = SatState::Down;
                    o.ended_at = Some(back);
                    o.aftershocks += 1;
                    o.dark_s += back - lost;
                }
                last => {
                    let end = last.as_ref().and_then(|o| o.ended_at);
                    *last = Some(Outage {
                        id: 0,
                        satellite: self.satellite,
                        kind: SatState::Down,
                        started_at: lost,
                        ended_at: Some(back),
                        aftershocks: 0,
                        dark_s: back - lost,
                        requested: asked_for(history, &self.satellite, end, lost - REBOOT_S, lost),
                    });
                }
            }
            (self.rough_start, self.rough_end) = (false, false);
            self.save(now, history);
        }
    }

    fn refine(&mut self, now: Ts, over: &[(Ts, Ts)], history: &dyn History) {
        let Some(o) = &mut self.last else { return };
        let (start, Some(end)) = (o.started_at, o.ended_at) else { return };
        let near = |a: Ts, b: Ts| (a - b).abs() <= SLACK_S;
        let floor = self.floor;
        let inside = |d: &&(Ts, Ts)| d.0 >= floor && d.0 <= end && d.1 >= start - SLACK_S;
        let mut own: Vec<(Ts, Ts)> = over.iter().filter(inside).copied().collect();
        if own.is_empty() {
            // A short drop can look like a later one if the clocks disagree.
            own.extend(over.iter().find(|d| d.0 > end && near(d.0, start) && near(d.1, end)));
        }
        let (Some(first), Some(last)) = (own.first(), own.last()) else { return };
        let seen_dark = start + o.dark_s;
        if self.rough_start && first.0 <= start + SLACK_S {
            o.started_at = first.0.min(start);
            self.rough_start = false;
        }
        if self.rough_end && (near(last.1, end) || (seen_dark - SLACK_S..end).contains(&last.1)) {
            o.ended_at = Some(last.1);
            self.rough_end = false;
        }
        let (new_start, new_end) = (o.started_at, o.ended_at.unwrap_or(end).max(o.started_at));
        if (new_start, new_end) == (start, end) {
            return;
        }
        o.ended_at = Some(new_end);
        let again = own.len() as u32 - 1;
        if (new_start, new_end) == (first.0, last.1) && again >= o.aftershocks {
            o.aftershocks = again;
            o.dark_s = own.iter().map(|d| d.1 - d.0).sum();
        } else if o.aftershocks == 0 {
            o.dark_s = new_end - new_start;
        } else {
            o.dark_s = (o.dark_s + (start - new_start) + (new_end - end)).max(0);
        }
        self.save(now, history);
    }
}

/// Whether the owner asked for the reboot that caused an outage: one within
/// `from..=to`, and after `last_end`, because a reboot causes only one.
fn asked_for(history: &dyn History, satellite: &Mac, last_end: Option<Ts>, from: Ts, to: Ts) -> bool {
    let from = last_end.map_or(from, |end| from.max(end));
    history.reboot_requested(satellite, from, to).unwrap_or_else(|e| {
        tracing::warn!("could not read the actions: {e:#}");
        false
    })
}

/// When the link was lost that is still missing, unless the log's line about
/// it is about something else. Never later than it was seen to be missing,
/// however far the router's clock is ahead.
fn still_lost(log: &[Drop], floor: Ts, seen_at: Ts) -> Option<Ts> {
    log.last().filter(|d| d.1.is_none() && d.0 > floor && d.0 <= seen_at + SLACK_S).map(|d| d.0.min(seen_at))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Store;

    const T: Ts = 1_768_440_000;
    const UPSTAIRS: Mac = Mac([0, 0, 0x5e, 0, 0x53, 0x10]);
    const GARAGE: Mac = Mac([0, 0, 0x5e, 0, 0x53, 0x90]);

    /// Upstairs and its outages, polled every ten seconds from T on.
    struct World {
        store: Store,
        book: OutageBook,
        now: Ts,
        log: Vec<Drop>,
    }

    impl World {
        fn new() -> Self {
            let store = Store::open(std::path::Path::new(":memory:")).unwrap();
            let book = OutageBook::load(UPSTAIRS, &store);
            Self { store, book, now: T - 10, log: vec![] }
        }
        fn restart(&mut self) {
            self.book = OutageBook::load(UPSTAIRS, &self.store);
        }
        /// Polls that all see this, the last one at `T + to`.
        fn sees(&mut self, state: SatState, to: i64) {
            let mut at = Some(self.now + 10);
            while self.now < T + to {
                self.now += 10;
                self.book.follow(self.now, state, at.take(), &self.log, &self.store);
                self.book.consult(self.now, &self.log, &self.store);
            }
        }
        fn asked(&self, at: i64, kind: ActionKind, mac: Option<Mac>, outcome: ActionOutcome) {
            let action = Action {
                id: 0,
                at: T + at,
                kind,
                mac,
                name: "x".into(),
                outcome,
                detail: None,
                finished_at: None,
                walk_saved: false,
            };
            self.store.save_action(&action).unwrap();
        }
        fn reboot(&self, at: i64) {
            self.asked(at, ActionKind::RebootSatellite, Some(UPSTAIRS), ActionOutcome::Sent);
        }
        fn reboot_router(&self, at: i64) {
            self.asked(at, ActionKind::RebootRouter, None, ActionOutcome::Sent);
        }
        /// Oldest first: when each began, and whether the owner caused it.
        fn outages(&self) -> Vec<(i64, bool)> {
            self.store.outages(0).unwrap().iter().rev().map(|o| (o.started_at - T, o.requested)).collect()
        }
    }
    use SatState::*;

    #[test]
    fn a_reboot_that_was_asked_for_marks_its_outage() {
        for go_dark_after in [0, 30, 170, 290] {
            let mut w = World::new();
            w.sees(Up, 100);
            w.reboot(101);
            w.sees(Up, 100 + go_dark_after);
            w.sees(Down, 400 + go_dark_after);
            w.sees(Up, 1000);
            assert_eq!(w.outages(), [(110 + go_dark_after, true)]);
        }
    }

    #[test]
    fn what_was_going_on_already_was_not_asked_for() {
        // The usual case: it hangs, the owner reboots it, it drops and returns.
        let mut w = World::new();
        w.sees(Up, 100);
        w.sees(Hung, 200);
        w.reboot(205);
        w.sees(Down, 300);
        w.sees(Up, 1000);
        assert_eq!(w.outages(), [(110, false)]);

        // Pressed between the two polls that it takes to be sure.
        let mut w = World::new();
        w.sees(Up, 100);
        w.now += 10;
        w.reboot(115);
        w.now += 10;
        w.book.follow(w.now, Down, Some(T + 110), &[], &w.store);
        assert_eq!(w.outages(), [(110, false)]);

        // Phoniquiti restarts after the button was pressed, and only the
        // router's log knows that the link had been lost long before.
        let mut w = World::new();
        w.log = vec![(T - 400, None)];
        w.reboot(-100);
        w.sees(Down, 100);
        assert_eq!(w.outages(), [(-400, false)]);
    }

    #[test]
    fn only_a_reboot_that_can_have_caused_it_counts() {
        let outage = |asked: &dyn Fn(&World)| {
            let mut w = World::new();
            w.sees(Up, 1000);
            asked(&w);
            w.sees(Down, 1100);
            w.outages()[0].1
        };
        assert!(outage(&|w| w.reboot(1001)));
        assert!(outage(&|w| w.reboot_router(1001)));
        assert!(!outage(&|w| w.asked(1001, ActionKind::RebootSatellite, Some(UPSTAIRS), ActionOutcome::Failed)));
        assert!(!outage(&|w| w.asked(1001, ActionKind::RebootSatellite, Some(GARAGE), ActionOutcome::Sent)));
        assert!(!outage(&|w| w.asked(1001, ActionKind::Disconnect, Some(UPSTAIRS), ActionOutcome::Done)));
        // It went on working for too long after that one.
        assert!(!outage(&|w| w.reboot(690)));
    }

    #[test]
    fn one_reboot_causes_one_outage() {
        let mut w = World::new();
        w.sees(Up, 100);
        w.reboot(101);
        w.sees(Down, 200);
        w.sees(Up, 340);
        w.sees(Down, 400);
        assert_eq!(w.outages(), [(110, true), (350, false)]);
    }

    /// The satellite cannot be seen until the router is back, and then it is
    /// not there yet.
    #[test]
    fn a_reboot_of_the_router_takes_its_satellites_down() {
        let mut w = World::new();
        w.sees(Up, 100);
        w.reboot_router(101);
        w.sees(Up, 110);
        w.book.pause();
        w.now = T + 490;
        w.sees(Down, 540);
        w.sees(Up, 1000);
        assert_eq!(w.outages(), [(500, true)]);

        // Phoniquiti restarted in the meantime.
        let mut w = World::new();
        w.sees(Up, 100);
        w.reboot_router(101);
        w.restart();
        w.now = T + 490;
        w.sees(Down, 540);
        assert_eq!(w.outages(), [(500, true)]);
    }

    #[test]
    fn drops_that_only_the_routers_log_knows() {
        for (pressed, requested) in [(90, true), (105, false), (-250, false)] {
            let mut w = World::new();
            w.reboot(pressed);
            w.now = T + 990;
            w.log = vec![(T + 100, Some(T + 180))];
            w.sees(Up, 1000);
            assert_eq!(w.outages(), [(100, requested)], "{pressed}");
        }
    }
}
