//! Who is in the fictional network, and what happened to it before the demo
//! began. Times are seconds relative to the demo's start.

use crate::model::{Mac, SatState};

pub const MIN: i64 = 60;
pub const HOUR: i64 = 3600;
pub const DAY: i64 = 86_400;

// ---------------------------------------------------------------------------
// Repeatable randomness
// ---------------------------------------------------------------------------

/// SplitMix64 over a seed and a number.
pub fn hash(seed: u64, n: i64) -> u64 {
    let mut z = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ (n as u64).wrapping_mul(0xd1b5_4a32_d192_ed03);
    z = z.wrapping_add(0x9e37_79b9_7f4a_7c15);
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

/// 0 to 1.
pub fn chance(seed: u64, n: i64) -> f64 {
    (hash(seed, n) >> 11) as f64 / (1u64 << 53) as f64
}

pub fn pick<T: Copy>(from: &[T], seed: u64, n: i64) -> T {
    from[(hash(seed, n) % from.len() as u64) as usize]
}

/// -1 to 1, drifting from one value to the next over `period` seconds.
pub fn noise(seed: u64, t: i64, period: i64) -> f64 {
    let (i, part) = (t.div_euclid(period), t.rem_euclid(period) as f64 / period as f64);
    let (a, b) = (chance(seed, i), chance(seed, i + 1));
    (a + (b - a) * part) * 2.0 - 1.0
}

/// What a counter shows after `secs` at about `per_s`. The wobble is always
/// slower than the growth, so the counter never runs backwards.
pub fn grow(seed: u64, secs: i64, per_s: f64) -> u64 {
    const PERIOD: i64 = 240;
    let wobble = |s| 0.45 * PERIOD as f64 * noise(seed, s, PERIOD);
    let secs = secs.max(0);
    (per_s * (secs as f64 + wobble(secs) - wobble(0))).max(0.0) as u64
}

// ---------------------------------------------------------------------------
// The Orbi units
// ---------------------------------------------------------------------------

/// `Mac::same_unit` compares only the last byte here, because every address
/// shares the ones before it. So units, their radios and the clients stay at
/// least 16 apart: router 01, Upstairs 14 (radio 17), Garage 28 (radio 2b),
/// regular clients 40-5f, the story's new phones 60-ff.
pub fn mac(first: u8, last: u8) -> Mac {
    Mac([first, 0x00, 0x5e, 0x00, 0x53, last])
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unit {
    Router,
    Upstairs,
    Garage,
}

impl Unit {
    pub const SATELLITES: [Unit; 2] = [Unit::Upstairs, Unit::Garage];

    fn last_byte(self) -> u8 {
        match self {
            Unit::Router => 0x01,
            Unit::Upstairs => 0x14,
            Unit::Garage => 0x28,
        }
    }
    pub fn mac(self) -> Mac {
        mac(0x00, self.last_byte())
    }
    /// The address a satellite uses on the backhaul.
    pub fn radio(self) -> Mac {
        mac(0x06, self.last_byte() + 3)
    }
    pub fn ip(self) -> String {
        ip(match self {
            Unit::Router => 1,
            Unit::Upstairs => 11,
            Unit::Garage => 12,
        })
    }
    pub fn name(self) -> &'static str {
        match self {
            Unit::Router => "the router",
            Unit::Upstairs => "Upstairs",
            Unit::Garage => "Garage",
        }
    }
    pub fn seed(self) -> u64 {
        self.last_byte().into()
    }
}

pub fn ip(last: u8) -> String {
    format!("192.168.50.{last}")
}

// ---------------------------------------------------------------------------
// The router's jacks and radios
// ---------------------------------------------------------------------------

/// Average bytes a second through the internet jack: in and out.
pub const INTERNET_PER_S: (f64, f64) = (2.3e6, 2.4e5);

/// A Wi-Fi chip of the router.
pub struct Chip {
    pub name: &'static str,
    /// Percent of the time the channel is in use on a quiet day, by the
    /// router and by others, and how much more it gets in the evening.
    pub own: (f64, f64),
    pub others: (f64, f64),
    /// Other people's networks on the channel.
    pub networks: u32,
}

pub const CHIPS: [Chip; 3] = [
    Chip { name: "wifi0", own: (7.0, 16.0), others: (2.5, 4.0), networks: 3 },
    Chip { name: "wifi1", own: (6.0, 5.0), others: (27.0, 24.0), networks: 14 },
    Chip { name: "wifi2", own: (9.0, 14.0), others: (3.0, 3.0), networks: 1 },
];

impl Chip {
    /// Percent of the time at `t`: the router's part and the others'.
    /// `evening`: from 0 to 1, how much of the evening's rush there is.
    pub fn busy(&self, t: i64, evening: f64) -> (f64, f64) {
        let seed = 0xb000 + self.name.bytes().map(u64::from).sum::<u64>();
        let part = |(quiet, more): (f64, f64), salt| {
            (quiet + more * evening) * (1.0 + 0.45 * noise(seed + salt, t, 45) + 0.25 * noise(seed + salt + 1, t, 900))
        };
        (part(self.own, 0), part(self.others, 2))
    }
}

pub fn temperature(t: i64, evening: f64) -> f64 {
    61.5 + 3.0 * evening + 1.6 * noise(0xc001, t, 1800) + 0.7 * noise(0xc002, t, 200)
}

/// How long the internet takes to answer, in milliseconds.
pub fn answer_ms(t: i64, evening: f64) -> f64 {
    let spike = if chance(0xc003, t.div_euclid(5)) > 0.985 { 25.0 } else { 0.0 };
    10.5 + 3.5 * evening + 1.5 * noise(0xc004, t, 40) + 1.2 * noise(0xc005, t, 1500) + spike
}

/// 0 to 1: how busy the network is. It peaks at half past eight in the
/// evening.
pub fn evening(second_of_day: i64) -> f64 {
    let off = (second_of_day - (20 * HOUR + 1800)).abs();
    let off = off.min(DAY - off);
    (1.0 - off as f64 / (4 * HOUR) as f64).max(0.0)
}

// ---------------------------------------------------------------------------
// Devices
// ---------------------------------------------------------------------------

/// A kind of Wi-Fi link and how the router's station list describes it.
pub struct Phy {
    pub mode: &'static str,
    pub band: &'static str,
    pub channel: u16,
    pub width: u16,
    pub streams: u8,
    pub max_kbps: u32,
    pub caps: &'static str,
    pub xcaps: &'static str,
    pub htcaps: &'static str,
    pub vhtcaps: &'static str,
    pub kbps: &'static [u32],
}

pub static AX5: Phy = Phy {
    mode: "11AXA_HE80",
    band: "5G",
    channel: 48,
    width: 80,
    streams: 2,
    max_kbps: 1_201_000,
    caps: "EPs",
    xcaps: "EBO",
    htcaps: "AWPSM",
    vhtcaps: "gGs",
    kbps: &[1_201_000, 1_080_900, 960_800, 864_800],
};
pub static AC5: Phy =
    Phy { mode: "11AC_VHT80", max_kbps: 866_700, xcaps: "BO", kbps: &[866_700, 780_000, 650_000], ..AX5 };
pub static N24: Phy = Phy {
    mode: "11NG_HT20",
    band: "2.4G",
    channel: 11,
    width: 20,
    streams: 1,
    max_kbps: 72_200,
    caps: "EPSs",
    xcaps: "B",
    htcaps: "PM",
    vhtcaps: "0gR",
    kbps: &[72_200, 65_000, 57_800],
};
/// An old chip that leaves two columns blank.
pub static OLD24: Phy = Phy { xcaps: "", vhtcaps: "", kbps: &[65_000, 52_000, 39_000], ..N24 };
pub static UPSTAIRS_LINK: Phy = Phy {
    channel: 157,
    streams: 4,
    max_kbps: 2_401_900,
    xcaps: "WBQf",
    vhtcaps: "gGTRs",
    kbps: &[1_921_600, 1_921_600, 1_921_600, 1_921_600, 1_921_600, 1_729_400],
    ..AX5
};
pub static GARAGE_LINK: Phy = Phy { kbps: &[1_201_000, 1_152_900, 1_080_900, 972_800, 900_700], ..UPSTAIRS_LINK };

#[derive(Clone, Copy)]
pub enum Via {
    /// The jack on its unit, and the speed in Mbit/s. The router's first one
    /// leads to the internet.
    Wired(u8, u32),
    /// The kind of link, and the signal in dBm.
    Wifi(&'static Phy, i32),
}
use Via::{Wifi, Wired};

#[derive(Clone, Copy)]
pub struct Dev {
    pub mac: Mac,
    pub ip: u8,
    /// Empty: the router does not know one.
    pub name: &'static str,
    pub kind: &'static str,
    pub model: &'static str,
    pub home: Unit,
    pub via: Via,
    /// Average bytes a second towards the device. Only the router's own radios
    /// count them.
    pub per_s: f64,
    /// When it joined. `None`: as soon as its unit was up.
    pub joined: Option<i64>,
}

impl Dev {
    pub fn seed(&self) -> u64 {
        u64::from(self.mac.0[0]) << 8 | u64::from(self.mac.0[5])
    }
    /// `5G Wireless1`
    pub fn interface(&self) -> String {
        match self.via {
            Wired(..) => "wired".into(),
            Wifi(phy, _) => format!("{} Wireless1", phy.band),
        }
    }
}

const IOT: &str = "IoT (Generic)";
const PC: &str = "Computer (Generic)";
const PHONE: &str = "Smart Phone (Generic)";
const NOTHING: &str = "";

/// Moves between the router and Upstairs in the story.
pub const TABLET: Mac = Mac([0x02, 0, 0x5e, 0, 0x53, 0x47]);
/// Moved to Garage hours ago, but the router still lists it.
pub const GHOST: Mac = Mac([0x02, 0, 0x5e, 0, 0x53, 0x53]);
/// Goes up in the evening and comes down in the morning.
pub const WANDERER: Mac = Mac([0x02, 0, 0x5e, 0, 0x53, 0x4f]);
pub const COMMUTERS: [u8; 2] = [0x40, 0x41];
/// Whose the devices are, by the last byte of their addresses.
pub const OWNERS: [(u8, &str); 7] =
    [(0x40, "Sam"), (0x41, "Sam"), (0x43, "Sam"), (0x4e, "Robin"), (0x4f, "Robin"), (0x53, "Alex"), (0x57, "Alex")];
/// Their absence is worth a warning.
pub const WATCHED: [u8; 2] = [0x4c, 0x55];

#[rustfmt::skip]
pub static DEVICES: [Dev; 24] = {
    use Unit::*;
    const fn d(
        first: u8, last: u8, ip: u8, name: &'static str, kind: &'static str, model: &'static str,
        home: Unit, via: Via, per_s: f64, joined: Option<i64>,
    ) -> Dev {
        Dev { mac: Mac([first, 0x00, 0x5e, 0x00, 0x53, last]), ip, name, kind, model, home, via, per_s, joined }
    }
    [
        d(0, 0x40, 21, "WORK-LAPTOP", PC, "", Router, Wifi(&AX5, -44), 95e3, Some(-(3 * HOUR + 622))),
        d(2, 0x41, 22, "Blue phone", PHONE, "Example Phone 5", Router, Wifi(&AX5, -58), 21e3, Some(-(HOUR + 3017))),
        d(0, 0x42, 23, "Living room TV", "TV", "Example TV 55", Router, Wifi(&AC5, -51), 410e3, Some(-(5 * HOUR + 140))),
        d(0, 0x43, 24, "DESK-PC", "Desktop", "", Router, Wired(2, 1000), 0.0, None),
        d(0, 0x44, 25, "Game console", "Game Console", "", Router, Wired(3, 1000), 0.0, None),
        d(0, 0x45, 26, "Thermostat", IOT, "Example Thermostat 2", Router, Wifi(&N24, -57), 14.0, None),
        d(0, 0x46, 27, "Kitchen speaker", "Media Player", "", Router, Wifi(&AC5, -62), 9e3, None),
        d(2, 0x47, 28, "Tablet", "Tablet", "Example Tab 9", Router, Wifi(&AX5, -60), 60e3, Some(-(6 * HOUR + 1511))),
        d(0, 0x48, 29, "Printer", "Printer", "Example Printer 100", Router, Wifi(&OLD24, -66), 3.0, None),
        d(0, 0x49, 30, NOTHING, IOT, "", Router, Wifi(&OLD24, -73), 5.0, None),
        d(0, 0x4a, 31, "Lamps & Blinds", IOT, "", Router, Wired(4, 100), 0.0, None),
        d(0, 0x4b, 32, "Doorbell", IOT, "", Router, Wifi(&N24, -69), 700.0, None),
        d(0, 0x4c, 41, "NAS", "Network Storage", "Example NAS 4", Upstairs, Wired(1, 1000), 0.0, None),
        d(0, 0x4d, 42, "Bedroom TV", "TV", "", Upstairs, Wired(2, 100), 0.0, None),
        d(0, 0x4e, 43, "SCHOOL-LAPTOP", PC, "", Upstairs, Wifi(&AX5, -49), 0.0, Some(-80)),
        d(2, 0x4f, 44, "Green phone", PHONE, "", Upstairs, Wifi(&AX5, -55), 0.0, Some(-(9 * HOUR + 2045))),
        d(0, 0x50, 45, "Bedroom speaker", "Media Player", "", Upstairs, Wifi(&AC5, -60), 0.0, None),
        d(2, 0x51, 46, NOTHING, NOTHING, "", Upstairs, Wifi(&AC5, -71), 0.0, None),
        d(0, 0x52, 47, "書斎の温度と湿度センサー", IOT, "", Upstairs, Wifi(&N24, -64), 0.0, None),
        d(2, 0x53, 61, "Red phone", PHONE, "Example Phone 3", Garage, Wifi(&AX5, -56), 18e3, Some(-(3 * HOUR + 427))),
        d(0, 0x54, 62, "Garage door", IOT, "", Garage, Wifi(&N24, -52), 0.0, None),
        d(0, 0x55, 63, "Driveway camera", "IP Camera", "Example Cam 2", Garage, Wifi(&N24, -67), 0.0, None),
        d(0, 0x56, 64, "Workshop-Dehumidifier-And-Water-Leak-Sensor-Next-To-The-Freezer", IOT, "", Garage,
            Wifi(&OLD24, -70), 0.0, None),
        d(0, 0x57, 65, "WORKBENCH-PC", "Desktop", "", Garage, Wired(1, 1000), 0.0, None),
    ]
};

/// Who answers when all are asked what they are: address, name and model.
pub const ANNOUNCED: [(u8, &str, &str); 5] = [
    (23, "Living room", "Example TV 55"),
    (27, "Kitchen", "Example Speaker Mini"),
    (29, "Example Printer 100", "Example Printer 100"),
    (30, "Hall plug", "Example Smart Plug"),
    (41, "NAS", "Example NAS 4"),
];

/// The phone that joins in loop `n`. Its address comes round again only after
/// 160 loops, which is more than three days.
pub fn new_phone(n: i64, joined: i64) -> Dev {
    Dev {
        mac: mac(0x02, 0x60 + (n * 37).rem_euclid(160) as u8),
        ip: 200 + n.rem_euclid(40) as u8,
        name: "VISITOR-PHONE",
        kind: PHONE,
        model: "",
        home: Unit::Router,
        via: Wifi(&AX5, -61),
        per_s: 130e3,
        joined: Some(joined),
    }
}

// ---------------------------------------------------------------------------
// Before the demo
// ---------------------------------------------------------------------------

/// The router's last restart, and when its Wi-Fi answered again.
pub const BOOT: i64 = -(12 * DAY + 5 * HOUR + 1060);
pub const BOOTED: i64 = BOOT + 4 * MIN;

/// A stretch in which a satellite was not simply up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Spell {
    pub state: SatState,
    pub from: i64,
    pub to: i64,
}

/// When the provider's line was dead before the demo, and for how long.
pub const LINE_DEAD: [(i64, i64); 3] = [
    (-(17 * DAY + 3 * HOUR + 920), 41 * MIN),
    (-(5 * DAY + 11 * HOUR + 2205), 130),
    (-(9 * HOUR + 1335), 6 * MIN + 20),
];

pub struct PastOutage {
    pub unit: Unit,
    pub from: i64,
    /// Seconds it hung before the link dropped, and seconds without a link.
    pub hung: i64,
    pub down: i64,
    /// Seconds after the return before, and length.
    pub aftershocks: &'static [(i64, i64)],
    pub requested: bool,
}

#[rustfmt::skip]
pub const PAST: [PastOutage; 6] = {
    use Unit::*;
    const fn o(unit: Unit, ago: i64, hung: i64, down: i64, aftershocks: &'static [(i64, i64)], requested: bool) -> PastOutage {
        PastOutage { unit, from: -ago, hung, down, aftershocks, requested }
    }
    [
        o(Upstairs, 27 * DAY + 3 * HOUR + 641, 80, 170, &[(45, 9)], false),
        o(Upstairs, 21 * DAY + 14 * HOUR + 2218, 17 * MIN, 0, &[], false),
        o(Garage, 16 * DAY + 2 * HOUR + 1375, 0, 340, &[(30, 12), (50, 7)], false),
        o(Upstairs, 10 * DAY + 20 * HOUR + 87, 0, 3 * MIN, &[], true),
        o(Garage, 8 * DAY + 9 * HOUR + 3109, 0, 95, &[], false),
        o(Upstairs, 4 * DAY + 7 * HOUR + 1833, 150, 90, &[(55, 8)], false),
    ]
};

impl PastOutage {
    pub fn spells(&self) -> Vec<Spell> {
        let dropped = self.from + self.hung;
        let mut out = vec![
            Spell { state: SatState::Hung, from: self.from, to: dropped },
            Spell { state: SatState::Down, from: dropped, to: dropped + self.down },
        ];
        let mut back = dropped + self.down;
        for (after, len) in self.aftershocks {
            out.push(Spell { state: SatState::Down, from: back + after, to: back + after + len });
            back += after + len;
        }
        out.retain(|s| s.from < s.to);
        out
    }
}
