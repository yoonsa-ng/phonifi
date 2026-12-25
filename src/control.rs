//! The buttons: disconnect or block a device, reboot a satellite or the router,
//! switch its lights or a jack off, move its Wi-Fi to a better channel. A press is written down before anything is
//! sent, and a reboot is followed until the unit is back. What is switched off
//! is remembered, because the router forgets it when it restarts.

mod switched;
mod watch;

use crate::api::{self, Answer, AppState, Params, Refusal};
use crate::config::ControlsConfig;
use crate::history::History;
use crate::model::*;
use crate::neighbours;
use crate::store::Store;
use axum::body::Bytes;
use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::Json;
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex as ShortLock, PoisonError};
use std::time::Duration;
use switched::{Keeper, Step, Taken};
use tokio::sync::{watch as channel, Mutex};
use tokio::time::{sleep, timeout};
use watch::{is_live, Watch, BACK_BY_S};

/// The same unit is not rebooted again before this has passed.
const WAIT_S: i64 = 300;
/// Two presses of the same button within this time are one too many.
const TWICE_S: i64 = 10;
/// Channels are not changed again before this has passed, unless the router
/// refused.
const MOVED_S: i64 = 120;
/// If the router does not say whether it changed a channel, its polls do, by
/// then. Before it uses a channel with radar on it, it listens for a minute.
const ARRIVED_BY: Duration = Duration::from_secs(100);
/// These buttons have been used on a real router. For the others the page says
/// that they have not, until they work here for the first time.
const TRIED: [ActionKind; 4] = [ActionKind::LightsOff, ActionKind::LightsOn, ActionKind::PortOff, ActionKind::PortOn];

// What an action says about itself while nothing is decided. The store has no
// other place for it, so a restart reads it back from there.
const ASKING: &str = "The router has not answered yet.";
const WAS_DARK: &str = "It was not working when the button was pressed. Waiting for it to come back.";

const NO_DATA: &str = "There is no data from the router yet. Try again in a moment.";
const REBOOTING: &str = "The router is rebooting. Try again when it is back.";
const OUT_OF_REACH: &str = "The router cannot be reached at the moment, so nothing was sent.";
const OLD_SCRIPT: &str = "The script on the router is too old for this. It needs the one that came with this PhoniFi.";

const OVERTAKEN: &str = "This proposal is out of date, so nothing was sent. Look at the new one first.";
const TURNED_OFF: &str = "This button is turned off in PhoniFi's settings.";
const NO_CONFIRM: &str = "Nothing was sent: \"confirm\" has to be true.";

/// Everything the router can be told. There is no way to say anything else.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Order {
    Disconnect(Mac),
    RebootSatellite(Mac),
    RebootRouter,
    /// Lights and jacks go off, a device is blocked.
    Off(Switch),
    On(Switch),
    Channel(Move),
}

impl Order {
    fn kind(self) -> ActionKind {
        match self {
            Order::Disconnect(_) => ActionKind::Disconnect,
            Order::RebootSatellite(_) => ActionKind::RebootSatellite,
            Order::RebootRouter => ActionKind::RebootRouter,
            Order::Off(Switch::Lights) => ActionKind::LightsOff,
            Order::On(Switch::Lights) => ActionKind::LightsOn,
            Order::Off(Switch::Port(_)) => ActionKind::PortOff,
            Order::On(Switch::Port(_)) => ActionKind::PortOn,
            Order::Off(Switch::Device(_)) => ActionKind::Block,
            Order::On(Switch::Device(_)) => ActionKind::Unblock,
            Order::Channel(_) => ActionKind::Channel,
        }
    }
    fn mac(self) -> Option<Mac> {
        match self {
            Order::Disconnect(mac) | Order::RebootSatellite(mac) => Some(mac),
            Order::Off(Switch::Device(mac)) | Order::On(Switch::Device(mac)) => Some(mac),
            Order::RebootRouter | Order::Off(_) | Order::On(_) | Order::Channel(_) => None,
        }
    }
}

/// A key under `[controls]` in the settings, and an address of the API.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Button {
    Disconnect,
    RebootSatellite,
    RebootRouter,
    Lights,
    Ports,
    Block,
}

impl From<Switch> for Button {
    fn from(what: Switch) -> Self {
        match what {
            Switch::Lights => Button::Lights,
            Switch::Port(_) => Button::Ports,
            Switch::Device(_) => Button::Block,
        }
    }
}

/// Why an order did not go through, in a sentence for the owner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotDone {
    /// The router did not take it.
    Refused(String),
    /// No answer came, and the router may have taken it all the same.
    Unclear(String),
}

pub type Sending<'a> = Pin<Box<dyn Future<Output = Result<(), NotDone>> + Send + 'a>>;

/// Carries an order to the router: the real one over SSH, or the demo's.
pub trait Commander: Send + Sync {
    fn send(&self, order: Order) -> Sending<'_>;
    /// What works on an invented router proves nothing.
    fn is_real(&self) -> bool {
        true
    }
}

/// Refuses everything. For tests.
pub struct Nobody;

impl Commander for Nobody {
    fn send(&self, _order: Order) -> Sending<'_> {
        Box::pin(async { Err(NotDone::Refused("There is nobody to tell.".into())) })
    }
}

