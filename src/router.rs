//! The SSH link to the router: runs the system's `ssh` with one of the few
//! requests the router allows. `poll` reads; the others are the buttons.

use crate::config::{CanaryConfig, Config};
use crate::control::{Commander, NotDone, Order, Sending};
use crate::model::{Band, Move, Switch};
use crate::source::{RawPoll, Source, SourceError};
use anyhow::bail;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::net::TcpStream;
use tokio::process::Command;
use tokio::time::timeout;

const POLL_LIMIT: Duration = Duration::from_secs(9);
/// The router in turn has to wait for a satellite that may be half dead.
const ORDER_LIMIT: Duration = Duration::from_secs(20);
const HANG_UP_LIMIT: Duration = Duration::from_secs(1);
const CANARY_LIMIT: Duration = Duration::from_secs(2);
const MAX_ANSWER: usize = 1 << 20;
const MAX_COMPLAINT: usize = 16 << 10;
/// Characters of the router's own sentence that the owner gets to see.
const MAX_SENTENCE: usize = 200;
/// The system allows about 104 bytes, and ssh adds 17 while it sets one up.
const MAX_CONTROL_PATH: usize = 85;

/// How to reach the router.
#[derive(Clone)]
struct Line {
    /// Everything between `ssh` and the host.
    options: Vec<String>,
    host: String,
    /// The socket of the connection that stays open between polls.
    control: Option<PathBuf>,
}

pub struct RouterLink {
    line: Line,
    canary: Option<CanaryConfig>,
}

/// Sends the buttons' orders over the same connection as the polls.
pub struct RouterCommander {
    line: Line,
}

impl RouterLink {
    pub fn new(config: &Config) -> anyhow::Result<Self> {
        let control = if cfg!(unix) { control_path(config, std::env::var("RUNTIME_DIRECTORY").ok()) } else { None };
        Self::with_control(config, control)
    }

    fn with_control(config: &Config, control: Option<PathBuf>) -> anyhow::Result<Self> {
        let r = &config.router;
        let mut options: Vec<String> =
            ["-T", "-F", "none", "-p", &r.port.to_string(), "-l", &r.user].map(String::from).into();
        let nowhere = if cfg!(windows) { "NUL" } else { "/dev/null" };
        let mut set = |option: &str| options.extend(["-o".to_string(), option.to_string()]);
        for option in [
            "BatchMode=yes",
            "IdentitiesOnly=yes",
            "IdentityAgent=none",
            "StrictHostKeyChecking=yes",
            "UpdateHostKeys=no",
            "ConnectTimeout=5",
            "ServerAliveInterval=5",
            "ServerAliveCountMax=2",
            "ClearAllForwardings=yes",
            "ForwardAgent=no",
            "ForwardX11=no",
            "PermitLocalCommand=no",
        ] {
            set(option);
        }
        // Quoted, because ssh splits these values at spaces. And not `-i`: if
        // that file is missing, ssh tries the user's own keys instead.
        set(&format!("IdentityFile=\"{}\"", plain(&r.key_file)?));
        set(&format!("UserKnownHostsFile=\"{}\"", plain(&r.known_hosts_file)?));
        set(&format!("GlobalKnownHostsFile={nowhere}"));
        if let Some(path) = &control {
            set("ControlMaster=auto");
            set("ControlPersist=60");
            set(&format!("ControlPath=\"{}\"", plain(path)?));
        }
        Ok(Self { line: Line { options, host: r.host.clone(), control }, canary: config.canary.clone() })
    }

    pub fn commander(&self) -> RouterCommander {
        RouterCommander { line: self.line.clone() }
    }
}

impl Line {
    fn ssh(&self, last: &[&str]) -> Command {
        let mut command = Command::new("ssh");
        // The messages are matched, so they have to be in English.
        command.args(&self.options).args(last).env("LC_ALL", "C");
        command
    }

    /// `request`: one of those that `phoniquiti-gate` knows.
    fn request(&self, request: &str) -> Command {
        self.ssh(&["--", &self.host, request])
    }

