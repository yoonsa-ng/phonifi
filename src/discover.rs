//! Asks the devices in the network what they are, as a phone does when it
//! looks for a printer or a TV: one question to everybody, by mDNS and by
//! SSDP, and then a list of who said what. Many devices stay silent.
//!
//! Anybody in the network can answer, and can say anything. So an answer
//! counts only for the address it came from, it only ever becomes text on the
//! page, and nothing is fetched except from the device that answered.

use crate::fetch::{fetch, split_url};
use crate::parse::text;
use anyhow::{bail, Context};
use std::collections::{BTreeSet, HashMap};
use std::net::{IpAddr, Ipv4Addr};
use std::sync::Arc;
use std::time::Duration;
use tokio::net::UdpSocket;
use tokio::sync::watch;
use tokio::task::JoinSet;
use tokio::time::{timeout, timeout_at, Instant};

const EVERY: Duration = Duration::from_secs(5 * 60);
/// Questions get lost, so each is asked twice.
const TIMES: usize = 2;
/// How long the answers may take. Devices spread them over two seconds.
const LISTEN: Duration = Duration::from_secs(4);
const PAGE_PATIENCE: Duration = Duration::from_secs(4);

const MOST_DEVICES: usize = 256;
const MOST_SERVICES: usize = 40;
const MOST_PAGES: usize = 4;
const MOST_RECORDS: usize = 300;

/// What one device says about itself.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Clue {
    /// Often given by the owner, in the maker's app.
    pub name: Option<String>,
    pub model: Option<String>,
    pub maker: Option<String>,
    /// A description: "Samsung SOUNDBAR DMR"
    pub about: Option<String>,
    /// What it offers, as in `_ssh` or `_googlecast`.
    pub services: BTreeSet<String>,
    /// HomeKit's number for a kind of accessory.
    pub category: Option<u16>,
}

impl Clue {
    /// Adds what the other one knows and this one does not.
    pub fn fill(&mut self, other: &Clue) {
        for (mine, theirs) in [
            (&mut self.name, &other.name),
            (&mut self.model, &other.model),
            (&mut self.maker, &other.maker),
            (&mut self.about, &other.about),
        ] {
            if mine.is_none() {
                mine.clone_from(theirs);
            }
        }
        self.category = self.category.or(other.category);
        for s in &other.services {
            if self.services.len() < MOST_SERVICES {
                self.services.insert(s.clone());
            }
        }
    }
}

/// The answers of one round, by address.
pub type Heard = HashMap<Ipv4Addr, Clue>;

/// Asks now and every few minutes. `router` is only used to find out which of
/// this computer's networks is the right one.
pub fn start(router: String) -> watch::Receiver<Arc<Heard>> {
    let (tx, rx) = watch::channel(Arc::new(Heard::new()));
    tokio::spawn(async move {
        let mut trouble = false;
        loop {
            match round(&router).await {
                Ok(heard) => {
                    trouble = false;
                    tx.send_replace(Arc::new(heard));
                }
                Err(e) if !trouble => {
                    trouble = true;
                    tracing::warn!("cannot ask the devices what they are: {e:#}");
                }
                Err(_) => {}
            }
            tokio::time::sleep(EVERY).await;
        }
    });
    rx
}

