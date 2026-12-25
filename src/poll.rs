//! The poller: raw polls in, snapshots and history out.

mod clients;
mod heat;
mod minutes;
mod names;
mod radios;
mod rates;
mod roster;
mod slots;
pub(crate) mod words;

pub(crate) use minutes::Stat;
pub use rates::{ceiling_mbps, RateWindow};

use crate::config::{Aliases, Config};
use crate::discover::{Clue, Heard};
use crate::health::{self, Checks, OutageBook, Tracker, Turn, SLACK_S};
use crate::history::History;
use crate::identify::{self, Evidence};
use crate::model::*;
use crate::parse::parse_poll;
use crate::source::{RawPoll, Source, SourceError};
use clients::{role_of, unit_of, Scene, Unit};
use heat::Heat;
use minutes::{Minutes, RouterMinutes, Sample};
use names::Names;
use roster::Roster;
use slots::Slots;
use std::cmp::Reverse;
use std::collections::HashMap;
use std::net::Ipv4Addr;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::watch;

/// The store is asked about known devices this often.
const NOTE_EVERY_S: i64 = 60;
/// After a satellite or the router returns, its devices get this long to
/// reconnect before they count as gone.
const SETTLE_S: i64 = 600;
/// A router that lists no device at all is believed after this. Its list can
/// be empty for a moment.
const EMPTY_S: i64 = 120;
/// A satellite the router no longer lists is forgotten after this.
const FORGET_S: i64 = 600;
/// Traffic is not worked out over a longer time: the page calls it live.
const TRAFFIC_GAP_S: f64 = 90.0;

/// Turns polls into snapshots. Holds no clock and does no I/O besides
/// `History`, so tests can feed it any sequence of polls.
pub struct Engine {
    demo: bool,
    stale_after_s: i64,
    aliases: Aliases,
    satellite_names: HashMap<Mac, String>,
    history: Arc<dyn History>,

    /// The snapshot of the last good poll.
    shown: Option<Snapshot>,
    last_good: Option<Ts>,
    /// Failed polls since then, and the first one's time.
    failures: u32,
    failing_since: Ts,
    /// Busy and total CPU ticks, and the uptime, of the last poll.
    ticks: Option<(u64, u64)>,
    uptime_s: Option<u64>,
    router_restarted: Option<Ts>,
    /// Since when the router lists no device at all.
    empty_since: Option<Ts>,
    /// The jacks' counters at the last poll, and the router's clock then.
    traffic: Option<(f64, Vec<PortReport>)>,
    router_minutes: RouterMinutes,
    heat: Heat,
    slots: Slots,

    satellites: Vec<Satellite>,
    rates: RateWindow,
    /// `None` before the first good poll.
    roster: Option<Roster>,
    devices: HashMap<Mac, DeviceMemory>,
    devices_noted: Option<Ts>,
    /// What the store was told to remember.
    named: HashMap<Mac, (String, Option<Kind>)>,
    /// What the devices say about themselves, by address.
    announcements: Option<watch::Receiver<Arc<Heard>>>,
    /// The last answers that were read, and what they said, by device.
    heard: Option<Arc<Heard>>,
    clues: HashMap<Mac, Clue>,
}

struct Satellite {
    report: SatelliteReport,
    name: Option<String>,
    tracker: Tracker,
    book: OutageBook,
    minutes: Minutes,
    backhaul: Option<BackhaulView>,
    /// Phoniquiti has just started, or has not reached the router for a while,
    /// and the router's log has not been read since.
    unwatched: bool,
    /// Its devices cannot be connected, whatever the router's list says.
    cut_off: bool,
    returned: Option<Ts>,
    unlisted_since: Option<Ts>,
}

impl Satellite {
    fn new(report: SatelliteReport, history: &dyn History) -> Self {
        Self {
            name: None,
            tracker: Tracker::default(),
            book: OutageBook::load(report.mac, history),
            minutes: Minutes::new(report.mac),
            backhaul: None,
            unwatched: true,
            cut_off: false,
            returned: None,
            unlisted_since: None,
            report,
        }
    }
}