    /// Close the shared connection, so that the next poll does not inherit
    /// whatever was wrong with it.
    async fn hang_up(&self) {
        let Some(path) = self.control.as_ref().filter(|p| p.exists()) else { return };
        let mut command = self.ssh(&["-O", "exit", "--", &self.host]);
        command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).kill_on_drop(true);
        let _ = timeout(HANG_UP_LIMIT, command.status()).await;
        let _ = std::fs::remove_file(path);
    }
}

impl Source for RouterLink {
    async fn poll(&mut self) -> Result<RawPoll, SourceError> {
        let canary = async {
            match &self.canary {
                Some(c) => Some(is_alive(&c.host, c.port, CANARY_LIMIT).await),
                None => None,
            }
        };
        let (answer, canary_ok) = tokio::join!(ask(self.line.request("poll"), POLL_LIMIT), canary);
        if answer.is_err() {
            self.line.hang_up().await;
        }
        Ok(RawPoll { taken_at: chrono::Utc::now().timestamp(), text: answer?, canary_ok })
    }
}

impl Commander for RouterCommander {
    fn send(&self, order: Order) -> Sending<'_> {
        // Unlike a failed poll, a failure here does not hang up: a poll may be
        // running over the same connection.
        Box::pin(async move { taken(run(self.line.request(&words(order)), ORDER_LIMIT).await) })
    }
}

/// The router's word for an order. Nothing in it comes from outside but the
/// digits of an address or a jack.
fn words(order: Order) -> String {
    match order {
        Order::Disconnect(mac) => format!("kick {mac}"),
        Order::RebootSatellite(mac) => format!("reboot-satellite {mac}"),
        Order::RebootRouter => "reboot-router".into(),
        Order::Off(Switch::Lights) => "lights off".into(),
        Order::On(Switch::Lights) => "lights on".into(),
        Order::Off(Switch::Port(n)) => format!("port-off {n}"),
        Order::On(Switch::Port(n)) => format!("port-on {n}"),
        Order::Off(Switch::Device(mac)) => format!("block {mac}"),
        Order::On(Switch::Device(mac)) => format!("unblock {mac}"),
        Order::Channel(Move { band: Band::G24, from, to }) => format!("channel 2.4 {from} {to}"),
        Order::Channel(Move { band: Band::G5, from, to }) => format!("channel 5 {from} {to}"),
    }
}

/// A path that ssh takes literally. On Windows it also accepts forward slashes,
/// which need no escaping.
fn plain(path: &Path) -> anyhow::Result<String> {
    let Some(s) = path.to_str() else { bail!("{} is not valid text", path.display()) };
    if s.is_empty() || s.starts_with(['-', '~']) || s.contains(|c: char| c.is_control() || "\"%$".contains(c)) {
        bail!("{s:?} cannot be used as a file name for ssh");
    }
    Ok(if cfg!(windows) { s.replace('\\', "/") } else { s.to_string() })
}

/// Where the shared connection's socket goes: a directory of its own that
/// nobody else can enter. `None`: do without.
fn control_path(config: &Config, runtime: Option<String>) -> Option<PathBuf> {
    let r = &config.router;
    let base = match runtime.as_deref().and_then(|dirs| dirs.split(':').next()).filter(|d| !d.is_empty()) {
        Some(dir) => PathBuf::from(dir),
        None => std::path::absolute(&r.key_file).ok()?.parent()?.to_path_buf(),
    };
    let dir = base.join("ssh");
    // One per target, so that a changed setting never meets an old connection.
    let name = format!("{}@{}:{}", r.user, r.host, r.port)
        .bytes()
        .fold(0xcbf2_9ce4_8422_2325_u64, |hash, b| (hash ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3));
    let path = dir.join(format!("{name:016x}"));
    if path.as_os_str().len() > MAX_CONTROL_PATH {
        tracing::warn!("{} is too long for a shared ssh connection; every poll will open its own", path.display());
        return None;
    }
    if let Err(e) = private_dir(&dir) {
        tracing::warn!("no shared ssh connection, {}: {e}", dir.display());
        return None;
    }
    Some(path)
}

