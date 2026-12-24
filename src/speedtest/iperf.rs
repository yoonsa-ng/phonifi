//! Runs `iperf3` once and reads its JSON.

use crate::config::SpeedtestConfig;
use serde_json::Value;
use std::io::ErrorKind;
use std::process::Stdio;
use std::time::Duration;
use tokio::io::AsyncReadExt;
use tokio::process::{Child, Command};
use tokio::time::timeout;

/// Thirty seconds, the longest test, give about 20 kB.
const MAX_ANSWER: usize = 1 << 20;

#[derive(Debug, Clone, PartialEq)]
pub struct Measured {
    /// What arrived, not what was sent.
    pub mbps: f32,
    pub retransmits: Option<u32>,
    pub seconds: f32,
}

/// Why there is no result.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trouble {
    NotInstalled,
    /// It is installed but cannot work here.
    CannotRun,
    NoAnswer,
    Busy,
    BrokeOff,
    Nonsense,
}

impl Trouble {
    pub fn sentence(self, satellite: &str, host: &str) -> String {
        let device = format!("The device behind {satellite} ({host})");
        match self {
            Trouble::NotInstalled => "iperf3 is not installed on the machine Phoniquiti runs on.".into(),
            Trouble::CannotRun => "iperf3 could not work on the machine Phoniquiti runs on. The log says why.".into(),
            Trouble::NoAnswer => format!("{device} did not answer. It must be on and running: iperf3 --server"),
            Trouble::Busy => format!("{device} was busy with another test."),
            Trouble::BrokeOff => format!("The connection to the device behind {satellite} broke off during the test."),
            Trouble::Nonsense => "iperf3 gave an answer that made no sense. The log has it.".into(),
        }
    }
}

pub fn command(c: &SpeedtestConfig) -> Command {
    let mut command = Command::new("iperf3");
    command.args(["--client", &c.host, "--port", &c.port.to_string(), "--time", &c.seconds.to_string(), "--json"]);
    command
}

pub fn spawn(mut command: Command) -> Result<Child, Trouble> {
    // With --json it puts its complaints into the JSON as well.
    command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).kill_on_drop(true);
    command.spawn().map_err(|e| {
        tracing::warn!("cannot run iperf3: {e}");
        if e.kind() == ErrorKind::NotFound {
            Trouble::NotInstalled
        } else {
            Trouble::CannotRun
        }
    })
}

/// Waits for the end of the test. Beyond `limit` the program is killed.
pub async fn finish(mut child: Child, limit: Duration) -> Result<Measured, Trouble> {
    let mut text = Vec::new();
    let Some(stdout) = child.stdout.take() else { return Err(Trouble::CannotRun) };
    let read_all = timeout(limit, stdout.take(MAX_ANSWER as u64 + 1).read_to_end(&mut text)).await;
    // It has said everything, or will never stop.
    let _ = child.kill().await;
    match read_all {
        // iperf3 waits for minutes when nobody is there.
        Err(_) => Err(Trouble::NoAnswer),
        Ok(Err(e)) => {
            tracing::warn!("cannot read what iperf3 says: {e}");
            Err(Trouble::CannotRun)
        }
        Ok(Ok(_)) if text.len() > MAX_ANSWER => {
            tracing::warn!("iperf3 said more than a megabyte");
            Err(Trouble::Nonsense)
        }
        Ok(Ok(_)) => read(&text),
    }
}

