//! Phoniquiti: a dashboard for the NETGEAR Orbi Pro WiFi 6 (SXK80).
//!
//! ```text
//! Source ──raw poll──> parse ──RouterPoll──> poll::Engine ──Snapshot──> api
//! (router or demo)                             │      ▲
//!                                              ▼      │
//!                                           History (SQLite)
//! ```

pub mod api;
pub mod config;
pub mod control;
pub mod demo;
pub mod extras;
pub mod health;
pub mod history;
pub mod model;
pub mod netguard;
pub mod parse;
pub mod poll;
pub mod router;
pub mod score;
pub mod source;
pub mod speedtest;
pub mod store;
pub mod version;
