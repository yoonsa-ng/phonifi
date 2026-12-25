//! Phoniquiti's version. A build under test has four numbers: the last
//! shipped version plus a test number. Nothing has shipped yet, so 0.0.0.x.
//! A shipped release has three.

/// The full version, shown in the log, `/health` and the page.
pub const VERSION: &str = "0.0.0.13";
