//! `config.toml` and `aliases.json`. Everything personal lives in these two
//! files and nowhere in the code. `examples/` documents each setting.

use crate::model::Mac;
use anyhow::{bail, Context};
use serde::Deserialize;
use std::collections::HashMap;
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
            satellite_names: HashMap::new(),
            aliases_file: None,
        }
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
        for extra in ["poll_interval_s=1\n", "passwrod='x'\n"] {
            assert!(Config::parse(&format!("{ok}{extra}")).is_err(), "{extra}");
        }
        assert!(Config::parse(&ok.replace("192.168.1.1", "-oProxyCommand=x")).is_err());
    }
}
