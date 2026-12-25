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

/// "2.4 GHz"
impl fmt::Display for Band {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(if *self == Band::G24 { "2.4 GHz" } else { "5 GHz" })
    }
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
    /// The router's own jacks. Empty if its script is from before 0.0.0.6.
    pub ports: Vec<PortReport>,
    /// Which jack the router hears a device through.
    pub jacks: Vec<(Mac, u8)>,
    /// How busy the air is, for each of the router's Wi-Fi chips.
    pub air: Vec<AirReport>,
    /// The channels that a chip can be told to use: only those for devices,
    /// and nothing at all if the script is from before 0.0.0.13.
    pub channels: Vec<(String, Vec<u16>)>,
    /// `None`: its script is too old to switch anything.
    pub switches: Option<Switches>,
    /// The poll reached its end marker. A cut-off poll is still used, but a
    /// device missing from it has not necessarily left.
    pub complete: bool,
    /// Sections that could not be read, for the log and the status page.
    pub problems: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct SystemInfo {
    pub uptime_s: Option<u64>,
    /// The uptime with its fraction: the clock for the traffic counters.
    pub clock_s: Option<f64>,
    /// The hottest place on the router's chip.
    pub temperature_c: Option<f32>,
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
    /// `wifi0`: the part of the hardware it runs on. Two radios can share one,
    /// and then they share its channel.
    pub chip: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PortReport {
    /// As printed on the case.
    pub port: u8,
    /// It leads to the internet.
    pub internet: bool,
    /// `None`: no cable, or nothing at its other end.
    pub link_mbps: Option<u32>,
    /// Into the router, and out of it, since it started.
    pub rx_bytes: u64,
    pub tx_bytes: u64,
}

/// What is switched off, as the router has it. A restart ends all of it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Switches {
    /// `None`: nobody has used them since the router started, so they are on.
    pub lights: Option<bool>,
    pub ports_off: Vec<u8>,
    /// Devices that are kept out. `None`: the router could not say.
    pub blocked: Option<Vec<Mac>>,
}

/// Percent of the time that a chip's channel is in use.
#[derive(Debug, Clone, PartialEq)]
pub struct AirReport {
    pub chip: String,
    /// By the router and its own devices.
    pub own_pct: Option<f32>,
    /// By other networks, and whatever else sends there.
    pub others_pct: Option<f32>,
    /// Networks of other people heard on the channel.
    pub networks: Option<u32>,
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
    /// `None` if this is not checked, or no check has ended yet.
    pub internet: Option<InternetView>,
    pub satellites: Vec<SatelliteView>,
    pub clients: Vec<ClientView>,
    /// Devices the owner keeps an eye on that are not connected now.
    pub missing: Vec<Missing>,
}

/// A watched device that is gone.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Missing {
    pub mac: Mac,
    pub name: String,
    pub since: Ts,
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
    pub temperature_c: Option<f32>,
    /// It has been at 90 °C or more, and has not cooled down since.
    pub hot: bool,
    /// What went through the internet jack since the poll before.
    pub down_mbps: Option<f32>,
    pub up_mbps: Option<f32>,
    /// Empty if the router's script is too old to report them.
    pub ports: Vec<PortView>,
    pub radios: Vec<RadioView>,
    /// `None`: nobody has switched them since the router started.
    pub lights: Option<bool>,
    /// Jacks that are switched off. `None`: there was no poll yet, or the
    /// router's script is too old to switch anything.
    pub ports_off: Option<Vec<u8>>,
    /// As the router said. The page gets `blocked`.
    #[serde(skip)]
    pub kept_out: Option<Vec<Mac>>,
    /// The owner's wishes. Filled in again on every request, like `blocked`.
    pub wanted_off: WantedOff,
    pub blocked: Vec<Blocked>,
}

/// What the owner wants switched off, whether or not it is.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct WantedOff {
    pub lights: bool,
    pub ports: Vec<u8>,
}

/// A device that is kept out, or should be.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Blocked {
    pub mac: Mac,
    pub name: String,
    /// `None`: Phoniquiti does not know who blocked it, or when.
    pub since: Option<Ts>,
    /// The owner wants it, so it is done again after a restart of the router.
    pub wanted: bool,
    /// Whether the router keeps it out now. `None`: it cannot say.
    pub in_place: Option<bool>,
    /// Some satellite or radio still lists it.
    pub connected: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PortView {
    /// As printed on the case.
    pub port: u8,
    pub internet: bool,
    /// `None`: no cable, or nothing at its other end.
    pub link_mbps: Option<u32>,
    /// Out of the router and into it, since the poll before.
    pub to_mbps: Option<f32>,
    pub from_mbps: Option<f32>,
}