/// Who switches something.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum By {
    /// `wanted_before`: it was to be off already, so that stays if the router
    /// refuses now.
    Owner { wanted_before: bool },
    /// The router had forgotten it.
    PhoniFi,
}

/// The buttons as the API sees them.
pub struct Controls {
    config: ControlsConfig,
    commander: Arc<dyn Commander>,
    store: Arc<Store>,
    live: channel::Receiver<Arc<Snapshot>>,
    /// Held from the checks until the action is written down: the second of
    /// two presses has to see the first.
    lately: Mutex<Lately>,
    /// Held while something is switched, so that the last press is also the
    /// last one the router hears.
    switching: Mutex<()>,
    taken: ShortLock<Taken>,
}

/// What was sent a moment ago.
#[derive(Default)]
struct Lately {
    /// The newest reboot of each unit, unless the router refused it. `None`
    /// is the router.
    reboots: HashMap<Option<Mac>, Action>,
    disconnects: HashMap<Mac, Ts>,
    /// Off or on, and when.
    switches: HashMap<Switch, (bool, Ts)>,
    /// When somebody last changed channels.
    moved: Option<Ts>,
}

impl Controls {
    pub fn start(
        config: ControlsConfig,
        commander: Arc<dyn Commander>,
        store: Arc<Store>,
        live: channel::Receiver<Arc<Snapshot>>,
    ) -> Arc<Self> {
        // All of them: people press buttons rarely, so there are few.
        let mut past = store.actions(u32::MAX).unwrap_or_else(|e| {
            tracing::warn!("could not read the actions: {e:#}");
            vec![]
        });
        // By number: the clock may have been wrong at some time.
        past.sort_by_key(|a| a.id);
        let mut lately = Lately::default();
        for a in past.iter().filter(|a| a.kind.is_reboot() && a.outcome != ActionOutcome::Failed) {
            lately.reboots.insert(a.mac, a.clone());
        }
        let controls = Arc::new(Self {
            config,
            commander,
            store,
            live,
            lately: Mutex::new(lately),
            switching: Mutex::new(()),
            taken: ShortLock::default(),
        });
        for a in past.into_iter().filter(|a| a.outcome == ActionOutcome::Sent) {
            tokio::spawn(controls.clone().resume(a));
        }
        tokio::spawn(controls.clone().keep());
        controls
    }

    /// An action that PhoniFi's end cut short.
    async fn resume(self: Arc<Self>, action: Action) {
        if !action.kind.is_reboot() {
            let why = "PhoniFi stopped before the router answered, so nobody knows whether this worked.";
            self.finish(action, ActionOutcome::NoResponse, Some(why.into()), false).await;
        } else {
            let was_dark = action.detail.as_deref() == Some(WAS_DARK);
            self.follow(action, was_dark, was_dark).await;
        }
    }

    fn is_on(&self, button: Button) -> bool {
        match button {
            Button::Disconnect => self.config.disconnect,
            Button::RebootSatellite => self.config.reboot_satellite,
            Button::RebootRouter => self.config.reboot_router,
            Button::Lights => self.config.lights,
            Button::Ports => self.config.ports,
            Button::Block => self.config.block,
        }
    }

    /// Whether the owner lets 5 GHz use channels with radar on them.
    pub fn may_use_radar(&self) -> bool {
        self.config.dfs_channels
    }

    /// The router's picture together with what was switched since the last
    /// poll, and what the owner wants.
    pub fn show(&self, s: &mut Snapshot, labels: &HashMap<Mac, Label>) {
        let taken = self.taken.lock().unwrap_or_else(PoisonError::into_inner);
        switched::show(s, &taken, &self.store.switched_off(), labels);
    }

    /// Whether the owner switched it off, or the router has it off.
    fn is_off(&self, what: Switch) -> bool {
        let mut s = Snapshot::clone(&self.live.borrow());
        self.show(&mut s, &HashMap::new());
        self.wanted(what).is_some() || switched::is_off(&s.router, what) == Some(true)
    }

    /// Checks an order and writes it down. It is sent afterwards: the answer,
    /// the action's id, does not wait for the router.
    async fn accept(self: Arc<Self>, order: Order) -> Result<i64, Refusal> {
        if let Order::Off(what) | Order::On(what) = order {
            return self.accept_switch(order, what).await;
        }
        let mut lately = self.lately.lock().await;
        let snapshot = self.live.borrow().clone();
        let now = api::now();
        let (name, was_dark) = lately.check(now, &snapshot, order)?;
        let mut action = new_action(now, order, name);
        action.id = self.save(&action).await.map_err(not_written)?;
        match order {
            Order::Disconnect(mac) => {
                lately.disconnects.retain(|_, at| (now - *at).abs() < TWICE_S);
                lately.disconnects.insert(mac, now);
            }
            _ => {
                lately.reboots.insert(action.mac, action.clone());
            }
        }
        let id = action.id;
        tokio::spawn(self.clone().carry_out(order, action, was_dark));
        Ok(id)
    }

