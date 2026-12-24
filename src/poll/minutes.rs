//! One line of history per minute, for each satellite and for the router.

use crate::history::History;
use crate::model::*;

#[derive(Debug, Default)]
pub struct Stat {
    min: f32,
    max: f32,
    sum: f32,
    n: u32,
}

impl Stat {
    pub fn add(&mut self, value: Option<f32>) {
        let Some(v) = value else { return };
        (self.min, self.max) = if self.n == 0 { (v, v) } else { (self.min.min(v), self.max.max(v)) };
        self.sum += v;
        self.n += 1;
    }
    pub fn result(&self) -> Option<MinAvgMax> {
        (self.n > 0).then(|| MinAvgMax { min: self.min, avg: self.sum / self.n as f32, max: self.max })
    }
}

#[derive(Debug, Default)]
struct Minute {
    ts: Ts,
    worst: Option<SatState>,
    tx: Stat,
    rx: Stat,
    rssi: Stat,
    snr: Stat,
    samples: u32,
}

/// What one good poll measured.
#[derive(Debug, Default, Clone, Copy)]
pub struct Sample {
    pub tx_kbps: Option<u32>,
    pub rx_kbps: Option<u32>,
    pub rssi_dbm: Option<i32>,
    pub snr_db: Option<i32>,
}

/// Collects the current minute of one satellite.
#[derive(Debug)]
pub struct Minutes {
    satellite: Mac,
    current: Option<Minute>,
}

impl Minutes {
    pub fn new(satellite: Mac) -> Self {
        Self { satellite, current: None }
    }

    /// Every attempt to poll calls this, so a minute without any (Phoniquiti
    /// was not running, or polls less often) is left out of the history.
    /// `sample` is `None` if the poll failed.
    pub fn add(&mut self, now: Ts, state: SatState, sample: Option<Sample>, history: &dyn History) {
        let ts = now.div_euclid(60) * 60;
        if self.current.as_ref().is_some_and(|m| m.ts != ts) {
            self.write(history);
        }
        let m = self.current.get_or_insert_with(|| Minute { ts, ..Minute::default() });
        // A single failed poll says nothing about the satellite.
        if sample.is_some() || state == SatState::Unknown {
            m.worst = Some(m.worst.map_or(state, |w| if badness(state) > badness(w) { state } else { w }));
        }
        let Some(s) = sample else { return };
        let mbps = |kbps: Option<u32>| kbps.map(|k| k as f32 / 1000.0);
        m.tx.add(mbps(s.tx_kbps));
        m.rx.add(mbps(s.rx_kbps));
        m.rssi.add(s.rssi_dbm.map(|v| v as f32));
        m.snr.add(s.snr_db.map(|v| v as f32));
        m.samples += 1;
    }

    fn write(&mut self, history: &dyn History) {
        let Some(m) = self.current.take() else { return };
        let minute = BackhaulMinute {
            ts: m.ts,
            satellite: self.satellite,
            state: m.worst.filter(|_| m.samples > 0).unwrap_or(SatState::Unknown),
            tx_mbps: m.tx.result(),
            rx_mbps: m.rx.result(),
            rssi_dbm: m.rssi.result(),
            snr_db: m.snr.result(),
            samples: m.samples,
        };
        if let Err(e) = history.record_minute(&minute) {
            tracing::warn!("could not save a minute: {e:#}");
        }
    }
}

/// Collects the current minute of the router.
#[derive(Debug, Default)]
pub struct RouterMinutes {
    ts: Ts,
    down: Stat,
    up: Stat,
    temperature: Stat,
    air: Vec<(String, Stat, Stat)>,
}

impl RouterMinutes {
    /// Every attempt to poll calls this, with `None` if it failed.
    pub fn add(&mut self, now: Ts, router: Option<&RouterView>, history: &dyn History) {
        let ts = now.div_euclid(60) * 60;
        if ts != self.ts {
            let done = std::mem::replace(self, Self { ts, ..Self::default() });
            done.write(history);
        }
        let Some(r) = router else { return };
        self.down.add(r.down_mbps);
        self.up.add(r.up_mbps);
        self.temperature.add(r.temperature_c);
        for radio in &r.radios {
            let Some((own, others)) = radio.own_pct.zip(radio.others_pct) else { continue };
            let i = self.air.iter().position(|a| a.0 == radio.chip).unwrap_or_else(|| {
                self.air.push((radio.chip.clone(), Stat::default(), Stat::default()));
                self.air.len() - 1
            });
            self.air[i].1.add(Some(own));
            self.air[i].2.add(Some(others));
        }
    }

    fn write(self, history: &dyn History) {
        let minute = RouterMinute {
            ts: self.ts,
            down: self.down.result(),
            up: self.up.result(),
            temperature_c: self.temperature.result().map(|t| t.avg),
            air: self
                .air
                .into_iter()
                .filter_map(|(chip, own, others)| {
                    Some(AirMinute { chip, own: own.result()?, others: others.result()? })
                })
                .collect(),
        };
        // An old script in the router reports none of it.
        if minute == (RouterMinute { ts: self.ts, ..RouterMinute::default() }) {
            return;
        }
        if let Err(e) = history.record_router_minute(&minute) {
            tracing::warn!("could not save a minute of the router: {e:#}");
        }
    }
}

fn badness(state: SatState) -> u8 {
    match state {
        SatState::Up => 0,
        SatState::Degraded => 1,
        SatState::Unknown => 2,
        SatState::Hung => 3,
        SatState::Down => 4,
    }
}
