//! A little network to poll, for the other `poll_*` tests. No tests in here.
#![allow(dead_code)]

use phoniquiti::config::{Aliases, Config};
use phoniquiti::history::{History, Memory, MemoryHistory};
use phoniquiti::model::*;
use phoniquiti::poll::Engine;
use phoniquiti::source::SourceError;
use std::sync::{Arc, MutexGuard};

/// The start of a minute.
pub const T0: Ts = 1_768_440_000;
pub const ROUTER: Mac = unit(0x01);
pub const UPSTAIRS: Mac = unit(0x10);
pub const UPSTAIRS_RADIO: Mac = Mac([0x06, 0, 0x5e, 0, 0x53, 0x13]);
pub const GARAGE: Mac = unit(0x90);
pub const GARAGE_RADIO: Mac = Mac([0x06, 0, 0x5e, 0, 0x53, 0x93]);

pub const fn unit(last: u8) -> Mac {
    Mac([0, 0, 0x5e, 0, 0x53, last])
}
pub const fn phone(last: u8) -> Mac {
    Mac([2, 0, 0x5e, 0, 0x53, last])
}

pub fn config(extra: &str) -> Config {
    let base = "[router]\nhost='192.168.50.1'\nkey_file='k'\nknown_hosts_file='h'\n";
    Config::parse(&format!("{base}{extra}")).unwrap()
}

pub fn radio(name: &str, role: RadioRole, mhz: u32) -> Radio {
    Radio { name: name.into(), role, frequency_mhz: Some(mhz) }
}

pub fn station(radio: &str, mac: Mac) -> Station {
    Station {
        radio: radio.into(),
        mac,
        channel: Some(48),
        rssi_dbm: Some(-50),
        snr_db: Some(42),
        streams_tx: Some(2),
        streams_rx: Some(2),
        width_mhz: Some(80),
        mode: Some("11AXA_HE80".into()),
        connected_s: Some(1000),
        idle_s: Some(0),
        tx_kbps: Some(1_201_000),
        rx_kbps: Some(1_080_900),
        tx_bytes: Some(5000),
        rx_bytes: Some(700),
    }
}

pub fn link(mac: Mac) -> Station {
    Station {
        channel: Some(157),
        streams_tx: Some(4),
        streams_rx: Some(4),
        tx_kbps: Some(1_921_600),
        rx_kbps: Some(1_729_400),
        ..station("ath2", mac)
    }
}

pub fn report(mac: Mac, ip: &str) -> SatelliteReport {
    SatelliteReport {
        mac,
        ip: Some(ip.into()),
        model: Some("SXS80".into()),
        firmware: Some("V4.3.3.200".into()),
        status: Some(2),
        ping_ok: Some(true),
        ping_ms: Some(1.7),
    }
}

pub fn on_satellite(satellite: Mac, mac: Mac) -> SatelliteClient {
    SatelliteClient {
        satellite,
        mac,
        ip: None,
        link: Link::Wifi,
        band: Some(Band::G5),
        wired_port: None,
        signal_score: Some(56),
        connected_s: Some(500),
        tx_mbps: Some(866),
        rx_mbps: Some(780),
    }
}

pub fn device(mac: Mac, name: &str, link: Link, unit: Mac) -> DeviceReport {
    DeviceReport {
        mac,
        ip: Some(format!("192.168.50.{}", mac.0[5])),
        name: Some(name.into()),
        model: None,
        kind: None,
        link: Some(link),
        band: None,
        unit: Some(unit),
    }
}

pub fn lost(at: Ts) -> LinkEvent {
    LinkEvent { at, satellite: UPSTAIRS, kind: LinkEventKind::Lost }
}
pub fn returned(at: Ts) -> LinkEvent {
    LinkEvent { at, satellite: UPSTAIRS, kind: LinkEventKind::Returned }
}

/// Polls every ten seconds. `poll` and `canary` are what the next one says.
pub struct World {
    pub engine: Engine,
    pub history: Arc<MemoryHistory>,
    pub now: Ts,
    pub poll: RouterPoll,
    pub canary: Option<bool>,
}