    async fn carry_out(self: Arc<Self>, order: Order, mut action: Action, was_dark: bool) {
        tracing::info!("sending {order:?}");
        let answer = self.commander.send(order).await;
        if let Err(e) = &answer {
            tracing::warn!("{order:?}: {e:?}");
        }
        let is_reboot = action.kind.is_reboot();
        let taken = answer.is_ok();
        if !matches!(answer, Err(NotDone::Refused(_))) {
            self.tell(&action, By::Owner { wanted_before: false }).await;
        }
        match answer {
            Err(NotDone::Refused(why)) => self.finish(action, ActionOutcome::Failed, Some(why), false).await,
            Ok(()) if !is_reboot => self.finish(action, ActionOutcome::Done, None, false).await,
            Err(NotDone::Unclear(why)) if !is_reboot => {
                self.finish(action, ActionOutcome::NoResponse, Some(why), false).await
            }
            // Taken, or perhaps taken: watching it tells.
            _ => {
                action.detail = match answer {
                    Err(NotDone::Unclear(why)) => Some(why),
                    _ => was_dark.then(|| WAS_DARK.into()),
                };
                self.record(&action).await;
                self.follow(action, was_dark, was_dark && taken).await;
            }
        }
    }

    /// Checks a change of channels and writes it down, one action for each band.
    async fn accept_moves(self: Arc<Self>, moves: Vec<Move>) -> Result<Vec<i64>, Refusal> {
        let mut lately = self.lately.lock().await;
        let snapshot = self.live.borrow().clone();
        let now = api::now();
        lately.check_moves(now, &snapshot, &moves)?;
        let mut all: Vec<(Move, Action)> = vec![];
        for m in moves {
            let mut action = new_action(now, Order::Channel(m), m.to_string());
            match self.save(&action).await {
                Ok(id) => action.id = id,
                Err(e) => {
                    for (_, mut other) in all {
                        other.finish(ActionOutcome::Failed, Some("Not everything could be written down.".into()));
                        self.record(&other).await;
                    }
                    return Err(not_written(e));
                }
            }
            all.push((m, action));
        }
        lately.moved = Some(now);
        let ids = all.iter().map(|(_, action)| action.id).collect();
        tokio::spawn(self.clone().carry_moves(all));
        Ok(ids)
    }

    /// One band after the other. Nothing here ever tries again by itself, and
    /// after a restart the router is back on the channels it chooses.
    async fn carry_moves(self: Arc<Self>, moves: Vec<(Move, Action)>) {
        let mut refused = true;
        for (m, mut action) in moves {
            let order = Order::Channel(m);
            tracing::info!("sending {order:?}");
            let answer = self.commander.send(order).await;
            if let Err(e) = &answer {
                tracing::warn!("{order:?}: {e:?}");
            }
            let arrived = match answer {
                Ok(()) => true,
                Err(NotDone::Refused(why)) => {
                    action.finish(ActionOutcome::Failed, Some(why));
                    self.record(&action).await;
                    continue;
                }
                Err(NotDone::Unclear(_)) => {
                    action.detail = Some("Waiting for the router to show up on the new channel.".into());
                    self.record(&action).await;
                    self.arrives(m).await
                }
            };
            refused = false;
            if arrived {
                action.finish(ActionOutcome::Done, None);
                let text = format!("The router moved {m}");
                self.note(Event { at: api::now(), kind: EventKind::ChannelChanged, mac: None, text }).await;
            } else {
                let why = "The router was asked, but did not show up on the new channel.";
                action.finish(ActionOutcome::NoResponse, Some(why.into()));
            }
            self.record(&action).await;
        }
        if refused {
            // It may be tried again at once.
            self.lately.lock().await.moved = None;
        }
    }

    /// Whether the polls show the new channel before the time is up.
    async fn arrives(&self, m: Move) -> bool {
        let mut live = self.live.clone();
        let there = |s: &Arc<Snapshot>| devices_radio(s, m.band).is_some_and(|r| r.channel == Some(m.to));
        let seen = timeout(ARRIVED_BY, live.wait_for(there)).await;
        matches!(seen, Ok(Ok(_)))
    }

    async fn accept_switch(self: Arc<Self>, order: Order, what: Switch) -> Result<i64, Refusal> {
        let known = match what {
            Switch::Device(mac) => self.known(mac).await,
            _ => None,
        };
        let mut lately = self.lately.lock().await;
        let mut snapshot = Snapshot::clone(&self.live.borrow());
        self.show(&mut snapshot, &self.store.labels());
        let now = api::now();
        let off = matches!(order, Order::Off(_));
        let name = lately.check_switch(now, &snapshot, what, off, known.as_ref())?;
        let mut action = new_action(now, order, name.clone());
        action.id = self.save(&action).await.map_err(not_written)?;

        // Before it is sent: if this machine loses its power now, it is still
        // what the owner wants.
        let before = self.wanted(what);
        let name = matches!(what, Switch::Device(_)).then_some(name);
        let wish = off.then(|| SwitchedOff { what, name, since: before.as_ref().map_or(now, |o| o.since) });
        if let Err(e) = self.wish(what, wish).await {
            action.finish(ActionOutcome::Failed, Some("It could not be written down.".into()));
            self.record(&action).await;
            return Err(not_written(e));
        }
        lately.switches.retain(|_, (_, at)| (now - *at).abs() < TWICE_S);
        lately.switches.insert(what, (off, now));
        let id = action.id;
        let by = By::Owner { wanted_before: before.is_some() };
        if snapshot.router.ports_off.is_none() {
            // An old script came with a restart, and that switched everything
            // on. There is nobody to tell.
            action.finish(ActionOutcome::Done, Some("The router had forgotten it already.".into()));
            self.record(&action).await;
            self.tell(&action, by).await;
        } else {
            let controls = self.clone();
            tokio::spawn(async move { controls.switch(order, what, action, by).await });
        }
        Ok(id)
    }