fn private_dir(dir: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    #[cfg(unix)]
    std::fs::set_permissions(dir, std::os::unix::fs::PermissionsExt::from_mode(0o700))?;
    Ok(())
}

/// Connected and refused both prove that something is there.
async fn is_alive(host: &str, port: u16, limit: Duration) -> bool {
    match timeout(limit, TcpStream::connect((host, port))).await {
        Ok(Ok(_)) => true,
        Ok(Err(e)) => matches!(e.kind(), ErrorKind::ConnectionRefused | ErrorKind::ConnectionReset),
        Err(_) => false,
    }
}

async fn ask(command: Command, limit: Duration) -> Result<Vec<u8>, SourceError> {
    let ended = run(command, limit).await?;
    judge(ended.code, ended.text, &ended.complaint)
}

/// What is left of an ssh that ended by itself.
struct Ended {
    code: Option<i32>,
    text: Vec<u8>,
    /// From stderr.
    complaint: String,
}

async fn run(mut command: Command, limit: Duration) -> Result<Ended, SourceError> {
    command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
    let mut child = command.spawn().map_err(|e| {
        tracing::error!("cannot run ssh: {e}");
        SourceError::BadAnswer("the ssh program could not be started on this machine".into())
    })?;
    let (Some(stdout), Some(stderr)) = (child.stdout.take(), child.stderr.take()) else {
        return Err(SourceError::Unreachable);
    };
    let complaint = Arc::new(Mutex::new(Vec::new()));
    let listener = tokio::spawn(listen(stderr, complaint.clone()));

    let finished = timeout(limit, async {
        let mut text = Vec::new();
        stdout.take(MAX_ANSWER as u64 + 1).read_to_end(&mut text).await?;
        // Beyond the limit nobody reads on, and ssh would never end.
        let code = if text.len() > MAX_ANSWER { None } else { child.wait().await?.code() };
        std::io::Result::Ok((text, code))
    })
    .await;
    // Dropping `child` kills it. Some versions of ssh keep stderr open for as
    // long as the shared connection lives, so its end is not waited for.
    let _ = timeout(Duration::from_millis(200), listener).await;
    let complaint = String::from_utf8_lossy(&complaint.lock().map(|c| c.clone()).unwrap_or_default()).into_owned();
    if !complaint.trim().is_empty() {
        tracing::debug!("ssh says: {}", complaint.trim());
    }
    match finished {
        Err(_) => Err(SourceError::Timeout),
        Ok(Err(_)) => Err(SourceError::Unreachable),
        Ok(Ok((text, _))) if text.len() > MAX_ANSWER => {
            Err(SourceError::BadAnswer("it was longer than one megabyte".into()))
        }
        Ok(Ok((text, code))) => Ok(Ended { code, text, complaint }),
    }
}

async fn listen(mut from: impl AsyncRead + Unpin, into: Arc<Mutex<Vec<u8>>>) {
    let mut chunk = [0u8; 1024];
    while let Ok(n @ 1..) = from.read(&mut chunk).await {
        let Ok(mut all) = into.lock() else { return };
        if all.len() + n <= MAX_COMPLAINT {
            all.extend_from_slice(&chunk[..n]);
        }
    }
}

/// Whether it is a poll.
fn judge(code: Option<i32>, text: Vec<u8>, complaint: &str) -> Result<Vec<u8>, SourceError> {
    let bad = |what: &str| Err(SourceError::BadAnswer(what.into()));
    match (code, version(&text)) {
        (Some(0), Some("1")) => Ok(text),
        (Some(0), Some(_)) => bad("its script and this Phoniquiti are not from the same version"),
        (Some(0), None) => bad("there is no poll in it"),
        _ => Err(trouble(code, complaint)),
    }
}