fn read(text: &[u8]) -> Result<Measured, Trouble> {
    let nonsense = || {
        tracing::warn!("iperf3 said: {}", String::from_utf8_lossy(&text[..text.len().min(500)]).trim());
        Trouble::Nonsense
    };
    let v: Value = serde_json::from_slice(text).map_err(|_| nonsense())?;
    if let Some(error) = v.get("error") {
        tracing::warn!("iperf3: {error}");
        return Err(judge(&error.to_string()));
    }
    let received = &v["end"]["sum_received"];
    let number = |key: &str| received[key].as_f64().filter(|n| n.is_finite() && *n >= 0.0);
    let (bits, seconds) = number("bits_per_second").zip(number("seconds")).ok_or_else(nonsense)?;
    if bits == 0.0 {
        return Err(Trouble::BrokeOff);
    }
    if let Some(percent) = v["end"]["cpu_utilization_percent"]["host_total"].as_f64() {
        // A test that uses up its share of the processor measures that share.
        tracing::info!("iperf3 used {percent:.0}% of a processor core");
    }
    Ok(Measured {
        mbps: tenths(bits / 1e6),
        // Only some systems count them.
        retransmits: v["end"]["sum_sent"]["retransmits"].as_u64().and_then(|n| u32::try_from(n).ok()),
        seconds: tenths(seconds),
    })
}

pub fn tenths(n: f64) -> f32 {
    (n * 10.0).round() as f32 / 10.0
}