impl Engine {
    pub fn new(config: &Config, aliases: Aliases, history: Arc<dyn History>, demo: bool) -> Self {
        Self {
            demo,
            stale_after_s: config.stale_after_s(),
            aliases,
            satellite_names: config.satellite_names.clone(),
            history,
            shown: None,
            last_good: None,
            failures: 0,
            failing_since: 0,
            ticks: None,
            uptime_s: None,
            router_restarted: None,
            empty_since: None,
            traffic: None,
            router_minutes: RouterMinutes::default(),
            heat: Heat::default(),
            slots: Slots::default(),
            satellites: vec![],
            rates: RateWindow::default(),
            roster: None,
            devices: HashMap::new(),
            devices_noted: None,
            named: HashMap::new(),
            announcements: None,
            heard: None,
            clues: HashMap::new(),
        }
    }

    /// Where to hear what the devices say about themselves.
    pub fn listen_to(&mut self, announcements: watch::Receiver<Arc<Heard>>) {
        self.announcements = Some(announcements);
    }

    /// The snapshot before the first poll.
    pub fn empty(&self, now: Ts) -> Snapshot {
        Snapshot {
            version: crate::version::VERSION,
            demo: self.demo,
            freshness: Freshness {
                now,
                last_good_poll: None,
                age_s: None,
                stale: true,
                stale_after_s: self.stale_after_s,
                error: None,
                problems: vec![],
            },
            router: RouterView::default(),
            internet: None,
            satellites: vec![],
            clients: vec![],
            missing: vec![],
        }
    }

    pub fn ingest(&mut self, now: Ts, result: Result<RawPoll, SourceError>) -> Snapshot {
        match result {
            Ok(raw) => {
                let mut poll = parse_poll(&raw.text);
                let problems = std::mem::take(&mut poll.problems);
                if poll == RouterPoll::default() {
                    return self.fail(now, &SourceError::BadAnswer("nothing in it could be read".into()));
                }
                poll.problems = problems;
                self.apply(now, &poll, raw.canary_ok)
            }
            Err(e) => self.fail(now, &e),
        }
    }

    /// A poll that worked.
    pub fn apply(&mut self, now: Ts, poll: &RouterPoll, canary_ok: Option<bool>) -> Snapshot {
        self.router_answered(now);
        let mut router = self.router(now, poll);
        self.rates.add(now, &poll.stations, poll.complete);
        self.check_satellites(now, poll, canary_ok);
        let mut clients = self.clients(now, poll);
        router.radios = radios::views(poll, &clients);
        self.router_minutes.add(now, Some(&router), self.history.as_ref());
        self.slots.add(now, &mut clients, &router.ports, self.history.as_ref());
        let snapshot = Snapshot {
            freshness: Freshness {
                last_good_poll: Some(now),
                age_s: Some(0),
                stale: false,
                problems: poll.problems.clone(),
                ..self.empty(now).freshness
            },
            router,
            satellites: self.satellites.iter().enumerate().map(|(i, s)| self.satellite_view(i, s, &clients)).collect(),
            clients,
            ..self.empty(now)
        };
        self.shown = Some(snapshot.clone());
        snapshot
    }

    /// A poll that did not: keep the last known data, mark it, and record no
    /// outage.
    pub fn fail(&mut self, now: Ts, why: &SourceError) -> Snapshot {
        self.failures = self.failures.saturating_add(1);
        match self.failures {
            1 => self.failing_since = now,
            2 => self.record(self.failing_since, EventKind::RouterUnreachable, None, unreachable(why)),
            _ => {}
        }
        // A clock that jumped either way also makes the data old.
        let stale = self.last_good.is_none_or(|t| (now - t).abs() >= self.stale_after_s);
        for s in &mut self.satellites {
            s.tracker.interrupted();
            if stale {
                s.tracker.lose_sight(now);
                s.book.pause();
                s.unwatched = true;
            }
            s.minutes.add(now, s.tracker.state, None, self.history.as_ref());
        }

        self.router_minutes.add(now, None, self.history.as_ref());
        self.slots.turn(now, self.history.as_ref());

        let mut snapshot = self.shown.clone().unwrap_or_else(|| self.empty(now));
        snapshot.router.reachable = false;
        for (view, s) in snapshot.satellites.iter_mut().zip(&self.satellites) {
            (view.state, view.since) = (s.tracker.state, s.tracker.since);
            view.failing.clone_from(&s.tracker.failing);
        }
        let f = &mut snapshot.freshness;
        f.now = now;
        f.age_s = self.last_good.map(|t| (now - t).max(0));
        f.stale = stale;
        f.error = Some(why.to_string());
        snapshot
    }

