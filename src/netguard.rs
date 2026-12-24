//! Who may talk to the page. There is no login, so two things keep strangers
//! out: where a request comes from, and the name it was sent to.

use crate::config::ServerConfig;
use anyhow::{bail, Context};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

/// Names only a home network hands out.
const HOME_NAMES: &[&str] = &[".local", ".lan", ".home", ".home.arpa", ".internal"];

/// The rules, from `server.allow_ranges` and `server.allow_hosts`.
#[derive(Debug)]
pub struct Guard {
    ranges: Vec<Cidr>,
    hosts: Vec<Host>,
}

impl Guard {
    pub fn new(config: &ServerConfig) -> anyhow::Result<Guard> {
        let ranges = config.allow_ranges.iter().map(|r| Cidr::parse(r));
        let hosts = config.allow_hosts.iter().map(|h| {
            Host::parse(h.trim()).with_context(|| format!("server.allow_hosts: \"{h}\" is not a plain host name"))
        });
        Ok(Guard {
            ranges: ranges.collect::<Result<_, _>>().context("server.allow_ranges")?,
            hosts: hosts.collect::<Result<_, _>>()?,
        })
    }

    /// Whether this address may use the page.
    pub fn ip_allowed(&self, ip: &IpAddr) -> bool {
        is_private(ip) || self.ranges.iter().any(|r| r.contains(ip))
    }

    /// Whether `host`, a Host header, is a name for this server. A web page
    /// anywhere can point its own domain name at a home address and then read
    /// the answers as if they were its own (DNS rebinding), but the browser
    /// still sends that domain as the Host.
    pub fn host_allowed(&self, host: &str) -> bool {
        let Some(host) = Host::parse(host) else { return false };
        self.hosts.contains(&host)
            || match &host {
                Host::Ip(ip) => self.ip_allowed(ip),
                Host::Name(n) => !n.contains('.') || HOME_NAMES.iter().any(|end| n.ends_with(end)),
            }
    }
}

/// Headers that proxies and tunnels add. A public tunnel on this machine
/// connects from loopback, so its headers are the only thing that gives it
/// away; no browser sends them itself.
pub fn is_proxy_header(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    matches!(name.as_str(), "forwarded" | "via" | "x-real-ip" | "cdn-loop")
        || name.starts_with("x-forwarded-")
        || name.starts_with("cf-")
}

/// `::ffff:a.b.c.d`, as a listener for both kinds of address sees IPv4, is
/// `a.b.c.d`.
fn canonical(ip: &IpAddr) -> IpAddr {
    match ip {
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map_or(*ip, IpAddr::V4),
        IpAddr::V4(_) => *ip,
    }
}

/// Loopback, home and link-local addresses. 100.64.0.0/10 is not among them:
/// an internet provider's other customers can have those.
fn is_private(ip: &IpAddr) -> bool {
    match canonical(ip) {
        IpAddr::V4(a) => a.is_loopback() || a.is_private() || a.is_link_local(),
        IpAddr::V6(a) => a.is_loopback() || a.is_unique_local() || a.is_unicast_link_local(),
    }
}

/// `10.8.0.0/24` or `fd00:1234::/48`.
#[derive(Debug, Clone, PartialEq)]
struct Cidr {
    net: IpAddr,
    prefix: u32,
}

impl Cidr {
    fn parse(s: &str) -> anyhow::Result<Cidr> {
        let parts = s.trim().split_once('/').and_then(|(ip, n)| Some((ip.parse::<IpAddr>().ok()?, number(n)?)));
        let Some((ip, prefix)) = parts else { bail!("\"{s}\" is not a range like 10.8.0.0/24") };
        let prefix = u32::from(prefix);
        // ::ffff:10.8.0.0/120 means 10.8.0.0/24.
        let (net, prefix) = match canonical(&ip) {
            IpAddr::V4(v4) if ip.is_ipv6() && prefix >= 96 => (IpAddr::V4(v4), prefix - 96),
            _ => (ip, prefix),
        };
        if prefix > if net.is_ipv4() { 32 } else { 128 } {
            bail!("\"{s}\" is not a range like 10.8.0.0/24");
        }
        if prefix == 0 {
            bail!("\"{s}\" would let in the whole internet");
        }
        Ok(Cidr { net, prefix })
    }

    fn contains(&self, ip: &IpAddr) -> bool {
        // The prefix is at least 1, so neither shift is by the full width.
        match (self.net, canonical(ip)) {
            (IpAddr::V4(n), IpAddr::V4(a)) => (u32::from(n) ^ u32::from(a)) >> (32 - self.prefix) == 0,
            (IpAddr::V6(n), IpAddr::V6(a)) => (u128::from(n) ^ u128::from(a)) >> (128 - self.prefix) == 0,
            _ => false,
        }
    }
}

/// A Host header without its port.
#[derive(Debug, Clone, PartialEq)]
enum Host {
    Ip(IpAddr),
    /// Lower case, without a final dot.
    Name(String),
}

impl Host {
    fn parse(s: &str) -> Option<Host> {
        if let Some((v6, port)) = s.strip_prefix('[').and_then(|s| s.split_once(']')) {
            let ip: Ipv6Addr = v6.parse().ok()?;
            let port_ok = port.is_empty() || port.strip_prefix(':').and_then(number).is_some();
            return port_ok.then(|| Host::Ip(canonical(&ip.into())));
        }
        let name = match s.split_once(':') {
            Some((name, port)) => number(port).map(|_| name)?,
            None => s,
        };
        let name = name.strip_suffix('.').unwrap_or(name).to_ascii_lowercase();
        if let Ok(ip) = name.parse::<Ipv4Addr>() {
            return Some(Host::Ip(ip.into()));
        }
        let plain = |part: &str| {
            !part.is_empty() && part.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        };
        name.split('.').all(plain).then_some(Host::Name(name))
    }
}

