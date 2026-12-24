//! What a device is: a phone, a printer, a lamp.
//!
//! The router has its own idea, but it takes a Mac mini for a laptop and a
//! soundbar for a TV, so Phoniquiti does not use it. It goes by what the
//! device says about itself, by its name and by who made its network part, in
//! that order. Whatever stays unclear stays open. The owner has the last word.

use crate::discover::Clue;
use crate::model::*;
use std::collections::HashMap;
use std::sync::OnceLock;

/// All that is known about a device that may say what it is.
#[derive(Debug, Clone, Copy, Default)]
pub struct Evidence<'a> {
    /// The owner's name for it. People name things after what they are.
    pub given_name: Option<&'a str>,
    /// What it says about itself when asked.
    pub clue: Option<&'a Clue>,
    /// What it calls itself towards the router.
    pub hostname: Option<&'a str>,
    pub maker: Option<&'a str>,
    pub wired: bool,
}

pub fn identify(e: &Evidence) -> Option<(Kind, KindSource)> {
    use KindSource::*;
    let clue = e.clue;
    let words = |text: Option<&str>| text.and_then(from_words);
    let ideas = [
        words(e.given_name).map(|k| (k, Name)),
        words(clue.and_then(|c| c.model.as_deref())).map(|k| (k, Announced)),
        words(clue.and_then(|c| c.about.as_deref())).map(|k| (k, Announced)),
        words(clue.and_then(|c| c.name.as_deref())).map(|k| (k, Announced)),
        words(e.hostname).map(|k| (k, Name)),
        clue.and_then(from_services).map(|k| (k, Announced)),
        e.maker.and_then(|m| from_maker(m, e.wired)).map(|k| (k, Maker)),
    ];
    ideas.into_iter().flatten().reduce(sharper)
}

/// The first idea counts. But "a computer" gives way to one that knows which.
fn sharper(first: (Kind, KindSource), next: (Kind, KindSource)) -> (Kind, KindSource) {
    match (first.0, next.0) {
        (Kind::Computer, Kind::Laptop | Kind::Desktop | Kind::Server) => next,
        _ => first,
    }
}

/// Puts the owner's own name and type on a device, or takes them off again.
pub fn put_label(c: &mut ClientView, label: Option<&Label>) {
    let name = label.and_then(|l| l.name.clone());
    let kind = label.and_then(|l| l.kind).map(|k| (k, KindSource::Owner));
    let from_name = || name.as_deref().and_then(from_words).map(|k| (k, KindSource::Name));
    let automatic = c.automatic.kind.zip(c.automatic.kind_source);
    let kind = kind.or_else(|| [from_name(), automatic].into_iter().flatten().reduce(sharper));
    (c.kind, c.kind_source) = kind.unzip();
    c.owner = label.and_then(|l| l.owner.clone());
    c.watched = label.is_some_and(|l| l.watched);
    (c.name, c.name_source) = match name {
        Some(name) => (name, NameSource::Owner),
        None => (c.automatic.name.clone(), c.automatic.name_source),
    };
}

// ---------------------------------------------------------------------------
// Words
// ---------------------------------------------------------------------------