    fn record(&self, at: Ts, kind: EventKind, mac: Option<Mac>, text: String) {
        if let Err(e) = self.history.record_event(&Event { at, kind, mac, text }) {
            tracing::warn!("could not save an event: {e:#}");
        }
    }

    fn router_answered(&mut self, now: Ts) {
        if self.failures >= 2 {
            let text = format!("The router answers again after {}", words::duration(now - self.failing_since));
            self.record(now, EventKind::RouterBack, None, text);
        }
        self.failures = 0;
        self.last_good = Some(now);
    }

    fn router(&mut self, now: Ts, poll: &RouterPoll) -> RouterView {
        let s = &poll.system;
        let ticks = s.cpu_busy_ticks.zip(s.cpu_total_ticks);
        // Counters start again after a restart.
        let cpu_pct = self.ticks.zip(ticks).and_then(|(old, new)| {
            let (busy, total) = (new.0.checked_sub(old.0)?, new.1.checked_sub(old.1)?);
            (total > 0).then(|| (busy as f32 / total as f32 * 100.0).min(100.0))
        });
        self.ticks = ticks.or(self.ticks);
        if s.uptime_s.zip(self.uptime_s).is_some_and(|(new, old)| new < old) {
            self.router_restarted = Some(now);
            let booted = now - s.uptime_s.and_then(|s| i64::try_from(s).ok()).unwrap_or(0);
            self.record(booted, EventKind::RouterRestarted, None, "The router restarted".into());
            if let Some(roster) = &mut self.roster {
                roster.router_restarted(booted);
            }
        }
        self.uptime_s = s.uptime_s.or(self.uptime_s);
        if let Some((at, kind, text)) = self.heat.read(now, s.temperature_c) {
            self.record(at, kind, None, text);
        }
        let ports = self.ports(poll);
        let internet = ports.iter().find(|p| p.internet);
        // Cut off before this came: then as it was.
        let old = self.shown.as_ref().map(|s| &s.router).filter(|_| poll.switches.is_none() && !poll.complete);
        let switches = poll.switches.as_ref();
        RouterView {
            reachable: true,
            internet: poll.internet,
            uptime_s: s.uptime_s,
            load1: s.load1,
            cpu_pct,
            mem_pct: s
                .mem_used_kb
                .zip(s.mem_total_kb.filter(|t| *t > 0))
                .map(|(used, total)| used as f32 / total as f32 * 100.0),
            temperature_c: s.temperature_c,
            hot: self.heat.hot,
            down_mbps: internet.and_then(|p| p.from_mbps),
            up_mbps: internet.and_then(|p| p.to_mbps),
            lights: old.map_or(switches.and_then(|s| s.lights), |r| r.lights),
            ports_off: old.map_or(switches.map(|s| s.ports_off.clone()), |r| r.ports_off.clone()),
            kept_out: old.map_or(switches.and_then(|s| s.blocked.clone()), |r| r.kept_out.clone()),
            ports,
            radios: vec![],
            ..RouterView::default()
        }
    }

    /// The jacks, with what went through each since the last poll.
    fn ports(&mut self, poll: &RouterPoll) -> Vec<PortView> {
        let old = self.traffic.take();
        let seconds = |then: f64| {
            let s = poll.system.clock_s? - then;
            (s >= 1.0 && s <= TRAFFIC_GAP_S).then_some(s)
        };
        let views = poll.ports.iter().map(|p| {
            let before = old
                .as_ref()
                .and_then(|(clock, ports)| Some((seconds(*clock)?, ports.iter().find(|x| x.port == p.port)?)));
            // The counters start again with the router.
            let rate = |now: u64, pick: fn(&PortReport) -> u64| {
                let (s, before) = before?;
                Some((now.checked_sub(pick(before))? as f64 * 8.0 / 1e6 / s) as f32)
            };
            PortView {
                port: p.port,
                internet: p.internet,
                link_mbps: p.link_mbps,
                to_mbps: rate(p.tx_bytes, |x| x.tx_bytes),
                from_mbps: rate(p.rx_bytes, |x| x.rx_bytes),
            }
        });
        let views = views.collect();
        self.traffic = poll.system.clock_s.map(|clock| (clock, poll.ports.clone()));
        views
    }