/// Digits only: `parse` alone would take `+80`.
fn number(s: &str) -> Option<u16> {
    s.bytes().all(|b| b.is_ascii_digit()).then(|| s.parse().ok())?
}

#[cfg(test)]
mod tests {
    use super::*;

    fn guard(ranges: &[&str], hosts: &[&str]) -> anyhow::Result<Guard> {
        let list = |v: &[&str]| v.iter().map(|s| s.to_string()).collect();
        Guard::new(&ServerConfig { allow_ranges: list(ranges), allow_hosts: list(hosts), ..Default::default() })
    }

    fn allows(g: &Guard, ip: &str) -> bool {
        g.ip_allowed(&ip.parse().unwrap())
    }

    #[test]
    fn home_addresses_pass_and_others_do_not() {
        let g = guard(&[], &[]).unwrap();
        for ip in [
            "127.0.0.1",
            "127.9.9.9",
            "10.1.2.3",
            "172.16.0.1",
            "172.31.255.255",
            "192.168.50.1",
            "169.254.10.20",
            "::1",
            "fc00::1",
            "fd12:3456::1",
            "fe80::1",
            "febf::1",
            "::ffff:192.168.50.7",
            "::ffff:127.0.0.1",
        ] {
            assert!(allows(&g, ip), "{ip}");
        }
        for ip in [
            "203.0.113.5",
            "0.0.0.0",
            "100.64.0.1",
            "100.127.255.254",
            "172.15.0.1",
            "172.32.0.1",
            "192.169.0.1",
            "169.253.0.1",
            "255.255.255.255",
            "::",
            "2001:db8::1",
            "fec0::1",
            "fe00::1",
            "::ffff:203.0.113.5",
            "::ffff:100.64.0.1",
            // The old "compatible" form is not the mapped one.
            "::192.168.50.7",
        ] {
            assert!(!allows(&g, ip), "{ip}");
        }
    }

    #[test]
    fn configured_ranges_pass() {
        let g =
            guard(&["100.64.0.0/10", " 2001:db8:1::/48 ", "203.0.113.7/32", "::ffff:198.51.100.0/120"], &[]).unwrap();
        for ip in [
            "100.64.0.0",
            "100.127.255.255",
            "::ffff:100.100.1.2",
            "2001:db8:1:ffff::9",
            "203.0.113.7",
            "198.51.100.200",
        ] {
            assert!(allows(&g, ip), "{ip}");
        }
        for ip in ["100.63.255.255", "100.128.0.0", "2001:db8:2::1", "203.0.113.6", "203.0.113.8", "198.51.101.1"] {
            assert!(!allows(&g, ip), "{ip}");
        }
    }

    #[test]
    fn bad_settings_stop_the_start() {
        for r in [
            "",
            "10.0.0.0",
            "10.0.0.0/",
            "10.0.0.0/33",
            "10.0.0.0/+8",
            "10.0.0/8",
            "fd00::/129",
            "x/8",
            "0.0.0.0/0",
            "::/0",
            "::ffff:0.0.0.0/96",
        ] {
            let e = guard(&["10.8.0.0/24", r], &[]).unwrap_err();
            assert!(format!("{e:#}").contains(&format!("server.allow_ranges: \"{r}\"")), "{e:#}");
        }
        for h in ["", "*", "*.example.com", "http://dash.example.com", "dash.example.com/", "a b", "x:y"] {
            assert!(guard(&[], &[h]).is_err(), "{h}");
        }
    }

    #[test]
    fn it_answers_to_its_own_names_only() {
        let g = guard(&["100.64.0.0/10"], &["Dash.Example.com"]).unwrap();
        for ok in [
            "192.168.50.2",
            "192.168.50.2:8480",
            "100.100.1.2:8480",
            "[fd00::5]:8480",
            "[::1]",
            "[::ffff:192.168.50.2]:8480",
            "localhost",
            "LOCALHOST:8480",
            "phoniquiti",
            "pi:8480",
            "phoniquiti.local:8480",
            "Pi.LAN.",
            "pi.home",
            "pi.home.arpa",
            "pi.internal",
            "dash.example.com",
            "DASH.example.COM:8480",
        ] {
            assert!(g.host_allowed(ok), "{ok}");
        }
        for no in [
            "",
            ":8480",
            ".",
            ".local",
            "attacker.example",
            "attacker.example:8480",
            "192.168.50.2.attacker.example",
            "local.attacker.example",
            "notlocal.example",
            "evil.xlocal",
            "dash.example.com.attacker.example",
            "xdash.example.com",
            "203.0.113.5",
            "0.0.0.0:8480",
            "[::]:8480",
            "[2001:db8::1]",
            "[::ffff:203.0.113.5]",
            "fd00::5",
            "[fd00::5",
            "[fd00::5]8480",
            "[x]",
            "pi:",
            "pi:x",
            "pi:+80",
            "pi:99999",
            "attacker.example#.local",
            "attacker.example/.local",
            "user@pi",
        ] {
            assert!(!g.host_allowed(no), "{no}");
        }
    }

    #[test]
    fn proxies_are_recognised() {
        for h in [
            "Forwarded",
            "X-Forwarded-For",
            "x-forwarded-host",
            "X-Forwarded-Proto",
            "X-Real-IP",
            "Via",
            "CF-Connecting-IP",
            "Cf-Ray",
            "Cdn-Loop",
        ] {
            assert!(is_proxy_header(h), "{h}");
        }
        for h in ["host", "origin", "accept", "content-type", "sec-fetch-site", "user-agent"] {
            assert!(!is_proxy_header(h), "{h}");
        }
    }
}