/// iperf3's wording changes between versions, so only a few words count.
fn judge(error: &str) -> Trouble {
    let says = |any: &[&str]| any.iter().any(|s| error.contains(s));
    if says(&["busy"]) {
        Trouble::Busy
    } else if says(&["unable to connect", "unable to send cookie"]) {
        Trouble::NoAnswer
    } else if says(&["unable to create a new", "unable to initialize", "parameter", "option"]) {
        Trouble::CannotRun
    } else {
        Trouble::BrokeOff
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// As iperf3 3.12 prints it, with one second of five and one stream.
    pub const GOOD: &str = r#"{
	"start":	{
		"connected":	[{
				"socket":	5,
				"local_host":	"192.168.50.2",
				"local_port":	43210,
				"remote_host":	"192.168.50.41",
				"remote_port":	5201
			}],
		"version":	"iperf 3.12",
		"system_info":	"Linux pi 6.1.0-example aarch64",
		"timestamp":	{
			"time":	"Thu, 15 Jan 2026 01:20:00 GMT",
			"timesecs":	1768440000
		},
		"connecting_to":	{
			"host":	"192.168.50.41",
			"port":	5201
		},
		"cookie":	"exampleexampleexampleexampleexample",
		"tcp_mss_default":	1448,
		"target_bitrate":	0,
		"fq_rate":	0,
		"sock_bufsize":	0,
		"sndbuf_actual":	16384,
		"rcvbuf_actual":	131072,
		"test_start":	{
			"protocol":	"TCP",
			"num_streams":	1,
			"blksize":	131072,
			"omit":	0,
			"duration":	5,
			"bytes":	0,
			"blocks":	0,
			"reverse":	0,
			"tos":	0,
			"target_bitrate":	0,
			"bidir":	0,
			"fqrate":	0
		}
	},
	"intervals":	[{
			"streams":	[{
					"socket":	5,
					"start":	0,
					"end":	1.000060,
					"seconds":	1.000060081,
					"bytes":	118489088,
					"bits_per_second":	947855759.5,
					"retransmits":	12,
					"snd_cwnd":	1150000,
					"rtt":	2500,
					"rttvar":	120,
					"pmtu":	1500,
					"omitted":	false,
					"sender":	true
				}],
			"sum":	{
				"start":	0,
				"end":	1.000060,
				"seconds":	1.000060081,
				"bytes":	118489088,
				"bits_per_second":	947855759.5,
				"retransmits":	12,
				"omitted":	false,
				"sender":	true
			}
		}],
	"end":	{
		"streams":	[{
				"sender":	{
					"socket":	5,
					"start":	0,
					"end":	5.000121,
					"seconds":	5.000121,
					"bytes":	588251136,
					"bits_per_second":	941179041.2,
					"retransmits":	31,
					"max_snd_cwnd":	1150000,
					"max_rtt":	3100,
					"min_rtt":	2100,
					"mean_rtt":	2600,
					"sender":	true
				},
				"receiver":	{
					"socket":	5,
					"start":	0,
					"end":	5.003417,
					"seconds":	5.000121,
					"bytes":	585203712,
					"bits_per_second":	935688493.6,
					"sender":	true
				}
			}],
		"sum_sent":	{
			"start":	0,
			"end":	5.000121,
			"seconds":	5.000121,
			"bytes":	588251136,
			"bits_per_second":	941179041.2,
			"retransmits":	31,
			"sender":	true
		},
		"sum_received":	{
			"start":	0,
			"end":	5.003417,
			"seconds":	5.003417,
			"bytes":	585203712,
			"bits_per_second":	935688493.6,
			"sender":	true
		},
		"cpu_utilization_percent":	{
			"host_total":	21.4,
			"host_user":	0.9,
			"host_system":	20.5,
			"remote_total":	18.2,
			"remote_user":	1.8,
			"remote_system":	16.4
		},
		"sender_tcp_congestion":	"cubic",
		"receiver_tcp_congestion":	"cubic"
	}
}
"#;

    fn failed(error: &str) -> String {
        format!("{{\"start\": {{\"connected\": []}}, \"intervals\": [], \"end\": {{}}, \"error\": \"{error}\"}}\n")
    }

    #[test]
    fn a_good_test() {
        let measured = Measured { mbps: 935.7, retransmits: Some(31), seconds: 5.0 };
        assert_eq!(read(GOOD.as_bytes()), Ok(measured.clone()));
        // Not every system counts what was sent twice.
        let plain = GOOD.replace("\"retransmits\"", "\"other\"");
        assert_eq!(read(plain.as_bytes()), Ok(Measured { retransmits: None, ..measured }));
    }

    #[test]
    fn errors_are_told_apart() {
        for (error, trouble) in [
            ("error - the server is busy running a test. try again later", Trouble::Busy),
            ("error - unable to connect to server: Connection refused", Trouble::NoAnswer),
            ("unable to connect to server: No route to host", Trouble::NoAnswer),
            (
                "unable to connect to server - server may have stopped running or use a different port, firewall \
                 issue, etc.: Connection timed out",
                Trouble::NoAnswer,
            ),
            ("error - unable to create a new stream: Read-only file system", Trouble::CannotRun),
            ("error - control socket has closed unexpectedly", Trouble::BrokeOff),
            ("error - unable to receive control message: Connection reset by peer", Trouble::BrokeOff),
            ("error - the server has terminated", Trouble::BrokeOff),
        ] {
            assert_eq!(read(failed(error).as_bytes()), Err(trouble), "{error}");
        }
        // It may break off after it has printed figures.
        let late = GOOD.replacen('{', "{ \"error\": \"error - unable to receive results\",", 1);
        assert_eq!(read(late.as_bytes()), Err(Trouble::BrokeOff));
        let nothing = GOOD.replace("935688493.6", "0");
        assert_eq!(read(nothing.as_bytes()), Err(Trouble::BrokeOff));
    }

    #[test]
    fn anything_else_is_nonsense() {
        let cut = &GOOD[..GOOD.len() / 2];
        let odd = GOOD.replace("935688493.6", "\"fast\"");
        let negative = GOOD.replace("935688493.6", "-1");
        for text in ["", " ", "iperf3: unrecognized option\n", "{}", "[]", "null", cut, &odd, &negative] {
            assert_eq!(read(text.as_bytes()), Err(Trouble::Nonsense), "{text}");
        }
        assert_eq!(read(b"\xff\xfe"), Err(Trouble::Nonsense));
    }

    #[test]
    fn the_arguments() {
        let c = SpeedtestConfig {
            host: "192.168.50.41".into(),
            port: 5202,
            every_minutes: 60,
            seconds: 7,
            wired_limit_mbps: 940,
            skip_while_in_use: vec![],
        };
        let command = command(&c);
        assert_eq!(command.as_std().get_program(), "iperf3");
        let args: Vec<_> = command.as_std().get_args().map(|a| a.to_str().unwrap()).collect();
        assert_eq!(args, ["--client", "192.168.50.41", "--port", "5202", "--time", "7", "--json"]);
    }
}
