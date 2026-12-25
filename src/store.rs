//! SQLite history. It lives on an SD card, so it writes little and rarely
//! waits for the card: a power cut may cost the last minutes, not the file.

use crate::history::History;
use crate::model::*;
use anyhow::{bail, Context};
use rusqlite::{params, Connection, ErrorCode, OpenFlags, OptionalExtension, Row, ToSql};
use serde::{de::DeserializeOwned, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

/// In order. A database's `user_version` says how many it has had. Never
/// change one that has shipped; add another.
const MIGRATIONS: &[&str] = &[
    include_str!("../migrations/0001_initial.sql"),
    include_str!("../migrations/0002_speed_and_actions.sql"),
    include_str!("../migrations/0003_labels.sql"),
    include_str!("../migrations/0004_internet_router_devices.sql"),
    include_str!("../migrations/0005_people_and_ports.sql"),
    include_str!("../migrations/0006_internet_speed.sql"),
    include_str!("../migrations/0007_blocked.sql"),
];

/// Devices first seen this soon after the first ones are known, not new.
const SETTLING_S: i64 = 86_400;
/// How far `last_seen` may lag, to spare the card.
const LAST_SEEN_EVERY_S: u64 = 600;
/// After this long without PhoniFi, nobody knows whether a device stayed.
/// `last_seen` lags, so that is added.
const AWAY_S: i64 = 900 + LAST_SEEN_EVERY_S as i64;
/// Rows deleted in one go, so nobody waits long for the lock.
const PRUNE_BATCH: i64 = 500;

pub struct Store {
    conn: Mutex<Connection>,
    /// A copy of the table: every poll and every open page asks for it.
    labels: Mutex<Arc<HashMap<Mac, Label>>>,
    /// The same for what is switched off.
    switched_off: Mutex<Arc<Vec<SwitchedOff>>>,
}

impl Store {
    /// `:memory:` keeps everything in memory.
    pub fn open(path: &Path) -> anyhow::Result<Store> {
        let conn = connect(path).map_err(|e| {
            let code = e.downcast_ref::<rusqlite::Error>().and_then(|e| e.sqlite_error_code());
            if matches!(code, Some(ErrorCode::NotADatabase | ErrorCode::DatabaseCorrupt)) {
                e.context("it is damaged or not a database; move it away and PhoniFi will start a new one")
            } else {
                e
            }
        });
        let conn = conn.with_context(|| format!("cannot use the history database {}", path.display()))?;
        let labels = read_labels(&conn).context("cannot read the names of devices")?;
        let off = read_switched_off(&conn).context("cannot read what is switched off")?;
        Ok(Store {
            conn: Mutex::new(conn),
            labels: Mutex::new(Arc::new(labels)),
            switched_off: Mutex::new(Arc::new(off)),
        })
    }

    /// A panic elsewhere rolled its transaction back, so the connection is
    /// still good.
    fn conn(&self) -> MutexGuard<'_, Connection> {
        self.conn.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Minutes with `from <= ts < to`, oldest first.
    pub fn minutes(&self, satellite: &Mac, from: Ts, to: Ts) -> anyhow::Result<Vec<BackhaulMinute>> {
        let conn = self.conn();
        let mut q = conn.prepare_cached(
            "SELECT ts, state, tx_min, tx_avg, tx_max, rx_min, rx_avg, rx_max,
                    rssi_min, rssi_avg, rssi_max, snr_min, snr_avg, snr_max, samples
             FROM minutes WHERE satellite = ?1 AND ts >= ?2 AND ts < ?3 ORDER BY ts",
        )?;
        let mut rows = q.query(params![satellite.to_string(), from, to])?;
        let mut out = vec![];
        while let Some(r) = rows.next()? {
            out.push(BackhaulMinute {
                ts: r.get(0)?,
                satellite: *satellite,
                state: from_text(r.get(1)?)?,
                tx_mbps: min_avg_max(r, 2)?,
                rx_mbps: min_avg_max(r, 5)?,
                rssi_dbm: min_avg_max(r, 8)?,
                snr_db: min_avg_max(r, 11)?,
                samples: r.get(14)?,
            });
        }
        Ok(out)
    }

    /// Outages that were still going at or after `from`, newest first.
    pub fn outages(&self, from: Ts) -> anyhow::Result<Vec<Outage>> {
        let conn = self.conn();
        let mut q = conn.prepare_cached(&format!(
            "{SELECT_OUTAGE} WHERE ended_at IS NULL OR ended_at >= ?1 ORDER BY started_at DESC, id DESC"
        ))?;
        let mut rows = q.query([from])?;
        let mut out = vec![];
        while let Some(r) = rows.next()? {
            out.push(outage(r)?);
        }
        Ok(out)
    }

    /// With `from <= at < to`, newest first. `mac`: only those of one device
    /// or satellite.
    pub fn events(&self, from: Ts, to: Ts, mac: Option<&Mac>, limit: u32) -> anyhow::Result<Vec<Event>> {
        let conn = self.conn();
        let mut q = conn.prepare_cached(&format!(
            "SELECT at, kind, mac, text FROM events WHERE at >= ?1 AND at < ?2 {}
             ORDER BY at DESC, id DESC LIMIT ?3",
            if mac.is_some() { "AND mac = ?4" } else { "AND ?4 IS NULL" }
        ))?;
        let mut rows = q.query(params![from, to, limit, mac.map(|m| m.to_string())])?;
        let mut out = vec![];
        while let Some(r) = rows.next()? {
            let mac: Option<String> = r.get(2)?;
            out.push(Event {
                at: r.get(0)?,
                kind: from_text(r.get(1)?)?,
                mac: mac.map(|m| m.parse()).transpose()?,
                text: r.get(3)?,
            });
        }
        Ok(out)
    }

    /// Minutes of internet checks with `from <= ts < to`, oldest first.
    pub fn internet_minutes(&self, from: Ts, to: Ts) -> anyhow::Result<Vec<InternetMinute>> {
        let conn = self.conn();
        let mut q = conn.prepare_cached(
            "SELECT ts, tries, failed, ms_min, ms_avg, ms_max FROM internet_minutes
             WHERE ts >= ?1 AND ts < ?2 ORDER BY ts",
        )?;
        let rows = q.query_map([from, to], |r| {
            Ok(InternetMinute { ts: r.get(0)?, tries: r.get(1)?, failed: r.get(2)?, ms: min_avg_max(r, 3)? })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Times without internet that were still going at or after `from`,
    /// newest first.
    pub fn internet_outages(&self, from: Ts) -> anyhow::Result<Vec<InternetOutage>> {
        let conn = self.conn();
        let mut q = conn.prepare_cached(
            "SELECT id, started_at, ended_at, fault FROM internet_outages
             WHERE ended_at IS NULL OR ended_at >= ?1 ORDER BY started_at DESC, id DESC",
        )?;
        let mut rows = q.query([from])?;
        let mut out = vec![];
        while let Some(r) = rows.next()? {
            let fault = from_text(r.get(3)?)?;
            out.push(InternetOutage { id: r.get(0)?, started_at: r.get(1)?, ended_at: r.get(2)?, fault });
        }
        Ok(out)
    }

    /// The router's minutes with `from <= ts < to`, oldest first, without
    /// what `air_minutes` returns.
    pub fn router_minutes(&self, from: Ts, to: Ts) -> anyhow::Result<Vec<RouterMinute>> {
        let conn = self.conn();
        let mut q = conn.prepare_cached(
            "SELECT ts, down_min, down_avg, down_max, up_min, up_avg, up_max, temperature FROM router_minutes
             WHERE ts >= ?1 AND ts < ?2 ORDER BY ts",
        )?;
        let rows = q.query_map([from, to], |r| {
            Ok(RouterMinute {
                ts: r.get(0)?,
                down: min_avg_max(r, 1)?,
                up: min_avg_max(r, 4)?,
                temperature_c: r.get(7)?,
                air: vec![],
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// How busy the air was, with `from <= ts < to`, oldest first.
    pub fn air_minutes(&self, from: Ts, to: Ts) -> anyhow::Result<Vec<(Ts, AirMinute)>> {
        let conn = self.conn();
        let mut q = conn.prepare_cached(
            "SELECT ts, chip, own_min, own_avg, own_max, others_min, others_avg, others_max FROM air_minutes
             WHERE ts >= ?1 AND ts < ?2 ORDER BY ts, chip",
        )?;
        let rows = q.query_map([from, to], |r| {
            let range =
                |i| Ok::<_, rusqlite::Error>(MinAvgMax { min: r.get(i)?, avg: r.get(i + 1)?, max: r.get(i + 2)? });
            Ok((r.get(0)?, AirMinute { chip: r.get(1)?, own: range(2)?, others: range(5)? }))
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// The five-minute slots of one device, or of all, with `from <= ts < to`,
    /// oldest first.
    pub fn device_slots(&self, mac: Option<&Mac>, from: Ts, to: Ts) -> anyhow::Result<Vec<DeviceSlot>> {
        let conn = self.conn();
        let mut q = conn.prepare_cached(&format!(
            "SELECT ts, mac, satellite, signal_min, signal_avg, signal_max, tx_bytes, rx_bytes, link, band, port
             FROM device_slots
             WHERE ts >= ?1 AND ts < ?2 {} ORDER BY ts, mac",
            if mac.is_some() { "AND mac = ?3" } else { "AND ?3 IS NULL" }
        ))?;
        let mut rows = q.query(params![from, to, mac.map(|m| m.to_string())])?;
        let mut out = vec![];
        while let Some(r) = rows.next()? {
            let bytes = |i| Ok::<_, rusqlite::Error>(r.get::<_, Option<i64>>(i)?.and_then(|n| u64::try_from(n).ok()));
            out.push(DeviceSlot {
                ts: r.get(0)?,
                mac: r.get::<_, String>(1)?.parse()?,
                satellite: r.get::<_, Option<String>>(2)?.map(|m| m.parse()).transpose()?,
                signal: min_avg_max(r, 3)?,
                tx_bytes: bytes(6)?,
                rx_bytes: bytes(7)?,
                link: r.get::<_, Option<String>>(8)?.map(from_text).transpose()?,
                band: r.get::<_, Option<String>>(9)?.map(from_text).transpose()?,
                port: r.get(10)?,
            });
        }
        Ok(out)
    }

    /// The slots with `from <= ts < to` in which any device was seen, oldest
    /// first. In the others nobody was watching.
    pub fn watched_slots(&self, from: Ts, to: Ts) -> anyhow::Result<Vec<Ts>> {
        let conn = self.conn();
        let mut q =
            conn.prepare_cached("SELECT DISTINCT ts FROM device_slots WHERE ts >= ?1 AND ts < ?2 ORDER BY ts")?;
        let rows = q.query_map([from, to], |r| r.get(0))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Every device seen at or after `from`, the one seen last first.
    pub fn devices(&self, from: Ts) -> anyhow::Result<Vec<KnownDevice>> {
        let conn = self.conn();
        let mut q = conn.prepare_cached(
            "SELECT d.mac, coalesce(l.name, d.name), coalesce(l.kind, d.kind), d.first_seen, d.last_seen,
                    l.owner, coalesce(l.watched, 0)
             FROM devices d LEFT JOIN labels l ON l.mac = d.mac WHERE d.last_seen >= ?1 ORDER BY d.last_seen DESC, d.mac",
        )?;
        let mut rows = q.query([from])?;
        let mut out = vec![];
        while let Some(r) = rows.next()? {
            out.push(KnownDevice {
                mac: r.get::<_, String>(0)?.parse()?,
                name: r.get(1)?,
                // A type from a later version is no reason to show nothing.
                kind: r.get::<_, Option<String>>(2)?.and_then(|k| from_text(k).ok()),
                owner: r.get(5)?,
                watched: r.get(6)?,
                first_seen: r.get(3)?,
                last_seen: r.get(4)?,
            });
        }
        Ok(out)
    }

    /// `false`: no such device.
    pub fn acknowledge(&self, mac: &Mac, now: Ts) -> anyhow::Result<bool> {
        let n = self.conn().execute(ACKNOWLEDGE, params![mac.to_string(), now])?;
        Ok(n > 0)
    }

    /// Watched devices that are gone. A device can have an excuse for a while,
    /// such as its satellite being out: then `here_since` is still there.
    pub fn missing(&self, now: Ts) -> anyhow::Result<Vec<Missing>> {
        let conn = self.conn();
        let mut q = conn.prepare_cached(
            "SELECT d.mac, coalesce(l.name, d.name, d.mac), coalesce(
                 (SELECT max(e.at) FROM events e WHERE e.mac = d.mac AND e.kind = 'left' AND e.at >= d.last_seen - 900),
                 d.last_seen)
             FROM labels l JOIN devices d ON d.mac = l.mac
             WHERE l.watched = 1 AND (d.here_since IS NULL OR d.last_seen < ?1) ORDER BY 3, 1",
        )?;
        let mut rows = q.query([now - AWAY_S])?;
        let mut out = vec![];
        while let Some(r) = rows.next()? {
            out.push(Missing { mac: r.get::<_, String>(0)?.parse()?, name: r.get(1)?, since: r.get(2)? });
        }
        Ok(out)
    }

    /// Bytes to and from each device in the slots from `from` on, the busiest
    /// first. Devices whose traffic nobody counts are not in it.
    pub fn usage(&self, from: Ts) -> anyhow::Result<Vec<(Mac, u64, u64)>> {
        let conn = self.conn();
        let mut q = conn.prepare_cached(
            "SELECT mac, sum(tx_bytes), sum(rx_bytes) FROM device_slots WHERE ts >= ?1 AND tx_bytes IS NOT NULL
             GROUP BY mac ORDER BY sum(tx_bytes) + sum(rx_bytes) DESC, mac",
        )?;
        let mut rows = q.query([from])?;
        let mut out = vec![];
        while let Some(r) = rows.next()? {
            let bytes = |i| Ok::<_, rusqlite::Error>(u64::try_from(r.get::<_, i64>(i)?).unwrap_or(0));
            out.push((r.get::<_, String>(0)?.parse()?, bytes(1)?, bytes(2)?));
        }
        Ok(out)
    }

    /// The same by steps: device, number of the step from `from` on, bytes to
    /// and from it.
    pub fn usage_steps(&self, from: Ts, step: i64) -> anyhow::Result<Vec<(Mac, i64, u64, u64)>> {
        let conn = self.conn();
        let mut q = conn.prepare_cached(
            "SELECT mac, (ts - ?1) / ?2, sum(tx_bytes), sum(rx_bytes) FROM device_slots
             WHERE ts >= ?1 AND tx_bytes IS NOT NULL GROUP BY 1, 2",
        )?;
        let mut rows = q.query([from, step])?;
        let mut out = vec![];
        while let Some(r) = rows.next()? {
            let bytes = |i| Ok::<_, rusqlite::Error>(u64::try_from(r.get::<_, i64>(i)?).unwrap_or(0));
            out.push((r.get::<_, String>(0)?.parse()?, r.get(1)?, bytes(2)?, bytes(3)?));
        }
        Ok(out)
    }

    /// What went through the internet jack, by steps like `usage_steps`: down
    /// and up, in bytes. Worked out from the average of each minute.
    pub fn internet_steps(&self, from: Ts, step: i64) -> anyhow::Result<Vec<(i64, u64, u64)>> {
        let conn = self.conn();
        let mut q = conn.prepare_cached(
            "SELECT (ts - ?1) / ?2, total(down_avg), total(up_avg) FROM router_minutes
             WHERE ts >= ?1 AND (down_avg IS NOT NULL OR up_avg IS NOT NULL) GROUP BY 1",
        )?;
        let bytes = |mbps: f64| (mbps * 60.0 * 1e6 / 8.0) as u64;
        let rows = q.query_map([from, step], |r| Ok((r.get(0)?, bytes(r.get(1)?), bytes(r.get(2)?))))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// The events that `/api/alerts` is made of, oldest first: about the
    /// router, new devices, and all of the watched ones.
    pub fn alert_events(&self, from: Ts) -> anyhow::Result<Vec<Event>> {
        let conn = self.conn();
        let mut q = conn.prepare_cached(
            "SELECT at, kind, mac, text FROM events WHERE at >= ?1 AND (
                 kind IN ('router_unreachable', 'router_back', 'router_restarted', 'router_hot', 'router_cooled', 'new_device', 'channel_changed')
                 OR kind IN ('joined', 'left', 'moved') AND mac IN (SELECT mac FROM labels WHERE watched = 1))
             ORDER BY at, id",
        )?;
        let mut rows = q.query([from])?;
        let mut out = vec![];
        while let Some(r) = rows.next()? {
            let mac: Option<String> = r.get(2)?;
            let mac = mac.map(|m| m.parse()).transpose()?;
            out.push(Event { at: r.get(0)?, kind: from_text(r.get(1)?)?, mac, text: r.get(3)? });
        }
        Ok(out)
    }

    /// Changes what the owner says about a device. Who does that knows it.
    /// `false`: no such device.
    pub fn set_label(&self, mac: &Mac, change: LabelChange, now: Ts) -> anyhow::Result<bool> {
        let mut labels = self.labels.lock().unwrap_or_else(PoisonError::into_inner);
        let mut label = labels.get(mac).cloned().unwrap_or_default();
        label.name = change.name.unwrap_or(label.name);
        label.kind = change.kind.unwrap_or(label.kind);
        label.owner = change.owner.unwrap_or(label.owner);
        label.watched = change.watched.unwrap_or(label.watched);
        let gone = label == Label::default();

        let mut conn = self.conn();
        let tx = conn.transaction()?;
        let id = mac.to_string();
        if !tx.query_row("SELECT EXISTS (SELECT 1 FROM devices WHERE mac = ?1)", [&id], |r| r.get(0))? {
            return Ok(false);
        }
        if gone {
            tx.execute("DELETE FROM labels WHERE mac = ?1", [&id])?;
        } else {
            let kind = label.kind.as_ref().map(to_text).transpose()?;
            tx.execute(
                "REPLACE INTO labels (mac, name, kind, owner, watched) VALUES (?1, ?2, ?3, ?4, ?5)",
                params![id, label.name, kind, label.owner, label.watched],
            )?;
            tx.execute(ACKNOWLEDGE, params![id, now])?;
        }
        tx.commit()?;
        let all = Arc::make_mut(&mut labels);
        if gone {
            all.remove(mac);
        } else {
            all.insert(*mac, label);
        }
        Ok(true)
    }

    /// What the owner switched off, the oldest first.
    pub fn switched_off(&self) -> Arc<Vec<SwitchedOff>> {
        self.switched_off.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// Remembers that something is to be off, or that it is not any more.
    pub fn remember_switch(&self, what: Switch, off: Option<&SwitchedOff>) -> anyhow::Result<()> {
        let mut all = self.switched_off.lock().unwrap_or_else(PoisonError::into_inner);
        let conn = self.conn();
        match off {
            Some(o) => conn.execute(
                "REPLACE INTO switched_off (what, name, since) VALUES (?1, ?2, ?3)",
                params![what.to_string(), o.name, o.since],
            )?,
            None => conn.execute("DELETE FROM switched_off WHERE what = ?1", [what.to_string()])?,
        };
        *all = Arc::new(read_switched_off(&conn)?);
        Ok(())
    }

    /// Returns the new row's id.
    pub fn add_speed_test(&self, t: &SpeedTest) -> anyhow::Result<i64> {
        let conn = self.conn();
        conn.execute(
            "INSERT INTO speed_tests (at, satellite, mbps, retransmits, seconds, negotiated_mbps, skipped, requested)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                t.at,
                t.satellite.map(|m| m.to_string()),
                t.mbps,
                t.retransmits,
                t.seconds,
                t.negotiated_mbps,
                t.skipped,
                t.requested
            ],
        )?;
        Ok(conn.last_insert_rowid())
    }

    /// Runs and skipped runs with `from <= at`, oldest first.
    pub fn speed_tests(&self, from: Ts) -> anyhow::Result<Vec<SpeedTest>> {
        let conn = self.conn();
        let mut q = conn.prepare_cached(
            "SELECT id, at, satellite, mbps, retransmits, seconds, negotiated_mbps, skipped, requested
             FROM speed_tests WHERE at >= ?1 ORDER BY at, id",
        )?;
        let mut rows = q.query([from])?;
        let mut out = vec![];
        while let Some(r) = rows.next()? {
            out.push(SpeedTest {
                id: r.get(0)?,
                at: r.get(1)?,
                satellite: r.get::<_, Option<String>>(2)?.map(|m| m.parse()).transpose()?,
                mbps: r.get(3)?,
                retransmits: r.get(4)?,
                seconds: r.get(5)?,
                negotiated_mbps: r.get(6)?,
                skipped: r.get(7)?,
                requested: r.get(8)?,
            });
        }
        Ok(out)
    }

    /// Returns the new row's id.
    pub fn add_internet_speed(&self, t: &InternetSpeed) -> anyhow::Result<i64> {
        let conn = self.conn();
        let bytes = t.bytes.map(|n| i64::try_from(n).unwrap_or(i64::MAX));
        conn.execute(
            "INSERT INTO internet_speeds (at, down_mbps, up_mbps, ms, bytes, skipped, requested)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![t.at, t.down_mbps, t.up_mbps, t.ms, bytes, t.skipped, t.requested],
        )?;
        Ok(conn.last_insert_rowid())
    }

    /// Runs and skipped runs with `from <= at`, oldest first.
    pub fn internet_speeds(&self, from: Ts) -> anyhow::Result<Vec<InternetSpeed>> {
        let conn = self.conn();
        let mut q = conn.prepare_cached(
            "SELECT id, at, down_mbps, up_mbps, ms, bytes, skipped, requested FROM internet_speeds
             WHERE at >= ?1 ORDER BY at, id",
        )?;
        let rows = q.query_map([from], |r| {
            Ok(InternetSpeed {
                id: r.get(0)?,
                at: r.get(1)?,
                down_mbps: r.get(2)?,
                up_mbps: r.get(3)?,
                ms: r.get(4)?,
                bytes: r.get::<_, Option<i64>>(5)?.and_then(|n| u64::try_from(n).ok()),
                skipped: r.get(6)?,
                requested: r.get(7)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// `id == 0` inserts and returns the new id; otherwise that row's outcome
    /// is brought up to date.
    pub fn save_action(&self, a: &Action) -> anyhow::Result<i64> {
        let conn = self.conn();
        if a.id == 0 {
            conn.execute(
                "INSERT INTO actions (at, kind, mac, name, outcome, detail, finished_at, walk_saved)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    a.at,
                    to_text(&a.kind)?,
                    a.mac.map(|m| m.to_string()),
                    a.name,
                    to_text(&a.outcome)?,
                    a.detail,
                    a.finished_at,
                    a.walk_saved
                ],
            )?;
            return Ok(conn.last_insert_rowid());
        }
        let n = conn.execute(
            "UPDATE actions SET outcome = ?2, detail = ?3, finished_at = ?4, walk_saved = ?5 WHERE id = ?1",
            params![a.id, to_text(&a.outcome)?, a.detail, a.finished_at, a.walk_saved],
        )?;
        if n == 0 {
            bail!("no action {}", a.id);
        }
        Ok(a.id)
    }

    /// Newest first.
    /// The kinds of action that have worked at least once.
    pub fn worked(&self) -> anyhow::Result<HashSet<ActionKind>> {
        let conn = self.conn();
        let mut q = conn.prepare_cached("SELECT DISTINCT kind FROM actions WHERE outcome = 'done'")?;
        let mut rows = q.query([])?;
        let mut out = HashSet::new();
        while let Some(r) = rows.next()? {
            out.insert(from_text(r.get(0)?)?);
        }
        Ok(out)
    }

    pub fn actions(&self, limit: u32) -> anyhow::Result<Vec<Action>> {
        let conn = self.conn();
        let mut q = conn.prepare_cached(
            "SELECT id, at, kind, mac, name, outcome, detail, finished_at, walk_saved
             FROM actions ORDER BY at DESC, id DESC LIMIT ?1",
        )?;
        let mut rows = q.query([limit])?;
        let mut out = vec![];
        while let Some(r) = rows.next()? {
            out.push(Action {
                id: r.get(0)?,
                at: r.get(1)?,
                kind: from_text(r.get(2)?)?,
                mac: r.get::<_, Option<String>>(3)?.map(|m| m.parse()).transpose()?,
                name: r.get(4)?,
                outcome: from_text(r.get(5)?)?,
                detail: r.get(6)?,
                finished_at: r.get(7)?,
                walk_saved: r.get(8)?,
            });
        }
        Ok(out)
    }

    /// Of all time. Requests the router did not take do not count.
    pub fn action_counts(&self) -> anyhow::Result<ActionCounts> {
        let count = |kind| {
            Ok::<_, anyhow::Error>(self.conn().query_row(
                "SELECT count(*) FROM actions WHERE kind = ?1 AND outcome <> 'failed'",
                [to_text(&kind)?],
                |r| r.get(0),
            )?)
        };
        Ok(ActionCounts {
            satellite_reboots: count(ActionKind::RebootSatellite)?,
            router_reboots: count(ActionKind::RebootRouter)?,
            disconnects: count(ActionKind::Disconnect)?,
            walks_saved: self.conn().query_row("SELECT count(*) FROM actions WHERE walk_saved", [], |r| r.get(0))?,
        })
    }

    /// Repeats a delete that ends in `LIMIT ?1` until nothing is left,
    /// letting others at the database in between.
    fn delete_all(&self, sql: &str, args: &[&dyn ToSql]) -> anyhow::Result<()> {
        let args: Vec<&dyn ToSql> = std::iter::once(&PRUNE_BATCH as &dyn ToSql).chain(args.iter().copied()).collect();
        while self.conn().prepare_cached(sql)?.execute(&args[..])? > 0 {
            std::thread::yield_now();
        }
        Ok(())
    }
}

impl History for Store {
    fn record_minute(&self, m: &BackhaulMinute) -> anyhow::Result<()> {
        let (sat, state) = (m.satellite.to_string(), to_text(&m.state)?);
        let mut args: Vec<&dyn ToSql> = vec![&sat, &m.ts, &state];
        for v in [&m.tx_mbps, &m.rx_mbps, &m.rssi_dbm, &m.snr_db] {
            match v {
                Some(v) => args.extend([&v.min as &dyn ToSql, &v.avg, &v.max]),
                None => args.extend([&rusqlite::types::Null as &dyn ToSql; 3]),
            }
        }
        args.push(&m.samples);
        self.conn()
            .prepare_cached(
                "INSERT OR REPLACE INTO minutes (satellite, ts, state, tx_min, tx_avg, tx_max, rx_min, rx_avg, rx_max,
                     rssi_min, rssi_avg, rssi_max, snr_min, snr_avg, snr_max, samples)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)",
            )?
            .execute(&args[..])?;
        Ok(())
    }

    fn save_outage(&self, o: &Outage) -> anyhow::Result<i64> {
        let (sat, kind) = (o.satellite.to_string(), to_text(&o.kind)?);
        let conn = self.conn();
        if o.id == 0 {
            conn.execute(
                "INSERT INTO outages (satellite, kind, started_at, ended_at, aftershocks, dark_s, requested)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![sat, kind, o.started_at, o.ended_at, o.aftershocks, o.dark_s, o.requested],
            )?;
            return Ok(conn.last_insert_rowid());
        }
        let n = conn.execute(
            "UPDATE outages SET satellite = ?2, kind = ?3, started_at = ?4, ended_at = ?5, aftershocks = ?6,
                 dark_s = ?7, requested = ?8 WHERE id = ?1",
            params![o.id, sat, kind, o.started_at, o.ended_at, o.aftershocks, o.dark_s, o.requested],
        )?;
        if n == 0 {
            bail!("no outage {}", o.id);
        }
        Ok(o.id)
    }

    fn last_outage(&self, satellite: &Mac) -> anyhow::Result<Option<Outage>> {
        let conn = self.conn();
        let mut q = conn.prepare_cached(&format!(
            "{SELECT_OUTAGE} WHERE satellite = ?1 ORDER BY started_at DESC, id DESC LIMIT 1"
        ))?;
        let mut rows = q.query([satellite.to_string()])?;
        rows.next()?.map(outage).transpose()
    }

    fn record_event(&self, e: &Event) -> anyhow::Result<()> {
        self.conn()
            .prepare_cached("INSERT INTO events (at, kind, mac, text) VALUES (?1, ?2, ?3, ?4)")?
            .execute(params![e.at, to_text(&e.kind)?, e.mac.map(|m| m.to_string()), e.text])?;
        Ok(())
    }

    fn note_devices(&self, now: Ts, present: &[Mac]) -> anyhow::Result<HashMap<Mac, DeviceMemory>> {
        let mut conn = self.conn();
        // Writes nothing to the card unless a statement below does.
        let tx = conn.transaction()?;
        let mut out = HashMap::new();
        {
            // When devices were first noted, not when the file was made: the
            // demo's history starts in the past.
            let created: Option<Ts> = tx
                .prepare_cached("SELECT value FROM meta WHERE key = 'created_at'")?
                .query_row([], |r| r.get(0))
                .optional()?;
            let created = match created {
                Some(t) => t,
                None => {
                    tx.execute("INSERT INTO meta (key, value) VALUES ('created_at', ?1)", [now])?;
                    now
                }
            };
            let mut find = tx.prepare_cached("SELECT first_seen, is_new, last_seen FROM devices WHERE mac = ?1")?;
            let mut add =
                tx.prepare_cached("INSERT INTO devices (mac, first_seen, last_seen, is_new) VALUES (?1, ?2, ?2, ?3)")?;
            let mut touch = tx.prepare_cached("UPDATE devices SET last_seen = ?2 WHERE mac = ?1")?;
            for m in present {
                let mac = m.to_string();
                let known = find
                    .query_row([&mac], |r| {
                        Ok((DeviceMemory { first_seen: r.get(0)?, is_new: r.get(1)? }, r.get::<_, Ts>(2)?))
                    })
                    .optional()?;
                let memory = match known {
                    Some((d, last_seen)) => {
                        if now.abs_diff(last_seen) >= LAST_SEEN_EVERY_S {
                            touch.execute(params![mac, now])?;
                        }
                        d
                    }
                    None => {
                        let d = DeviceMemory { first_seen: now, is_new: now - created >= SETTLING_S };
                        add.execute(params![mac, now, d.is_new])?;
                        d
                    }
                };
                out.insert(*m, memory);
            }
        }
        tx.commit()?;
        Ok(out)
    }

    fn remember_names(&self, named: &[(Mac, String, Option<Kind>)]) -> anyhow::Result<()> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        {
            let mut q = tx.prepare_cached(
                "UPDATE devices SET name = ?2, kind = ?3 WHERE mac = ?1 AND (name IS NOT ?2 OR kind IS NOT ?3)",
            )?;
            for (mac, name, kind) in named {
                q.execute(params![mac.to_string(), name, kind.as_ref().map(to_text).transpose()?])?;
            }
        }
        Ok(tx.commit()?)
    }

    fn save_here(&self, news: &[(Mac, Option<Here>)]) -> anyhow::Result<()> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        {
            let mut q = tx.prepare_cached("UPDATE devices SET here_since = ?2, here_witnessed = ?3 WHERE mac = ?1")?;
            for (mac, here) in news {
                q.execute(params![mac.to_string(), here.map(|h| h.since), here.is_some_and(|h| h.witnessed)])?;
            }
        }
        Ok(tx.commit()?)
    }

    fn here(&self, now: Ts) -> anyhow::Result<HashMap<Mac, Here>> {
        let conn = self.conn();
        let mut q = conn.prepare(
            "SELECT mac, here_since, here_witnessed FROM devices
             WHERE here_since <= ?1 AND last_seen BETWEEN ?1 - ?2 AND ?1 + 60",
        )?;
        let mut rows = q.query([now, AWAY_S])?;
        let mut out = HashMap::new();
        while let Some(r) = rows.next()? {
            out.insert(r.get::<_, String>(0)?.parse()?, Here { since: r.get(1)?, witnessed: r.get(2)? });
        }
        Ok(out)
    }

    fn record_router_minute(&self, m: &RouterMinute) -> anyhow::Result<()> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        if m.down.is_some() || m.up.is_some() || m.temperature_c.is_some() {
            let [down, up] = [m.down, m.up].map(|v| (v.map(|v| v.min), v.map(|v| v.avg), v.map(|v| v.max)));
            tx.prepare_cached(
                "INSERT OR REPLACE INTO router_minutes
                     (ts, down_min, down_avg, down_max, up_min, up_avg, up_max, temperature)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            )?
            .execute(params![m.ts, down.0, down.1, down.2, up.0, up.1, up.2, m.temperature_c])?;
        }
        for a in &m.air {
            tx.prepare_cached(
                "INSERT OR REPLACE INTO air_minutes
                     (ts, chip, own_min, own_avg, own_max, others_min, others_avg, others_max)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            )?
            .execute(params![
                m.ts,
                a.chip,
                a.own.min,
                a.own.avg,
                a.own.max,
                a.others.min,
                a.others.avg,
                a.others.max
            ])?;
        }
        Ok(tx.commit()?)
    }

    fn record_device_slots(&self, slots: &[DeviceSlot]) -> anyhow::Result<()> {
        let mut conn = self.conn();
        // One round of writing for all devices.
        let tx = conn.transaction()?;
        {
            let mut q = tx.prepare_cached(
                "INSERT OR REPLACE INTO device_slots
                     (ts, mac, satellite, signal_min, signal_avg, signal_max, tx_bytes, rx_bytes, link, band, port)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            )?;
            let bytes = |n: Option<u64>| n.map(|n| i64::try_from(n).unwrap_or(i64::MAX));
            for s in slots {
                q.execute(params![
                    s.ts,
                    s.mac.to_string(),
                    s.satellite.map(|m| m.to_string()),
                    s.signal.map(|v| v.min),
                    s.signal.map(|v| v.avg),
                    s.signal.map(|v| v.max),
                    bytes(s.tx_bytes),
                    bytes(s.rx_bytes),
                    s.link.as_ref().map(to_text).transpose()?,
                    s.band.as_ref().map(to_text).transpose()?,
                    s.port
                ])?;
            }
        }
        Ok(tx.commit()?)
    }

    fn record_internet_minute(&self, m: &InternetMinute) -> anyhow::Result<()> {
        self.conn()
            .prepare_cached(
                "INSERT OR REPLACE INTO internet_minutes (ts, tries, failed, ms_min, ms_avg, ms_max)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            )?
            .execute(params![m.ts, m.tries, m.failed, m.ms.map(|v| v.min), m.ms.map(|v| v.avg), m.ms.map(|v| v.max)])?;
        Ok(())
    }

    fn save_internet_outage(&self, o: &InternetOutage) -> anyhow::Result<i64> {
        let conn = self.conn();
        let fault = to_text(&o.fault)?;
        if o.id == 0 {
            conn.execute(
                "INSERT INTO internet_outages (started_at, ended_at, fault) VALUES (?1, ?2, ?3)",
                params![o.started_at, o.ended_at, fault],
            )?;
            return Ok(conn.last_insert_rowid());
        }
        let n = conn.execute(
            "UPDATE internet_outages SET started_at = ?2, ended_at = ?3, fault = ?4 WHERE id = ?1",
            params![o.id, o.started_at, o.ended_at, fault],
        )?;
        if n == 0 {
            bail!("no internet outage {}", o.id);
        }
        Ok(o.id)
    }

    fn labels(&self) -> Arc<HashMap<Mac, Label>> {
        self.labels.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    fn reboot_requested(&self, satellite: &Mac, from: Ts, to: Ts) -> anyhow::Result<bool> {
        Ok(self.conn().query_row(
            "SELECT EXISTS (SELECT 1 FROM actions WHERE at BETWEEN ?2 AND ?3 AND outcome <> 'failed'
                 AND (kind = 'reboot_router' OR (kind = 'reboot_satellite' AND mac = ?1)))",
            params![satellite.to_string(), from, to],
            |r| r.get(0),
        )?)
    }

    fn prune(&self, now: Ts, days: u32) -> anyhow::Result<()> {
        let cut = now - i64::from(days) * 86_400;
        let satellites: Vec<String> = {
            let conn = self.conn();
            let mut q = conn.prepare("SELECT DISTINCT satellite FROM minutes")?;
            let all = q.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?;
            all
        };
        for s in &satellites {
            self.delete_all(
                "DELETE FROM minutes WHERE satellite = ?3 AND ts IN
                     (SELECT ts FROM minutes WHERE satellite = ?3 AND ts < ?2 LIMIT ?1)",
                &[&cut, s],
            )?;
        }
        for table in ["speed_tests", "internet_speeds"] {
            self.delete_all(
                &format!("DELETE FROM {table} WHERE id IN (SELECT id FROM {table} WHERE at < ?2 LIMIT ?1)"),
                &[&cut],
            )?;
        }
        for table in ["internet_minutes", "router_minutes"] {
            self.delete_all(
                &format!("DELETE FROM {table} WHERE ts IN (SELECT ts FROM {table} WHERE ts < ?2 LIMIT ?1)"),
                &[&cut],
            )?;
        }
        for (table, what) in [("air_minutes", "chip"), ("device_slots", "mac")] {
            self.delete_all(
                &format!(
                    "DELETE FROM {table} WHERE (ts, {what}) IN (SELECT ts, {what} FROM {table} WHERE ts < ?2 LIMIT ?1)"
                ),
                &[&cut],
            )?;
        }
        self.delete_all(
            "DELETE FROM internet_outages WHERE id IN (SELECT id FROM internet_outages WHERE ended_at < ?2 LIMIT ?1)",
            &[&cut],
        )?;
        self.delete_all("DELETE FROM events WHERE id IN (SELECT id FROM events WHERE at < ?2 LIMIT ?1)", &[&cut])?;
        self.delete_all(
            "DELETE FROM outages WHERE id IN (SELECT id FROM outages WHERE ended_at < ?2 LIMIT ?1)",
            &[&cut],
        )
    }
}

fn connect(path: &Path) -> anyhow::Result<Connection> {
    let in_memory = path == Path::new(":memory:");
    if !in_memory {
        make_private(path)?;
    }
    let flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_CREATE | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let mut conn = Connection::open_with_flags(path, flags)?;
    conn.busy_timeout(Duration::from_secs(5))?;
    // Before anything that writes: a newer version's file must stay as it is.
    check_version(&conn, MIGRATIONS.len())?;
    if !in_memory {
        // SD cards go bad. Better to hear it now than to record nothing.
        let health: String = conn.query_row("PRAGMA quick_check(1)", [], |r| r.get(0))?;
        if health != "ok" {
            bail!("it is damaged ({health}); move it away and PhoniFi will start a new one");
        }
        conn.query_row("PRAGMA journal_mode = WAL", [], |_| Ok(()))?;
    }
    conn.pragma_update(None, "synchronous", "NORMAL")?;
    // About 4 MB: a few hours of history between two rounds of real writing.
    conn.query_row("PRAGMA wal_autocheckpoint = 1000", [], |_| Ok(()))?;
    conn.pragma_update(None, "temp_store", "MEMORY")?;
    migrate(&mut conn, MIGRATIONS)?;
    Ok(conn)
}

/// Creates the file, and its folder if missing, for this user only: the
/// history says who was at home and when. SQLite gives its side files the
/// same permissions.
fn make_private(path: &Path) -> std::io::Result<()> {
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        let mut folder = std::fs::DirBuilder::new();
        folder.recursive(true);
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut folder, 0o700);
        folder.create(dir)?;
    }
    let mut how = std::fs::OpenOptions::new();
    how.append(true).create(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut how, 0o600);
    let _file = how.open(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if _file.metadata()?.permissions().mode() & 0o077 != 0 {
            _file.set_permissions(std::fs::Permissions::from_mode(0o600))?;
        }
    }
    Ok(())
}

/// How many migrations the database has had. Reads only.
fn check_version(conn: &Connection, known: usize) -> anyhow::Result<usize> {
    let has: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    let has = usize::try_from(has).context("it is not a PhoniFi database")?;
    if has > known {
        bail!("it was written by a newer version of PhoniFi (format {has}, this one knows {known}); update PhoniFi or use another file");
    }
    let tables: i64 = conn.query_row("SELECT count(*) FROM sqlite_schema", [], |r| r.get(0))?;
    if has == 0 && tables > 0 {
        bail!("it belongs to another program");
    }
    Ok(has)
}

fn migrate(conn: &mut Connection, migrations: &[&str]) -> anyhow::Result<()> {
    let has = check_version(conn, migrations.len())?;
    for (n, sql) in migrations.iter().enumerate().skip(has) {
        let tx = conn.transaction()?;
        tx.execute_batch(sql).with_context(|| format!("migration {}", n + 1))?;
        tx.pragma_update(None, "user_version", n as i64 + 1)?;
        tx.commit()?;
    }
    Ok(())
}

fn read_labels(conn: &Connection) -> anyhow::Result<HashMap<Mac, Label>> {
    let mut q = conn.prepare("SELECT mac, name, kind, owner, watched FROM labels")?;
    let mut rows = q.query([])?;
    let mut out = HashMap::new();
    while let Some(r) = rows.next()? {
        let kind = r.get::<_, Option<String>>(2)?.map(from_text).transpose()?;
        out.insert(
            r.get::<_, String>(0)?.parse()?,
            Label { name: r.get(1)?, kind, owner: r.get(3)?, watched: r.get(4)? },
        );
    }
    Ok(out)
}

fn read_switched_off(conn: &Connection) -> anyhow::Result<Vec<SwitchedOff>> {
    let mut q = conn.prepare("SELECT what, name, since FROM switched_off ORDER BY since, what")?;
    let mut rows = q.query([])?;
    let mut out = vec![];
    while let Some(r) = rows.next()? {
        out.push(SwitchedOff { what: r.get::<_, String>(0)?.parse()?, name: r.get(1)?, since: r.get(2)? });
    }
    Ok(out)
}

const ACKNOWLEDGE: &str =
    "UPDATE devices SET is_new = 0, acknowledged_at = coalesce(acknowledged_at, ?2) WHERE mac = ?1";

const SELECT_OUTAGE: &str =
    "SELECT id, satellite, kind, started_at, ended_at, aftershocks, dark_s, requested FROM outages";

fn outage(r: &Row) -> anyhow::Result<Outage> {
    Ok(Outage {
        id: r.get(0)?,
        satellite: r.get::<_, String>(1)?.parse()?,
        kind: from_text(r.get(2)?)?,
        started_at: r.get(3)?,
        ended_at: r.get(4)?,
        aftershocks: r.get(5)?,
        dark_s: r.get(6)?,
        requested: r.get(7)?,
    })
}

fn min_avg_max(r: &Row, first: usize) -> rusqlite::Result<Option<MinAvgMax>> {
    let (min, avg, max) = (r.get(first)?, r.get(first + 1)?, r.get(first + 2)?);
    Ok(match (min, avg, max) {
        (Some(min), Some(avg), Some(max)) => Some(MinAvgMax { min, avg, max }),
        _ => None,
    })
}

/// States and event kinds are stored under the names the API uses.
fn to_text<T: Serialize>(v: &T) -> anyhow::Result<String> {
    Ok(serde_json::from_value(serde_json::to_value(v)?)?)
}

fn from_text<T: DeserializeOwned>(s: String) -> anyhow::Result<T> {
    Ok(serde_json::from_value(s.into())?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn version(c: &Connection) -> i64 {
        c.query_row("PRAGMA user_version", [], |r| r.get(0)).unwrap()
    }

    #[test]
    fn a_failed_migration_leaves_no_trace() {
        let mut c = Connection::open_in_memory().unwrap();
        let first = "CREATE TABLE a (x);";
        let e = migrate(&mut c, &[first, "CREATE TABLE b (x); CREATE TABLE a (x);"]).unwrap_err();
        assert!(format!("{e:#}").contains("migration 2"), "{e:#}");
        assert_eq!(version(&c), 1);
        // Corrected, it carries on from where it stopped.
        migrate(&mut c, &[first, "CREATE TABLE b (x);"]).unwrap();
        assert_eq!(version(&c), 2);
    }

    #[test]
    fn last_seen_is_written_every_ten_minutes_at_most() {
        let s = Store::open(Path::new(":memory:")).unwrap();
        let m: Mac = "00:00:5e:00:53:21".parse().unwrap();
        let writes = || s.conn().query_row("SELECT total_changes()", [], |r| r.get::<_, i64>(0)).unwrap();
        s.note_devices(1000, &[m]).unwrap();
        let before = writes();
        for t in (1010..1600).step_by(10) {
            s.note_devices(t, &[m, m]).unwrap();
        }
        assert_eq!(writes(), before);
        s.note_devices(1600, &[m]).unwrap();
        s.note_devices(1610, &[m]).unwrap();
        assert_eq!(writes(), before + 1);
    }

    #[test]
    fn speed_tests_come_back_as_saved() {
        let s = Store::open(Path::new(":memory:")).unwrap();
        let done = SpeedTest {
            id: 0,
            at: 2000,
            satellite: Some("00:00:5e:00:53:10".parse().unwrap()),
            mbps: Some(905.5),
            retransmits: Some(12),
            seconds: Some(5.0),
            negotiated_mbps: Some(1921),
            skipped: None,
            requested: true,
        };
        let skipped = SpeedTest {
            at: 1000,
            satellite: None,
            mbps: None,
            retransmits: None,
            seconds: None,
            negotiated_mbps: None,
            skipped: Some("Somebody is watching TV.".into()),
            requested: false,
            ..done.clone()
        };
        let a = s.add_speed_test(&done).unwrap();
        let b = s.add_speed_test(&skipped).unwrap();
        assert_eq!(s.speed_tests(0).unwrap(), [SpeedTest { id: b, ..skipped }, SpeedTest { id: a, ..done.clone() }]);
        s.prune(1500 + 86_400, 1).unwrap();
        assert_eq!(s.speed_tests(0).unwrap(), [SpeedTest { id: a, ..done }]);
    }

    #[test]
    fn internet_speeds_come_back_as_saved() {
        let s = Store::open(Path::new(":memory:")).unwrap();
        let done = InternetSpeed {
            id: 0,
            at: 2000,
            down_mbps: Some(912.5),
            up_mbps: Some(41.5),
            ms: Some(6.5),
            bytes: Some(1_234_567_890),
            skipped: None,
            requested: true,
        };
        let skipped = InternetSpeed {
            at: 1000,
            down_mbps: None,
            up_mbps: None,
            ms: None,
            bytes: None,
            skipped: Some("The internet was out.".into()),
            requested: false,
            ..done.clone()
        };
        let a = s.add_internet_speed(&done).unwrap();
        let b = s.add_internet_speed(&skipped).unwrap();
        let done = InternetSpeed { id: a, ..done };
        assert_eq!(s.internet_speeds(0).unwrap(), [InternetSpeed { id: b, ..skipped }, done.clone()]);
        s.prune(1500 + 86_400, 1).unwrap();
        assert_eq!(s.internet_speeds(0).unwrap(), [done]);
    }

    #[test]
    fn actions_are_kept_counted_and_excuse_outages() {
        let s = Store::open(Path::new(":memory:")).unwrap();
        let (sat, other): (Mac, Mac) = ("00:00:5e:00:53:10".parse().unwrap(), "00:00:5e:00:53:11".parse().unwrap());
        let mut a = Action {
            id: 0,
            at: 1000,
            kind: ActionKind::RebootSatellite,
            mac: Some(sat),
            name: "Upstairs".into(),
            outcome: ActionOutcome::Sent,
            detail: None,
            finished_at: None,
            walk_saved: false,
        };
        a.id = s.save_action(&a).unwrap();
        assert!(s.reboot_requested(&sat, 900, 1100).unwrap());
        assert!(!s.reboot_requested(&other, 900, 1100).unwrap());
        assert!(!s.reboot_requested(&sat, 1001, 1100).unwrap());
        (a.outcome, a.finished_at, a.walk_saved) = (ActionOutcome::Done, Some(1200), true);
        assert_eq!(s.save_action(&a).unwrap(), a.id);

        let refused = Action {
            id: 0,
            at: 2000,
            kind: ActionKind::RebootRouter,
            mac: None,
            outcome: ActionOutcome::Failed,
            walk_saved: false,
            ..a.clone()
        };
        s.save_action(&refused).unwrap();
        assert!(!s.reboot_requested(&sat, 1900, 2100).unwrap());
        s.save_action(&Action { at: 3000, outcome: ActionOutcome::Sent, ..refused.clone() }).unwrap();
        assert!(s.reboot_requested(&other, 2900, 3100).unwrap());

        s.prune(100 * 86_400, 30).unwrap();
        let all = s.actions(10).unwrap();
        assert_eq!(all.iter().map(|x| x.at).collect::<Vec<_>>(), [3000, 2000, 1000]);
        assert_eq!(all[2], a);
        assert_eq!(
            s.action_counts().unwrap(),
            ActionCounts { satellite_reboots: 1, router_reboots: 1, disconnects: 0, walks_saved: 1 }
        );
        assert!(s.save_action(&Action { id: 99, ..a }).is_err());
    }

    #[test]
    fn what_is_switched_off_is_kept() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("h.db");
        let device = Switch::Device("02:00:5e:00:53:31".parse().unwrap());
        let tablet = SwitchedOff { what: device, name: Some("Tablet".into()), since: 100 };
        let port = SwitchedOff { what: Switch::Port(3), name: None, since: 50 };
        {
            let store = Store::open(&path).unwrap();
            assert!(store.switched_off().is_empty());
            store.remember_switch(device, Some(&tablet)).unwrap();
            store.remember_switch(Switch::Port(3), Some(&port)).unwrap();
            // Again: it is the same thing, not a second one.
            store.remember_switch(Switch::Port(3), Some(&port)).unwrap();
            assert_eq!(*store.switched_off(), [port.clone(), tablet.clone()]);
        }
        let store = Store::open(&path).unwrap();
        assert_eq!(*store.switched_off(), [port, tablet.clone()]);
        store.remember_switch(Switch::Port(3), None).unwrap();
        store.remember_switch(Switch::Lights, None).unwrap();
        assert_eq!(*store.switched_off(), [tablet]);
        assert_eq!(*Store::open(&path).unwrap().switched_off(), *store.switched_off());
    }

    #[test]
    fn the_file_is_set_up_for_an_sd_card() {
        let dir = tempfile::tempdir().unwrap();
        let s = Store::open(&dir.path().join("h.db")).unwrap();
        let c = s.conn();
        let text = |q: &str| c.query_row(q, [], |r| r.get::<_, String>(0)).unwrap();
        let number = |q: &str| c.query_row(q, [], |r| r.get::<_, i64>(0)).unwrap();
        assert_eq!(text("PRAGMA journal_mode"), "wal");
        assert_eq!(number("PRAGMA synchronous"), 1);
        assert_eq!(number("PRAGMA busy_timeout"), 5000);
        assert_eq!(number("PRAGMA wal_autocheckpoint"), 1000);
        assert_eq!(version(&c), MIGRATIONS.len() as i64);
    }
}
