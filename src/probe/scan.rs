//! Which Wi-Fi networks this computer hears, from `iw dev <card> scan`.
//!
//! The text comes from strangers' radios. `iw` writes the names of networks
//! with everything odd as `\x..`, but not the names of devices, which may hold
//! a line break. So a stranger can make up a network here; but that they can
//! do with any radio as well.

use crate::model::Mac;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::{ErrorKind, Read};
use std::process::{Command, Stdio};
use std::time::Duration;

/// A network takes about 5 kB of text.
const MAX_TEXT: u64 = 8 << 20;
/// More than this nobody hears anywhere. The quietest are left out.
pub const MAX_NETWORKS: usize = 300;
/// On each channel the card listens for a moment only, and misses some. The
/// system remembers what it heard for half a minute, so the last scan also
/// tells what those before it found.
const PASSES: u32 = 2;
/// The card may be scanning for somebody else already.
const TRIES: u32 = 5;
const TRY_AGAIN_AFTER: Duration = Duration::from_secs(2);
/// A name is 32 bytes on the air.
const MAX_NAME: usize = 32;

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Ask {
    pub interface: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Scan {
    /// The network this computer is on, over the same card.
    pub on: Option<String>,
    /// The loudest first.
    pub networks: Vec<Network>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Network {
    pub bssid: Mac,
    /// `None`: it does not say its name.
    pub name: Option<String>,
    /// Its main channel.
    pub mhz: u32,
    pub width_mhz: u32,
    /// The middle of all it covers.
    pub middle_mhz: u32,
    pub signal_dbm: i32,
    pub security: Security,
    /// What it says of itself: how many devices it has, and for how much of
    /// the time it finds its channel in use.
    pub stations: Option<u32>,
    pub busy_pct: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Security {
    #[serde(rename = "None")]
    Open,
    /// No password, but encrypted all the same.
    #[serde(rename = "No password")]
    Owe,
    #[serde(rename = "WEP (unsafe)")]
    Wep,
    #[serde(rename = "WPA (old)")]
    Wpa,
    #[serde(rename = "WPA2")]
    Wpa2,
    #[serde(rename = "WPA2 and WPA3")]
    Wpa2Wpa3,
    #[serde(rename = "WPA3")]
    Wpa3,
    /// Everybody has their own password.
    #[serde(rename = "Company login")]
    Enterprise,
    #[serde(rename = "Not known")]
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Trouble {
    /// `iw` is missing.
    NoProgram,
    NoInterface,
    TurnedOff,
    NotAllowed,
    Busy,
    Failed,
}

pub fn look(ask: Ask) -> Result<Scan, Trouble> {
    if !is_interface(&ask.interface) {
        return Err(Trouble::NoInterface);
    }
    let mut text = String::new();
    let mut tries = 0;
    for _ in 0..PASSES {
        text = loop {
            match iw(&ask.interface, "scan") {
                Err(Trouble::Busy) if tries < TRIES => {
                    tries += 1;
                    std::thread::sleep(TRY_AGAIN_AFTER);
                }
                other => break other?,
            }
        };
    }
    // Not being on any network is no trouble.
    let on = iw(&ask.interface, "link").ok().and_then(|text| read_link(&text));
    Ok(Scan { on, networks: read(&text) })
}

/// A name as the system gives them: it goes into a command.
pub fn is_interface(name: &str) -> bool {
    let fine = |b: u8| b.is_ascii_alphanumeric() || b"_-.".contains(&b);
    (1..=15).contains(&name.len()) && name.bytes().all(fine) && !name.starts_with(['-', '.'])
}

fn iw(interface: &str, what: &str) -> Result<String, Trouble> {
    let mut command = Command::new("iw");
    command.args(["dev", interface, what]).env("LC_ALL", "C");
    let spawned = command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn();
    let mut child = spawned.map_err(|e| {
        eprintln!("cannot run iw: {e}");
        if e.kind() == ErrorKind::NotFound {
            Trouble::NoProgram
        } else {
            Trouble::Failed
        }
    })?;
    let (mut text, mut complaint) = (Vec::new(), String::new());
    // Its complaint is one line, which fits the pipe until it is read.
    let read = child.stdout.take().map(|out| out.take(MAX_TEXT).read_to_end(&mut text));
    if let Some(e) = child.stderr.take() {
        let _ = e.take(1000).read_to_string(&mut complaint);
    }
    let status = child.wait();
    if status.is_ok_and(|s| s.success()) && matches!(read, Some(Ok(_))) {
        return Ok(String::from_utf8_lossy(&text).into_owned());
    }
    eprintln!("iw {what}: {}", complaint.trim());
    Err(judge(&complaint))
}

/// `command failed: Device or resource busy (-16)`
fn judge(complaint: &str) -> Trouble {
    let number = complaint.rsplit_once("(-").and_then(|(_, n)| n.split(')').next());
    match number {
        Some("1" | "13") => Trouble::NotAllowed,
        Some("16") => Trouble::Busy,
        Some("19") => Trouble::NoInterface,
        Some("100" | "132") => Trouble::TurnedOff,
        _ => Trouble::Failed,
    }
}

/// The name behind `SSID: ` in what `iw dev <card> link` says.
fn read_link(text: &str) -> Option<String> {
    text.lines().find_map(|l| l.strip_prefix("\tSSID: ")).and_then(name)
}

// ---------------------------------------------------------------------------
// The scan
// ---------------------------------------------------------------------------

/// What one network's part of the text says, before it is put together.
#[derive(Default)]
struct Seen {
    name: Option<String>,
    mhz: Option<u32>,
    dbm: Option<f32>,
    private: bool,
    wpa: bool,
    rsn: bool,
    /// The words behind the suites of WPA2 and later.
    suites: String,
    /// The second 20 MHz lie above or below.
    second: Option<i32>,
    vht_width: Option<u32>,
    middles: [Option<u32>; 2],
    stations: Option<u32>,
    busy: Option<u32>,
}

/// Networks that say too little about themselves are left out.
pub fn read(text: &str) -> Vec<Network> {
    let mut all: HashMap<Mac, Network> = HashMap::new();
    let mut parts = text.lines().peekable();
    while let Some(line) = parts.next() {
        let Some(bssid) = line.strip_prefix("BSS ").and_then(|l| l.get(..17)?.parse::<Mac>().ok()) else { continue };
        let mut seen = Seen::default();
        // The heading that the lines further in belong to.
        let mut heading = "";
        while let Some(line) = parts.next_if(|l| !l.starts_with("BSS ")) {
            let Some(inner) = line.strip_prefix('\t') else { continue };
            if !inner.starts_with('\t') {
                heading = inner.split(':').next().unwrap_or("");
                seen.main(inner);
            }
            seen.detail(heading, inner);
        }
        // Heard twice, for example on two channels: the louder one counts.
        if let Some(n) = seen.network(bssid) {
            match all.get(&bssid) {
                Some(other) if other.signal_dbm >= n.signal_dbm => {}
                _ => drop(all.insert(bssid, n)),
            }
        }
    }
    let mut all: Vec<Network> = all.into_values().collect();
    all.sort_by_key(|n| (-n.signal_dbm, n.bssid.0));
    all.truncate(MAX_NETWORKS);
    all
}

impl Seen {
    /// A line of the first order: `freq: 2437`. What is said first counts.
    fn main(&mut self, line: &str) {
        let Some((key, value)) = line.split_once(':') else { return };
        let value = value.strip_prefix(' ').unwrap_or(value);
        match key {
            "freq" => self.mhz = self.mhz.or_else(|| first_number(value)),
            "signal" => self.dbm = self.dbm.or_else(|| value.split_whitespace().next()?.parse().ok()),
            "SSID" => self.name = self.name.take().or_else(|| name(value)),
            "capability" => self.private |= value.split_whitespace().any(|w| w == "Privacy"),
            "WPA" => self.wpa = true,
            "RSN" => self.rsn = true,
            _ => {}
        }
    }

    /// A line further in: `\t * channel width: 1 (80 MHz)`. The first one of
    /// a group stands beside its heading.
    fn detail(&mut self, heading: &str, line: &str) {
        let Some((_, detail)) = line.split_once("* ") else { return };
        let Some((key, value)) = detail.split_once(':') else { return };
        let value = value.trim();
        // One byte on the air, and 0 for none.
        let is_channel = |n: &u32| (1..=255).contains(n);
        match (heading, key) {
            ("RSN", "Authentication suites") => self.suites = value.into(),
            ("HT operation", "secondary channel offset") => {
                self.second = match value {
                    "above" => Some(1),
                    "below" => Some(-1),
                    _ => None,
                }
            }
            ("VHT operation", "channel width") => self.vht_width = first_number(value),
            ("VHT operation", "center freq segment 1") => self.middles[0] = first_number(value).filter(is_channel),
            ("VHT operation", "center freq segment 2") => self.middles[1] = first_number(value).filter(is_channel),
            ("BSS Load", "station count") => self.stations = first_number(value),
            ("BSS Load", "channel utilisation") => {
                // Of 255.
                self.busy = first_number(value).filter(|n| *n <= 255).map(|n| (n * 100 + 127) / 255);
            }
            _ => {}
        }
    }

    fn network(self, bssid: Mac) -> Option<Network> {
        let mhz = self.mhz?;
        channel(mhz)?;
        let signal = self.dbm.filter(|s| (-120.0..=20.0).contains(s))?;
        let (width_mhz, middle_mhz) = self.span(mhz);
        Some(Network {
            bssid,
            mhz,
            width_mhz,
            middle_mhz,
            signal_dbm: signal.round() as i32,
            security: self.security(),
            stations: self.stations,
            busy_pct: self.busy,
            name: self.name,
        })
    }

    /// Width and middle, as far as they fit the main channel.
    fn span(&self, mhz: u32) -> (u32, u32) {
        let fits = |width: u32, middle: u32| middle.abs_diff(mhz) <= width / 2 - 10;
        if let (true, Some(width @ 1..=3), [Some(first), second]) = (mhz > 5000, self.vht_width, self.middles) {
            // The middle of the whole, if it is 160 MHz wide in one piece.
            let whole = match second {
                Some(second) if width == 1 && second.abs_diff(first) == 8 => Some(second),
                _ => (width == 2).then_some(first),
            };
            let middle = |channel: u32| 5000 + 5 * channel;
            for (width, channel) in [(160, whole), (80, Some(first))] {
                if let Some(middle) = channel.map(middle).filter(|m| fits(width, *m)) {
                    return (width, middle);
                }
            }
        }
        match self.second {
            Some(1) => (40, mhz + 10),
            Some(_) => (40, mhz - 10),
            None => (20, mhz),
        }
    }

    fn security(&self) -> Security {
        let suites: Vec<&str> = self.suites.split_whitespace().collect();
        let says = |word: &str| suites.iter().any(|s| s.split('/').any(|part| part == word));
        if !self.rsn {
            return match (self.wpa, self.private) {
                (true, _) => Security::Wpa,
                (false, true) => Security::Wep,
                (false, false) => Security::Open,
            };
        }
        // "IEEE 802.1X" is two words.
        if says("802.1X") {
            Security::Enterprise
        } else if says("SAE") && says("PSK") {
            Security::Wpa2Wpa3
        } else if says("SAE") {
            Security::Wpa3
        } else if says("PSK") {
            Security::Wpa2
        } else if says("OWE") {
            Security::Owe
        } else {
            Security::Unknown
        }
    }
}

fn first_number(text: &str) -> Option<u32> {
    let end = text.find(|c: char| !c.is_ascii_digit()).unwrap_or(text.len());
    text[..end].parse().ok()
}

/// Band and channel. `None`: no Wi-Fi is there.
pub fn channel(mhz: u32) -> Option<(&'static str, u32)> {
    match mhz {
        2412..=2472 if mhz % 5 == 2 => Some(("2.4", (mhz - 2407) / 5)),
        2484 => Some(("2.4", 14)),
        5160..=5895 if mhz % 5 == 0 => Some(("5", (mhz - 5000) / 5)),
        5955..=7115 if mhz % 5 == 0 => Some(("6", (mhz - 5950) / 5)),
        _ => None,
    }
}

/// A network's name as `iw` writes it, `\x..` turned back. `None`: hidden.
fn name(raw: &str) -> Option<String> {
    let mut bytes = Vec::new();
    let mut rest = raw.as_bytes();
    while let [first, tail @ ..] = rest {
        let hex = |t: &[u8]| u8::from_str_radix(std::str::from_utf8(t.strip_prefix(b"x")?.get(..2)?).ok()?, 16).ok();
        match (first, hex(tail)) {
            (b'\\', Some(byte)) => {
                bytes.push(byte);
                rest = &tail[3..];
            }
            _ => {
                bytes.push(*first);
                rest = tail;
            }
        }
    }
    clean(&String::from_utf8_lossy(&bytes))
}

/// One line that shows what it is. `None`: nothing is left.
pub fn clean(name: &str) -> Option<String> {
    let turns = |c: char| matches!(c, '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{feff}' | '\u{61c}');
    let clean: String = name.chars().filter(|c| !c.is_control() && !turns(*c)).take(MAX_NAME).collect();
    let clean = clean.trim();
    (!clean.is_empty()).then(|| clean.to_string())
}

#[cfg(test)]
#[path = "scan_tests.rs"]
mod tests;