/// One of the router's Wi-Fi chips. All that it does shares one channel.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RadioView {
    /// `wifi0`
    pub chip: String,
    pub band: Option<Band>,
    pub channel: Option<u16>,
    /// What the router's script can move it to, lowest first. `None`: it
    /// cannot, or must not.
    pub channels: Option<Vec<u16>>,
    pub for_devices: bool,
    pub for_satellites: bool,
    /// Percent of the time that the channel is in use, by this network and by
    /// everybody else. `None` if the router's script is too old.
    pub own_pct: Option<f32>,
    pub others_pct: Option<f32>,
    /// Other people's networks on the same channel.
    pub networks: Option<u32>,
    /// Devices on it now, satellites not included.
    pub client_count: usize,
}

/// Whether the internet answers, as this computer sees it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct InternetView {
    pub answers: bool,
    /// How long the last answer took.
    pub ms: Option<f32>,
    /// When it came or went, as far as Phoniquiti saw.
    pub since: Option<Ts>,
    /// Why it is out. `None` while it answers.
    pub fault: Option<Fault>,
}

/// Where the way to the internet is broken.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Fault {
    /// The router itself did not answer.
    Router,
    /// Nothing is plugged into the router's internet jack, or the modem is
    /// off.
    Cable,
    /// All is well up to the router's internet jack.
    Provider,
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
    /// Whose it is, in the owner's words.
    pub owner: Option<String>,
    /// Its absence is worth a warning.
    pub watched: bool,
}

/// What to change about a label. The outer `None` leaves a part as it is, the
/// inner one takes it off.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LabelChange {
    pub name: Option<Option<String>>,
    pub kind: Option<Option<Kind>>,
    pub owner: Option<Option<String>>,
    pub watched: Option<bool>,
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
    /// Whose it is, and whether its absence is worth a warning: the owner's
    /// words, never a guess.
    pub owner: Option<String>,
    pub watched: bool,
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
    /// Since when it has been here without a break. This is what Phoniquiti
    /// saw, not what the router says: that is `connected_s`.
    pub here: Option<Here>,
    /// The jack its cable is in, as printed on the case of its unit. Several
    /// devices can share one through a switch.
    pub port: Option<u8>,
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
    /// What goes to the device and comes from it now, since the poll before.
    /// Counted by the router's Wi-Fi, or by its jack if this device is alone
    /// on it. Satellites do not say.
    pub to_mbps: Option<f32>,
    pub from_mbps: Option<f32>,
    /// Not seen before and not acknowledged yet.
    pub is_new: bool,
    /// The router lets nothing through for it. A satellite can still list it.
    pub blocked: bool,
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
            owner: None,
            watched: false,
            hostname: None,
            announced_name: None,
            model: None,
            maker: None,
            ip: None,
            satellite: None,
            link,
            band: None,
            here: None,
            port: None,
            tx_mbps: None,
            rx_mbps: None,
            signal_dbm: None,
            signal_score: None,
            connected_s: None,
            tx_bytes: None,
            rx_bytes: None,
            to_mbps: None,
            from_mbps: None,
            is_new: false,
            blocked: false,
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
    /// The router started again, by itself or because somebody asked.
    RouterRestarted,
    RouterHot,
    RouterCooled,
    InternetOut,
    InternetBack,
    /// Somebody pressed a button on the page.
    Action,
    /// The router took a new Wi-Fi channel because somebody pressed Apply.
    ChannelChanged,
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

/// One minute of asking whether the internet answers.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct InternetMinute {
    pub ts: Ts,
    /// Checks, and how many of them got no answer.
    pub tries: u32,
    pub failed: u32,
    /// How long the answers took.
    pub ms: Option<MinAvgMax>,
}

/// A time without internet.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct InternetOutage {
    /// 0 until the store has saved it.
    pub id: i64,
    pub started_at: Ts,
    /// `None` while it lasts.
    pub ended_at: Option<Ts>,
    pub fault: Fault,
}

/// One minute of the router itself.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RouterMinute {
    pub ts: Ts,
    /// Through the internet jack, Mbit/s.
    pub down: Option<MinAvgMax>,
    pub up: Option<MinAvgMax>,
    pub temperature_c: Option<f32>,
    pub air: Vec<AirMinute>,
}

/// One minute of one chip's channel, in percent of the time.
#[derive(Debug, Clone, PartialEq)]
pub struct AirMinute {
    pub chip: String,
    pub own: MinAvgMax,
    pub others: MinAvgMax,
}