/// Signs of each kind. They are looked up in a text of lower-case words with
/// one space around each word and each number, so a space in a sign is the
/// edge of a word: " tv " is only the word, "pc " also the end of "deskpc".
/// Signs of two words also count when they are written as one.
const WORDS: &[(Kind, &[&str])] = {
    use Kind::*;
    &[
        (
            Printer3d,
            &[
                "3 d printer",
                "3 dprinter",
                " qidi",
                " bambu",
                " prusa",
                " creality",
                " voron",
                " klipper",
                " octoprint",
                " octopi ",
                " mainsail",
                " elegoo",
                " anycubic",
            ],
        ),
        (Doorbell, &["doorbell"]),
        (Vacuum, &["vacuum", " roomba", " roborock", " deebot", " braava", "robovac"]),
        (Watch, &["watch "]),
        (Tablet, &["tablet", "ipad ", " galaxy tab", " tab s ", " tab a ", " kindle"]),
        (
            Laptop,
            &[
                "laptop",
                "macbook",
                "notebook ",
                "chromebook",
                " thinkpad",
                " ideapad",
                " zenbook",
                " vivobook",
                " galaxy book",
            ],
        ),
        (Phone, &["phone ", " pixel ", " oneplus ", " z fold ", " z flip "]),
        (Display, &["nest hub", " echo show", " smart display"]),
        (Hub, &["smartthings", " hue bridge", " hub ", " homey ", " home assistant", " hubitat"]),
        (Console, &["playstation", " ps 3 ", " ps 4 ", " ps 5 ", "xbox", "nintendo", " steam deck", " console "]),
        (
            Speaker,
            &[
                "speaker",
                "soundbar",
                " sonos",
                "homepod",
                " audioaccessory",
                " home mini",
                " nest mini",
                " nest audio",
                " echo ",
                " echo dot",
            ],
        ),
        (Streamer, &["chromecast", "apple tv ", "fire tv ", "fire stick", "google tv ", " shield ", " roku"]),
        (Tv, &[" tv ", "smart tv ", "roomtv ", "roku tv ", "television", " bravia"]),
        (Camera, &["camera", "cam ", " cctv "]),
        (Printer, &["printer", "laserjet", "officejet", "deskjet", " ecotank", " pixma", " workforce"]),
        (Storage, &[" nas ", "synology", "diskstation", "truenas", " qnap", " unraid"]),
        (Desktop, &["desktop", "mac mini", " imac", "mac pro ", "mac studio", "workstation"]),
        (Server, &["server "]),
        (Computer, &["pc ", "computer", " mac ", " raspberry", " linux ", " ubuntu "]),
        (Light, &["light ", "lights ", "lamp ", "lamps ", "bulb ", "bulbs ", " led strip", " lifx"]),
        (Plug, &["plug ", "plugs ", " outlet ", " socket "]),
        (Thermostat, &["thermostat", " ecobee"]),
        (
            Appliance,
            &[
                "fridge",
                "refrigerator",
                "washer ",
                "washing machine",
                " dryer ",
                "dishwasher",
                " oven ",
                " microwave",
                "humidifier",
                "purifier",
                "air conditioner",
                " aircon ",
                " heater ",
                " freezer ",
            ],
        ),
        (
            SmartHome,
            &[
                "sensor",
                " garage",
                " blinds ",
                " curtains ",
                " smart lock",
                " door lock",
                " sprinkler",
                " irrigation ",
                " smoke detector",
            ],
        ),
        (Network, &[" router ", " access point ", " repeater ", " extender "]),
    ]
};

/// What a name or a description says. The last word that means something
/// decides: a "TV room lamp" is a lamp, an "iPhone dock speaker" a speaker.
pub fn from_words(text: &str) -> Option<Kind> {
    // Windows calls every new computer that, laptops too.
    let windows = |rest: &str| rest.len() == 7 && rest.bytes().all(|b| b.is_ascii_alphanumeric());
    if text.trim().to_ascii_uppercase().strip_prefix("DESKTOP-").is_some_and(windows) {
        return Some(Kind::Computer);
    }
    let words = spaced(text);
    let mut best: Option<(usize, Kind)> = None;
    for (kind, signs) in WORDS {
        let find = |sign: &str| words.rfind(sign).map(|at| at + sign.trim_end().len());
        let end = signs.iter().filter_map(|s| find(s).max(as_one_word(s).and_then(|s| find(&s)))).max();
        if let Some(end) = end.filter(|end| best.is_none_or(|b| *end > b.0)) {
            best = Some((end, *kind));
        }
    }
    let list: Vec<&str> = words.split_whitespace().collect();
    // MYBOOK, JANESBOOK
    let book = |w: &&str| w.len() > 4 && w.ends_with("book") && *w != "facebook";
    best.map(|b| b.1)
        .or_else(|| list.iter().any(book).then_some(Kind::Laptop))
        .or_else(|| galaxy_phone(&list).then_some(Kind::Phone))
}