    /// Sends one order to switch something, and says what came of it.
    async fn switch(&self, order: Order, what: Switch, mut action: Action, by: By) {
        let _turn = self.switching.lock().await;
        let off = matches!(order, Order::Off(_));
        let mut forget = false;
        if off != self.wanted(what).is_some() {
            action.finish(ActionOutcome::Failed, Some("It was changed again before this was sent.".into()));
        } else {
            tracing::info!("sending {order:?}");
            let answer = self.commander.send(order).await;
            if let Err(e) = &answer {
                tracing::warn!("{order:?}: {e:?}");
            }
            match answer {
                Ok(()) => {
                    self.taken.lock().unwrap_or_else(PoisonError::into_inner).insert(what, (off, api::now()));
                    let why = "The router had forgotten it, so PhoniFi did it again by itself.";
                    action.finish(ActionOutcome::Done, (by == By::PhoniFi).then(|| why.into()));
                }
                Err(NotDone::Unclear(why)) => action.finish(ActionOutcome::NoResponse, Some(why)),
                Err(NotDone::Refused(why)) => {
                    // What it refuses once is not asked for again and again.
                    forget = off && by == By::Owner { wanted_before: false };
                    action.finish(ActionOutcome::Failed, Some(why));
                }
            }
        }
        if forget {
            if let Err(e) = self.wish(what, None).await {
                tracing::warn!("could not forget {what}: {e:#}");
            }
        }
        if action.outcome == ActionOutcome::Failed {
            // It may be tried again at once.
            self.lately.lock().await.switches.remove(&what);
        } else {
            self.tell(&action, by).await;
        }
        self.record(&action).await;
    }

    /// Switches off again what the router forgot, for as long as there are
    /// polls.
    async fn keep(self: Arc<Self>) {
        let mut keeper = Keeper::default();
        let mut live = self.live.clone();
        while live.changed().await.is_ok() {
            let polled = live.borrow_and_update().clone();
            let wanted = self.store.switched_off();
            let now = api::now();
            if wanted.is_empty() || self.lately.lock().await.router_reboot(now).is_some() {
                continue;
            }
            let mut snapshot = Snapshot::clone(&polled);
            self.show(&mut snapshot, &self.store.labels());
            let step = keeper.look(now, &snapshot, &wanted, |what| self.is_on(what.into()));
            let (Some(Step::Again(o)) | Some(Step::GiveUp(o))) = &step else { continue };
            let name = match o.what {
                Switch::Lights => LIGHTS.to_string(),
                Switch::Port(n) => port_name(n),
                Switch::Device(mac) => {
                    let named = snapshot.router.blocked.iter().find(|b| b.mac == mac);
                    named.map_or_else(|| mac.to_string(), |b| b.name.clone())
                }
            };
            let order = Order::Off(o.what);
            let mut action = new_action(now, order, name);
            if matches!(step, Some(Step::GiveUp(_))) {
                let state = if action.kind == ActionKind::Block { "blocked" } else { "switched off" };
                let text = format!(
                    "{} did not stay {state}, although the router was asked {} times. PhoniFi stops trying for now",
                    capital(&action.thing()),
                    switched::TRIES
                );
                tracing::warn!("{text}");
                self.note(Event { at: now, kind: EventKind::Action, mac: action.mac, text }).await;
                continue;
            }
            match self.save(&action).await {
                Ok(id) => action.id = id,
                Err(e) => {
                    tracing::error!("could not write an action down, so nothing was sent: {e:#}");
                    continue;
                }
            }
            self.switch(order, o.what, action, By::PhoniFi).await;
        }
    }

    fn wanted(&self, what: Switch) -> Option<SwitchedOff> {
        self.store.switched_off().iter().find(|o| o.what == what).cloned()
    }

    /// Remembers what the owner wants off, or no longer.
    async fn wish(&self, what: Switch, off: Option<SwitchedOff>) -> anyhow::Result<()> {
        let store = self.store.clone();
        tokio::task::spawn_blocking(move || store.remember_switch(what, off.as_ref())).await?
    }

    /// A device from the history, connected or not.
    async fn known(&self, mac: Mac) -> Option<KnownDevice> {
        let store = self.store.clone();
        let devices = tokio::task::spawn_blocking(move || store.devices(0)).await;
        match devices.map_err(anyhow::Error::from).and_then(|r| r) {
            Ok(all) => all.into_iter().find(|d| d.mac == mac),
            Err(e) => {
                tracing::warn!("could not read the devices: {e:#}");
                None
            }
        }
    }