/// Five minutes of one device. No slot means that it was not connected, or
/// that nobody watched: then no other device has one either.
#[derive(Debug, Clone, PartialEq)]
pub struct DeviceSlot {
    pub ts: Ts,
    pub mac: Mac,
    /// Where it was last in this time. `None`: on the router.
    pub satellite: Option<Mac>,
    /// How, at that last place. `None`: saved before 0.0.0.8.
    pub link: Option<Link>,
    pub band: Option<Band>,
    pub port: Option<u8>,
    /// dBm on the router, a score from 0 to 100 on a satellite, none on a
    /// cable. Only readings from that last place count.
    pub signal: Option<MinAvgMax>,
    /// To the device, and from it. As `ClientView::to_mbps`: only on the
    /// router itself.
    pub tx_bytes: Option<u64>,
    pub rx_bytes: Option<u64>,
}

/// How long Phoniquiti has seen a device without a break.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Here {
    pub since: Ts,
    /// Phoniquiti saw it come. Otherwise it was there before Phoniquiti began
    /// to look, so it may have been here for longer.
    pub witnessed: bool,
}

/// A device Phoniquiti has seen, connected or not.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct KnownDevice {
    pub mac: Mac,
    /// The owner's name for it, or the last one Phoniquiti had.
    pub name: Option<String>,
    pub kind: Option<Kind>,
    pub owner: Option<String>,
    pub watched: bool,
    pub first_seen: Ts,
    /// To within ten minutes.
    pub last_seen: Ts,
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

/// One run of the internet speed test, or the reason there is no result.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct InternetSpeed {
    /// 0 until the store has saved it.
    pub id: i64,
    pub at: Ts,
    pub down_mbps: Option<f32>,
    pub up_mbps: Option<f32>,
    /// To the server and back while the line was quiet.
    pub ms: Option<f32>,
    /// What the test itself used up, both ways.
    pub bytes: Option<u64>,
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
    LightsOff,
    LightsOn,
    PortOff,
    PortOn,
    /// Keeps a device out until `Unblock`.
    Block,
    Unblock,
    /// Moves one band of the router's Wi-Fi to another channel.
    Channel,
}

impl ActionKind {
    /// Takes minutes, and shows only in what comes after it.
    pub fn is_reboot(self) -> bool {
        matches!(self, ActionKind::RebootSatellite | ActionKind::RebootRouter)
    }
}

/// One band of the router's own Wi-Fi goes from one channel to another.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Move {
    pub band: Band,
    pub from: u16,
    pub to: u16,
}

/// "2.4 GHz from channel 6 to channel 11"
impl fmt::Display for Move {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} from channel {} to channel {}", self.band, self.from, self.to)
    }
}

/// Something that can be switched off. A device that is off is blocked.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Switch {
    /// The router's own.
    Lights,
    /// As printed on the case.
    Port(u8),
    Device(Mac),
}

/// As the store writes it.
impl fmt::Display for Switch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Switch::Lights => f.write_str("lights"),
            Switch::Port(n) => write!(f, "port {n}"),
            Switch::Device(mac) => write!(f, "{mac}"),
        }
    }
}

impl FromStr for Switch {
    type Err = BadMac;
    fn from_str(s: &str) -> Result<Self, BadMac> {
        match s.strip_prefix("port ") {
            Some(n) => n.parse().map(Switch::Port).map_err(|_| BadMac),
            None if s == "lights" => Ok(Switch::Lights),
            None => s.parse().map(Switch::Device),
        }
    }
}

/// What the owner switched off. The router forgets it when it restarts, so
/// this is where it is remembered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SwitchedOff {
    pub what: Switch,
    /// The device's name at that time.
    pub name: Option<String>,
    pub since: Ts,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActionOutcome {
    /// The router took the request; a reboot is still being waited for.
    Sent,
    /// It was done, or the unit went away and came back.
    Done,
    /// A reboot was sent, but the unit never went away, or never came back. Of
    /// everything else: no answer came.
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
    /// `None` for the router, its lights and its ports.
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

    #[test]
    fn switches_are_written_and_read() {
        let device = Switch::Device("02:00:5e:00:53:31".parse().unwrap());
        for (switch, text) in [(Switch::Lights, "lights"), (Switch::Port(3), "port 3"), (device, "02:00:5e:00:53:31")] {
            assert_eq!((switch.to_string().as_str(), text.parse()), (text, Ok(switch)));
        }
        for bad in ["", "light", "port", "port ", "port x", "port 300", "02:00"] {
            assert!(bad.parse::<Switch>().is_err(), "{bad}");
        }
    }
}