    // -----------------------------------------------------------------------
    // Satellites
    // -----------------------------------------------------------------------

    fn check_satellites(&mut self, now: Ts, poll: &RouterPoll, canary_ok: Option<bool>) {
        let history = self.history.clone();
        let history = history.as_ref();
        for report in &poll.satellites {
            match self.satellites.iter_mut().find(|s| s.report.mac == report.mac) {
                Some(s) => {
                    s.report = report.clone();
                    s.unlisted_since = None;
                }
                None => self.satellites.push(Satellite::new(report.clone(), history)),
            }
        }
        for s in &mut self.satellites {
            if poll.complete && !poll.satellites.iter().any(|r| r.mac == s.report.mac) {
                s.unlisted_since.get_or_insert(now);
            }
        }
        self.satellites.retain_mut(|s| {
            let Some(since) = s.unlisted_since.filter(|t| (now - t).abs() >= FORGET_S) else { return true };
            s.book.abandon(now, since, history);
            false
        });

        let names = Names::new(&self.aliases, &self.satellite_names, poll);
        for s in &mut self.satellites {
            s.name = names.satellite(&s.report).or(s.name.take());
        }
        let links = backhaul_links(poll, &self.satellites, &self.rates);
        let list_is_known = poll.complete && poll.radios.iter().any(|r| r.role == RadioRole::Backhaul);
        let log = trustworthy(now, poll);

        for (i, link) in links.into_iter().enumerate() {
            let s = &mut self.satellites[i];
            let report = poll.satellites.iter().find(|r| r.mac == s.report.mac);
            let checks = Checks {
                backhaul: match (&link, report) {
                    (Some(_), _) => Some(true),
                    (None, None) => None,
                    (None, Some(_)) if list_is_known => Some(false),
                    (None, Some(r)) => r.status.map(|status| status != 0),
                },
                ping: report.and_then(|r| r.ping_ok),
                // It is behind the first satellite.
                canary: canary_ok.filter(|_| i == 0),
            };
            let drops = health::drops(s.report.mac, &log);
            if s.unwatched && (poll.complete || !drops.is_empty()) {
                s.book.catch_up(now, &drops, history);
                s.unwatched = false;
            }
            let change = s.tracker.read(now, &checks);
            let state = s.tracker.state;
            let turn = s.book.follow(now, state, change.map(|c| c.at), &drops, history);
            s.book.consult(now, &drops, history);
            if change.is_some_and(|c| c.from == SatState::Unknown) {
                if let Some(start) = s.book.dark_since(state) {
                    s.tracker.backdate(start);
                }
            }
            s.cut_off = state.is_dark() || checks.verdict() == Some(SatState::Down);
            if matches!(turn, Turn::Light(_)) || change.is_some_and(|c| c.from.is_dark() && !c.to.is_dark()) {
                s.returned = Some(now);
            }

            let rates = link.map(|l| self.rates.best(l)).unwrap_or_default();
            s.backhaul = match link {
                Some(l) => Some(backhaul_view(l, rates)),
                // Cut off before the list came, so nothing new is known.
                None if checks.backhaul != Some(false) && !poll.complete => s.backhaul.take(),
                None => None,
            };
            let (tx_kbps, rx_kbps) = link.map(|l| self.rates.sure(l)).unwrap_or_default();
            let sample = Sample {
                tx_kbps,
                rx_kbps,
                rssi_dbm: link.and_then(|l| l.rssi_dbm),
                snr_db: link.and_then(|l| l.snr_db),
            };
            s.minutes.add(now, state, Some(sample), history);

            if let Some(c) = change {
                self.tell_change(i, c, turn);
            }
        }
    }