    /// `rescue`: if the satellite comes back, nobody had to walk to it.
    async fn follow(&self, action: Action, was_dark: bool, rescue: bool) {
        let mut watch = Watch::new(&action, was_dark, api::now());
        let mut live = self.live.clone();
        loop {
            let snapshot = live.borrow_and_update().clone();
            if let Some((outcome, detail)) = watch.look(api::now(), &snapshot) {
                let rescued = rescue && outcome == ActionOutcome::Done;
                return self.finish(action, outcome, detail, rescued).await;
            }
            // Also without news: the time can be up.
            const TICK: Duration = Duration::from_secs(5);
            if let Ok(Err(_)) = timeout(TICK, live.changed()).await {
                sleep(TICK).await;
            }
        }
    }

    async fn finish(&self, mut action: Action, outcome: ActionOutcome, detail: Option<String>, rescued: bool) {
        let mut lately = self.lately.lock().await;
        // Of two reboots of a satellite that stayed away, the second did it.
        let newest = lately.reboots.get(&action.mac).is_none_or(|a| a.id == action.id);
        action.finish(outcome, detail);
        action.walk_saved = rescued && newest;
        self.record(&action).await;
        match (action.kind, action.mac) {
            (ActionKind::Disconnect, Some(mac)) if outcome == ActionOutcome::Failed => {
                lately.disconnects.remove(&mac);
            }
            (kind, _) if !kind.is_reboot() => {}
            // Refused: it may be tried again at once.
            (_, unit) if newest && outcome == ActionOutcome::Failed => {
                lately.reboots.remove(&unit);
            }
            (_, unit) if newest => {
                lately.reboots.insert(unit, action);
            }
            _ => {}
        }
    }

    /// Puts it among the other events. What came of it shows there anyway.
    async fn tell(&self, action: &Action, by: By) {
        let thing = action.thing();
        let mut text = match action.kind {
            ActionKind::Disconnect => format!("Somebody disconnected {thing} on this page"),
            ActionKind::RebootSatellite | ActionKind::RebootRouter => {
                format!("Somebody pressed reboot for {thing} on this page")
            }
            ActionKind::LightsOff | ActionKind::PortOff => format!("Somebody switched {thing} off on this page"),
            ActionKind::LightsOn | ActionKind::PortOn => format!("Somebody switched {thing} on again on this page"),
            ActionKind::Block => format!("Somebody blocked {thing} on this page"),
            ActionKind::Unblock => format!("Somebody let {thing} back in on this page"),
            ActionKind::Channel => format!("Somebody moved {thing} on this page"),
        };
        if by == By::PhoniFi {
            let done = if action.kind == ActionKind::Block { "blocked" } else { "switched off" };
            text = format!("PhoniFi {done} {thing} again, because the router had forgotten it");
        }
        self.note(Event { at: action.at, kind: EventKind::Action, mac: action.mac, text }).await;
    }

    async fn note(&self, event: Event) {
        let store = self.store.clone();
        let saved = tokio::task::spawn_blocking(move || store.record_event(&event)).await;
        if let Err(e) = saved.map_err(anyhow::Error::from).and_then(|r| r) {
            tracing::warn!("could not save an event: {e:#}");
        }
    }

    async fn record(&self, action: &Action) {
        if let Err(e) = self.save(action).await {
            tracing::warn!("could not save what became of an action: {e:#}");
        }
    }

    /// SQLite blocks.
    async fn save(&self, action: &Action) -> anyhow::Result<i64> {
        let (store, action) = (self.store.clone(), action.clone());
        tokio::task::spawn_blocking(move || store.save_action(&action)).await?
    }
}

/// The radio for devices on a band, never the one that only links the
/// satellites.
fn devices_radio(s: &Snapshot, band: Band) -> Option<&RadioView> {
    s.router.radios.iter().find(|r| r.band == Some(band) && r.for_devices)
}

const LIGHTS: &str = "Lights";

fn port_name(n: u8) -> String {
    format!("Port {n}")
}

fn capital(s: &str) -> String {
    let mut all = s.chars();
    all.next().map(|c| c.to_uppercase().chain(all).collect()).unwrap_or_default()
}

fn new_action(at: Ts, order: Order, name: String) -> Action {
    Action {
        id: 0,
        at,
        kind: order.kind(),
        mac: order.mac(),
        name,
        outcome: ActionOutcome::Sent,
        detail: Some(ASKING.into()),
        finished_at: None,
        walk_saved: false,
    }
}

impl Action {
    fn finish(&mut self, outcome: ActionOutcome, detail: Option<String>) {
        (self.outcome, self.detail, self.finished_at) = (outcome, detail, Some(api::now()));
    }

    /// What it was done to, inside a sentence.
    fn thing(&self) -> String {
        match self.kind {
            ActionKind::RebootRouter => "the router".into(),
            ActionKind::LightsOff | ActionKind::LightsOn => "the router's lights".into(),
            ActionKind::PortOff | ActionKind::PortOn => self.name.to_lowercase(),
            _ => self.name.clone(),
        }
    }
}