/// Whether the router took an order. Its script prints `ok` or
/// `error: <sentence>`.
fn taken(ended: Result<Ended, SourceError>) -> Result<(), NotDone> {
    let unclear = || NotDone::Unclear("The router's answer did not arrive. The request may have got through.".into());
    let Ended { code, text, complaint } = match ended {
        Ok(ended) => ended,
        // ssh did not even start.
        Err(e @ SourceError::BadAnswer(_)) => return Err(NotDone::Refused(e.to_string())),
        Err(_) => return Err(unclear()),
    };
    let text = String::from_utf8_lossy(&text);
    if let Some(why) = text.lines().find_map(|l| l.strip_prefix("error:")) {
        return Err(NotDone::Refused(sentence(why)));
    }
    // Whatever happened to the connection afterwards.
    if text.lines().any(|l| l.trim_end() == "ok") {
        return Ok(());
    }
    if code == Some(0) {
        return Err(unclear());
    }
    let never_connected = ["connect to host", "resolve hostname", "kex_exchange"];
    Err(match trouble(code, &complaint) {
        SourceError::Timeout => unclear(),
        SourceError::Unreachable if !never_connected.iter().any(|s| complaint.contains(s)) => unclear(),
        e => NotDone::Refused(e.to_string()),
    })
}

/// The router's own words, fit to be shown.
fn sentence(raw: &str) -> String {
    let marks = |c: char| matches!(c, '\u{200e}' | '\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}');
    let clean: String = raw.trim().chars().filter(|c| !c.is_control() && !marks(*c)).take(MAX_SENTENCE).collect();
    if clean.trim().is_empty() {
        return "The router refused without saying why.".into();
    }
    clean
}

/// ssh ends with 255 for its own troubles, and otherwise with the code of the
/// router's script. What it wrote to stderr never goes into the error, which
/// is shown to everybody at home.
fn trouble(code: Option<i32>, complaint: &str) -> SourceError {
    let complaint = complaint.to_lowercase();
    let says = |any: &[&str]| any.iter().any(|s| complaint.contains(s));
    let bad = |what: &str| SourceError::BadAnswer(what.into());
    match code {
        Some(255) | None => {
            if says(&["host key verification failed", "host identification has changed", "host key is known"]) {
                SourceError::HostKeyChanged
            } else if says(&["no matching", "unable to negotiate"]) {
                SourceError::BadAnswer("it offers no encryption that this machine accepts".into())
            } else if says(&["permission denied (", "too many authentication failures", "load key", "no such identity"])
            {
                // With the bracket: a firewall also says "permission denied".
                SourceError::KeyRefused
            } else if says(&["not responding"]) {
                SourceError::Timeout
            } else {
                SourceError::Unreachable
            }
        }
        Some(_) if says(&["can't open", "not found", "no such file"]) => bad("its phoniquiti-gate script is missing"),
        Some(2) if says(&["refused"]) => bad("its script refused the request"),
        Some(_) => bad("its script failed"),
    }
}

