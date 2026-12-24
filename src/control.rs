//! The buttons: disconnect a device, reboot a satellite, reboot the router.
//! A press is written down before anything is sent, and a reboot is followed
//! until the unit is back.

mod watch;

use crate::api::{self, Answer, AppState, Params, Refusal};
use crate::config::ControlsConfig;
use crate::history::History;
use crate::model::*;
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
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{watch as channel, Mutex};
use tokio::time::{sleep, timeout};
use watch::{is_live, Watch, BACK_BY_S};

/// The same unit is not rebooted again before this has passed.
const WAIT_S: i64 = 300;
/// Two presses within this time are one press too many.
const DISCONNECT_WAIT_S: i64 = 10;
/// Whether the buttons have been tried on a real router.
const TESTED: bool = false;

// What an action says about itself while nothing is decided. The store has no
// other place for it, so a restart reads it back from there.
const ASKING: &str = "The router has not answered yet.";
const WAS_DARK: &str = "It was not working when the button was pressed. Waiting for it to come back.";

/// Everything the router can be told. There is no way to say anything else.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Order {
    Disconnect(Mac),
    RebootSatellite(Mac),
    RebootRouter,
}

impl Order {
    fn kind(self) -> ActionKind {
        match self {
            Order::Disconnect(_) => ActionKind::Disconnect,
            Order::RebootSatellite(_) => ActionKind::RebootSatellite,
            Order::RebootRouter => ActionKind::RebootRouter,
        }
    }
    fn mac(self) -> Option<Mac> {
        match self {
            Order::Disconnect(mac) | Order::RebootSatellite(mac) => Some(mac),
            Order::RebootRouter => None,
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
}

/// Refuses everything. For tests.
pub struct Nobody;

impl Commander for Nobody {
    fn send(&self, _order: Order) -> Sending<'_> {
        Box::pin(async { Err(NotDone::Refused("There is nobody to tell.".into())) })
    }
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
}

/// What was sent a moment ago.
#[derive(Default)]
struct Lately {
    /// The newest reboot of each unit, unless the router refused it. `None`
    /// is the router.
    reboots: HashMap<Option<Mac>, Action>,
    disconnects: HashMap<Mac, Ts>,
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
        for a in past.iter().filter(|a| a.kind != ActionKind::Disconnect && a.outcome != ActionOutcome::Failed) {
            lately.reboots.insert(a.mac, a.clone());
        }
        let controls = Arc::new(Self { config, commander, store, live, lately: Mutex::new(lately) });
        for a in past.into_iter().filter(|a| a.outcome == ActionOutcome::Sent) {
            tokio::spawn(controls.clone().resume(a));
        }
        controls
    }

    /// An action that Phoniquiti's end cut short.
    async fn resume(self: Arc<Self>, action: Action) {
        if action.kind == ActionKind::Disconnect {
            let why = "Phoniquiti stopped before the router answered, so nobody knows whether this worked.";
            self.finish(action, ActionOutcome::NoResponse, Some(why.into()), false).await;
        } else {
            let was_dark = action.detail.as_deref() == Some(WAS_DARK);
            self.follow(action, was_dark, was_dark).await;
        }
    }

    fn is_on(&self, kind: ActionKind) -> bool {
        match kind {
            ActionKind::Disconnect => self.config.disconnect,
            ActionKind::RebootSatellite => self.config.reboot_satellite,
            ActionKind::RebootRouter => self.config.reboot_router,
        }
    }