fn not_written(e: anyhow::Error) -> Refusal {
    tracing::error!("could not write an action down: {e:#}");
    let why = "This could not be written down, so nothing was sent. PhoniFi's log says why.";
    Refusal::new(StatusCode::INTERNAL_SERVER_ERROR, why)
}

fn missing(why: impl Into<String>) -> Refusal {
    Refusal::new(StatusCode::NOT_FOUND, why)
}

fn not_now(why: impl Into<String>) -> Refusal {
    Refusal::new(StatusCode::CONFLICT, why)
}

impl Lately {
    /// The router's reboot, while nobody knows yet how it ends.
    fn router_reboot(&self, now: Ts) -> Option<&Action> {
        let reboot = self.reboots.get(&None)?;
        (reboot.outcome == ActionOutcome::Sent && (now - reboot.at).abs() < BACK_BY_S).then_some(reboot)
    }

    /// Until when a unit may not be rebooted. `None` as the unit: the router.
    fn wait_until(&self, now: Ts, unit: Option<Mac>) -> Option<Ts> {
        // `abs`: a clock that was set back must not lock the button for hours.
        let own = self.reboots.get(&unit).filter(|a| (now - a.at).abs() < WAIT_S).map(|a| a.at + WAIT_S);
        // At the latest. It ends when the router is back.
        let routers = self.router_reboot(now).filter(|_| unit.is_some()).map(|a| a.at + BACK_BY_S);
        own.max(routers)
    }

    /// The target's name, and whether it is a satellite that is hung or down.
    fn check(&self, now: Ts, s: &Snapshot, order: Order) -> Result<(String, bool), Refusal> {
        if s.freshness.last_good_poll.is_none() {
            return Err(not_now(NO_DATA));
        }
        let (name, was_dark) = match order {
            Order::Disconnect(mac) => {
                let c = s.clients.iter().find(|c| c.mac == mac);
                let c = c.ok_or_else(|| missing("This device is not connected."))?;
                if let Some(satellite) = c.satellite {
                    let place = s.satellites.iter().find(|x| x.mac == satellite);
                    return Err(not_now(format!(
                        "{} is connected to {}. The router can only disconnect devices from its own Wi-Fi.",
                        c.name,
                        place.map_or("a satellite", |x| &x.name)
                    )));
                }
                if c.link != Link::Wifi {
                    let why = format!("{} is connected by cable. Only Wi-Fi can be disconnected.", c.name);
                    return Err(not_now(why));
                }
                (c.name.clone(), false)
            }
            Order::RebootSatellite(mac) => {
                let x = s.satellites.iter().find(|x| x.mac == mac);
                let x = x.ok_or_else(|| missing("PhoniFi does not know this satellite."))?;
                (x.name.clone(), x.state.is_dark())
            }
            _ => ("Router".into(), false),
        };
        if order != Order::RebootRouter && self.router_reboot(now).is_some() {
            return Err(not_now(REBOOTING));
        }
        match order {
            Order::Disconnect(mac) => {
                if self.disconnects.get(&mac).is_some_and(|at| (now - at).abs() < TWICE_S) {
                    return Err(not_now(format!("{name} was disconnected a moment ago.")));
                }
            }
            _ => {
                if let Some(until) = self.wait_until(now, order.mac()) {
                    let minutes = (until - now + 59) / 60;
                    let who = if order == Order::RebootRouter { "The router" } else { &name };
                    let why = format!("{who} was asked to reboot a moment ago. Try again in {minutes} min.");
                    return Err(not_now(why));
                }
            }
        }
        if !is_live(s, now) {
            return Err(not_now(OUT_OF_REACH));
        }
        Ok((name, was_dark))
    }

    /// That these are the best channels was looked up already.
    fn check_moves(&self, now: Ts, s: &Snapshot, moves: &[Move]) -> Result<(), Refusal> {
        if s.freshness.last_good_poll.is_none() {
            return Err(not_now(NO_DATA));
        }
        if self.router_reboot(now).is_some() {
            return Err(not_now(REBOOTING));
        }
        if self.moved.is_some_and(|at| (now - at).abs() < MOVED_S) {
            return Err(not_now("The channels were changed a moment ago. Try again in two minutes."));
        }
        if !is_live(s, now) {
            return Err(not_now(OUT_OF_REACH));
        }
        for m in moves {
            let radio = devices_radio(s, m.band).filter(|r| r.channel == Some(m.from));
            let radio = radio.ok_or_else(|| not_now(OVERTAKEN))?;
            match &radio.channels {
                None => return Err(not_now(OLD_SCRIPT)),
                Some(all) if !all.contains(&m.to) => return Err(not_now(OVERTAKEN)),
                Some(_) => {}
            }
        }
        Ok(())
    }

