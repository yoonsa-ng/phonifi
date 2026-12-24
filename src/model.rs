//! The types every part of Phoniquiti shares.
//!
//! Two layers:
//! - `RouterPoll` and friends: what one poll of the router said, straight
//!   from the parsers. Missing data is `None` or an empty list, never a guess.
//! - `Snapshot` and friends: what the API serves. `docs/api.md` describes it.
//!
//! Times are Unix seconds, UTC. MAC addresses are lower case with colons.
//! Rates are Mbit/s in the API and kbit/s in a poll.

use serde::{Deserialize, Serialize};
use std::fmt;
use std::str::FromStr;

/// Unix seconds, UTC.
pub type Ts = i64;

/// A MAC address, always `aa:bb:cc:dd:ee:ff` in lower case.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Mac(pub [u8; 6]);

impl Mac {
    /// Set by a device that made its address up, as phones do per network.
    pub fn is_private(&self) -> bool {
        self.0[0] & 0x02 != 0
    }

    /// Whether two addresses belong to the same Orbi unit. A unit's radios
    /// share its middle four bytes; the first byte gains the private bit and
    /// the last one counts up.
    pub fn same_unit(&self, other: &Mac) -> bool {
        self.0[1..5] == other.0[1..5] && self.0[5].abs_diff(other.0[5]) < 16
    }
}

impl fmt::Display for Mac {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let b = self.0;
        write!(f, "{:02x}:{:02x}:{:02x}:{:02x}:{:02x}:{:02x}", b[0], b[1], b[2], b[3], b[4], b[5])
    }
}

impl fmt::Debug for Mac {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
#[error("not a MAC address")]
pub struct BadMac;

impl FromStr for Mac {
    type Err = BadMac;
    fn from_str(s: &str) -> Result<Self, BadMac> {
        let mut out = [0u8; 6];
        let mut n = 0;
        for part in s.trim().split(':') {
            if n == 6 || part.len() != 2 || !part.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err(BadMac);
            }
            out[n] = u8::from_str_radix(part, 16).map_err(|_| BadMac)?;
            n += 1;
        }
        if n == 6 {
            Ok(Mac(out))
        } else {
            Err(BadMac)
        }
    }
}

