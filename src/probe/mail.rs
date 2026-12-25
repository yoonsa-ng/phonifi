//! How the dashboard asks a helper for something, and gets the answer.
//!
//! A changed request file makes systemd start the helper, see `systemd/`. The
//! answer lies where only root can put a file, but its words come from the
//! internet or from the neighbours' radios, so they are read with suspicion.

use super::{Reply, Request};
use serde::{de::DeserializeOwned, Serialize};
use std::io::{ErrorKind, Read, Write};
use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::time::Instant;

const LOOK_EVERY: Duration = Duration::from_millis(200);
/// systemd starts a helper within a second, even on a busy Raspberry Pi.
const START_LIMIT: Duration = Duration::from_secs(15);
/// A helper writes its answer in one go. What is still nonsense after this
/// long stays nonsense.
const HALF_WRITTEN: Duration = Duration::from_secs(1);

/// The way to one helper and back.
#[derive(Debug, Clone)]
pub struct Mail {
    /// `None`: this program was not started by systemd, so nobody is listening.
    request: Option<PathBuf>,
    answer: PathBuf,
    /// The longest answer that is read.
    most: u64,
    start_limit: Duration,
}

/// Why there is no answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lost {
    /// Nobody took the request.
    NoHelper,
    CannotAsk,
    TooLong,
    Nonsense,
}

impl Lost {
    /// `job`: what the helper is for.
    pub fn sentence(self, job: &str) -> String {
        match self {
            Lost::NoHelper => {
                format!("The helper for {job} is not installed. The setup guide of Phoniquiti says how to add it.")
            }
            Lost::CannotAsk => format!("Phoniquiti could not ask the helper for {job}. The log says why."),
            Lost::TooLong => format!("The helper for {job} gave no answer in time. The log may say why."),
            Lost::Nonsense => format!("The helper for {job} gave an answer that made no sense."),
        }
    }
}

/// How a file was when it was last looked at. A helper that starts empties its
/// file, so a start shows too.
type Mark = Option<(SystemTime, u64)>;

impl Mail {
    pub fn for_speed() -> Self {
        Self::to("speed", 4 << 10)
    }

    /// Three hundred networks with long names take about 80 kB.
    pub fn for_neighbours() -> Self {
        Self::to("scan", 256 << 10)
    }

    /// The names are those in `systemd/phoniquiti-<name>.path` and `.service`.
    fn to(name: &str, most: u64) -> Self {
        let own = std::env::var("RUNTIME_DIRECTORY").ok();
        let own = own.as_deref().and_then(|dirs| dirs.split(':').next()).filter(|d| !d.is_empty()).map(PathBuf::from);
        Self {
            request: own.map(|dir| dir.join(format!("{name}.ask"))),
            answer: format!("/run/phoniquiti-{name}.json").into(),
            most,
            start_limit: START_LIMIT,
        }
    }

    /// Between two files in this folder, with little patience.
    #[cfg(test)]
    pub fn within(dir: &std::path::Path, start_limit: Duration) -> Self {
        Self { request: Some(dir.join("ask")), answer: dir.join("answer.json"), most: 4 << 10, start_limit }
    }

    /// Asks for `what` and waits for the answer, up to `patience`.
    pub async fn send<A: Serialize, T: DeserializeOwned>(&self, what: A, patience: Duration) -> Result<Reply<T>, Lost> {
        let request = Request { id: number(), ask: what };
        let mut mark = self.mark();
        self.put(&request)?;
        let asked = Instant::now();
        let (mut started, mut nonsense) = (false, None);
        loop {
            tokio::time::sleep(LOOK_EVERY).await;
            let new = self.mark();
            if new != mark {
                (mark, started) = (new, true);
                nonsense = None;
                match self.read() {
                    Ok(Some(reply)) if reply.id == request.id => return Ok(reply),
                    // It was still busy with an older request, and systemd
                    // does not notice what comes in meanwhile.
                    Ok(Some(_)) => self.put(&request)?,
                    Ok(None) => {}
                    // Or only half of it is there yet.
                    Err(Lost::Nonsense) => nonsense = Some(Instant::now()),
                    Err(e) => return Err(e),
                }
            }
            if !started && asked.elapsed() > self.start_limit {
                return Err(Lost::NoHelper);
            }
            if nonsense.is_some_and(|since| since.elapsed() > HALF_WRITTEN) {
                return Err(Lost::Nonsense);
            }
            if asked.elapsed() > patience {
                return Err(Lost::TooLong);
            }
        }
    }

