//! `config.toml` and `aliases.json`. Everything personal lives in these two
//! files and nowhere in the code. `examples/` documents each setting.

use crate::model::Mac;
use anyhow::{bail, Context};
use serde::Deserialize;
use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub router: RouterConfig,
    #[serde(default)]
    pub server: ServerConfig,
    #[serde(default)]
    pub history: HistoryConfig,
    /// A device behind the satellite that is always on. It tells a hung
    /// satellite from a healthy one.
    pub canary: Option<CanaryConfig>,
    /// Measures what really gets through to a device behind the satellite.
    /// Without it the page shows only what the radios claim.
    pub speedtest: Option<SpeedtestConfig>,
    /// Asks whether the internet answers. Without it the page has only the
    /// router's word.
    pub internet: Option<InternetConfig>,
    /// Measures how fast the internet is. It moves a lot of data, so it is
    /// off without this.
    pub internet_speed: Option<InternetSpeedConfig>,
    /// Listens for other people's Wi-Fi networks with this computer's own
    /// Wi-Fi.
    pub neighbours: Option<NeighboursConfig>,
    #[serde(default)]
    pub controls: ControlsConfig,
    #[serde(default)]
    pub extras: ExtrasConfig,
    #[serde(default)]
    pub identify: IdentifyConfig,
    /// Names for satellites, by MAC address.
    #[serde(default)]
    pub satellite_names: HashMap<Mac, String>,
    #[serde(default)]
    pub aliases_file: Option<PathBuf>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RouterConfig {
    pub host: String,
    #[serde(default = "d_user")]
    pub user: String,
    #[serde(default = "d_ssh_port")]
    pub port: u16,
    pub key_file: PathBuf,
    /// Holds the router's host key. Phoniquiti refuses any other.
    pub known_hosts_file: PathBuf,
    #[serde(default = "d_interval")]
    pub poll_interval_s: u64,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct ServerConfig {
    pub bind: String,
    pub port: u16,
    /// Ranges allowed besides private addresses, such as a VPN's.
    pub allow_ranges: Vec<String>,
    /// Host names the page may be opened under, besides addresses, one-word
    /// names and home-network names.
    pub allow_hosts: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct HistoryConfig {
    pub database: PathBuf,
    pub keep_days: u32,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CanaryConfig {
    pub host: String,
    /// Any TCP port. A refused connection also proves the device is there.
    pub port: u16,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SpeedtestConfig {
    /// A wired device behind the satellite that runs `iperf3 --server`.
    pub host: String,
    #[serde(default = "d_iperf_port")]
    pub port: u16,
    /// 0: only when somebody presses the button.
    #[serde(default = "d_every")]
    pub every_minutes: u32,
    #[serde(default = "d_seconds")]
    pub seconds: u32,
    /// What the slowest cable on the way can carry. The satellite's link may
    /// be faster than any test over that cable can show.
    #[serde(default = "d_wired_limit")]
    pub wired_limit_mbps: u32,
    /// No test runs while another device is connected to one of these ports on
    /// this machine, such as a video server's. That goes for the button too.
    /// Programs in a container with its own network are not seen.
    #[serde(default)]
    pub skip_while_in_use: Vec<u16>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct InternetConfig {
    /// Addresses and ports outside the home that always answer. No names:
    /// then a broken name server would look like a broken line.
    pub check: Vec<SocketAddr>,
    pub every_s: u64,
}

impl Default for InternetConfig {
    fn default() -> Self {
        let check = [[1, 1, 1, 1], [8, 8, 8, 8]].map(|ip| SocketAddr::from((ip, 443)));
        Self { check: check.into(), every_s: 10 }
    }
}

/// Both this and `NeighboursConfig` need a helper beside the service, see
/// `src/probe.rs`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct InternetSpeedConfig {
    /// 0: only when somebody presses the button.
    pub every_hours: u32,
    /// How long each way takes.
    pub seconds: u32,
    /// What this computer's own cable can carry. The line may be faster.
    pub wired_limit_mbps: u32,
    /// As under `[speedtest]`.
    pub skip_while_in_use: Vec<u16>,
}

impl Default for InternetSpeedConfig {
    fn default() -> Self {
        Self { every_hours: 12, seconds: 5, wired_limit_mbps: 940, skip_while_in_use: vec![] }
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct NeighboursConfig {
    /// The card that listens. It should be on the owner's own Wi-Fi: that is
    /// how Phoniquiti knows which networks are not the neighbours'.
    pub interface: String,
    /// 0: only when somebody presses the button.
    pub every_minutes: u32,
    /// As under `[speedtest]`.
    pub skip_while_in_use: Vec<u16>,
}

impl Default for NeighboursConfig {
    fn default() -> Self {
        Self { interface: "wlan0".into(), every_minutes: 60, skip_while_in_use: vec![] }
    }
}

/// Which buttons work. All are off unless turned on.
#[derive(Debug, Clone, Copy, Default, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct ControlsConfig {
    pub disconnect: bool,
    pub reboot_satellite: bool,
    pub reboot_router: bool,
    /// The router's own.
    pub lights: bool,
    pub ports: bool,
    /// Keep devices out.
    pub block: bool,
    /// Apply the channels that "Optimize channels" proposes.
    pub channels: bool,
    /// On 5 GHz, also those where a router has to make way for radar.
    pub dfs_channels: bool,
}

fn d_iperf_port() -> u16 {
    5201
}
fn d_every() -> u32 {
    60
}
fn d_seconds() -> u32 {
    5
}
fn d_wired_limit() -> u32 {
    940
}
fn d_user() -> String {
    "root".into()
}
fn d_ssh_port() -> u16 {
    22
}
fn d_interval() -> u64 {
    10
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self { bind: "0.0.0.0".into(), port: 8480, allow_ranges: vec![], allow_hosts: vec![] }
    }
}

impl Default for HistoryConfig {
    fn default() -> Self {
        Self { database: "/var/lib/phoniquiti/phoniquiti.db".into(), keep_days: 30 }
    }
}

impl Config {
    pub fn load(path: &Path) -> anyhow::Result<Config> {
        let text = std::fs::read_to_string(path).with_context(|| format!("cannot read {}", path.display()))?;
        Config::parse(&text).with_context(|| format!("in {}", path.display()))
    }

    pub fn parse(text: &str) -> anyhow::Result<Config> {
        let c: Config = toml::from_str(text)?;
        if c.router.host.is_empty() || c.router.host.starts_with('-') || c.router.user.starts_with('-') {
            bail!("router.host and router.user must be plain names or addresses");
        }
        if !(5..=300).contains(&c.router.poll_interval_s) {
            bail!("router.poll_interval_s must be between 5 and 300");
        }
        if let Some(s) = &c.speedtest {
            if s.host.is_empty() || s.host.starts_with('-') {
                bail!("speedtest.host must be a plain name or address");
            }
            if !(1..=30).contains(&s.seconds) || (s.every_minutes != 0 && !(10..=1440).contains(&s.every_minutes)) {
                bail!("speedtest.seconds must be 1 to 30, and speedtest.every_minutes 0 or 10 to 1440");
            }
        }
        if let Some(i) = &c.internet {
            if i.check.is_empty() || i.check.len() > 4 || !(5..=60).contains(&i.every_s) {
                bail!("internet.check needs one to four addresses, and internet.every_s must be 5 to 60");
            }
        }
        if let Some(s) = &c.internet_speed {
            if s.every_hours > 168 || !crate::probe::speed::SECONDS.contains(&s.seconds) {
                bail!("internet_speed.every_hours must be 0 to 168, and internet_speed.seconds 3 to 15");
            }
        }
        if let Some(n) = &c.neighbours {
            if !crate::probe::scan::is_interface(&n.interface) {
                bail!("neighbours.interface must be the name of a Wi-Fi card, such as wlan0");
            }
            if n.every_minutes != 0 && !(10..=1440).contains(&n.every_minutes) {
                bail!("neighbours.every_minutes must be 0 or 10 to 1440");
            }
        }
        if let Some(url) = &c.extras.printer_status_url {
            crate::fetch::split_url(url).context("extras.printer_status_url")?;
        }
        if c.history.keep_days == 0 {
            bail!("history.keep_days must be at least 1");
        }
        Ok(c)
    }

    /// No good poll for this long means the page greys out: three polls, and
    /// at least 30 seconds.
    pub fn stale_after_s(&self) -> i64 {
        (self.router.poll_interval_s as i64 * 3).max(30)
    }

    /// The fictional network needs no router and keeps nothing on disk.
    pub fn demo() -> Config {
        Config {
            router: RouterConfig {
                host: "demo".into(),
                user: "demo".into(),
                port: 22,
                key_file: PathBuf::new(),
                known_hosts_file: PathBuf::new(),
                poll_interval_s: 5,
            },
            server: ServerConfig { bind: "127.0.0.1".into(), ..ServerConfig::default() },
            history: HistoryConfig { database: ":memory:".into(), keep_days: 30 },
            canary: Some(CanaryConfig { host: "demo".into(), port: 1 }),
            speedtest: Some(SpeedtestConfig {
                host: "demo".into(),
                port: d_iperf_port(),
                every_minutes: d_every(),
                seconds: d_seconds(),
                wired_limit_mbps: d_wired_limit(),
                skip_while_in_use: vec![],
            }),
            internet: Some(InternetConfig { every_s: 5, ..InternetConfig::default() }),
            internet_speed: Some(InternetSpeedConfig { every_hours: 6, ..Default::default() }),
            neighbours: Some(NeighboursConfig::default()),
            controls: ControlsConfig {
                disconnect: true,
                reboot_satellite: true,
                reboot_router: true,
                lights: true,
                ports: true,
                block: true,
                channels: true,
                dfs_channels: false,
            },
            extras: ExtrasConfig::default(),
            identify: IdentifyConfig::default(),
            satellite_names: HashMap::new(),
            aliases_file: None,
        }
    }
}

/// What the page shows beside the network. Nothing, unless it is named here.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct ExtrasConfig {
    /// The temperature, memory and disk of the computer Phoniquiti runs on.
    pub host: bool,
    /// Where a 3D printer's status can be read, as `http://host:port/path`.
    pub printer_status_url: Option<String>,
}

/// How Phoniquiti finds out what a device is.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct IdentifyConfig {
    /// Asks all devices, every five minutes. Otherwise only names and
    /// addresses are used.
    pub ask_devices: bool,
}

impl Default for IdentifyConfig {
    fn default() -> Self {
        Self { ask_devices: true }
    }
}

/// Friendly names by MAC address.
pub type Aliases = HashMap<Mac, String>;

pub fn load_aliases(path: &Path) -> anyhow::Result<Aliases> {
    let text = std::fs::read_to_string(path).with_context(|| format!("cannot read {}", path.display()))?;
    serde_json::from_str(&text).with_context(|| format!("in {}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_examples_load() {
        let c = Config::parse(include_str!("../examples/config.example.toml")).unwrap();
        assert_eq!((c.server.port, c.router.poll_interval_s, c.history.keep_days), (8480, 10, 30));
        let a: Aliases = serde_json::from_str(include_str!("../examples/aliases.example.json")).unwrap();
        assert!(!a.is_empty());
    }

    #[test]
    fn bad_settings_are_refused() {
        let ok = "[router]\nhost='192.168.1.1'\nkey_file='k'\nknown_hosts_file='h'\n";
        assert!(Config::parse(ok).is_ok());
        for extra in ["poll_interval_s=1\n", "passwrod='x'\n", "[extras]\nprinter_status_url='https://printer/'\n"] {
            assert!(Config::parse(&format!("{ok}{extra}")).is_err(), "{extra}");
        }
        assert!(Config::parse(&ok.replace("192.168.1.1", "-oProxyCommand=x")).is_err());
    }

    #[test]
    fn the_helpers_jobs() {
        let with = |extra: &str| {
            Config::parse(&format!("[router]\nhost='192.168.1.1'\nkey_file='k'\nknown_hosts_file='h'\n{extra}"))
        };
        let none = with("").unwrap();
        assert_eq!((none.internet_speed, none.neighbours), (None, None));
        let c = with("[internet_speed]\n[neighbours]\n").unwrap();
        let (s, n) = (c.internet_speed.unwrap(), c.neighbours.unwrap());
        assert_eq!((s.every_hours, s.seconds, s.wired_limit_mbps), (12, 5, 940));
        assert_eq!((n.interface.as_str(), n.every_minutes), ("wlan0", 60));
        assert!(with("[internet_speed]\nevery_hours=0\n[neighbours]\nevery_minutes=0\n").is_ok());
        for bad in ["every_hours=169", "every_hours=-1", "seconds=2", "seconds=16", "host='example.com'"] {
            assert!(with(&format!("[internet_speed]\n{bad}\n")).is_err(), "{bad}");
        }
        for bad in ["interface=''", "interface='-h'", "interface='a b'", "every_minutes=5", "every_minutes=1441"] {
            assert!(with(&format!("[neighbours]\n{bad}\n")).is_err(), "{bad}");
        }
    }

    #[test]
    fn the_internet_check() {
        let with = |extra: &str| {
            Config::parse(&format!("[router]\nhost='192.168.1.1'\nkey_file='k'\nknown_hosts_file='h'\n{extra}"))
        };
        assert_eq!(with("").unwrap().internet, None);
        assert_eq!(with("[internet]\n").unwrap().internet, Some(InternetConfig::default()));
        let own = with("[internet]\ncheck=['9.9.9.9:53']\nevery_s=30\n").unwrap().internet.unwrap();
        assert_eq!((own.check[0].to_string(), own.every_s), ("9.9.9.9:53".into(), 30));
        for bad in ["check=[]", "check=['example.com:443']", "check=['1.1.1.1']", "every_s=1", "every_s=600"] {
            assert!(with(&format!("[internet]\n{bad}\n")).is_err(), "{bad}");
        }
    }
}