impl Serialize for Mac {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Mac {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        String::deserialize(d)?.parse().map_err(serde::de::Error::custom)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Band {
    #[serde(rename = "2.4")]
    G24,
    #[serde(rename = "5")]
    G5,
}

// ---------------------------------------------------------------------------
// What one poll said
// ---------------------------------------------------------------------------

/// One parsed poll. `Default` is "the router said nothing".
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RouterPoll {
    pub system: SystemInfo,
    /// The router has a default route, so it believes it is online.
    pub internet: Option<bool>,
    pub radios: Vec<Radio>,
    pub stations: Vec<Station>,
    pub satellites: Vec<SatelliteReport>,
    /// Devices connected to satellites, wired or wireless.
    pub satellite_clients: Vec<SatelliteClient>,
    /// The router's own device list: best names and models, but it is only
    /// refreshed about every 15 minutes.
    pub devices: Vec<DeviceReport>,
    /// DHCP leases: a name for a device that joined a moment ago.
    pub leases: Vec<Lease>,
    /// Drops and returns of satellites, from the router's log, oldest first.
    pub link_events: Vec<LinkEvent>,
    /// The poll reached its end marker. A cut-off poll is still used, but a
    /// device missing from it has not necessarily left.
    pub complete: bool,
    /// Sections that could not be read, for the log and the status page.
    pub problems: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct SystemInfo {
    pub uptime_s: Option<u64>,
    pub load1: Option<f32>,
    /// Ticks since boot from `/proc/stat`; CPU use needs two polls.
    pub cpu_busy_ticks: Option<u64>,
    pub cpu_total_ticks: Option<u64>,
    pub mem_total_kb: Option<u64>,
    pub mem_used_kb: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RadioRole {
    Clients,
    Backhaul,
    Unknown,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Radio {
    /// `ath0`. Radios come and go, so never hard-code one.
    pub name: String,
    pub role: RadioRole,
    pub frequency_mhz: Option<u32>,
}

/// One entry of a radio's station list, with its traffic counters. On a
/// backhaul radio this is a satellite.
#[derive(Debug, Clone, PartialEq)]
pub struct Station {
    pub radio: String,
    pub mac: Mac,
    pub channel: Option<u16>,
    pub rssi_dbm: Option<i32>,
    pub snr_db: Option<i32>,
    pub streams_tx: Option<u8>,
    pub streams_rx: Option<u8>,
    pub width_mhz: Option<u16>,
    /// `11AXA_HE80`, without the driver's prefix.
    pub mode: Option<String>,
    pub connected_s: Option<u64>,
    /// Seconds since it was last heard. A device that moved to a satellite
    /// can stay listed here for hours, idle.
    pub idle_s: Option<u64>,
    /// Router to device. A single reading is unreliable: it often shows
    /// 48000 or less on a fast link. See `poll::RateWindow`.
    pub tx_kbps: Option<u32>,
    pub rx_kbps: Option<u32>,
    /// Router to device, since it connected.
    pub tx_bytes: Option<u64>,
    pub rx_bytes: Option<u64>,
}

/// The router's own record of one satellite.
#[derive(Debug, Clone, PartialEq)]
pub struct SatelliteReport {
    pub mac: Mac,
    pub ip: Option<String>,
    pub model: Option<String>,
    pub firmware: Option<String>,
    /// The router's status number: 0 is disconnected.
    pub status: Option<u8>,
    /// The router pinged the satellite during this poll.
    pub ping_ok: Option<bool>,
    pub ping_ms: Option<f32>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SatelliteClient {
    pub satellite: Mac,
    pub mac: Mac,
    pub ip: Option<String>,
    pub link: Link,
    pub band: Option<Band>,
    pub wired_port: Option<u8>,
    /// The satellite's own 0-100 score. It is not dBm.
    pub signal_score: Option<u8>,
    pub connected_s: Option<u64>,
    pub tx_mbps: Option<u32>,
    pub rx_mbps: Option<u32>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct DeviceReport {
    pub mac: Mac,
    pub ip: Option<String>,
    pub name: Option<String>,
    pub link: Option<Link>,
    pub band: Option<Band>,
    /// The Orbi unit it is connected to. The router's own MAC or a satellite's.
    pub unit: Option<Mac>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Lease {
    pub mac: Mac,
    pub ip: String,
    pub name: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkEventKind {
    Lost,
    Returned,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LinkEvent {
    pub at: Ts,
    pub satellite: Mac,
    pub kind: LinkEventKind,
}

// ---------------------------------------------------------------------------
// What the API serves
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Link {
    Wifi,
    Wired,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SatState {
    Up,
    /// Some checks fail and some pass.
    Degraded,
    /// The radio link is there but nothing answers behind it.
    Hung,
    Down,
    /// The router itself is unreachable. Never counted as an outage.
    Unknown,
}

impl SatState {
    /// The devices behind the satellite are cut off.
    pub fn is_dark(self) -> bool {
        matches!(self, SatState::Hung | SatState::Down)
    }
    pub fn as_str(self) -> &'static str {
        match self {
            SatState::Up => "up",
            SatState::Degraded => "degraded",
            SatState::Hung => "hung",
            SatState::Down => "down",
            SatState::Unknown => "unknown",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Check {
    /// The router lists the satellite's link.
    Backhaul,
    /// The satellite answers the router's ping.
    Ping,
    /// The configured device behind it answers the Pi.
    Canary,
}

/// `GET /api/state`
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Snapshot {
    pub version: &'static str,
    pub demo: bool,
    pub freshness: Freshness,
    pub router: RouterView,
    pub satellites: Vec<SatelliteView>,
    pub clients: Vec<ClientView>,
}

/// Filled in again on every request, so a stuck poller cannot look live.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Freshness {
    /// Server time of this answer.
    pub now: Ts,
    /// Last good poll. `None` before the first one.
    pub last_good_poll: Option<Ts>,
    pub age_s: Option<i64>,
    /// No good poll for `stale_after_s`: show everything greyed out.
    pub stale: bool,
    pub stale_after_s: i64,
    /// Why the last attempt failed, in words a person can act on.
    pub error: Option<String>,
    /// Sections of the last poll that could not be read.
    pub problems: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct RouterView {
    pub reachable: bool,
    pub internet: Option<bool>,
    pub uptime_s: Option<u64>,
    pub load1: Option<f32>,
    pub cpu_pct: Option<f32>,
    pub mem_pct: Option<f32>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SatelliteView {
    pub mac: Mac,
    pub name: String,
    pub ip: Option<String>,
    pub model: Option<String>,
    pub firmware: Option<String>,
    pub state: SatState,
    /// When it entered this state, as far as Phoniquiti saw.
    pub since: Option<Ts>,
    pub failing: Vec<Check>,
    pub ping_ms: Option<f32>,
    /// `None` while the link is gone.
    pub backhaul: Option<BackhaulView>,
    pub client_count: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct BackhaulView {
    /// Router to satellite. Highest reading of the last minute.
    pub tx_mbps: Option<u32>,
    pub rx_mbps: Option<u32>,
    /// The most this link could negotiate with its streams and width.
    pub ceiling_mbps: Option<u32>,
    pub rssi_dbm: Option<i32>,
    pub snr_db: Option<i32>,
    pub channel: Option<u16>,
    pub width_mhz: Option<u16>,
    pub streams_tx: Option<u8>,
    pub streams_rx: Option<u8>,
    pub connected_s: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum NameSource {
    /// Typed on the page.
    Owner,
    /// The owner's alias file.
    Alias,
    /// The router's device list.
    Router,
    Dhcp,
    /// What it calls itself when asked.
    Announced,
    /// Nothing better than the address.
    Mac,
}

/// What a device is. `src/web/kinds.js` has the words and drawings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Phone,
    Tablet,
    Watch,
    Laptop,
    Desktop,
    /// It computes, but its form is unknown.
    Computer,
    Server,
    Storage,
    Tv,
    /// A screen that listens, for a shelf or a wall.
    Display,
    Speaker,
    Streamer,
    Console,
    Camera,
    Doorbell,
    Printer,
    #[serde(rename = "3d_printer")]
    Printer3d,
    Vacuum,
    Light,
    Plug,
    Thermostat,
    Appliance,
    Hub,
    SmartHome,
    Network,
}

impl Kind {
    pub const ALL: [Kind; 25] = {
        use Kind::*;
        [
            Phone, Tablet, Watch, Laptop, Desktop, Computer, Server, Storage, Tv, Display, Speaker, Streamer, Console,
            Camera, Doorbell, Printer, Printer3d, Vacuum, Light, Plug, Thermostat, Appliance, Hub, SmartHome, Network,
        ]
    };
}

/// How Phoniquiti knows what a device is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum KindSource {
    /// Picked on the page.
    Owner,
    /// The device says so when asked.
    Announced,
    /// Its name says so.
    Name,
    /// This maker's things are all of that kind.
    Maker,
}

/// What the owner says about a device, on the page.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Label {
    pub name: Option<String>,
    pub kind: Option<Kind>,
}

/// What Phoniquiti says about a device by itself: what comes back when the
/// owner takes a label off.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Automatic {
    pub name: String,
    pub name_source: NameSource,
    pub kind: Option<Kind>,
    pub kind_source: Option<KindSource>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ClientView {
    pub mac: Mac,
    pub name: String,
    pub name_source: NameSource,
    pub kind: Option<Kind>,
    pub kind_source: Option<KindSource>,
    pub automatic: Automatic,
    /// What the device calls itself towards the router.
    pub hostname: Option<String>,
    /// What it calls itself when asked, often set in the maker's app.
    pub announced_name: Option<String>,
    /// As it says itself.
    pub model: Option<String>,
    /// Who made the device, or at least its network part.
    pub maker: Option<String>,
    pub ip: Option<String>,
    /// `None`: connected to the router. Otherwise the satellite's MAC.
    pub satellite: Option<Mac>,
    pub link: Link,
    pub band: Option<Band>,
    /// Router or satellite to device.
    pub tx_mbps: Option<u32>,
    pub rx_mbps: Option<u32>,
    /// Only for Wi-Fi devices on the router.
    pub signal_dbm: Option<i32>,
    /// Only for Wi-Fi devices on a satellite, 0-100.
    pub signal_score: Option<u8>,
    pub connected_s: Option<u64>,
    /// Only for Wi-Fi devices on the router, since they connected.
    pub tx_bytes: Option<u64>,
    pub rx_bytes: Option<u64>,
    /// Not seen before and not acknowledged yet.
    pub is_new: bool,
    /// Uses a made-up address, so "new" may just be an old phone.
    pub private_mac: bool,
    pub first_seen: Option<Ts>,
}

impl ClientView {
    /// A device of which nothing else is known yet.
    pub fn new(mac: Mac, name: String, name_source: NameSource, link: Link) -> Self {
        ClientView {
            mac,
            name: name.clone(),
            name_source,
            kind: None,
            kind_source: None,
            automatic: Automatic { name, name_source, kind: None, kind_source: None },
            hostname: None,
            announced_name: None,
            model: None,
            maker: None,
            ip: None,
            satellite: None,
            link,
            band: None,
            tx_mbps: None,
            rx_mbps: None,
            signal_dbm: None,
            signal_score: None,
            connected_s: None,
            tx_bytes: None,
            rx_bytes: None,
            is_new: false,
            private_mac: mac.is_private(),
            first_seen: None,
        }
    }
}

/// The order of every list of devices.
pub fn sort_clients(clients: &mut [ClientView]) {
    clients.sort_by_cached_key(|c| (c.name.to_lowercase(), c.mac));
}

// ---------------------------------------------------------------------------
// History
// ---------------------------------------------------------------------------

/// One minute of one satellite's link. A rate reading here has already been
/// through `poll::RateWindow`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct BackhaulMinute {
    /// Start of the minute.
    pub ts: Ts,
    #[serde(skip)]
    pub satellite: Mac,
    /// The worst state seen in the minute.
    pub state: SatState,
    pub tx_mbps: Option<MinAvgMax>,
    pub rx_mbps: Option<MinAvgMax>,
    pub rssi_dbm: Option<MinAvgMax>,
    pub snr_db: Option<MinAvgMax>,
    /// Good polls in the minute.
    pub samples: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct MinAvgMax {
    pub min: f32,
    pub avg: f32,
    pub max: f32,
}

/// One stretch of a satellite being dark (`SatState::is_dark`).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Outage {
    /// 0 until the store has saved it.
    pub id: i64,
    pub satellite: Mac,
    /// `Hung` or `Down`: the worst it got.
    pub kind: SatState,
    pub started_at: Ts,
    /// `None` while it lasts.
    pub ended_at: Option<Ts>,
    /// Drops within two minutes of the return. The router reconfigures its
    /// radios then, so they belong to the same outage.
    pub aftershocks: u32,
    /// Seconds dark, aftershocks included.
    pub dark_s: i64,
    /// The owner asked for the reboot that caused it.
    pub requested: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EventKind {
    /// A device joined; `is_new` devices get `NewDevice` instead.
    Joined,
    Left,
    /// Moved between the router and a satellite.
    Moved,
    NewDevice,
    SatelliteState,
    RouterUnreachable,
    RouterBack,
}

/// One line of the event log.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Event {
    pub at: Ts,
    pub kind: EventKind,
    pub mac: Option<Mac>,
    /// Plain words, ready to show.
    pub text: String,
}

/// One run of the speed test, or the reason it did not run.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SpeedTest {
    /// 0 until the store has saved it.
    pub id: i64,
    pub at: Ts,
    pub satellite: Option<Mac>,
    /// What got through, from the Phoniquiti machine to the device behind the
    /// satellite. `None` if the test did not finish.
    pub mbps: Option<f32>,
    pub retransmits: Option<u32>,
    pub seconds: Option<f32>,
    /// `backhaul.tx_mbps` at that moment, to compare with.
    pub negotiated_mbps: Option<u32>,
    /// Why there is no result, in a sentence for the owner.
    pub skipped: Option<String>,
    /// Somebody pressed the button, as opposed to the schedule.
    pub requested: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActionKind {
    /// Drops a Wi-Fi device from the router. It may rejoin at once.
    Disconnect,
    RebootSatellite,
    RebootRouter,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActionOutcome {
    /// The router took the request; a reboot is still being waited for.
    Sent,
    /// The device was dropped, or the unit went away and came back.
    Done,
    /// A reboot was sent, but the unit never went away, or never came back.
    NoResponse,
    /// The router did not take the request.
    Failed,
}

/// Something the owner told the network to do.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Action {
    /// 0 until the store has saved it.
    pub id: i64,
    pub at: Ts,
    pub kind: ActionKind,
    /// `None` for the router.
    pub mac: Option<Mac>,
    /// Its name at the time.
    pub name: String,
    pub outcome: ActionOutcome,
    /// More about the outcome, in a sentence for the owner.
    pub detail: Option<String>,
    pub finished_at: Option<Ts>,
    /// A reboot that brought back a satellite which was hung or down: nobody
    /// had to walk to it.
    pub walk_saved: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct ActionCounts {
    pub satellite_reboots: u32,
    pub router_reboots: u32,
    pub disconnects: u32,
    pub walks_saved: u32,
}

/// What the store remembers about a device.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeviceMemory {
    pub first_seen: Ts,
    pub is_new: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mac_reads_either_case_and_prints_lower() {
        let m: Mac = "00:00:5E:00:53:AF".parse().unwrap();
        assert_eq!(m.to_string(), "00:00:5e:00:53:af");
        for bad in
            ["", "00:00:5e:00:53", "00:00:5e:00:53:af:00", "0:00:5e:00:53:af", "zz:00:5e:00:53:af", "+1:00:5e:00:53:af"]
        {
            assert!(bad.parse::<Mac>().is_err(), "{bad}");
        }
    }

    #[test]
    fn a_satellites_radio_matches_its_unit() {
        let unit: Mac = "00:00:5e:00:53:10".parse().unwrap();
        let radio: Mac = "06:00:5e:00:53:13".parse().unwrap();
        let other: Mac = "06:00:5e:00:53:43".parse().unwrap();
        assert!(unit.same_unit(&radio) && !unit.same_unit(&other));
        assert!(radio.is_private() && !unit.is_private());
    }
}
