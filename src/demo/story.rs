//! What is happening at `t` seconds after the demo's start.

use super::net::*;
use crate::control::Order;
use crate::model::{Band, Mac, SatState, Switch};

/// The story repeats every 30 minutes.
pub const LOOP: i64 = 30 * MIN;
const PHONE_JOINS: i64 = 2 * MIN;
const TABLET_MOVES: i64 = 4 * MIN;
const UPSTAIRS_DARK: [Spell; 3] = [
    Spell { state: SatState::Hung, from: 6 * MIN, to: 510 },
    Spell { state: SatState::Down, from: 510, to: 10 * MIN },
    Spell { state: SatState::Down, from: 11 * MIN, to: 11 * MIN + 8 },
];
const ROUTER_GONE: std::ops::Range<i64> = 14 * MIN..15 * MIN;
const GARAGE_DEAF: std::ops::Range<i64> = 18 * MIN..20 * MIN;
/// The provider's line is dead while everything at home works.
const LINE_DEAD_AT: std::ops::Range<i64> = 24 * MIN..26 * MIN;
/// A held outage starts this late, so that there is something to lose.
const CALM_FIRST: i64 = 30;

// What the buttons do, in seconds after they were pressed.
const REBOOT_FROM: i64 = 4;
const SATELLITE_BACK: i64 = REBOOT_FROM + 90;
/// The router's uptime counts from here, long before it answers.
const ROUTER_BOOTS: i64 = 30;
const ROUTER_BACK: i64 = REBOOT_FROM + 2 * MIN;
/// The satellites find the router again a little later.
const SATELLITES_FOLLOW: i64 = ROUTER_BACK + 20;
const DEVICE_BACK: i64 = 20;
const CABLE_BACK: i64 = 4;

/// What the demo shows: the whole story, or one situation for ever.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scene {
    Story,
    Calm,
    Hung,
    Down,
    Degraded,
    Unreachable,
    NewDevice,
}

impl Scene {
    /// By its name in `PHONIQUITI_DEMO_SCENE`.
    pub fn named(name: &str) -> Option<Scene> {
        Some(match name {
            "calm" => Scene::Calm,
            "hung" => Scene::Hung,
            "down" => Scene::Down,
            "degraded" => Scene::Degraded,
            "unreachable" => Scene::Unreachable,
            "new-device" => Scene::NewDevice,
            _ => return None,
        })
    }
}

pub struct Story {
    pub scene: Scene,
    /// What the buttons asked for and when, oldest first.
    pub orders: Vec<(i64, Order)>,
}

/// A device on the network.
pub struct Seen {
    pub dev: Dev,
    pub unit: Unit,
    pub since: i64,
}

/// A device that the router still lists after it moved away.
pub struct Ghost {
    pub dev: Dev,
    pub since: i64,
    pub left: i64,
}

/// Which loop, and how far into it.
fn loop_at(t: i64) -> (i64, i64) {
    let t = t.max(0);
    (t / LOOP, t % LOOP)
}

/// The dark spells that belong together end when the satellite is rebooted.
fn cure(spells: &mut Vec<Spell>, off: i64, on: i64) {
    let (Some(first), Some(last)) = (spells.first(), spells.last()) else { return };
    if first.from < on && last.to > off {
        spells.retain(|s| s.from < off);
        if let Some(last) = spells.last_mut() {
            last.to = last.to.min(off);
        }
    }
}

impl Story {
    pub fn reachable(&self, t: i64) -> bool {
        let rebooting = self.router_reboots().any(|at| (at + REBOOT_FROM..at + ROUTER_BACK).contains(&t));
        !rebooting
            && match self.scene {
                Scene::Story => !ROUTER_GONE.contains(&loop_at(t).1),
                Scene::Unreachable => t < CALM_FIRST,
                _ => true,
            }
    }

    /// How long the internet takes to answer, in milliseconds, if it does.
    pub fn internet(&self, t: i64) -> Option<f32> {
        let dead = self.scene == Scene::Story && LINE_DEAD_AT.contains(&loop_at(t).1);
        (self.reachable(t) && !dead).then(|| answer_ms(t, 0.4) as f32)
    }