/// The argument of `@@phoniquiti`, which comes first, or after a greeting.
fn version(text: &[u8]) -> Option<&str> {
    let start = std::str::from_utf8(&text[..text.len().min(4096)])
        .unwrap_or_else(|e| std::str::from_utf8(&text[..e.valid_up_to()]).unwrap_or_default());
    start.lines().find_map(|l| l.strip_prefix("@@phoniquiti ")).map(str::trim)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(extra: &str) -> Config {
        Config::parse(&format!(
            "[router]\nhost = '192.168.50.1'\nkey_file = '/var/lib/phoni quiti/router_key'\n\
             known_hosts_file = '/etc/phoni quiti/known_hosts'\n{extra}"
        ))
        .unwrap()
    }

    fn arguments(command: &Command) -> Vec<String> {
        command.as_std().get_args().map(|a| a.to_str().unwrap().to_string()).collect()
    }

    #[test]
    fn the_arguments() {
        let link = RouterLink::with_control(&config("port = 2222\nuser = 'admin'\n"), Some("/run/p/ssh/x".into()));
        let link = link.unwrap();
        let command = link.line.request("poll");
        assert_eq!(command.as_std().get_program(), "ssh");
        let args = arguments(&command);
        let nowhere = if cfg!(windows) { "GlobalKnownHostsFile=NUL" } else { "GlobalKnownHostsFile=/dev/null" };
        let mut expected = vec!["-T", "-F", "none", "-p", "2222", "-l", "admin"];
        for option in [
            "BatchMode=yes",
            "IdentitiesOnly=yes",
            "IdentityAgent=none",
            "StrictHostKeyChecking=yes",
            "UpdateHostKeys=no",
            "ConnectTimeout=5",
            "ServerAliveInterval=5",
            "ServerAliveCountMax=2",
            "ClearAllForwardings=yes",
            "ForwardAgent=no",
            "ForwardX11=no",
            "PermitLocalCommand=no",
            "IdentityFile=\"/var/lib/phoni quiti/router_key\"",
            "UserKnownHostsFile=\"/etc/phoni quiti/known_hosts\"",
            nowhere,
            "ControlMaster=auto",
            "ControlPersist=60",
            "ControlPath=\"/run/p/ssh/x\"",
        ] {
            expected.extend(["-o", option]);
        }
        expected.extend(["--", "192.168.50.1", "poll"]);
        assert_eq!(args, expected);

        // An order differs from a poll in its last word only.
        let m = "00:00:5E:00:53:10".parse().unwrap();
        for (order, request) in [
            (Order::Disconnect(m), "kick 00:00:5e:00:53:10"),
            (Order::RebootSatellite(m), "reboot-satellite 00:00:5e:00:53:10"),
            (Order::RebootRouter, "reboot-router"),
            (Order::Off(Switch::Lights), "lights off"),
            (Order::On(Switch::Lights), "lights on"),
            (Order::Off(Switch::Port(3)), "port-off 3"),
            (Order::On(Switch::Port(3)), "port-on 3"),
            (Order::Off(Switch::Device(m)), "block 00:00:5e:00:53:10"),
            (Order::On(Switch::Device(m)), "unblock 00:00:5e:00:53:10"),
            (Order::Channel(Move { band: Band::G24, from: 6, to: 11 }), "channel 2.4 6 11"),
            (Order::Channel(Move { band: Band::G5, from: 48, to: 52 }), "channel 5 48 52"),
        ] {
            *expected.last_mut().unwrap() = request;
            assert_eq!(arguments(&link.commander().line.request(&words(order))), expected);
        }

        let alone = RouterLink::with_control(&config(""), None).unwrap();
        assert!(!arguments(&alone.line.ssh(&[])).iter().any(|a| a.starts_with("Control")));
    }

    #[test]
    fn odd_file_names_are_refused() {
        for name in ["", "-oProxyCommand=x", "~/key", "a\"b", "%h", "${HOME}/key", "a\nb"] {
            assert!(plain(Path::new(name)).is_err(), "{name:?}");
        }
        assert_eq!(plain(Path::new("/a b/c")).unwrap(), "/a b/c");
        #[cfg(windows)]
        assert_eq!(plain(Path::new(r"D:\a b\c")).unwrap(), "D:/a b/c");
    }

    #[test]
    fn the_shared_connection_has_a_short_private_path() {
        let dir = tempfile::tempdir().unwrap();
        let mut c = config("");
        c.router.key_file = dir.path().join("router_key");
        let beside_the_key = control_path(&c, None);
        // The system's temporary directory can be too long by itself.
        if dir.path().as_os_str().len() < 60 {
            let path = beside_the_key.unwrap();
            assert_eq!(path.parent().unwrap(), dir.path().join("ssh"));
            assert!(path.parent().unwrap().is_dir());
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                assert_eq!(path.parent().unwrap().metadata().unwrap().permissions().mode() & 0o777, 0o700);
            }
            let runtime = tempfile::tempdir().unwrap();
            let dirs = if cfg!(unix) { format!("{}:/other", runtime.path().display()) } else { return };
            let other = control_path(&c, Some(dirs)).unwrap();
            assert_eq!(other.parent().unwrap(), runtime.path().join("ssh"));
            assert_eq!(other.file_name(), path.file_name());
            c.router.port = 2222;
            assert_ne!(control_path(&c, None).unwrap().file_name(), path.file_name());
        }
        c.router.key_file = dir.path().join("x".repeat(90)).join("router_key");
        assert_eq!(control_path(&c, None), None);
    }

    #[test]
    fn failures_are_told_apart() {
        use SourceError::*;
        let changed = "@@@@@@@\n@    WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED!     @\n@@@@@@@\n\
                       Host key verification failed.\r\n";
        for (complaint, error) in [
            (changed, HostKeyChanged),
            (
                "No ED25519 host key is known for 192.168.50.1 and you have requested strict checking.\r\n\
                 Host key verification failed.\r\n",
                HostKeyChanged,
            ),
            ("root@192.168.50.1: Permission denied (publickey).\r\n", KeyRefused),
            ("Received disconnect from 192.168.50.1 port 22:2: Too many authentication failures\r\n", KeyRefused),
            (
                "no such identity: /var/lib/phoniquiti/router_key: No such file or directory\r\n\
                 root@192.168.50.1: Permission denied (publickey).\r\n",
                KeyRefused,
            ),
            ("Load key \"/var/lib/phoniquiti/router_key\": error in libcrypto\r\n", KeyRefused),
            ("ssh: connect to host 192.168.50.1 port 22: Connection refused\r\n", Unreachable),
            ("ssh: connect to host 192.168.50.1 port 22: Connection timed out\r\n", Unreachable),
            ("ssh: connect to host 192.168.50.1 port 22: No route to host\r\n", Unreachable),
            ("ssh: connect to host 192.168.50.1 port 22: Permission denied\r\n", Unreachable),
            ("ssh: Could not resolve hostname orbi: Name or service not known\r\n", Unreachable),
            ("kex_exchange_identification: Connection closed by remote host\r\n", Unreachable),
            ("Timeout, server 192.168.50.1 not responding.\r\n", Timeout),
            ("", Unreachable),
        ] {
            assert_eq!(judge(Some(255), vec![], complaint), Err(error), "{complaint}");
        }
        assert_eq!(judge(None, vec![], ""), Err(Unreachable));
        let bad = |code, text: &str, complaint| match judge(Some(code), text.into(), complaint) {
            Err(BadAnswer(what)) => what,
            other => panic!("{other:?}"),
        };
        assert!(bad(255, "", "Unable to negotiate with 192.168.50.1 port 22: no matching host key type found.")
            .contains("encryption"));
        assert!(bad(2, "", "refused\n").contains("refused"));
        assert!(bad(2, "", "/bin/sh: can't open '/usr/sbin/phoniquiti-gate'\n").contains("missing"));
        assert!(bad(127, "", "-ash: phoniquiti-gate: not found\n").contains("missing"));
        assert!(bad(1, "", "SECRET").contains("failed"));
        assert!(bad(0, "", "").contains("no poll"));
        assert!(bad(0, "hello\n", "").contains("no poll"));
        assert!(bad(0, "@@phoniquiti 2\n@@end\n", "").contains("version"));
    }

    #[test]
    fn a_poll_passes_unchanged() {
        for text in [&b"@@phoniquiti 1\n@@end\n"[..], b"welcome\n@@phoniquiti 1\n@@leases\n\xff\xfe\n@@end\n"] {
            assert_eq!(judge(Some(0), text.to_vec(), "some warning").unwrap(), text);
        }
    }

    #[test]
    fn stderr_never_reaches_the_owner() {
        for code in [Some(255), Some(1), Some(2), Some(127), None] {
            for complaint in ["SECRET", "SECRET: Permission denied (publickey)", "SECRET not found", "refused SECRET"] {
                let error = judge(code, b"SECRET".to_vec(), complaint).unwrap_err();
                assert!(!error.to_string().contains("SECRET"), "{error}");
            }
        }
    }

    /// Not a test: the others run it in place of ssh.
    #[test]
    #[ignore]
    fn pretend_ssh() {
        use std::io::Write;
        match std::env::var("PRETEND").as_deref() {
            Ok("answer") => {
                println!("\n@@phoniquiti 1\n@@end");
                std::process::exit(0);
            }
            Ok("refuse") => {
                eprintln!("root@192.168.50.1: Permission denied (publickey).");
                std::process::exit(255);
            }
            Ok("babble") => {
                let block = [b'x'; 4096];
                while std::io::stdout().write_all(&block).is_ok() {}
            }
            Ok("order taken") => {
                println!("\nok");
                std::process::exit(0);
            }
            Ok("order refused") => {
                println!("\nerror: the satellite did not take the request");
                std::process::exit(1);
            }
            Ok("hang") => std::thread::sleep(Duration::from_secs(30)),
            _ => {}
        }
    }

    fn pretend(what: &str) -> Command {
        let mut c = Command::new(std::env::current_exe().unwrap());
        c.args(["--exact", "router::tests::pretend_ssh", "--ignored", "--nocapture"]).env("PRETEND", what);
        c
    }

    #[tokio::test]
    async fn running_a_program() {
        let long = Duration::from_secs(20);
        let text = ask(pretend("answer"), long).await.unwrap();
        assert_eq!(version(&text), Some("1"));
        assert_eq!(ask(pretend("refuse"), long).await, Err(SourceError::KeyRefused));
        assert!(
            matches!(ask(pretend("babble"), long).await, Err(SourceError::BadAnswer(what)) if what.contains("megabyte"))
        );
        let started = std::time::Instant::now();
        assert_eq!(ask(pretend("hang"), Duration::from_millis(500)).await, Err(SourceError::Timeout));
        assert!(started.elapsed() < Duration::from_secs(10));
        assert!(matches!(ask(Command::new("no-such-program-here"), long).await, Err(SourceError::BadAnswer(_))));
    }

    #[tokio::test]
    async fn sending_an_order() {
        let long = Duration::from_secs(20);
        assert_eq!(taken(run(pretend("order taken"), long).await), Ok(()));
        let refused = |why: &str| Err(NotDone::Refused(why.into()));
        let answer = taken(run(pretend("order refused"), long).await);
        assert_eq!(answer, refused("the satellite did not take the request"));
        assert_eq!(taken(run(pretend("refuse"), long).await), refused(&SourceError::KeyRefused.to_string()));
        // It may have got through before the time was up.
        let late = taken(run(pretend("hang"), Duration::from_millis(500)).await);
        assert!(matches!(late, Err(NotDone::Unclear(_))), "{late:?}");
        let answer = taken(run(Command::new("no-such-program-here"), long).await);
        assert!(matches!(answer, Err(NotDone::Refused(why)) if why.contains("could not be started")));
    }

    #[test]
    fn answers_to_an_order() {
        let answer = |code, text: &str, complaint: &str| {
            taken(Ok(Ended { code: Some(code), text: text.into(), complaint: complaint.into() }))
        };
        assert_eq!(answer(0, "ok\n", "some warning"), Ok(()));
        // The router was gone before it could say goodbye.
        assert_eq!(answer(255, "ok\n", "Connection to 192.168.50.1 closed by remote host.\r\n"), Ok(()));

        let why = |text: &str| match answer(1, text, "") {
            Err(NotDone::Refused(why)) => why,
            other => panic!("{other:?}"),
        };
        assert_eq!(why("error: reboots are turned off on this router\n"), "reboots are turned off on this router");
        assert_eq!(why("error: a\u{1b}[31mb\u{202e}c\u{7}\r\nok\n"), "a[31mbc");
        assert_eq!(why(&format!("error: {}\n", "é".repeat(5000))).chars().count(), 200);
        assert!(why("error: \u{7} \n").contains("without saying why"));

        // Never connected, so nothing can have happened.
        for complaint in [
            "ssh: connect to host 192.168.50.1 port 22: Connection timed out\r\n",
            "ssh: Could not resolve hostname orbi: Name or service not known\r\n",
            "kex_exchange_identification: Connection closed by remote host\r\n",
            "Host key verification failed.\r\n",
            "root@192.168.50.1: Permission denied (publickey).\r\n",
        ] {
            assert!(matches!(answer(255, "", complaint), Err(NotDone::Refused(_))), "{complaint}");
        }
        assert!(matches!(answer(2, "", "refused\n"), Err(NotDone::Refused(_))));
        assert!(matches!(answer(1, "", "SECRET"), Err(NotDone::Refused(why)) if !why.contains("SECRET")));
        // Everything else may have.
        for (code, text, complaint) in [
            (0, "", ""),
            (0, "okay\n", ""),
            (255, "", "Timeout, server 192.168.50.1 not responding.\r\n"),
            (255, "", "client_loop: send disconnect: Broken pipe\r\n"),
            (255, "", ""),
        ] {
            assert!(matches!(answer(code, text, complaint), Err(NotDone::Unclear(_))), "{complaint}");
        }
    }

    /// The router's script would refuse anything else, but it should never
    /// have to.
    #[test]
    fn only_known_requests_can_be_formed() {
        let is_mac = |s: &str| {
            s.len() == 17
                && s.bytes().enumerate().all(|(i, b)| match i % 3 {
                    2 => b == b':',
                    _ => b.is_ascii_digit() || (b'a'..=b'f').contains(&b),
                })
        };
        for n in 0..=255u8 {
            for bytes in [[n; 6], [n, 0, 0x0a, 0xff, !n, 0x20], [0x3b, 0x26, 0x24, n, 0x60, 0x7c]] {
                let mac = crate::model::Mac(bytes);
                assert!(words(Order::Disconnect(mac)).strip_prefix("kick ").is_some_and(is_mac));
                assert!(words(Order::RebootSatellite(mac)).strip_prefix("reboot-satellite ").is_some_and(is_mac));
                let device = Switch::Device(mac);
                assert!(words(Order::Off(device)).strip_prefix("block ").is_some_and(is_mac));
                assert!(words(Order::On(device)).strip_prefix("unblock ").is_some_and(is_mac));
            }
        }
        assert_eq!(words(Order::RebootRouter), "reboot-router");
        for n in [0, 1, u16::MAX] {
            for band in [Band::G24, Band::G5] {
                let request = words(Order::Channel(Move { band, from: n, to: n }));
                assert!(request.bytes().all(|b| b.is_ascii_digit() || b" .chanel".contains(&b)), "{request}");
            }
        }
    }

    /// With the real ssh, against somebody who hangs up at once.
    #[tokio::test]
    async fn a_poll_that_fails() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mut c = config("");
        c.router.host = "127.0.0.1".into();
        c.router.port = listener.local_addr().unwrap().port();
        let server = tokio::spawn(async move { while listener.accept().await.is_ok() {} });
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("socket");
        std::fs::write(&socket, "").unwrap();
        let mut link = RouterLink::with_control(&c, cfg!(unix).then(|| socket.clone())).unwrap();
        match link.poll().await {
            Err(SourceError::Unreachable) => assert!(cfg!(windows) || !socket.exists(), "the next poll starts afresh"),
            Err(SourceError::BadAnswer(what)) if what.contains("could not be started") => {}
            other => panic!("{other:?}"),
        }
        server.abort();
    }

    #[tokio::test]
    async fn the_canary() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        // Windows takes two seconds to report a refusal.
        let limit = Duration::from_secs(10);
        assert!(is_alive("127.0.0.1", port, limit).await);
        drop(listener);
        assert!(is_alive("127.0.0.1", port, limit).await, "refused is alive");
        assert!(!is_alive("127.0.0.1", port, Duration::ZERO).await, "silence is not");
    }
}