    fn tell_change(&self, i: usize, c: health::Change, turn: Turn) {
        let s = &self.satellites[i];
        // The first state after the start is only news if it ends or begins an
        // outage, and one that outlasted the router's absence is no news.
        if c.from == c.to || (c.from == SatState::Unknown && turn == Turn::Nothing) {
            return;
        }
        let lasted = c.from_since.map(|since| words::lasted(c.at - since, c.from_seen));
        let mut text = format!("{} {}", self.satellite_name(i), words::entered(c.to));
        if c.to == SatState::Up {
            let lasted = match turn {
                Turn::Light(dark) => dark.map(words::duration),
                _ => lasted.filter(|_| !c.from.is_dark()),
            };
            if let Some(lasted) = lasted {
                text += &format!(" after {lasted}");
            }
        } else {
            if c.to.is_dark() && !c.from.is_dark() {
                let devices = self.roster.as_ref().map_or(0, |r| r.count_on(s.report.mac));
                text += &roster::went_with_it(devices);
            }
            text += &words::before(c.from, lasted);
        }
        self.record(c.at, EventKind::SatelliteState, Some(s.report.mac), text);
    }

    fn satellite_name(&self, i: usize) -> String {
        match (&self.satellites[i].name, i) {
            (Some(name), _) => name.clone(),
            (None, 0) => "Satellite".into(),
            (None, i) => format!("Satellite {}", i + 1),
        }
    }

    fn satellite_view(&self, i: usize, s: &Satellite, clients: &[ClientView]) -> SatelliteView {
        SatelliteView {
            mac: s.report.mac,
            name: self.satellite_name(i),
            ip: s.report.ip.clone(),
            model: s.report.model.clone(),
            firmware: s.report.firmware.clone(),
            state: s.tracker.state,
            since: s.tracker.since,
            failing: s.tracker.failing.clone(),
            ping_ms: s.report.ping_ms,
            backhaul: s.backhaul.clone(),
            client_count: clients.iter().filter(|c| c.satellite == Some(s.report.mac)).count(),
        }
    }

    // -----------------------------------------------------------------------
    // Clients
    // -----------------------------------------------------------------------

    fn clients(&mut self, now: Ts, poll: &RouterPoll) -> Vec<ClientView> {
        let units: Vec<Unit> = self.satellites.iter().map(|s| Unit { mac: s.report.mac, cut_off: s.cut_off }).collect();
        let mut clients = Scene {
            poll,
            units: &units,
            rates: &self.rates,
            names: &Names::new(&self.aliases, &self.satellite_names, poll),
            was_on_satellite: &|mac| self.roster.as_ref().is_some_and(|r| r.was_on_satellite(mac)),
        }
        .clients();

        // What the last poll knew and this one does not say.
        let before = self.shown.as_ref().map_or(&[][..], |s| &s.clients);
        for c in &mut clients {
            let Some(old) = before.iter().find(|old| old.mac == c.mac) else { continue };
            if c.automatic.name_source == NameSource::Mac {
                c.automatic = old.automatic.clone();
            }
            for (new, old) in [(&mut c.ip, &old.ip), (&mut c.hostname, &old.hostname)] {
                *new = new.take().or_else(|| old.clone());
            }
        }
        let cut_off = |place: Option<Mac>| units.iter().any(|u| Some(u.mac) == place && u.cut_off);
        // After a restart the router takes minutes to list its wired devices.
        if !poll.devices.is_empty() {
            self.empty_since = None;
        } else if poll.complete && self.empty_since.is_none() {
            self.empty_since = Some(now);
        }
        let settling = poll.system.uptime_s.is_some_and(|s| s < SETTLE_S as u64);
        let no_list = self.empty_since.is_some_and(|since| settling || now - since < EMPTY_S);
        let unsaid = |c: &ClientView| !poll.complete || (no_list && c.link == Link::Wired && c.satellite.is_none());
        let missing: Vec<ClientView> = before
            .iter()
            .filter(|old| unsaid(old) && !cut_off(old.satellite) && !clients.iter().any(|c| c.mac == old.mac))
            .cloned()
            .collect();
        clients.extend(missing);

        self.hear(&clients);
        let labels = self.history.labels();
        for c in &mut clients {
            self.identify(c);
            identify::put_label(c, labels.get(&c.mac));
        }
        sort_clients(&mut clients);

        self.note_devices(now, &mut clients);
        self.tell_comings_and_goings(now, poll.complete, &mut clients);
        clients
    }