    /// The name of what is to be switched. The router's script checks again,
    /// and more: only it knows where this computer is connected.
    fn check_switch(
        &self,
        now: Ts,
        s: &Snapshot,
        what: Switch,
        off: bool,
        known: Option<&KnownDevice>,
    ) -> Result<String, Refusal> {
        if s.freshness.last_good_poll.is_none() {
            return Err(not_now(NO_DATA));
        }
        let r = &s.router;
        let in_place = switched::is_off(r, what) == Some(true);
        let (name, wanted) = match what {
            Switch::Lights => (LIGHTS.to_string(), r.wanted_off.lights),
            Switch::Port(n) => {
                let wanted = r.wanted_off.ports.contains(&n);
                match r.ports.iter().find(|p| p.port == n) {
                    None if !wanted => return Err(missing(format!("The router has no port {n}."))),
                    Some(p) if p.internet && off => {
                        let why = format!("Port {n} is the one to the internet. Without it, everybody is offline.");
                        return Err(not_now(why));
                    }
                    _ => (port_name(n), wanted),
                }
            }
            Switch::Device(mac) => {
                // Its radios differ from it in the first byte.
                let own = |x: &&SatelliteView| x.mac == mac || (x.mac.0[0] != mac.0[0] && x.mac.same_unit(&mac));
                if let Some(x) = s.satellites.iter().find(own).filter(|_| off) {
                    return Err(not_now(format!("{} is a satellite. Only devices can be blocked.", x.name)));
                }
                let blocked = r.blocked.iter().find(|b| b.mac == mac);
                let name = blocked
                    .map(|b| b.name.clone())
                    .or_else(|| s.clients.iter().find(|c| c.mac == mac).map(|c| c.name.clone()))
                    .or_else(|| known.map(|d| d.name.clone().unwrap_or_else(|| mac.to_string())));
                let name = name.ok_or_else(|| missing("PhoniFi has never seen this device."))?;
                (name, blocked.is_some_and(|b| b.wanted))
            }
        };
        let already = |is: &str| {
            Err(not_now(match what {
                Switch::Lights => format!("The router's lights are {is} already."),
                _ => format!("{name} is {is} already."),
            }))
        };
        match (off, what) {
            // One of the lights can come back on by itself, so off again.
            (true, Switch::Lights) => {}
            (true, Switch::Port(_)) if in_place && wanted => return already("switched off"),
            (true, Switch::Device(_)) if in_place && wanted => return already("blocked"),
            (false, _) if in_place || wanted => {}
            (false, Switch::Device(_)) => return Err(not_now(format!("{name} is not blocked."))),
            (false, _) => return already("on"),
            _ => {}
        }
        if self.router_reboot(now).is_some() {
            return Err(not_now(REBOOTING));
        }
        if self.switches.get(&what).is_some_and(|(was, at)| *was == off && (now - at).abs() < TWICE_S) {
            return Err(not_now("This was pressed a moment ago."));
        }
        if !is_live(s, now) {
            return Err(not_now(OUT_OF_REACH));
        }
        if off && r.ports_off.is_none() {
            return Err(not_now(OLD_SCRIPT));
        }
        Ok(name)
    }
}

/// `GET /api/actions` and `POST /api/actions/...`.
pub fn routes() -> axum::Router<AppState> {
    let press = |button| post(move |State(s): State<AppState>, body: Bytes| press(s.controls, button, body));
    axum::Router::new()
        .route("/api/actions", get(list))
        .route("/api/actions/disconnect", press(Button::Disconnect))
        .route("/api/actions/reboot-satellite", press(Button::RebootSatellite))
        .route("/api/actions/reboot-router", press(Button::RebootRouter))
        .route("/api/actions/lights", press(Button::Lights))
        .route("/api/actions/port", press(Button::Ports))
        .route("/api/actions/block", press(Button::Block))
        .route("/api/actions/channels", post(change_channels))
}

/// Applies what `GET /api/neighbours/plan` proposes, and nothing else.
async fn change_channels(State(s): State<AppState>, body: Bytes) -> Result<(StatusCode, Json<Value>), Refusal> {
    let moves = read_moves(&body);
    if !s.controls.config.channels {
        return Err(Refusal::new(StatusCode::FORBIDDEN, TURNED_OFF));
    }
    let moves = moves?;
    // Exactly what somebody saw: no newer scan came between, and the router is
    // still where it was.
    let (_, plan) = neighbours::plan(&s);
    let proposed = |m: &Move| plan.iter().any(|a| (a.band, a.present, a.best) == (m.band, Some(m.from), m.to));
    if !moves.iter().all(proposed) {
        return Err(not_now(OVERTAKEN));
    }
    let ids = tokio::spawn(s.controls.clone().accept_moves(moves)).await.map_err(|e| went_wrong("channels", e))??;
    Ok((StatusCode::ACCEPTED, Json(json!({"ok": true, "ids": ids}))))
}

fn read_moves(body: &[u8]) -> Result<Vec<Move>, Refusal> {
    let body: Value = serde_json::from_slice(body).unwrap_or_default();
    if !body.is_object() {
        return Err(Refusal::bad("The body must be a JSON object."));
    }
    if body["confirm"] != true {
        return Err(Refusal::bad(NO_CONFIRM));
    }
    let moves: Vec<Move> = serde_json::from_value(body["changes"].clone()).unwrap_or_default();
    let twice = moves.len() == 2 && moves[0].band == moves[1].band;
    if !(1..=2).contains(&moves.len()) || twice || moves.iter().any(|m| m.from == m.to) {
        let why =
            "Nothing was sent: \"changes\" has to name a band, and the channels \"from\" and \"to\", for each change.";
        return Err(Refusal::bad(why));
    }
    Ok(moves)
}

