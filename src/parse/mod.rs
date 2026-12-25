//! Turns the router's poll text into a `RouterPoll`. The format is described
//! in `docs/poll-format.md`.
//!
//! Everything here is untrusted: device names come from whatever joins the
//! Wi-Fi.

mod devices;
mod json;
mod satellite;
mod sections;
mod stations;
mod system;
pub(crate) mod text;

use crate::model::RouterPoll;

const MAX_INPUT: usize = 1 << 20;
/// Longest list kept, whatever the router says.
const MAX_LIST: usize = 1000;

/// What could not be read, each thing once. Fixed sentences only, so nothing
/// a device sent can end up in the log this way.
#[derive(Default)]
struct Problems(Vec<&'static str>);

impl Problems {
    fn add(&mut self, what: &'static str) {
        if !self.0.contains(&what) {
            self.0.push(what);
        }
    }
}

/// Never fails: what cannot be read is left out and named in `problems`.
pub fn parse_poll(text: &[u8]) -> RouterPoll {
    let too_long = text.len() > MAX_INPUT;
    let text = String::from_utf8_lossy(&text[..text.len().min(MAX_INPUT)]);
    let sections = sections::Sections::split(&text);
    let complete = !too_long && sections.reached_end();

    let mut problems = Problems::default();
    if too_long {
        problems.add("The router's answer was too long, so the end of it was ignored.");
    } else if !complete {
        problems.add("The router's answer was cut off.");
    }
    let p = &mut problems;
    RouterPoll {
        system: system::system(&sections, p),
        internet: system::internet(&sections, p),
        radios: system::radios(&sections, p),
        stations: stations::stations(&sections, p),
        satellites: satellite::satellites(&sections, p),
        satellite_clients: satellite::clients(&sections, p),
        devices: devices::devices(&sections, p),
        leases: devices::leases(&sections, p),
        link_events: satellite::link_events(&sections),
        ports: system::ports(&sections, p),
        jacks: system::jacks(&sections, p),
        air: system::air(&sections, p),
        channels: system::channels(&sections, p),
        switches: system::switches(&sections, p),
        complete,
        problems: problems.0.into_iter().map(String::from).collect(),
    }
}
