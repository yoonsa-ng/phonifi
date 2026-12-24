//! Two things beside the network that share its fate: the computer Phoniquiti
//! runs on, and a 3D printer. Both are off until the settings name them, both
//! are only read, and only while somebody looks at the page.

use crate::api::{Answer, AppState};
use crate::config::ExtrasConfig;
use anyhow::{bail, Context};
use axum::extract::State;
use axum::routing::get;
use axum::{Json, Router};
use serde::Serialize;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::Mutex;

/// Several open pages cost no more than one.
const FRESH: Duration = Duration::from_secs(15);
const PRINTER_PATIENCE: Duration = Duration::from_secs(10);
/// A status is a few hundred bytes. Whatever sends more is no status.
const LARGEST_ANSWER: u64 = 64 * 1024;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Host {
    pub temperature_c: Option<f64>,
    pub memory_pct: Option<f64>,
    pub disk_free_bytes: Option<u64>,
    pub disk_total_bytes: Option<u64>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Printer {
    /// False: it is off, or its status made no sense. The rest is then empty.
    pub answers: bool,
    pub state: Option<String>,
    pub progress_pct: Option<f64>,
    pub remaining_s: Option<i64>,
    pub file: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
struct Seen {
    host: Option<Host>,
    printer: Option<Printer>,
}

pub struct Extras {
    config: ExtrasConfig,
    /// Where the history lies: that is the disk that matters.
    disk: PathBuf,
    demo: bool,
    last: Mutex<Option<(Instant, Seen)>>,
}

impl Extras {
    pub fn new(config: ExtrasConfig, database: &Path, demo: bool) -> Arc<Self> {
        let disk = database.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new(".")).to_path_buf();
        Arc::new(Extras { config, disk, demo, last: Mutex::new(None) })
    }

    /// Whoever comes second waits for the first one's answer.
    async fn seen(&self) -> Seen {
        let mut last = self.last.lock().await;
        if let Some((_, seen)) = last.as_ref().filter(|(at, _)| at.elapsed() < FRESH) {
            return seen.clone();
        }
        let seen = if self.demo { made_up() } else { self.look().await };
        *last = Some((Instant::now(), seen.clone()));
        seen
    }

    async fn look(&self) -> Seen {
        let host = async {
            match self.config.host {
                true => Some(host(&self.disk).await),
                false => None,
            }
        };
        let printer = async {
            let url = self.config.printer_status_url.as_deref()?;
            let answer = tokio::time::timeout(PRINTER_PATIENCE, fetch(url)).await;
            Some(answer.ok().and_then(Result::ok).and_then(|v| read_printer(&v)).unwrap_or_default())
        };
        let (host, printer) = tokio::join!(host, printer);
        Seen { host, printer }
    }
}

/// `GET /api/extras`.
pub fn routes() -> Router<AppState> {
    Router::new().route("/api/extras", get(extras))
}

async fn extras(State(s): State<AppState>) -> Answer {
    Ok(Json(json!(s.extras.seen().await)))
}

fn made_up() -> Seen {
    Seen {
        host: Some(Host {
            temperature_c: Some(51.6),
            memory_pct: Some(38.0),
            disk_free_bytes: Some(48_300_000_000),
            disk_total_bytes: Some(62_100_000_000),
        }),
        printer: Some(Printer {
            answers: true,
            state: Some("printing".into()),
            progress_pct: Some(42.0),
            remaining_s: Some(5_340),
            file: Some("cable-clip-x12".into()),
        }),
    }
}

// ---------------------------------------------------------------------------
// The computer
// ---------------------------------------------------------------------------

async fn host(disk: &Path) -> Host {
    let read = |path: &'static str| async move { tokio::fs::read_to_string(path).await.unwrap_or_default() };
    let space = async {
        let mut df = tokio::process::Command::new("df");
        df.arg("-Pk").arg(disk).env("LC_ALL", "C").stdin(std::process::Stdio::null()).kill_on_drop(true);
        let out = tokio::time::timeout(Duration::from_secs(3), df.output()).await.ok()?.ok()?;
        read_df(&String::from_utf8_lossy(&out.stdout))
    };
    let (temperature, memory, space) =
        tokio::join!(read("/sys/class/thermal/thermal_zone0/temp"), read("/proc/meminfo"), space);
    Host {
        temperature_c: read_temperature(&temperature),
        memory_pct: read_memory(&memory),
        disk_free_bytes: space.map(|s| s.0),
        disk_total_bytes: space.map(|s| s.1),
    }
}

fn read_temperature(text: &str) -> Option<f64> {
    let c = text.trim().parse::<f64>().ok()? / 1000.0;
    (-40.0..=150.0).contains(&c).then_some(c)
}

fn read_memory(text: &str) -> Option<f64> {
    let kb = |key: &str| {
        let line = text.lines().find_map(|l| l.strip_prefix(key)?.strip_prefix(':'))?;
        line.split_whitespace().next()?.parse::<f64>().ok()
    };
    let (total, free) = (kb("MemTotal")?, kb("MemAvailable")?);
    (total > 0.0 && free <= total).then(|| 100.0 * (total - free) / total)
}

/// Free and total bytes from `df -Pk`. "Free" is what is left for a program
/// without special rights.
fn read_df(text: &str) -> Option<(u64, u64)> {
    let mut numbers = text.lines().nth(1)?.split_whitespace().skip(1).map(|n| n.parse::<u64>().ok());
    let (total, _used, free) = (numbers.next()??, numbers.next()??, numbers.next()??);
    Some((free.checked_mul(1024)?, total.checked_mul(1024)?))
}

// ---------------------------------------------------------------------------
// The printer
// ---------------------------------------------------------------------------

/// `http://host:port/path` in its three parts. Nothing else is accepted.
pub fn split_url(url: &str) -> anyhow::Result<(&str, u16, &str)> {
    let rest = url.strip_prefix("http://").context("must begin with http://")?;
    let (place, path) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
    let (host, port) = match place.rsplit_once(':') {
        Some((host, port)) => (host, port.parse().context("has a port that is no number")?),
        None => (place, 80),
    };
    let plain = |c: char| c.is_ascii_alphanumeric() || ".-_".contains(c);
    if host.is_empty() || !host.chars().all(plain) || !url.chars().all(|c| c.is_ascii_graphic()) {
        bail!("must be http://name-or-address:port/path");
    }
    Ok((host, port, if path.is_empty() { "/" } else { path }))
}

/// One small question in the home network. HTTP/1.0, so that the answer comes
/// in one piece and the connection ends with it.
async fn fetch(url: &str) -> anyhow::Result<Value> {
    let (host, port, path) = split_url(url)?;
    let mut line = TcpStream::connect((host, port)).await?;
    line.write_all(format!("GET {path} HTTP/1.0\r\nHost: {host}\r\nAccept: application/json\r\n\r\n").as_bytes())
        .await?;
    let mut answer = Vec::new();
    line.take(LARGEST_ANSWER).read_to_end(&mut answer).await?;
    let answer = String::from_utf8_lossy(&answer);
    let (head, body) = answer.split_once("\r\n\r\n").context("no answer")?;
    if head.split_whitespace().nth(1) != Some("200") {
        bail!("refused");
    }
    Ok(serde_json::from_str(body)?)
}

/// Reads a plain `{state, progress, eta_seconds, filename}`, or what Moonraker
/// says to `/printer/objects/query?print_stats&display_status`.
fn read_printer(v: &Value) -> Option<Printer> {
    let short = |v: &Value, most: usize| {
        let text: String = v.as_str()?.trim().chars().take(most).collect();
        (!text.is_empty()).then_some(text)
    };
    let percent = |p: f64| (0.0..=100.0).contains(&p).then_some(p);
    if let Some(stats) = v.pointer("/result/status/print_stats") {
        let state = short(&stats["state"], 40)?;
        let part = v.pointer("/result/status/display_status/progress").and_then(Value::as_f64);
        let spent = stats["print_duration"].as_f64().unwrap_or(0.0);
        // At first the pace says nothing about the rest.
        let remaining = part.filter(|p| state == "printing" && (0.005..=1.0).contains(p) && spent > 60.0);
        return Some(Printer {
            answers: true,
            progress_pct: part.and_then(|p| percent(p * 100.0)),
            remaining_s: remaining.map(|p| (spent * (1.0 - p) / p) as i64),
            file: short(&stats["filename"], 200),
            state: Some(state),
        });
    }
    Some(Printer {
        answers: true,
        state: Some(short(&v["state"], 40).filter(|s| s != "unreachable")?),
        progress_pct: v["progress"].as_f64().and_then(percent),
        remaining_s: v["eta_seconds"].as_i64().filter(|s| *s >= 0),
        file: short(&v["filename"], 200),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::net::TcpListener;

    #[test]
    fn reads_the_computer() {
        assert_eq!(read_temperature("54530\n"), Some(54.53));
        assert_eq!((read_temperature(""), read_temperature("999999")), (None, None));
        let m = "MemTotal:        4000 kB\nMemFree:          100 kB\nMemAvailable:    3000 kB\n";
        assert_eq!(read_memory(m), Some(25.0));
        assert_eq!(read_memory("MemTotal: 4000 kB\n"), None);
        let df = "Filesystem 1024-blocks Used Available Capacity Mounted on\n/dev/root 1000 300 650 32% /\n";
        assert_eq!(read_df(df), Some((650 * 1024, 1000 * 1024)));
        assert_eq!((read_df(""), read_df("a\nb - - -")), (None, None));
    }

    #[test]
    fn reads_both_kinds_of_printer_status() {
        let plain = json!({"state": "printing", "progress": 40.5, "eta_seconds": 600, "filename": "clip", "x": 1});
        let p = read_printer(&plain).unwrap();
        assert_eq!(
            (p.answers, p.progress_pct, p.remaining_s, p.file.as_deref()),
            (true, Some(40.5), Some(600), Some("clip"))
        );

        let moonraker = |state: &str| {
            json!({"result": {"status": {
                "print_stats": {"state": state, "print_duration": 300.0, "filename": "clip.gcode"},
                "display_status": {"progress": 0.25}}}})
        };
        let p = read_printer(&moonraker("printing")).unwrap();
        assert_eq!((p.progress_pct, p.remaining_s), (Some(25.0), Some(900)));
        assert_eq!(read_printer(&moonraker("paused")).unwrap().remaining_s, None);

        for nonsense in [json!([]), json!({}), json!({"state": 5}), json!({"state": "unreachable"})] {
            assert_eq!(read_printer(&nonsense), None, "{nonsense}");
        }
        let long = read_printer(&json!({"state": "standby", "filename": "x".repeat(5000), "progress": 900})).unwrap();
        assert_eq!((long.file.unwrap().len(), long.progress_pct), (200, None));
    }

    #[test]
    fn only_plain_addresses_are_accepted() {
        assert_eq!(split_url("http://127.0.0.1:8791/status").unwrap(), ("127.0.0.1", 8791, "/status"));
        assert_eq!(split_url("http://printer").unwrap(), ("printer", 80, "/"));
        for bad in [
            "https://printer/",
            "printer/status",
            "http:///x",
            "http://a:b/",
            "http://u@h/",
            "http://h/a b",
            "http://h/\r\nX: y",
        ] {
            assert!(split_url(bad).is_err(), "{bad}");
        }
    }

    /// Says `answer` to whoever connects, once per connection.
    async fn printer_that_says(answer: &'static str) -> String {
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/status", l.local_addr().unwrap());
        tokio::spawn(async move {
            while let Ok((mut c, _)) = l.accept().await {
                let mut asked = [0; 512];
                let _ = c.read(&mut asked).await;
                let _ = c.write_all(answer.as_bytes()).await;
            }
        });
        url
    }

    #[tokio::test]
    async fn a_printer_that_is_off_is_no_error() {
        let look = |url: String| async move {
            let config = ExtrasConfig { host: false, printer_status_url: Some(url) };
            let seen = Extras::new(config, Path::new("x.db"), false).seen().await;
            assert_eq!(seen.host, None);
            seen.printer.unwrap()
        };
        let ok = printer_that_says("HTTP/1.1 200 OK\r\nContent-Length: 19\r\n\r\n{\"state\":\"standby\"}").await;
        assert_eq!(look(ok).await.state.as_deref(), Some("standby"));
        let broken = printer_that_says("HTTP/1.1 502 Bad Gateway\r\n\r\n{\"state\":\"standby\"}").await;
        assert_eq!(look(broken).await, Printer::default());
        assert_eq!(look(printer_that_says("nonsense").await).await, Printer::default());
        assert_eq!(look("http://127.0.0.1:1/".into()).await, Printer::default());
    }

    #[tokio::test]
    async fn nothing_is_asked_unless_the_settings_say_so() {
        let seen = Extras::new(ExtrasConfig::default(), Path::new("x.db"), false).seen().await;
        assert_eq!((seen.host, seen.printer), (None, None));
    }
}
