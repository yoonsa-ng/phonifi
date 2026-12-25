//! A fictional network. The only data that may ever appear in screenshots or
//! other public material. LANE D. `demo/README.md` tells its story.

pub(crate) mod net;
mod seed;
mod story;
mod text;

use crate::control::{Commander, NotDone, Order, Sending};
use crate::discover::{Clue, Heard};
use crate::history::History;
use crate::internet::MadeUp;
use crate::model::{Band, LabelChange, Move, SatState, Switch, Ts};
use crate::source::{RawPoll, Source, SourceError};
use crate::store::Store;
use std::net::Ipv4Addr;
use std::sync::{Arc, Mutex, PoisonError};
pub use story::Scene;
use story::Story;

pub struct DemoSource {
    stage: Stage,
}

/// Does to the fictional network what the buttons ask for.
pub struct DemoCommander {
    stage: Stage,
}

/// What the source and the commander share.
#[derive(Clone)]
struct Stage {
    start: Ts,
    scene: Scene,
    /// Oldest first, with the seconds since the start.
    orders: Arc<Mutex<Vec<(i64, Order)>>>,
}

impl Stage {
    /// Seconds since the start. A clock that steps back must not lead before
    /// the beginning.
    fn time(&self, now: Ts) -> i64 {
        (now - self.start).max(0)
    }
    fn story(&self) -> Story {
        let orders = self.orders.lock().unwrap_or_else(PoisonError::into_inner).clone();
        Story { scene: self.scene, orders }
    }
}

impl DemoSource {
    /// `start` is the demo's "now"; its story runs from there, or the scene
    /// named in `PHONIQUITI_DEMO_SCENE` is held for ever.
    pub fn new(start: Ts) -> Self {
        let scene = match std::env::var("PHONIQUITI_DEMO_SCENE").as_deref() {
            Err(std::env::VarError::NotPresent) | Ok("") => Scene::Story,
            Ok(name) => Scene::named(name).unwrap_or_else(|| {
                tracing::warn!("PHONIQUITI_DEMO_SCENE={name:?} is not a scene; showing the whole story");
                Scene::Story
            }),
            Err(e) => {
                tracing::warn!("PHONIQUITI_DEMO_SCENE: {e}; showing the whole story");
                Scene::Story
            }
        };
        Self::with_scene(start, scene)
    }

    pub fn with_scene(start: Ts, scene: Scene) -> Self {
        Self { stage: Stage { start, scene, orders: Arc::default() } }
    }

    pub fn commander(&self) -> DemoCommander {
        DemoCommander { stage: self.stage.clone() }
    }

    /// The fictional internet, as somebody at home would see it.
    pub fn internet(&self) -> MadeUp {
        let stage = self.stage.clone();
        Box::new(move |now| stage.story().internet(stage.time(now)))
    }

    /// The raw poll at a given moment. `poll` calls this with the real time.
    /// The same `start`, `now` and orders always give the same bytes.
    pub fn at(&self, now: Ts) -> Result<RawPoll, SourceError> {
        let (story, t) = (self.stage.story(), self.stage.time(now));
        if !story.reachable(t) {
            return Err(SourceError::Unreachable);
        }
        let canary_ok = Some(!story.state(net::Unit::Upstairs, t).is_dark());
        Ok(RawPoll { taken_at: now, text: text::poll(&story, self.stage.start, t), canary_ok })
    }
}

impl DemoCommander {
    /// An order at a given moment. `send` calls this with the real time.
    /// Refuses what `router/phoniquiti-gate` would, in the same words.
    pub fn at(&self, now: Ts, order: Order) -> Result<(), NotDone> {
        let (story, t) = (self.stage.story(), self.stage.time(now));
        let refused = |why: &str| Err(NotDone::Refused(why.into()));
        if !story.reachable(t) {
            return refused(&SourceError::Unreachable.to_string());
        }
        match order {
            Order::Disconnect(mac) if !story.on_routers_wifi(mac, t) => {
                return refused("this device is not on the router's own Wi-Fi");
            }
            Order::RebootSatellite(mac) => match net::Unit::SATELLITES.into_iter().find(|u| u.mac() == mac) {
                None => return refused("the router has no such satellite"),
                Some(unit) if story.state(unit, t) == SatState::Down => {
                    return refused("the satellite did not take the request");
                }
                Some(_) => {}
            },
            Order::Off(Switch::Port(1)) | Order::On(Switch::Port(1)) => {
                return refused("this port is the one to the internet");
            }
            Order::Off(Switch::Port(6..)) | Order::On(Switch::Port(6..)) => {
                return refused("the router has no such port");
            }
            Order::Off(Switch::Device(mac)) if mac.same_unit(&net::Unit::Router.mac()) => {
                return refused("this is the router itself");
            }
            Order::Off(Switch::Device(mac)) if net::Unit::SATELLITES.iter().any(|u| mac.same_unit(&u.mac())) => {
                return refused("this is a satellite");
            }
            Order::Channel(m) if story.channel(m.band, t) != m.from => {
                return refused("the router is not on this channel any more");
            }
            Order::Channel(m) if !offered(m) => {
                return refused("this radio does not offer this channel");
            }
            _ => {}
        }
        self.stage.orders.lock().unwrap_or_else(PoisonError::into_inner).push((t, order));
        Ok(())
    }
}

/// As in `text::channels`.
fn offered(m: Move) -> bool {
    match m.band {
        Band::G24 => (1..=11).contains(&m.to),
        Band::G5 => (36..=64).contains(&m.to) && m.to % 4 == 0,
    }
}

impl Commander for DemoCommander {
    fn send(&self, order: Order) -> Sending<'_> {
        Box::pin(async move { self.at(chrono::Utc::now().timestamp(), order) })
    }
    fn is_real(&self) -> bool {
        false
    }
}

impl Source for DemoSource {
    async fn poll(&mut self) -> Result<RawPoll, SourceError> {
        self.at(chrono::Utc::now().timestamp())
    }
}

/// What the fictional devices say when asked what they are.
pub fn announcements() -> Heard {
    net::ANNOUNCED
        .into_iter()
        .map(|(host, name, model)| {
            let clue = Clue { name: Some(name.into()), model: Some(model.into()), ..Clue::default() };
            (Ipv4Addr::new(192, 168, 50, host), clue)
        })
        .collect()
}

/// Fill an empty store with the days before `now`.
/// What the owner of the fictional network said about their devices.
pub fn seed_labels(store: &Store, now: Ts) -> anyhow::Result<()> {
    for (last, owner) in net::OWNERS {
        let device = net::DEVICES.iter().find(|d| d.mac.0[5] == last).expect("in the table");
        store.set_label(&device.mac, LabelChange { owner: Some(Some(owner.into())), ..Default::default() }, now)?;
    }
    for last in net::WATCHED {
        let device = net::DEVICES.iter().find(|d| d.mac.0[5] == last).expect("in the table");
        store.set_label(&device.mac, LabelChange { watched: Some(true), ..Default::default() }, now)?;
    }
    Ok(())
}

pub fn seed_history(history: &dyn History, now: Ts) -> anyhow::Result<()> {
    // Evenings should be evenings where the demo is looked at.
    let here = chrono::DateTime::from_timestamp(now, 0).unwrap_or_default().with_timezone(&chrono::Local);
    seed::seed(history, now, 30, here.offset().local_minus_utc().into())
}