    /// Notes which devices gave the newest answers. An answer has only an
    /// address, and that can belong to another device tomorrow, so each round
    /// is read once, right away.
    fn hear(&mut self, clients: &[ClientView]) {
        let Some(heard) = self.announcements.as_ref().map(|a| a.borrow().clone()) else { return };
        if self.heard.as_ref().is_some_and(|old| Arc::ptr_eq(old, &heard)) {
            return;
        }
        for c in clients {
            let ip = c.ip.as_deref().and_then(|ip| ip.parse::<Ipv4Addr>().ok());
            if let Some(clue) = ip.and_then(|ip| heard.get(&ip)) {
                let mut clue = clue.clone();
                // What it said before still holds, unless it says otherwise.
                if let Some(before) = self.clues.get(&c.mac) {
                    clue.fill(before);
                }
                self.clues.insert(c.mac, clue);
            }
        }
        self.heard = Some(heard);
    }

    /// What this device is, by all that is known.
    fn identify(&self, c: &mut ClientView) {
        let clue = self.clues.get(&c.mac);
        c.model = clue.and_then(|x| x.model.clone());
        c.announced_name = clue.and_then(|x| x.name.clone());
        if let (NameSource::Mac | NameSource::Announced, Some(name)) = (c.automatic.name_source, &c.announced_name) {
            (c.automatic.name, c.automatic.name_source) = (name.clone(), NameSource::Announced);
        }
        let maker = identify::maker(&c.mac);
        c.maker = maker.map(str::to_string).or_else(|| clue?.maker.clone());
        let given = c.automatic.name_source == NameSource::Alias;
        let kind = identify::identify(&Evidence {
            given_name: given.then_some(c.automatic.name.as_str()),
            clue,
            hostname: c.hostname.as_deref(),
            maker,
            wired: c.link == Link::Wired,
        });
        (c.automatic.kind, c.automatic.kind_source) = kind.unzip();
    }

    fn note_devices(&mut self, now: Ts, clients: &mut [ClientView]) {
        let due = self.devices_noted.is_none_or(|t| (now - t).abs() >= NOTE_EVERY_S);
        if due || clients.iter().any(|c| !self.devices.contains_key(&c.mac)) {
            let present: Vec<Mac> = clients.iter().map(|c| c.mac).collect();
            match self.history.note_devices(now, &present) {
                Ok(known) => self.devices.extend(known),
                Err(e) => tracing::warn!("could not save who is present: {e:#}"),
            }
            self.devices_noted = Some(now);
            self.note_names(clients);
        }
        for c in clients {
            let known = self.devices.get(&c.mac);
            c.is_new = known.is_some_and(|d| d.is_new);
            c.first_seen = known.map(|d| d.first_seen);
        }
    }

    fn note_names(&mut self, clients: &[ClientView]) {
        let news: Vec<(Mac, String, Option<Kind>)> = clients
            .iter()
            .filter(|c| c.automatic.name_source != NameSource::Mac || c.automatic.kind.is_some())
            .map(|c| (c.mac, c.automatic.name.clone(), c.automatic.kind))
            .filter(|(mac, name, kind)| self.named.get(mac).is_none_or(|(n, k)| (n, k) != (name, kind)))
            .collect();
        if news.is_empty() {
            return;
        }
        match self.history.remember_names(&news) {
            Ok(()) => self.named.extend(news.into_iter().map(|(mac, name, kind)| (mac, (name, kind)))),
            Err(e) => tracing::warn!("could not save what the devices are called: {e:#}"),
        }
    }

    fn tell_comings_and_goings(&mut self, now: Ts, complete: bool, clients: &mut [ClientView]) {
        let recent = |t: Option<Ts>| t.is_some_and(|t| (0..SETTLE_S).contains(&(now - t)));
        let restarted = recent(self.router_restarted);
        let mut roster = self.roster.take().unwrap_or_else(|| {
            Roster::new(self.history.here(now).unwrap_or_else(|e| {
                tracing::warn!("could not read since when devices are here: {e:#}");
                HashMap::new()
            }))
        });
        let find = |mac: Mac| self.satellites.iter().position(|s| s.report.mac == mac);
        let excused = |place: Option<Mac>| {
            let satellite = place.and_then(find).map(|i| &self.satellites[i]);
            restarted
                || satellite.is_some_and(|s| s.cut_off || s.tracker.state == SatState::Unknown || recent(s.returned))
        };
        let name_of = |place: Option<Mac>| match place {
            None => "the router".to_string(),
            Some(mac) => find(mac).map_or("another satellite".into(), |i| self.satellite_name(i)),
        };
        for e in roster.update(now, clients, complete, excused, name_of) {
            self.record(e.at, e.kind, e.mac, e.text);
        }
        let news = roster.take_news();
        if !news.is_empty() {
            if let Err(e) = self.history.save_here(&news) {
                tracing::warn!("could not save since when devices are here: {e:#}");
            }
        }
        for c in clients {
            c.here = roster.here(&c.mac);
        }
        self.roster = Some(roster);
    }
}