    /// The last answer, whoever asked for it.
    pub fn last<T: DeserializeOwned>(&self) -> Option<Reply<T>> {
        self.read().ok().flatten()
    }

    fn mark(&self) -> Mark {
        let m = std::fs::metadata(&self.answer).ok()?;
        Some((m.modified().ok()?, m.len()))
    }

    /// Under another name first, so that it is whole when it appears.
    fn put<A: Serialize>(&self, request: &Request<A>) -> Result<(), Lost> {
        let path = self.request.as_ref().ok_or(Lost::NoHelper)?;
        let write = || {
            let new = path.with_extension("new");
            // Never through a link, wherever it leads.
            match std::fs::remove_file(&new) {
                Err(e) if e.kind() != ErrorKind::NotFound => return Err(e),
                _ => {}
            }
            let mut file = std::fs::File::create_new(&new)?;
            file.write_all(&serde_json::to_vec(request)?)?;
            std::fs::rename(&new, path)
        };
        write().map_err(|e| {
            tracing::warn!("cannot write {}: {e}", path.display());
            Lost::CannotAsk
        })
    }

    /// `None`: there is none, or not yet.
    fn read<T: DeserializeOwned>(&self) -> Result<Option<Reply<T>>, Lost> {
        let read = || {
            let file = std::fs::File::open(&self.answer)?;
            if !file.metadata()?.is_file() {
                return Err(ErrorKind::InvalidInput.into());
            }
            let mut text = Vec::new();
            file.take(self.most + 1).read_to_end(&mut text)?;
            Ok::<_, std::io::Error>(text)
        };
        match read() {
            Ok(text) if text.is_empty() => Ok(None),
            Ok(text) if text.len() as u64 > self.most => Err(Lost::Nonsense),
            Ok(text) => serde_json::from_slice(&text).map(Some).map_err(|_| Lost::Nonsense),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
            Err(e) => {
                tracing::warn!("cannot read {}: {e}", self.answer.display());
                Err(Lost::Nonsense)
            }
        }
    }
}