async fn round(router: &str) -> anyhow::Result<Heard> {
    let probe = UdpSocket::bind("0.0.0.0:0").await?;
    // Sends nothing. It only picks the way to the router.
    probe.connect((router, 9)).await.context("no way to the router")?;
    let IpAddr::V4(here) = probe.local_addr()?.ip() else { bail!("the router is not reached by IPv4") };
    // Bound to that address, the questions leave through that network.
    let socket = UdpSocket::bind((here, 0)).await?;

    let mut heard = Heard::new();
    let mut pages: HashMap<Ipv4Addr, BTreeSet<String>> = HashMap::new();
    let mut packet = vec![0; 9000];
    for _ in 0..TIMES {
        for q in questions() {
            socket.send_to(&q, ("224.0.0.251", 5353)).await.context("mDNS")?;
        }
        socket.send_to(SEARCH.as_bytes(), ("239.255.255.250", 1900)).await.context("SSDP")?;
        let end = Instant::now() + LISTEN;
        while let Ok(got) = timeout_at(end, socket.recv_from(&mut packet)).await {
            let Ok((n, from)) = got else {
                tokio::time::sleep(Duration::from_millis(50)).await;
                continue;
            };
            let IpAddr::V4(from) = from.ip() else { continue };
            if !from.is_private() || (heard.len() >= MOST_DEVICES && !heard.contains_key(&from)) {
                continue;
            }
            if packet[..n].starts_with(b"HTTP/") {
                if let Some(page) = own_page(&packet[..n], from) {
                    let pages = pages.entry(from).or_default();
                    if pages.len() < MOST_PAGES && heard.len() < MOST_DEVICES {
                        heard.entry(from).or_default();
                        pages.insert(page);
                    }
                }
            } else if let Some(clue) = read_mdns(&packet[..n], from) {
                heard.entry(from).or_default().fill(&clue);
            }
        }
    }

    let mut asked = JoinSet::new();
    for (ip, url) in pages.into_iter().flat_map(|(ip, urls)| urls.into_iter().map(move |u| (ip, u))) {
        asked.spawn(async move {
            let page = timeout(PAGE_PATIENCE, fetch(&url)).await.ok()?.ok()?;
            read_description(&page).map(|d| (ip, d))
        });
    }
    let mut described = Vec::new();
    while let Some(answer) = asked.join_next().await {
        described.extend(answer.ok().flatten());
    }
    // A device's page of a public type is meant for others to read. Pages of
    // a maker's own type have code names in them.
    described.sort_by_key(|(_, d)| (!d.standard, d.clue.name.clone()));
    for (ip, d) in described {
        heard.entry(ip).or_default().fill(&d.clue);
    }
    heard.retain(|_, clue| *clue != Clue::default());
    Ok(heard)
}

// ---------------------------------------------------------------------------
// mDNS
// ---------------------------------------------------------------------------

/// `_services` asks for everything a device offers; not all of them answer
/// that. The others carry a name or a model.
const ASK_FOR: [&str; 14] = [
    "_services._dns-sd._udp",
    "_airplay._tcp",
    "_raop._tcp",
    "_googlecast._tcp",
    "_hap._tcp",
    "_ipp._tcp",
    "_printer._tcp",
    "_sonos._tcp",
    "_hue._tcp",
    "_matter._tcp",
    "_androidtvremote2._tcp",
    "_moonraker._tcp",
    "_octoprint._tcp",
    "_workstation._tcp",
];

const PTR: u16 = 12;
const TXT: u16 = 16;
const A: u16 = 1;

fn questions() -> Vec<Vec<u8>> {
    let ask = |names: &[&str]| {
        let mut q = vec![0, 0, 0, 0, 0, names.len() as u8, 0, 0, 0, 0, 0, 0];
        for name in names {
            for label in name.split('.').chain(["local"]) {
                q.push(label.len() as u8);
                q.extend(label.as_bytes());
            }
            q.push(0);
            q.extend(PTR.to_be_bytes());
            // Class IN, and please answer me alone.
            q.extend(0x8001u16.to_be_bytes());
        }
        q
    };
    ASK_FOR.chunks(7).map(ask).collect()
}

/// `None`: it is no answer, or it is about somebody else. A HomePod answers
/// for a Mac that sleeps, for example.
fn read_mdns(packet: &[u8], from: Ipv4Addr) -> Option<Clue> {
    let mut r = Reader { all: packet, at: 0 };
    let (_id, flags) = (r.number()?, r.number()?);
    if flags & 0x8000 == 0 {
        return None;
    }
    let (questions, a, b, c) = (r.number()?, r.number()?, r.number()?, r.number()?);
    for _ in 0..questions {
        r.name()?;
        r.at += 4;
    }
    let mut clue = Clue::default();
    let mut addresses = Vec::new();
    for _ in 0..(usize::from(a) + usize::from(b) + usize::from(c)).min(MOST_RECORDS) {
        // What came before a damaged record still counts.
        let Some((owner, kind, data)) = r.record() else { break };
        match kind {
            A => addresses.extend(<[u8; 4]>::try_from(&packet[data]).ok().map(Ipv4Addr::from)),
            PTR => {
                let Some(target) = (Reader { all: &packet[..data.end], at: data.start }).name() else { continue };
                let everything = owner.first().is_some_and(|l| l == "_services");
                let service = if everything { target.first() } else { owner.first() };
                note_service(&mut clue, service);
            }
            TXT => {
                note_service(&mut clue, owner.get(1));
                read_txt(&mut clue, &owner, &packet[data]);
            }
            _ => {}
        }
    }
    (addresses.is_empty() || addresses.contains(&from)).then_some(clue)
}