/// Each satellite's own entry in the router's station lists, if it has one.
fn backhaul_links<'a>(poll: &'a RouterPoll, satellites: &[Satellite], rates: &RateWindow) -> Vec<Option<&'a Station>> {
    let macs: Vec<Mac> = satellites.iter().map(|s| s.report.mac).collect();
    let mut links: Vec<Option<&Station>> = vec![None; macs.len()];
    for station in &poll.stations {
        if role_of(poll, &station.radio) == RadioRole::Clients {
            continue;
        }
        let Some(i) = unit_of(station.mac, macs.iter().copied()).and_then(|m| macs.iter().position(|x| *x == m)) else {
            continue;
        };
        // It can be on two radios at once: the one in use says more.
        let rank = |s: &Station| (s.idle_s.unwrap_or(0) > 60, Reverse(rates.best(s).0), s.idle_s);
        if links[i].is_none_or(|best| rank(station) < rank(best)) {
            links[i] = Some(station);
        }
    }
    links
}

fn backhaul_view(s: &Station, (tx, rx): (Option<u32>, Option<u32>)) -> BackhaulView {
    BackhaulView {
        tx_mbps: tx.map(|k| k / 1000),
        rx_mbps: rx.map(|k| k / 1000),
        ceiling_mbps: ceiling_mbps(s.streams_tx.or(s.streams_rx), s.width_mhz, s.mode.as_deref()),
        rssi_dbm: s.rssi_dbm,
        snr_db: s.snr_db,
        channel: s.channel,
        width_mhz: s.width_mhz,
        streams_tx: s.streams_tx,
        streams_rx: s.streams_rx,
        connected_s: s.connected_s,
    }
}

/// The router's log lives in memory, so nothing in it is older than the last
/// boot. Lines that are were written before the clock was set.
fn trustworthy(now: Ts, poll: &RouterPoll) -> Vec<LinkEvent> {
    let booted =
        poll.system.uptime_s.and_then(|s| now.checked_sub(i64::try_from(s).ok()?)).unwrap_or(Ts::MIN + SLACK_S);
    poll.link_events.iter().filter(|e| (booted - SLACK_S..=now + SLACK_S).contains(&e.at)).copied().collect()
}

fn unreachable(why: &SourceError) -> String {
    match why {
        SourceError::Unreachable | SourceError::Timeout => "The router did not answer".into(),
        other => other.to_string().split(". ").next().unwrap_or_default().trim_end_matches('.').to_string(),
    }
}

/// Poll for ever, publishing each snapshot.
pub async fn run<S: Source>(mut source: S, mut engine: Engine, interval_s: u64, out: watch::Sender<Arc<Snapshot>>) {
    let mut tick = tokio::time::interval(Duration::from_secs(interval_s.max(1)));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut trouble = None;
    loop {
        tick.tick().await;
        let result = source.poll().await;
        // Once, not with every poll.
        let error = result.as_ref().err().cloned();
        if error != trouble {
            match &error {
                Some(e) => tracing::warn!("{e}"),
                None => tracing::info!("The router answers again."),
            }
            trouble = error;
        }
        let now = chrono::Utc::now().timestamp();
        // SQLite blocks.
        let work = tokio::task::spawn_blocking(move || {
            let snapshot = engine.ingest(now, result);
            (engine, snapshot)
        });
        match work.await {
            Ok((back, snapshot)) => {
                engine = back;
                out.send_replace(Arc::new(snapshot));
            }
            Err(e) => {
                tracing::error!("the poller stopped: {e}");
                return;
            }
        }
    }
}