/// Never the same twice, also after a restart.
fn number() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos() as u64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};
    use std::path::Path;

    const SOON: Duration = Duration::from_millis(600);
    const LATER: Duration = Duration::from_secs(20);

    /// Plays systemd and the helper: `answer` turns each new request into the
    /// texts of the answer file, one after the other.
    fn helper(
        dir: &Path,
        answer: impl Fn(usize, Value) -> Vec<String> + Send + 'static,
    ) -> tokio::task::JoinHandle<()> {
        let dir = dir.to_path_buf();
        tokio::spawn(async move {
            let (mut seen, mut count) = (Vec::new(), 0);
            loop {
                tokio::time::sleep(Duration::from_millis(20)).await;
                let Ok(text) = std::fs::read(dir.join("ask")) else { continue };
                if text == seen {
                    continue;
                }
                for part in answer(count, serde_json::from_slice(&text).unwrap()) {
                    std::fs::write(dir.join("answer.json"), part).unwrap();
                    tokio::time::sleep(Duration::from_millis(250)).await;
                }
                (seen, count) = (text, count + 1);
            }
        })
    }

    async fn send(dir: &Path, patience: Duration) -> Result<Reply<u32>, Lost> {
        Mail::within(dir, SOON).send(json!({"seconds": 5}), patience).await
    }

    #[tokio::test]
    async fn there_and_back() {
        let dir = tempfile::tempdir().unwrap();
        // One from before must not be taken for the answer.
        std::fs::write(dir.path().join("answer.json"), r#"{"id":1,"at":2,"result":3}"#).unwrap();
        assert_eq!(Mail::within(dir.path(), SOON).last::<u32>().unwrap().result, 3);
        let h = helper(dir.path(), |_, r| {
            assert_eq!(r["ask"], json!({"seconds": 5}));
            let whole = format!(r#"{{"id":{},"at":7,"result":42}}"#, r["id"]);
            // Emptied at the start, then half of it, then all.
            vec!["".into(), whole[..whole.len() / 2].into(), whole]
        });
        for _ in 0..2 {
            let reply = send(dir.path(), LATER).await.unwrap();
            assert_eq!((reply.at, reply.result), (7, 42));
        }
        h.abort();
        assert!(!dir.path().join("ask.new").exists());
    }

    #[tokio::test]
    async fn nobody_there() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(send(dir.path(), LATER).await, Err(Lost::NoHelper));
        let nowhere = Mail { request: None, ..Mail::within(dir.path(), SOON) };
        assert_eq!(nowhere.send::<_, u32>(1, LATER).await, Err(Lost::NoHelper));
        let gone = Mail::within(&dir.path().join("no-such-folder"), SOON);
        assert_eq!(gone.send::<_, u32>(1, LATER).await, Err(Lost::CannotAsk));
        assert!(Lost::NoHelper.sentence("the scan").contains("is not installed"));
        assert_eq!(gone.last::<u32>(), None);
    }

    #[tokio::test]
    async fn it_starts_and_says_nothing_or_nonsense() {
        let long = "9".repeat(5000);
        for (text, lost) in [
            ("".to_string(), Lost::TooLong),
            ("{".into(), Lost::Nonsense),
            ("null".into(), Lost::Nonsense),
            ("\u{0}\u{0}".into(), Lost::Nonsense),
            (r#"{"id":ID,"at":7,"result":"fast"}"#.into(), Lost::Nonsense),
            (r#"{"id":ID,"at":7,"result":1,"more":1}"#.into(), Lost::Nonsense),
            (format!(r#"{{"id":ID,"at":7,"result":1}}{}"#, " ".repeat(5000)), Lost::Nonsense),
            (long, Lost::Nonsense),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let h = helper(dir.path(), move |_, r| vec![text.replace("ID", &r["id"].to_string())]);
            assert_eq!(send(dir.path(), Duration::from_secs(3)).await, Err(lost));
            h.abort();
        }
    }

    /// The helper was busy, so its first answer is to somebody else.
    #[tokio::test]
    async fn an_answer_to_an_older_request() {
        let dir = tempfile::tempdir().unwrap();
        let (ask, answer) = (dir.path().join("ask"), dir.path().join("answer.json"));
        let asked = |ask: PathBuf| async move {
            loop {
                tokio::time::sleep(Duration::from_millis(20)).await;
                if let Ok(text) = std::fs::read(&ask) {
                    std::fs::remove_file(&ask).unwrap();
                    return serde_json::from_slice::<Value>(&text).unwrap();
                }
            }
        };
        let h = tokio::spawn(async move {
            let first = asked(ask.clone()).await;
            std::fs::write(&answer, r#"{"id":5,"at":7,"result":1}"#).unwrap();
            // So it is asked once more.
            assert_eq!(asked(ask).await, first);
            std::fs::write(&answer, format!(r#"{{"id":{},"at":8,"result":2}}"#, first["id"])).unwrap();
        });
        assert_eq!(send(dir.path(), LATER).await.unwrap().result, 2);
        h.await.unwrap();
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn links_are_not_followed() {
        let dir = tempfile::tempdir().unwrap();
        let other = dir.path().join("somebody-elses");
        std::fs::write(&other, "precious").unwrap();
        std::os::unix::fs::symlink(&other, dir.path().join("ask.new")).unwrap();
        assert_eq!(send(dir.path(), LATER).await, Err(Lost::NoHelper));
        assert_eq!(std::fs::read_to_string(&other).unwrap(), "precious");
    }
}