/// " apple tv " as " appletv ". `None` if it is one word already.
fn as_one_word(sign: &str) -> Option<String> {
    let inner = sign.trim();
    inner.contains(' ').then(|| sign.replace(inner, &inner.replace(' ', "")))
}

/// "Galaxy S9", "S24 Ultra", "Galaxy A54"
fn galaxy_phone(words: &[&str]) -> bool {
    let number = |w: &str| !w.is_empty() && w.bytes().all(|b| b.is_ascii_digit());
    words.windows(3).any(|w| match w {
        ["galaxy", "s" | "a" | "m" | "note" | "xcover", n] => number(n),
        ["s", n, "ultra" | "plus" | "fe" | "edge"] => number(n),
        _ => false,
    })
}

/// `Mac-Studio_2` becomes " mac studio 2 ", `PS5` " ps 5 ".
fn spaced(text: &str) -> String {
    let mut out = String::from(" ");
    let mut last = ' ';
    for c in text.chars().flat_map(char::to_lowercase) {
        let edge = !c.is_alphanumeric() || c.is_numeric() != last.is_numeric();
        if edge && !out.ends_with(' ') {
            out.push(' ');
        }
        if c.is_alphanumeric() {
            out.push(c);
        }
        last = c;
    }
    if !out.ends_with(' ') {
        out.push(' ');
    }
    out
}

// ---------------------------------------------------------------------------
// Services and makers
// ---------------------------------------------------------------------------

/// What a device offers to others in the network. The first match counts.
fn from_services(clue: &Clue) -> Option<Kind> {
    use Kind::*;
    let has = |names: &[&str]| names.iter().any(|n| clue.services.contains(*n));
    // HomeKit's own numbers for kinds of accessories.
    let homekit = match clue.category {
        Some(2) => Some(Hub),
        Some(5) => Some(Light),
        Some(7) => Some(Plug),
        Some(9) => Some(Thermostat),
        Some(17) => Some(Camera),
        Some(18) => Some(Doorbell),
        Some(26) => Some(Speaker),
        Some(31) => Some(Tv),
        Some(_) => Some(SmartHome),
        None => None,
    };
    if has(&["_moonraker", "_octoprint"]) {
        Some(Printer3d)
    } else if has(&["_sonos"]) {
        Some(Speaker)
    } else if has(&["_hue", "_smartthings", "_meshcop"]) {
        Some(Hub)
    } else if homekit.is_some() {
        homekit
    } else if has(&["_ssh", "_sftp-ssh", "_rfb", "_workstation"]) {
        Some(Computer)
    } else if has(&["_ipp", "_ipps", "_printer", "_pdl-datastream"]) {
        Some(Printer)
    } else if has(&["_androidtvremote2"]) {
        Some(Tv)
    } else if has(&["_matter", "_matterc"]) {
        Some(SmartHome)
    } else {
        None
    }
}