fn note_service(clue: &mut Clue, service: Option<&String>) {
    let plain = |s: &&String| s.starts_with('_') && s.len() <= 32 && s.bytes().all(|b| b.is_ascii_graphic());
    if let Some(s) = service.filter(plain).filter(|_| clue.services.len() < MOST_SERVICES) {
        clue.services.insert(s.to_ascii_lowercase());
    }
}

/// The remarks to one service. Each means something else by the same key.
fn read_txt(clue: &mut Clue, owner: &[String], data: &[u8]) {
    let [instance, service, ..] = owner else { return };
    let mut remarks = HashMap::new();
    let mut rest = data;
    while let Some((n, after)) = rest.split_first() {
        let Some((remark, after)) = after.split_at_checked(usize::from(*n)) else { break };
        rest = after;
        if let Some((k, v)) = String::from_utf8_lossy(remark).split_once('=') {
            remarks.insert(k.to_ascii_lowercase(), v.to_string());
        }
    }
    let remark = |key: &str| remarks.get(key).and_then(|v| text::name(v));
    let (name, model) = match service.to_ascii_lowercase().as_str() {
        "_airplay" | "_device-info" => (text::name(instance), remark("model")),
        "_raop" => (None, remark("am")),
        // Speakers that play together appear as one more device.
        "_googlecast" if remark("md").as_deref() != Some("Google Cast Group") => (remark("fn"), remark("md")),
        "_hap" => {
            clue.category = clue.category.or(remark("ci").and_then(|c| c.parse().ok()));
            (text::name(instance), remark("md"))
        }
        "_ipp" | "_printer" => (text::name(instance), remark("ty")),
        _ => return,
    };
    clue.fill(&Clue { name, model, ..Clue::default() });
}

struct Reader<'a> {
    all: &'a [u8],
    at: usize,
}

impl Reader<'_> {
    fn number(&mut self) -> Option<u16> {
        let b = self.all.get(self.at..self.at + 2)?;
        self.at += 2;
        Some(u16::from_be_bytes([b[0], b[1]]))
    }

    /// The parts of a name. A name may end by pointing to an earlier one.
    fn name(&mut self) -> Option<Vec<String>> {
        let mut out = Vec::new();
        let mut at = self.at;
        let mut end = None;
        // No honest name needs more steps, and a loop of pointers ends here.
        for _ in 0..40 {
            let n = usize::from(*self.all.get(at)?);
            match n {
                0 => {
                    self.at = end.unwrap_or(at + 1);
                    return Some(out);
                }
                1..=63 => {
                    out.push(String::from_utf8_lossy(self.all.get(at + 1..at + 1 + n)?).into_owned());
                    at += 1 + n;
                }
                192.. => {
                    end.get_or_insert(at + 2);
                    at = (n & 63) << 8 | usize::from(*self.all.get(at + 1)?);
                }
                _ => return None,
            }
        }
        None
    }

    /// Owner, type and where the data lies.
    fn record(&mut self) -> Option<(Vec<String>, u16, std::ops::Range<usize>)> {
        let owner = self.name()?;
        let kind = self.number()?;
        self.at += 6; // class and lifetime
        let n = usize::from(self.number()?);
        let data = self.at..self.at + n;
        self.all.get(data.clone())?;
        self.at += n;
        Some((owner, kind, data))
    }
}

// ---------------------------------------------------------------------------
// SSDP
// ---------------------------------------------------------------------------

const SEARCH: &str = "M-SEARCH * HTTP/1.1\r\nHOST: 239.255.255.250:1900\r\nMAN: \"ssdp:discover\"\r\nMX: 2\r\n\
                      ST: upnp:rootdevice\r\n\r\n";