impl World {
    /// The satellite Upstairs, up, and nobody on the network. Time stands
    /// just before T0.
    pub fn new() -> World {
        Self::with(Arc::new(MemoryHistory::default()))
    }

    pub fn with(history: Arc<MemoryHistory>) -> World {
        let poll = RouterPoll {
            internet: Some(true),
            radios: vec![
                radio("ath0", RadioRole::Clients, 5240),
                radio("ath1", RadioRole::Clients, 2462),
                radio("ath2", RadioRole::Backhaul, 5785),
            ],
            stations: vec![link(UPSTAIRS_RADIO)],
            satellites: vec![report(UPSTAIRS, "192.168.50.24")],
            complete: true,
            ..RouterPoll::default()
        };
        World { engine: engine(history.clone()), history, now: T0 - 10, poll, canary: Some(true) }
    }

    pub fn restart(&mut self) {
        self.engine = engine(self.history.clone());
    }

    pub fn step(&mut self) -> Snapshot {
        self.now += 10;
        self.engine.apply(self.now, &self.poll, self.canary)
    }
    pub fn steps(&mut self, n: usize) -> Snapshot {
        assert!(n > 0);
        (0..n).map(|_| self.step()).last().unwrap()
    }
    /// Poll until this time, included.
    pub fn until(&mut self, t: Ts) -> Snapshot {
        assert!(t > self.now && (t - self.now) % 10 == 0);
        self.steps(((t - self.now) / 10) as usize)
    }
    pub fn fail(&mut self) -> Snapshot {
        self.now += 10;
        self.engine.fail(self.now, &SourceError::Unreachable)
    }
    pub fn fails(&mut self, n: usize) -> Snapshot {
        (0..n).map(|_| self.fail()).last().unwrap()
    }

    pub fn up(&mut self) {
        self.poll.stations.retain(|s| s.radio != "ath2");
        self.poll.stations.push(link(UPSTAIRS_RADIO));
        self.poll.satellites[0] = report(UPSTAIRS, "192.168.50.24");
        self.canary = self.canary.map(|_| true);
    }
    pub fn hung(&mut self) {
        self.up();
        (self.poll.satellites[0].ping_ok, self.poll.satellites[0].ping_ms) = (Some(false), None);
        self.canary = self.canary.map(|_| false);
    }
    pub fn down(&mut self) {
        self.hung();
        self.poll.stations.retain(|s| s.radio != "ath2");
        self.poll.satellites[0].status = Some(0);
    }
    pub fn deaf(&mut self) {
        self.up();
        (self.poll.satellites[0].ping_ok, self.poll.satellites[0].ping_ms) = (Some(false), None);
    }

    pub fn memory(&self) -> MutexGuard<'_, Memory> {
        self.history.inner.lock().unwrap()
    }
    /// The outages without their numbers.
    pub fn outages(&self) -> Vec<Outage> {
        let mut all: Vec<Outage> = self.memory().outages.iter().map(|o| Outage { id: 0, ..o.clone() }).collect();
        all.sort_by_key(|o| o.started_at);
        all
    }
    pub fn events(&self) -> Vec<String> {
        self.memory().events.iter().map(|e| e.text.clone()).collect()
    }
    /// The events since the last call.
    pub fn new_events(&self) -> Vec<String> {
        std::mem::take(&mut self.memory().events).into_iter().map(|e| e.text).collect()
    }
}

fn engine(history: Arc<MemoryHistory>) -> Engine {
    let aliases = Aliases::from([(unit(0x52), "NAS".to_string())]);
    let config = config("[satellite_names]\n'00:00:5e:00:53:10' = 'Upstairs'\n'00:00:5e:00:53:90' = 'Garage'\n");
    Engine::new(&config, aliases, history as Arc<dyn History>, false)
}

/// An outage that is over.
pub fn outage(kind: SatState, from: Ts, to: Ts) -> Outage {
    Outage {
        id: 0,
        satellite: UPSTAIRS,
        kind,
        started_at: from,
        ended_at: Some(to),
        aftershocks: 0,
        dark_s: to - from,
        requested: false,
    }
}