    /// Checks an order and writes it down. It is sent afterwards: the answer,
    /// the action's id, does not wait for the router.
    async fn accept(self: Arc<Self>, order: Order) -> Result<i64, Refusal> {
        let mut lately = self.lately.lock().await;
        let snapshot = self.live.borrow().clone();
        let now = api::now();
        let (name, was_dark) = lately.check(now, &snapshot, order)?;
        let mut action = Action {
            id: 0,
            at: now,
            kind: order.kind(),
            mac: order.mac(),
            name,
            outcome: ActionOutcome::Sent,
            detail: Some(ASKING.into()),
            finished_at: None,
            walk_saved: false,
        };
        action.id = self.save(&action).await.map_err(|e| {
            tracing::error!("could not write an action down: {e:#}");
            let why = "This could not be written down, so nothing was sent. Phoniquiti's log says why.";
            Refusal::new(StatusCode::INTERNAL_SERVER_ERROR, why)
        })?;
        match order {
            Order::Disconnect(mac) => {
                lately.disconnects.retain(|_, at| (now - *at).abs() < DISCONNECT_WAIT_S);
                lately.disconnects.insert(mac, now);
            }
            Order::RebootSatellite(_) | Order::RebootRouter => {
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
        let is_reboot = !matches!(order, Order::Disconnect(_));
        let taken = answer.is_ok();
        if !matches!(answer, Err(NotDone::Refused(_))) {
            self.tell(&action).await;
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
        (action.outcome, action.detail, action.finished_at) = (outcome, detail, Some(api::now()));
        action.walk_saved = rescued && newest;
        self.record(&action).await;
        match (action.kind, action.mac) {
            (ActionKind::Disconnect, Some(mac)) if outcome == ActionOutcome::Failed => {
                lately.disconnects.remove(&mac);
            }
            (ActionKind::Disconnect, _) => {}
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
    async fn tell(&self, action: &Action) {
        let text = match action.kind {
            ActionKind::Disconnect => format!("Somebody disconnected {} on this page", action.name),
            ActionKind::RebootSatellite => format!("Somebody pressed reboot for {} on this page", action.name),
            ActionKind::RebootRouter => "Somebody pressed reboot for the router on this page".into(),
        };
        let event = Event { at: action.at, kind: EventKind::Action, mac: action.mac, text };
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
        let missing = |why: &str| Refusal::new(StatusCode::NOT_FOUND, why);
        let not_now = |why: String| Err(Refusal::new(StatusCode::CONFLICT, why));
        if s.freshness.last_good_poll.is_none() {
            return not_now("There is no data from the router yet. Try again in a moment.".into());
        }
        let (name, was_dark) = match order {
            Order::Disconnect(mac) => {
                let c = s.clients.iter().find(|c| c.mac == mac);
                let c = c.ok_or_else(|| missing("This device is not connected."))?;
                if let Some(satellite) = c.satellite {
                    let place = s.satellites.iter().find(|x| x.mac == satellite);
                    return not_now(format!(
                        "{} is connected to {}. The router can only disconnect devices from its own Wi-Fi.",
                        c.name,
                        place.map_or("a satellite", |x| &x.name)
                    ));
                }
                if c.link != Link::Wifi {
                    return not_now(format!("{} is connected by cable. Only Wi-Fi can be disconnected.", c.name));
                }
                (c.name.clone(), false)
            }
            Order::RebootSatellite(mac) => {
                let x = s.satellites.iter().find(|x| x.mac == mac);
                let x = x.ok_or_else(|| missing("Phoniquiti does not know this satellite."))?;
                (x.name.clone(), x.state.is_dark())
            }
            Order::RebootRouter => ("Router".into(), false),
        };
        if order != Order::RebootRouter && self.router_reboot(now).is_some() {
            return not_now("The router is rebooting. Try again when it is back.".into());
        }
        match order {
            Order::Disconnect(mac) => {
                if self.disconnects.get(&mac).is_some_and(|at| (now - at).abs() < DISCONNECT_WAIT_S) {
                    return not_now(format!("{name} was disconnected a moment ago."));
                }
            }
            _ => {
                if let Some(until) = self.wait_until(now, order.mac()) {
                    let minutes = (until - now + 59) / 60;
                    let who = if order == Order::RebootRouter { "The router" } else { &name };
                    return not_now(format!("{who} was asked to reboot a moment ago. Try again in {minutes} min."));
                }
            }
        }
        if !is_live(s, now) {
            return not_now("The router cannot be reached at the moment, so nothing was sent.".into());
        }
        Ok((name, was_dark))
    }
}

/// `GET /api/actions` and `POST /api/actions/...`.
pub fn routes() -> axum::Router<AppState> {
    let press = |kind| post(move |State(s): State<AppState>, body: Bytes| press(s.controls, kind, body));
    axum::Router::new()
        .route("/api/actions", get(list))
        .route("/api/actions/disconnect", press(ActionKind::Disconnect))
        .route("/api/actions/reboot-satellite", press(ActionKind::RebootSatellite))
        .route("/api/actions/reboot-router", press(ActionKind::RebootRouter))
}

async fn press(controls: Arc<Controls>, kind: ActionKind, body: Bytes) -> Result<(StatusCode, Json<Value>), Refusal> {
    if !controls.is_on(kind) {
        return Err(Refusal::new(StatusCode::FORBIDDEN, "This button is turned off in Phoniquiti's settings."));
    }
    let order = read_order(kind, &body)?;
    // In a task of its own: a page that is closed now must not leave an action
    // that is written down but never sent.
    let id = tokio::spawn(controls.accept(order)).await.map_err(|e| {
        tracing::error!("{order:?}: {e}");
        Refusal::new(StatusCode::INTERNAL_SERVER_ERROR, "Something went wrong. Phoniquiti's log says what.")
    })??;
    Ok((StatusCode::ACCEPTED, Json(json!({"ok": true, "id": id}))))
}

fn read_order(kind: ActionKind, body: &[u8]) -> Result<Order, Refusal> {
    let body: Value = serde_json::from_slice(body).unwrap_or_default();
    if !body.is_object() {
        return Err(Refusal::bad("The body must be a JSON object."));
    }
    if body["confirm"] != true {
        return Err(Refusal::bad("Nothing was sent: \"confirm\" has to be true."));
    }
    let mac = || api::mac(body["mac"].as_str().unwrap_or_default());
    Ok(match kind {
        ActionKind::Disconnect => Order::Disconnect(mac()?),
        ActionKind::RebootSatellite => Order::RebootSatellite(mac()?),
        // Whoever names a device here means something smaller.
        ActionKind::RebootRouter if !body["mac"].is_null() => {
            return Err(Refusal::bad("Nothing was sent: this reboots the router, which needs no \"mac\"."))
        }
        ActionKind::RebootRouter => Order::RebootRouter,
    })
}

async fn list(State(s): State<AppState>, params: Params) -> Answer {
    let limit = api::number(&api::readable(params)?, "limit", 50, 1..=500)?;
    let (counts, actions) =
        api::history(&s, move |store| Ok((store.action_counts()?, store.actions(limit as u32)?))).await?;
    let c = &s.controls;
    let now = api::now();
    let known: Vec<Mac> = s.live.borrow().satellites.iter().map(|x| x.mac).collect();
    let (router, satellites) = {
        let lately = c.lately.lock().await;
        let satellites = known.into_iter().filter_map(|mac| Some((mac, lately.wait_until(now, Some(mac))?)));
        (lately.wait_until(now, None), satellites.collect::<BTreeMap<Mac, Ts>>())
    };
    Ok(Json(json!({
        "enabled": {
            "disconnect": c.is_on(ActionKind::Disconnect),
            "reboot_satellite": c.is_on(ActionKind::RebootSatellite),
            "reboot_router": c.is_on(ActionKind::RebootRouter),
        },
        "tested": TESTED,
        "wait_until": {"router": router, "satellites": satellites},
        "counts": counts,
        "actions": actions,
    })))
}