/// Where the device describes itself, if that is at its own address.
fn own_page(answer: &[u8], from: Ipv4Addr) -> Option<String> {
    let answer = String::from_utf8_lossy(answer);
    let url = answer.lines().find_map(|l| {
        let (key, value) = l.split_once(':')?;
        key.trim().eq_ignore_ascii_case("location").then(|| value.trim())
    })?;
    let (host, _, _) = split_url(url).ok()?;
    (host == from.to_string() && url.len() <= 300).then(|| url.to_string())
}

struct Description {
    /// Of a type that everybody knows, not only the maker.
    standard: bool,
    clue: Clue,
}

fn read_description(page: &str) -> Option<Description> {
    // The first device is the whole; the ones inside it are its parts.
    let device = page.split_once("<device>")?.1;
    let tag = |name: &str| {
        let inside = device.split_once(&format!("<{name}>"))?.1.split_once("</")?.0;
        text::name(&text::unescape(inside))
    };
    Some(Description {
        standard: tag("deviceType").is_some_and(|t| t.starts_with("urn:schemas-upnp-org:")),
        clue: Clue {
            name: tag("friendlyName"),
            model: tag("modelName"),
            maker: tag("manufacturer"),
            about: tag("modelDescription"),
            ..Clue::default()
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const HERE: Ipv4Addr = Ipv4Addr::new(192, 168, 50, 21);

    fn name(parts: &[&str]) -> Vec<u8> {
        let mut out = Vec::new();
        for p in parts {
            out.push(p.len() as u8);
            out.extend(p.as_bytes());
        }
        out.push(0);
        out
    }

    fn record(owner: &[&str], kind: u16, data: &[u8]) -> Vec<u8> {
        let mut out = name(owner);
        out.extend(kind.to_be_bytes());
        out.extend([0, 1, 0, 0, 0, 120]);
        out.extend((data.len() as u16).to_be_bytes());
        out.extend(data);
        out
    }

    fn txt(remarks: &[&str]) -> Vec<u8> {
        remarks.iter().flat_map(|r| [&[r.len() as u8], r.as_bytes()].concat()).collect()
    }

    fn answer(records: &[Vec<u8>]) -> Vec<u8> {
        let mut out = vec![0, 0, 0x84, 0, 0, 0, 0, records.len() as u8, 0, 0, 0, 0];
        records.iter().for_each(|r| out.extend(r));
        out
    }

    const AIRPLAY: [&str; 4] = ["Jane’s Mac mini", "_airplay", "_tcp", "local"];

    #[test]
    fn a_mac_and_a_display() {
        let packet = answer(&[
            record(&["_services", "_dns-sd", "_udp", "local"], PTR, &name(&["_ssh", "_tcp", "local"])),
            record(&["_airplay", "_tcp", "local"], PTR, &name(&AIRPLAY)),
            record(&AIRPLAY, TXT, &txt(&["deviceid=00:00:5E:00:53:21", "model=Mac16,10", "flags"])),
            record(&["Janes-Mac", "local"], A, &HERE.octets()),
        ]);
        let c = read_mdns(&packet, HERE).unwrap();
        assert_eq!((c.name.as_deref(), c.model.as_deref()), (Some("Jane’s Mac mini"), Some("Mac16,10")));
        assert_eq!(c.services.iter().map(String::as_str).collect::<Vec<_>>(), ["_airplay", "_ssh"]);
        // The same words from another address: it speaks for a sleeping Mac.
        assert_eq!(read_mdns(&packet, Ipv4Addr::new(192, 168, 50, 22)), None);

        let cast = ["Example-Display-1234", "_googlecast", "_tcp", "local"];
        let packet = answer(&[record(&cast, TXT, &txt(&["md=Example Display", "fn=Kitchen display"]))]);
        let c = read_mdns(&packet, HERE).unwrap();
        assert_eq!((c.name.as_deref(), c.model.as_deref()), (Some("Kitchen display"), Some("Example Display")));
        let packet = answer(&[record(&cast, TXT, &txt(&["md=Google Cast Group", "fn=Downstairs"]))]);
        assert_eq!(read_mdns(&packet, HERE).unwrap().name, None);

        let lamp = ["Lamp", "_hap", "_tcp", "local"];
        let c = read_mdns(&answer(&[record(&lamp, TXT, &txt(&["ci=5", "md=L1"]))]), HERE).unwrap();
        assert_eq!((c.category, c.model.as_deref()), (Some(5), Some("L1")));
    }

    #[test]
    fn damaged_and_hostile_packets() {
        let whole = answer(&[
            record(&AIRPLAY, TXT, &txt(&["model=Mac16,10"])),
            record(&["_services", "_dns-sd", "_udp", "local"], PTR, &name(&["_ssh", "_tcp", "local"])),
        ]);
        for n in 0..whole.len() {
            read_mdns(&whole[..n], HERE);
            for bad in [0x00, 0x3f, 0x80, 0xc0, 0xff] {
                let mut p = whole.clone();
                p[n] = bad;
                read_mdns(&p, HERE);
            }
        }
        // A name that points to itself.
        let mut p = vec![0, 0, 0x84, 0, 0, 0, 0, 1, 0, 0, 0, 0];
        p.extend([0xc0, 12, 0, 12, 0, 1, 0, 0, 0, 0, 0, 0]);
        assert_eq!(read_mdns(&p, HERE), Some(Clue::default()));
        // Our own question comes back.
        assert_eq!(read_mdns(&questions()[0], HERE), None);

        let many: Vec<Vec<u8>> = (0..200)
            .map(|i| {
                let service = format!("_s{i}");
                record(&["_services", "_dns-sd", "_udp", "local"], PTR, &name(&[service.as_str(), "_tcp", "local"]))
            })
            .collect();
        assert_eq!(read_mdns(&answer(&many), HERE).unwrap().services.len(), MOST_SERVICES);
        let odd = ["A\u{202e}B\u{7}", "_airplay", "_tcp", "local"];
        let c = read_mdns(&answer(&[record(&odd, TXT, &txt(&[&format!("model={}", "x".repeat(200))]))]), HERE).unwrap();
        assert_eq!((c.name.as_deref(), c.model.unwrap().len()), (Some("AB"), 64));
    }

    #[test]
    fn only_a_device_s_own_page() {
        let page =
            |location: &str| own_page(format!("HTTP/1.1 200 OK\r\nLocation: {location}\r\n\r\n").as_bytes(), HERE);
        assert_eq!(page("http://192.168.50.21:9197/dmr").as_deref(), Some("http://192.168.50.21:9197/dmr"));
        for bad in [
            "http://192.168.50.1/reboot",
            "http://127.0.0.1:8480/",
            "https://192.168.50.21/",
            "http://192.168.50.21@192.168.50.1/",
            "http://192.168.50.21.example.com/",
            "",
        ] {
            assert_eq!(page(bad), None, "{bad}");
        }
        assert_eq!(own_page(b"HTTP/1.1 200 OK\r\n\r\n", HERE), None);
    }

    #[test]
    fn descriptions() {
        let page = "<root><device><deviceType>urn:schemas-upnp-org:device:MediaRenderer:1</deviceType>\
                    <friendlyName>Jane&apos;s &lt;b&gt; bar</friendlyName><manufacturer>Example</manufacturer>\
                    <modelName>EX-1</modelName><modelDescription>Example SOUNDBAR</modelDescription></device></root>";
        let d = read_description(page).unwrap();
        assert!(d.standard);
        assert_eq!(d.clue.name.as_deref(), Some("Jane's <b> bar"));
        assert_eq!((d.clue.model.as_deref(), d.clue.about.as_deref()), (Some("EX-1"), Some("Example SOUNDBAR")));
        assert!(!read_description("<device><modelName>EX").unwrap().standard);
        assert!(read_description("<html>").is_none());
    }

    #[test]
    fn questions_are_well_formed() {
        let q = questions();
        assert_eq!(q.len(), 2);
        for q in q {
            let mut r = Reader { all: &q, at: 12 };
            for _ in 0..7 {
                assert_eq!(r.name().unwrap().last().unwrap(), "local");
                assert_eq!((r.number(), r.number()), (Some(PTR), Some(0x8001)));
            }
            assert_eq!(r.at, q.len());
        }
    }
}