/// Only makers whose things are nearly all of one kind.
fn from_maker(maker: &str, wired: bool) -> Option<Kind> {
    use Kind::*;
    Some(match maker {
        // An Apple TV would have said so.
        "Apple" if wired => Computer,
        "Raspberry Pi" | "Dell" | "Lenovo" | "ASUS" | "MSI" | "Gigabyte" | "ASRock" | "Acer" | "Framework"
        | "Intel" | "Super Micro" | "ASIX" => Computer,
        "OnePlus" | "Motorola" | "OPPO" | "vivo" | "HTC" => Phone,
        "Garmin" | "Fitbit" => Watch,
        "Sony PlayStation" | "Nintendo" | "Valve" => Console,
        "Sonos" | "Bose" => Speaker,
        "Roku" => Streamer,
        "Vizio" | "Hisense" => Tv,
        "Wyze" | "Arlo" | "Reolink" | "Hikvision" | "Dahua" | "Axis" => Camera,
        "iRobot" | "Roborock" | "Dreame" => Vacuum,
        "Canon" | "Epson" | "Brother" | "Lexmark" => Printer,
        "Synology" | "QNAP" => Storage,
        "ecobee" => Thermostat,
        "LIFX" => Light,
        "Philips Hue" | "SmartThings" => Hub,
        "GE Appliances" | "Whirlpool" => Appliance,
        "Tuya" | "Belkin" | "Chamberlain" | "Honeywell" | "Leedarson" | "Lutron" | "Aqara" => SmartHome,
        "NETGEAR" | "Ubiquiti" | "Linksys" | "MikroTik" => Network,
        _ => return None,
    })
}

/// Who made a device's network part, from the first half of its address.
/// `None` for made-up addresses and for makers nobody would recognise.
pub fn maker(mac: &Mac) -> Option<&'static str> {
    static MAKERS: OnceLock<HashMap<[u8; 3], &'static str>> = OnceLock::new();
    let makers = MAKERS.get_or_init(|| {
        let mut all = HashMap::new();
        for line in include_str!("makers.txt").lines().filter(|l| !l.starts_with('#')) {
            let Some((name, starts)) = line.split_once(':') else { continue };
            for start in starts.split_whitespace() {
                if let Ok(n) = u32::from_str_radix(start, 16) {
                    let [_, a, b, c] = n.to_be_bytes();
                    all.insert([a, b, c], name);
                }
            }
        }
        all
    });
    let b = mac.0;
    (!mac.is_private()).then(|| makers.get(&[b[0], b[1], b[2]]).copied()).flatten()
}

#[cfg(test)]
mod tests {
    use super::*;
    use Kind::*;

    #[test]
    fn names_say_what_things_are() {
        for (name, kind) in [
            ("MacStudio", Desktop),
            ("SteamDeck", Console),
            ("Living-SmartTV", Tv),
            ("Jane's Mac mini (2)", Desktop),
            ("MAC-STUDIO", Desktop),
            ("Janes-MacBook-Pro", Laptop),
            ("JANESBOOK", Laptop),
            ("WORK-LAPTOP", Laptop),
            ("DESKTOP-4F7K2QX", Computer),
            ("DESKTOP-UPSTAIRS", Desktop),
            ("DESK-PC", Computer),
            ("JANEPC", Computer),
            ("HOMESERVER", Server),
            ("Jane's iPhone", Phone),
            ("GALAXY-S9", Phone),
            ("JANE-S-S24-ULTRA", Phone),
            ("Galaxy-Z-Flip9", Phone),
            ("JANE-S-TAB-S9-ULTRA", Tablet),
            ("Pixel-Tablet", Tablet),
            ("Pixel 8", Phone),
            ("WATCH", Watch),
            ("Galaxy Watch5", Watch),
            ("Pixel-Watch", Watch),
            ("Google Nest Hub", Display),
            ("Google Home Mini", Speaker),
            ("Living room soundbar", Speaker),
            ("Chromecast", Streamer),
            ("Apple TV", Streamer),
            ("AppleTV14,1", Streamer),
            ("AudioAccessory5,1", Speaker),
            ("Mac16,10", Computer),
            ("MacBookPro18,3", Laptop),
            ("MacPro7,1", Desktop),
            ("Bedroom TV", Tv),
            ("TV room lamp", Light),
            ("Samsung TV soundbar", Speaker),
            ("3D printer", Printer3d),
            ("Office printer", Printer),
            ("PS5", Console),
            ("Nintendo Switch", Console),
            ("HALLPLUG", Plug),
            ("ROBOT_VACUUM_X10", Vacuum),
            ("Front doorbell camera", Camera),
            ("Driveway cam", Camera),
            ("NAS", Storage),
            ("SmartThings Station", Hub),
            ("Garage door", SmartHome),
        ] {
            assert_eq!(from_words(name), Some(kind), "{name}");
        }
        for name in
            ["", "localhost", "JONAS", "Guest", "00:00:5e:00:53:21", "facebook", "S24", "書斎", "ultra", "Tabby"]
        {
            assert_eq!(from_words(name), None, "{name}");
        }
    }

