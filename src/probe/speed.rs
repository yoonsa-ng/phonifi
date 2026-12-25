//! How fast the internet is: several `curl` at once fetch random data from
//! Cloudflare's public speed test, and then send it some.
//!
//! What flows while the speed still climbs is thrown away. Nothing is saved
//! and nothing is sent that says who is asking: `curl` introduces itself as
//! `curl`, as it does everywhere.

use serde::{Deserialize, Serialize};
use std::io::{ErrorKind, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::ops::RangeInclusive;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

const HOST: &str = "speed.cloudflare.com";
/// Connections at once. One alone rarely fills a fast line, and a processor
/// core can only do the encryption of a few. More than this only costs work.
const LANES: usize = 6;
/// The server refuses to give 100 MB or more at once, and somebody who asks for
/// this much a few dozen times has to wait for an hour. A lane that is done
/// with it begins again.
const PORTION: u64 = 99_999_999;
/// While the speed climbs. This part of the time does not count.
const CLIMB: Duration = Duration::from_millis(1500);
/// The first byte may take this long.
const PATIENCE: Duration = Duration::from_secs(10);
const KNOCKS: usize = 5;
/// How long each way takes. The climb has to fit in twice.
pub const SECONDS: RangeInclusive<u32> = 3..=15;

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Ask {
    /// Each way.
    pub seconds: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Speeds {
    pub down_mbps: f32,
    pub up_mbps: f32,
    /// To the server and back, before the line was full.
    pub ms: Option<f32>,
    /// Everything that was fetched and sent.
    pub bytes: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Trouble {
    /// `curl` is missing.
    NoProgram,
    NoAnswer,
    /// The server is there but does not want to.
    Refused,
    BrokeOff,
    /// The two are not from the same version.
    BadRequest,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Way {
    Down,
    Up,
}

/// Starts `curl` for one portion.
type Tool = fn(Way, Ipv4Addr, u32) -> Command;

pub fn measure(ask: Ask) -> Result<Speeds, Trouble> {
    if !SECONDS.contains(&ask.seconds) {
        return Err(Trouble::BadRequest);
    }
    let server = find()?;
    let ms = knock(SocketAddr::from((server, 443)));
    let (down_mbps, fetched) = flow(curl, Way::Down, server, ask.seconds, CLIMB)?;
    let (up_mbps, sent) = flow(curl, Way::Up, server, ask.seconds, CLIMB)?;
    Ok(Speeds { down_mbps, up_mbps, ms, bytes: fetched + sent })
}

// ---------------------------------------------------------------------------
// The server
// ---------------------------------------------------------------------------

fn plain_curl(limit_s: u32) -> Command {
    let mut c = Command::new("curl");
    // -q comes first, or somebody's own settings count. The home network is
    // on the short addresses only, and the helper's cage goes by them.
    c.args(["-q", "--ipv4", "--silent", "--fail", "--http1.1", "--connect-timeout", "5"]);
    c.args(["--max-time", &limit_s.to_string()]);
    c
}

/// The server's address, from the system's name server. In the cage that one
/// is out of reach if it is in the home, such as the router. Then a public one
/// is asked, by address.
fn find() -> Result<Ipv4Addr, Trouble> {
    let mut trouble = Trouble::NoAnswer;
    for public in [false, true] {
        let mut c = plain_curl(10);
        if public {
            c.args(["--doh-url", "https://1.1.1.1/dns-query"]);
        }
        c.args(["--write-out", "%{remote_ip}", &format!("https://{HOST}/__down?bytes=0")]);
        let answer = c.stdin(Stdio::null()).stderr(Stdio::null()).output().map_err(cannot_run)?;
        if answer.status.success() {
            return address(&answer.stdout).ok_or(Trouble::NoAnswer);
        }
        trouble = judge(answer.status);
        if trouble != Trouble::NoAnswer {
            break;
        }
    }
    Err(trouble)
}

fn address(text: &[u8]) -> Option<Ipv4Addr> {
    let ip: Ipv4Addr = std::str::from_utf8(text).ok()?.trim().parse().ok()?;
    (!ip.is_private() && !ip.is_loopback() && !ip.is_link_local() && !ip.is_unspecified()).then_some(ip)
}

/// The middle one of a few connections, in milliseconds.
fn knock(server: SocketAddr) -> Option<f32> {
    let mut times: Vec<f32> = (0..KNOCKS)
        .filter_map(|_| {
            let started = Instant::now();
            TcpStream::connect_timeout(&server, Duration::from_secs(2)).ok()?;
            Some(started.elapsed().as_secs_f32() * 1000.0)
        })
        .collect();
    times.sort_by(f32::total_cmp);
    times.get(times.len() / 2).map(|ms| (ms * 10.0).round() / 10.0)
}

fn curl(way: Way, server: Ipv4Addr, limit_s: u32) -> Command {
    let mut c = plain_curl(limit_s);
    c.args(["--resolve", &format!("{HOST}:443:{server}")]);
    // A Raspberry Pi has no hardware for AES. This cipher is made for such
    // processors, and four to five times as fast there.
    c.args(["--tlsv1.3", "--tls13-ciphers", "TLS_CHACHA20_POLY1305_SHA256"]);
    match way {
        Way::Down => c.arg(format!("https://{HOST}/__down?bytes={PORTION}")),
        // Without "Expect", which curl would send and then wait for a word.
        Way::Up => {
            c.args(["--request", "POST", "--header", "Expect:", "--upload-file", "-", &format!("https://{HOST}/__up")])
        }
    };
    c
}

fn cannot_run(e: std::io::Error) -> Trouble {
    eprintln!("cannot run curl: {e}");
    Trouble::NoProgram
}

/// By curl's exit code.
fn judge(status: ExitStatus) -> Trouble {
    eprintln!("curl: {status}");
    match status.code() {
        // The server answered with an error, such as "too many requests".
        Some(22) => Trouble::Refused,
        // It does not know an option: too old, or built without them.
        Some(2 | 4) => Trouble::NoProgram,
        // No name, no connection, too late.
        Some(5 | 6 | 7 | 28 | 35) => Trouble::NoAnswer,
        _ => Trouble::BrokeOff,
    }
}

// ---------------------------------------------------------------------------
// The flow
// ---------------------------------------------------------------------------

/// Several lanes in one direction.
struct Flow {
    tool: Tool,
    way: Way,
    server: Ipv4Addr,
    limit_s: u32,
    bytes: AtomicU64,
    /// Lanes that still work.
    alive: AtomicUsize,
    over: AtomicBool,
    trouble: Mutex<Option<Trouble>>,
    running: [Mutex<Option<Child>>; LANES],
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Mbit/s without the climb, and all bytes with it.
fn flow(tool: Tool, way: Way, server: Ipv4Addr, seconds: u32, climb: Duration) -> Result<(f32, u64), Trouble> {
    let f = Flow {
        tool,
        way,
        server,
        limit_s: seconds + PATIENCE.as_secs() as u32,
        bytes: AtomicU64::new(0),
        alive: AtomicUsize::new(LANES),
        over: AtomicBool::new(false),
        trouble: Mutex::new(None),
        running: Default::default(),
    };
    let mbps = std::thread::scope(|s| {
        for slot in &f.running {
            s.spawn(|| {
                if let Err(trouble) = f.lane(slot) {
                    *lock(&f.trouble) = Some(trouble);
                }
                f.alive.fetch_sub(1, Relaxed);
            });
        }
        let mbps = f.watch(Duration::from_secs(seconds.into()), climb);
        f.end();
        mbps
    })?;
    Ok((mbps, f.bytes.load(Relaxed)))
}

impl Flow {
    fn watch(&self, length: Duration, climb: Duration) -> Result<f32, Trouble> {
        let failed = |otherwise| Err(lock(&self.trouble).unwrap_or(otherwise));
        let asked = Instant::now();
        while self.bytes.load(Relaxed) == 0 {
            if self.alive.load(Relaxed) == 0 || asked.elapsed() > PATIENCE {
                return failed(Trouble::NoAnswer);
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        let began = Instant::now();
        std::thread::sleep(climb);
        let (before, from) = (self.bytes.load(Relaxed), Instant::now());
        std::thread::sleep(length.saturating_sub(began.elapsed()));
        let (after, to) = (self.bytes.load(Relaxed), Instant::now());
        // Whatever was in the pipes went out into nothing.
        if after == before || self.alive.load(Relaxed) == 0 {
            return failed(Trouble::BrokeOff);
        }
        let mbps = (after - before) as f64 * 8.0 / 1e6 / (to - from).as_secs_f64();
        Ok((mbps * 10.0).round() as f32 / 10.0)
    }

    fn end(&self) {
        self.over.store(true, Relaxed);
        for slot in &self.running {
            if let Some(child) = &mut *lock(slot) {
                let _ = child.kill();
            }
        }
    }

    /// Moves one portion after the other until it is over.
    fn lane(&self, slot: &Mutex<Option<Child>>) -> Result<(), Trouble> {
        let mut block = vec![0; 64 << 10];
        while !self.over.load(Relaxed) {
            let mut c = (self.tool)(self.way, self.server, self.limit_s);
            c.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
            match self.way {
                Way::Down => c.stdout(Stdio::piped()),
                Way::Up => c.stdin(Stdio::piped()),
            };
            let mut child = c.spawn().map_err(cannot_run)?;
            let (from, to) = (child.stdout.take(), child.stdin.take());
            *lock(slot) = Some(child);
            if self.over.load(Relaxed) {
                // It came too late to be stopped with the others.
                self.end();
            }
            if let Some(mut from) = from {
                while let Ok(n @ 1..) = from.read(&mut block) {
                    self.bytes.fetch_add(n as u64, Relaxed);
                }
            }
            if let Some(mut to) = to {
                self.pour(&mut to, &block);
            }
            let status = wait(slot);
            if !self.over.load(Relaxed) && !status.is_some_and(|s| s.success()) {
                return Err(status.map_or(Trouble::BrokeOff, judge));
            }
        }
        Ok(())
    }

    /// What has left the pipe may still wait in the system's own buffers.
    /// Those fill up during the climb, which does not count.
    fn pour(&self, to: &mut impl Write, block: &[u8]) {
        let mut left = PORTION;
        while left > 0 {
            let n = left.min(block.len() as u64) as usize;
            match to.write(&block[..n]) {
                Ok(n @ 1..) => {
                    left -= n as u64;
                    self.bytes.fetch_add(n as u64, Relaxed);
                }
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                _ => break,
            }
        }
    }
}

/// In short looks, so that `end` can get at it.
fn wait(slot: &Mutex<Option<Child>>) -> Option<ExitStatus> {
    loop {
        if let Some(status) = lock(slot).as_mut()?.try_wait().ok()? {
            return Some(status);
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SERVER: Ipv4Addr = Ipv4Addr::new(192, 0, 2, 1);
    const SHORT: Duration = Duration::from_millis(200);

    /// Not a test: the others run it in place of curl.
    #[test]
    #[ignore]
    fn pretend_curl() {
        let block = [0; 8192];
        match std::env::var("PRETEND").as_deref() {
            Ok("pour") => while std::io::stdout().write_all(&block).is_ok() {},
            Ok("drain") => {
                std::io::copy(&mut std::io::stdin().lock(), &mut std::io::sink()).unwrap();
            }
            Ok("hang") => std::thread::sleep(Duration::from_secs(60)),
            Ok(code) => std::process::exit(code.parse().unwrap()),
            Err(_) => {}
        }
    }

    fn pretend(what: &str) -> Command {
        let mut c = Command::new(std::env::current_exe().unwrap());
        // --quiet: what it says before it starts would count as data.
        c.args(["--exact", "probe::speed::tests::pretend_curl", "--ignored", "--nocapture", "--quiet"]);
        c.env("PRETEND", what);
        c
    }

    #[test]
    fn both_ways() {
        for (way, tool) in [(Way::Down, (|_, _, _| pretend("pour")) as Tool), (Way::Up, |_, _, _| pretend("drain"))] {
            let started = Instant::now();
            let (mbps, bytes) = flow(tool, way, SERVER, 1, SHORT).unwrap();
            assert!(mbps > 1.0 && bytes > 100_000, "{way:?}: {mbps} {bytes}");
            // All of them were stopped.
            assert!(started.elapsed() < Duration::from_secs(20));
        }
    }

    #[test]
    fn what_goes_wrong() {
        let failed = |way, tool: Tool| flow(tool, way, SERVER, 1, SHORT).unwrap_err();
        // Its first words are not data: a real curl has none.
        for (tool, trouble) in [
            ((|_, _, _| pretend("22")) as Tool, Trouble::Refused),
            (|_, _, _| pretend("7"), Trouble::NoAnswer),
            (|_, _, _| pretend("56"), Trouble::BrokeOff),
            (|_, _, _| Command::new("no-such-program-here"), Trouble::NoProgram),
        ] {
            for way in [Way::Up, Way::Down] {
                assert_eq!(failed(way, tool), trouble, "{way:?}");
            }
        }
        // What the pipes take in is no upload. All of them are full by the end
        // of a real climb, also where programs start slowly.
        let hung = flow(|_, _, _| pretend("hang"), Way::Up, SERVER, 3, CLIMB);
        assert_eq!(hung.unwrap_err(), Trouble::BrokeOff);
    }

    #[test]
    fn only_sensible_requests() {
        for seconds in [0, 1, 2, 16, u32::MAX] {
            assert_eq!(measure(Ask { seconds }), Err(Trouble::BadRequest));
        }
    }

    #[test]
    fn the_servers_address() {
        assert_eq!(address(b"203.0.113.9\n"), Some(Ipv4Addr::new(203, 0, 113, 9)));
        for bad in [&b""[..], b"example.com", b"192.168.50.1", b"127.0.0.1", b"0.0.0.0", b"2001:db8::9", b"\xff"] {
            assert_eq!(address(bad), None);
        }
    }

    #[test]
    fn a_door_that_is_shut() {
        let door = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let at = door.local_addr().unwrap();
        assert!(knock(at).is_some_and(|ms| ms < 1000.0));
        drop(door);
        assert_eq!(knock(at), None);
    }

    /// Nothing may tell who is asking.
    #[test]
    fn the_arguments() {
        for way in [Way::Down, Way::Up] {
            let c = curl(way, SERVER, 15);
            let args: Vec<_> = c.get_args().map(|a| a.to_str().unwrap()).collect();
            assert_eq!((c.get_program().to_str(), args[0]), (Some("curl"), "-q"));
            let all = args.join(" ");
            assert!(all.contains("--resolve speed.cloudflare.com:443:192.0.2.1"));
            for telling in ["agent", "referer", "phoniquiti", "cookie"] {
                assert!(!all.to_lowercase().contains(telling), "{all}");
            }
            let headers: Vec<_> =
                args.iter().zip(&args[1..]).filter(|(a, _)| **a == "--header").map(|(_, h)| *h).collect();
            assert_eq!(headers, if way == Way::Up { vec!["Expect:"] } else { vec![] });
            let url = args.last().unwrap();
            assert_eq!(*url == "https://speed.cloudflare.com/__up", way == Way::Up, "{url}");
        }
    }
}
