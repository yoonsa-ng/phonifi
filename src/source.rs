//! Where raw polls come from: the real router (`router::RouterLink`) or the
//! fictional one (`demo::DemoSource`). Both hand over the same text, so the
//! demo exercises everything the real thing does.

use crate::model::Ts;
use std::future::Future;

/// One raw poll.
#[derive(Debug, Clone)]
pub struct RawPoll {
    pub taken_at: Ts,
    /// Output of the router's `poll` command; see `docs/poll-format.md`. May
    /// hold bytes that are not UTF-8.
    pub text: Vec<u8>,
    /// Whether the configured device behind the satellite answered.
    /// `None`: none is configured.
    pub canary_ok: Option<bool>,
}

/// Why there is no poll. The text is shown to the owner.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SourceError {
    #[error("The router did not answer.")]
    Unreachable,
    #[error("The router refused Phoniquiti's key. A router reboot removes keys that are not in its boot image.")]
    KeyRefused,
    #[error("The router's identity changed. Check it before trusting it again.")]
    HostKeyChanged,
    #[error("The router took too long to answer.")]
    Timeout,
    #[error("The router's answer made no sense: {0}")]
    BadAnswer(String),
}

pub trait Source: Send {
    fn poll(&mut self) -> impl Future<Output = Result<RawPoll, SourceError>> + Send;
}
