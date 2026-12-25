//! Phoniquiti: a dashboard for the NETGEAR Orbi Pro WiFi 6 (SXK80).
//!
//! ```text
//! Source ──raw poll──> parse ──RouterPoll──> poll::Engine ──Snapshot──> api
//! (router or demo)                          ▲  │      ▲
//! discover ──what devices say of themselves─┘  ▼      │
//!                                           History (SQLite)
//! ```

pub mod api;
pub mod config;
pub mod control;
pub mod demo;
pub mod discover;
pub mod extras;
pub mod fetch;
pub mod health;
pub mod history;
pub mod identify;
pub mod internet;
pub mod linespeed;
pub mod model;
pub mod neighbours;
pub mod netguard;
pub mod parse;
pub mod poll;
pub mod probe;
pub mod router;
pub mod score;
pub mod source;
pub mod speedtest;
pub mod store;
pub mod version;