fn went_wrong(what: impl std::fmt::Debug, e: tokio::task::JoinError) -> Refusal {
    tracing::error!("{what:?}: {e}");
    Refusal::new(StatusCode::INTERNAL_SERVER_ERROR, "Something went wrong. PhoniFi's log says what.")
}

async fn press(controls: Arc<Controls>, button: Button, body: Bytes) -> Result<(StatusCode, Json<Value>), Refusal> {
    let order = read_order(button, &body);
    // What is off can always be switched on again, whatever the settings say
    // by now.
    let undoes = matches!(&order, Ok(Order::On(what)) if controls.is_off(*what));
    if !controls.is_on(button) && !undoes {
        return Err(Refusal::new(StatusCode::FORBIDDEN, TURNED_OFF));
    }
    let order = order?;
    // In a task of its own: a page that is closed now must not leave an action
    // that is written down but never sent.
    let id = tokio::spawn(controls.accept(order)).await.map_err(|e| went_wrong(order, e))??;
    Ok((StatusCode::ACCEPTED, Json(json!({"ok": true, "id": id}))))
}

fn read_order(button: Button, body: &[u8]) -> Result<Order, Refusal> {
    let body: Value = serde_json::from_slice(body).unwrap_or_default();
    if !body.is_object() {
        return Err(Refusal::bad("The body must be a JSON object."));
    }
    if body["confirm"] != true {
        return Err(Refusal::bad(NO_CONFIRM));
    }
    let mac = || api::mac(body["mac"].as_str().unwrap_or_default());
    let flag = |key: &str| {
        let why = || Refusal::bad(format!("Nothing was sent: \"{key}\" has to be true or false."));
        body[key].as_bool().ok_or_else(why)
    };
    let switch = |what, on: bool| if on { Order::On(what) } else { Order::Off(what) };
    Ok(match button {
        Button::Disconnect => Order::Disconnect(mac()?),
        Button::RebootSatellite => Order::RebootSatellite(mac()?),
        // Whoever names a device here means something smaller.
        Button::RebootRouter if !body["mac"].is_null() => {
            return Err(Refusal::bad("Nothing was sent: this reboots the router, which needs no \"mac\"."))
        }
        Button::RebootRouter => Order::RebootRouter,
        Button::Lights => switch(Switch::Lights, flag("on")?),
        Button::Ports => {
            // The script on the router takes one digit.
            let port = body["port"].as_u64().and_then(|n| u8::try_from(n).ok()).filter(|n| (1..=9).contains(n));
            let port =
                port.ok_or_else(|| Refusal::bad("Nothing was sent: \"port\" has to be a number from 1 to 9."))?;
            switch(Switch::Port(port), flag("on")?)
        }
        Button::Block => switch(Switch::Device(mac()?), !flag("blocked")?),
    })
}

async fn list(State(s): State<AppState>, params: Params) -> Answer {
    let limit = api::number(&api::readable(params)?, "limit", 50, 1..=500)?;
    let (counts, actions, worked) =
        api::history(&s, move |store| Ok((store.action_counts()?, store.actions(limit as u32)?, store.worked()?)))
            .await?;
    let c = &s.controls;
    let real = c.commander.is_real();
    let tested = |kinds: &[ActionKind]| kinds.iter().any(|k| TRIED.contains(k) || real && worked.contains(k));
    let now = api::now();
    let (known, needs_script) = {
        let live = s.live.borrow();
        let polled = live.freshness.last_good_poll.is_some();
        let known: Vec<Mac> = live.satellites.iter().map(|x| x.mac).collect();
        (known, polled && live.router.ports_off.is_none())
    };
    let (router, satellites) = {
        let lately = c.lately.lock().await;
        let satellites = known.into_iter().filter_map(|mac| Some((mac, lately.wait_until(now, Some(mac))?)));
        (lately.wait_until(now, None), satellites.collect::<BTreeMap<Mac, Ts>>())
    };
    Ok(Json(json!({
        "enabled": {
            "disconnect": c.is_on(Button::Disconnect),
            "reboot_satellite": c.is_on(Button::RebootSatellite),
            "reboot_router": c.is_on(Button::RebootRouter),
            "lights": c.is_on(Button::Lights),
            "ports": c.is_on(Button::Ports),
            "block": c.is_on(Button::Block),
            "channels": c.config.channels,
        },
        // Lights, ports and blocking need a newer script on the router.
        "needs_script": needs_script,
        "tested": {
            "disconnect": tested(&[ActionKind::Disconnect]),
            "reboot_satellite": tested(&[ActionKind::RebootSatellite]),
            "reboot_router": tested(&[ActionKind::RebootRouter]),
            "lights": tested(&[ActionKind::LightsOff, ActionKind::LightsOn]),
            "ports": tested(&[ActionKind::PortOff, ActionKind::PortOn]),
            "block": tested(&[ActionKind::Block, ActionKind::Unblock]),
            "channels": tested(&[ActionKind::Channel]),
        },
        "wait_until": {"router": router, "satellites": satellites},
        "counts": counts,
        "actions": actions,
    })))
}