    #[test]
    fn better_evidence_wins() {
        let clue =
            |name: &str, model: &str| Clue { name: Some(name.into()), model: Some(model.into()), ..Clue::default() };
        // The router's name is the product's box; the device knows better.
        let hub = clue("Kitchen", "Google Nest Hub");
        let e =
            Evidence { clue: Some(&hub), hostname: Some("Chromecast"), maker: Some("Google"), ..Default::default() };
        assert_eq!(identify(&e), Some((Display, KindSource::Announced)));
        let e = Evidence { given_name: Some("Kitchen TV"), ..e };
        assert_eq!(identify(&e), Some((Tv, KindSource::Name)));

        // The model says only "a Mac"; its name says which.
        let mac = clue("Jane’s Mac mini", "Mac16,10");
        let e = Evidence { clue: Some(&mac), ..Default::default() };
        assert_eq!(identify(&e), Some((Desktop, KindSource::Announced)));
        let e = Evidence { hostname: Some("JANESBOOK"), maker: Some("Intel"), ..Default::default() };
        assert_eq!(identify(&e), Some((Laptop, KindSource::Name)));

        let e = Evidence { hostname: Some("STAGE"), maker: Some("Apple"), wired: true, ..Default::default() };
        assert_eq!(identify(&e), Some((Computer, KindSource::Maker)));
        assert_eq!(identify(&Evidence { wired: false, ..e }), None);
        assert_eq!(identify(&Evidence::default()), None);
    }

    #[test]
    fn services_help_when_words_do_not() {
        let clue = |services: &[&str], category| Clue {
            services: services.iter().map(|s| s.to_string()).collect(),
            category,
            ..Clue::default()
        };
        for (services, category, kind) in [
            (&["_ssh", "_moonraker"][..], None, Some(Printer3d)),
            (&["_ssh", "_ipp"], None, Some(Computer)),
            (&["_ipp"], None, Some(Printer)),
            (&["_meshcop", "_matter"], None, Some(Hub)),
            (&["_hap"], Some(7), Some(Plug)),
            (&["_spotify-connect"], None, None),
        ] {
            assert_eq!(from_services(&clue(services, category)), kind, "{services:?}");
        }
    }

    #[test]
    fn makers() {
        let line = include_str!("makers.txt").lines().find_map(|l| l.strip_prefix("Raspberry Pi: ")).unwrap();
        for start in line.split_whitespace() {
            let [_, a, b, c] = u32::from_str_radix(start, 16).unwrap().to_be_bytes();
            assert_eq!(maker(&Mac([a, b, c, 0, 0, 1])), Some("Raspberry Pi"));
            // Made up by the device: the same digits mean nothing.
            assert_eq!(maker(&Mac([a | 2, b, c, 0, 0, 1])), None);
        }
        assert_eq!(maker(&"00:00:5e:00:53:01".parse().unwrap()), None);
        // Every maker above is spelled as in the list.
        let list: Vec<&str> = include_str!("makers.txt").lines().filter_map(|l| Some(l.split_once(':')?.0)).collect();
        let code = include_str!("identify.rs");
        let table = code.split_once("Some(match maker {").unwrap().1.split_once("_ => return None").unwrap().0;
        for name in
            table.lines().filter(|l| !l.trim_start().starts_with("//")).flat_map(|l| l.split('"').skip(1).step_by(2))
        {
            assert!(list.contains(&name), "{name}");
        }
    }
}
