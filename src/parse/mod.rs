//! Turns the router's poll text into a `RouterPoll`. LANE A.

use crate::model::RouterPoll;

/// Never fails: what cannot be read is left out and named in `problems`.
pub fn parse_poll(_text: &[u8]) -> RouterPoll {
    RouterPoll::default()
}