    fn router_reboots(&self) -> impl Iterator<Item = i64> + '_ {
        self.orders.iter().filter(|(_, order)| *order == Order::RebootRouter).map(|(at, _)| *at)
    }

    /// The router's last start before `t`.
    pub fn boot(&self, t: i64) -> i64 {
        self.router_reboots().map(|at| at + ROUTER_BOOTS).filter(|at| *at <= t).last().unwrap_or(BOOT)
    }

    /// When its Wi-Fi answered again after that.
    pub fn booted(&self, t: i64) -> i64 {
        self.router_reboots().map(|at| at + ROUTER_BACK).filter(|at| *at <= t).last().unwrap_or(BOOTED)
    }

    /// When a device that was disconnected, blocked or behind a jack that was
    /// off may be back, if it ever was.
    fn let_back(&self, dev: &Dev, t: i64) -> Option<i64> {
        let device = Switch::Device(dev.mac);
        let ends = self.orders.iter().filter(|(at, _)| *at <= t).filter_map(|(at, order)| match (order, dev.via) {
            (Order::Disconnect(mac), _) if *mac == dev.mac => Some(at + DEVICE_BACK),
            (Order::On(what), Via::Wifi(..)) if *what == device => Some(at + DEVICE_BACK),
            (Order::On(Switch::Port(n)), Via::Wired(port, _)) if *n == port => Some(at + CABLE_BACK),
            _ => None,
        });
        ends.max()
    }

    /// What is switched off or blocked. A restart of the router ends it all.
    pub fn off(&self, t: i64) -> Vec<Switch> {
        let mut off = vec![];
        for (at, order) in self.orders.iter().filter(|(at, _)| *at <= t) {
            match order {
                Order::Off(what) if !off.contains(what) => off.push(*what),
                Order::On(what) => off.retain(|x| x != what),
                Order::RebootRouter if at + REBOOT_FROM <= t => off.clear(),
                _ => {}
            }
        }
        off
    }

    /// The router's channel for devices. A restart brings the usual one back.
    pub fn channel(&self, band: Band, t: i64) -> u16 {
        let usual = if band == Band::G24 { N24.channel } else { AX5.channel };
        let mut channel = usual;
        for (at, order) in self.orders.iter().filter(|(at, _)| *at <= t) {
            match order {
                Order::Channel(m) if m.band == band => channel = m.to,
                Order::RebootRouter if at + REBOOT_FROM <= t => channel = usual,
                _ => {}
            }
        }
        channel
    }

    /// `None`: nobody has used them since the router started.
    pub fn lights(&self, t: i64) -> Option<bool> {
        let mut lights = None;
        for (at, order) in self.orders.iter().filter(|(at, _)| *at <= t) {
            match order {
                Order::Off(Switch::Lights) => lights = Some(false),
                Order::On(Switch::Lights) => lights = lights.map(|_| true),
                Order::RebootRouter if at + REBOOT_FROM <= t => lights = None,
                _ => {}
            }
        }
        lights
    }

    pub fn on_routers_wifi(&self, mac: Mac, t: i64) -> bool {
        self.present(t).iter().any(|s| s.dev.mac == mac && s.unit == Unit::Router && matches!(s.dev.via, Via::Wifi(..)))
    }

    pub fn answers_ping(&self, unit: Unit, t: i64) -> bool {
        let deaf = match self.scene {
            Scene::Story => GARAGE_DEAF.contains(&loop_at(t).1),
            scene => scene == Scene::Degraded,
        };
        !self.state(unit, t).is_dark() && !(deaf && unit == Unit::Garage)
    }

    /// The dark spells of a satellite that began by `t`, oldest first. Of the
    /// story's own, the last few loops are enough for the router's log.
    pub fn spells(&self, unit: Unit, t: i64) -> Vec<Spell> {
        let mut troubles: Vec<Vec<Spell>> = vec![];
        if unit == Unit::Upstairs {
            let held = |state| vec![Spell { state, from: CALM_FIRST, to: i64::MAX }];
            match self.scene {
                Scene::Story => {
                    let n = loop_at(t).0;
                    for base in ((n - 4).max(0)..=n).map(|n| n * LOOP) {
                        let spells = UPSTAIRS_DARK.map(|s| Spell { from: base + s.from, to: base + s.to, ..s });
                        troubles.push(spells.into());
                    }
                }
                Scene::Hung => troubles.push(held(SatState::Hung)),
                Scene::Down => troubles.push(held(SatState::Down)),
                _ => {}
            }
        }
        let mut out: Vec<Spell> = PAST.iter().filter(|o| o.unit == unit).flat_map(|o| o.spells()).collect();
        for (at, order) in self.orders.iter().filter(|_| unit != Unit::Router) {
            let back = match order {
                Order::RebootSatellite(mac) if *mac == unit.mac() => at + SATELLITE_BACK,
                Order::RebootRouter => at + SATELLITES_FOLLOW,
                _ => continue,
            };
            let off = at + REBOOT_FROM;
            troubles.iter_mut().for_each(|t| cure(t, off, back));
            out.push(Spell { state: SatState::Down, from: off, to: back });
        }
        out.extend(troubles.into_iter().flatten());
        out.retain(|s| s.from <= t);
        out.sort_by_key(|s| s.from);
        out
    }

    pub fn state(&self, unit: Unit, t: i64) -> SatState {
        self.spells(unit, t).last().filter(|s| t < s.to).map_or(SatState::Up, |s| s.state)
    }

    /// When the unit's present connection began. For the router: when its
    /// Wi-Fi came up.
    pub fn link_since(&self, unit: Unit, t: i64) -> i64 {
        let returns = self.spells(unit, t).into_iter().filter(|s| s.state == SatState::Down && s.to <= t).map(|s| s.to);
        let booted = self.booted(t);
        returns.max().map_or(booted, |back| back.max(booted))
    }

    /// The last moment up to `t` at which the satellite could report.
    pub fn last_word(&self, unit: Unit, mut t: i64) -> i64 {
        for s in self.spells(unit, t).iter().rev() {
            if (s.from..s.to).contains(&t) {
                t = s.from - 1;
            }
        }
        t
    }

    pub fn present(&self, t: i64) -> Vec<Seen> {
        let units = [Unit::Router, Unit::Upstairs, Unit::Garage]
            .map(|u| (u, self.state(u, t) != SatState::Down, self.link_since(u, t)));
        let off = self.off(t);
        let seen = |dev: Dev| {
            let (home, joined) = if dev.mac == TABLET { self.tablet(&dev, t) } else { (dev.home, dev.joined) };
            let (unit, up, link_since) = units.into_iter().find(|u| u.0 == home)?;
            // Wi-Fi devices take a moment to find a unit that came back.
            let settle = if let Via::Wired(..) = dev.via { 0 } else { 3 + (hash(dev.seed(), 0) % 25) as i64 };
            let since = (link_since + settle).max(joined.unwrap_or(i64::MIN));
            // A satellite keeps a blocked device on its Wi-Fi, for nothing.
            let kept_out = unit == Unit::Router
                && match dev.via {
                    Via::Wired(port, _) => off.contains(&Switch::Port(port)),
                    Via::Wifi(..) => off.contains(&Switch::Device(dev.mac)),
                };
            let since = since.max(self.let_back(&dev, t).filter(|_| unit == Unit::Router).unwrap_or(i64::MIN));
            (up && !kept_out && since <= t).then_some(Seen { dev, unit, since })
        };
        DEVICES.iter().copied().chain(self.new_phones(t)).filter_map(seen).collect()
    }

    fn tablet(&self, dev: &Dev, t: i64) -> (Unit, Option<i64>) {
        let (n, m) = loop_at(t);
        match self.scene {
            Scene::Story if m >= TABLET_MOVES => (Unit::Upstairs, Some(n * LOOP + TABLET_MOVES)),
            Scene::Story if n > 0 => (Unit::Router, Some(n * LOOP)),
            _ => (Unit::Router, dev.joined),
        }
    }

    /// This loop's new phone, if it has come yet.
    fn new_phones(&self, t: i64) -> Option<Dev> {
        let (n, m) = loop_at(t);
        match self.scene {
            Scene::Story if m >= PHONE_JOINS => Some(new_phone(n, n * LOOP + PHONE_JOINS)),
            Scene::NewDevice => Some(new_phone(0, -20)),
            _ => None,
        }
    }

    pub fn ghosts(&self, t: i64) -> Vec<Ghost> {
        let find = |mac| *DEVICES.iter().find(|d| d.mac == mac).expect("in the table");
        let red = find(GHOST);
        let mut out = vec![Ghost { dev: red, since: BOOTED + 40, left: red.joined.unwrap_or(0) }];
        let (n, m) = loop_at(t);
        if self.scene == Scene::Story && (TABLET_MOVES..TABLET_MOVES + MIN).contains(&m) {
            let (dev, left) = (find(TABLET), n * LOOP + TABLET_MOVES);
            out.push(Ghost { dev, since: self.tablet(&dev, left - 1).1.unwrap_or(0), left });
        }
        // A restart empties the router's list.
        out.retain(|g| g.left > self.booted(t));
        out
    }

    /// Everyone who holds an address: also those who left a while ago.
    pub fn leases(&self, t: i64) -> Vec<Dev> {
        let last_loop = (self.scene == Scene::Story && t >= LOOP).then(|| new_phone(loop_at(t).0 - 1, 0));
        DEVICES.iter().copied().chain(last_loop).chain(self.new_phones(t)).collect()
    }
}
