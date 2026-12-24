//! Plain words for the event log.

use crate::model::SatState;

/// `1 device`, `5 devices`
pub fn counted(n: i64, what: &str) -> String {
    format!("{n} {what}{}", if n == 1 { "" } else { "s" })
}

/// `40 s`, `4 min`, `3 h`, `2 days`
pub fn duration(seconds: i64) -> String {
    match seconds.max(0) {
        s @ 0..60 => format!("{s} s"),
        s @ 60..5400 => format!("{} min", (s + 30) / 60),
        s @ 5400..172_800 => format!("{} h", (s + 1800) / 3600),
        s => counted((s + 43_200) / 86_400, "day"),
    }
}

/// What a satellite did to get into a state.
pub fn entered(state: SatState) -> &'static str {
    match state {
        SatState::Up => "is back",
        SatState::Degraded => "answers only some checks",
        SatState::Hung => "stopped answering",
        SatState::Down => "disconnected",
        SatState::Unknown => "cannot be seen",
    }
}

/// A duration whose beginning nobody may have seen.
pub fn lasted(seconds: i64, seen: bool) -> String {
    format!("{}{}", if seen { "" } else { "at least " }, duration(seconds))
}

/// ` (up for 3 h before)`
pub fn before(state: SatState, lasted: Option<String>) -> String {
    let was = match state {
        SatState::Up => "up",
        SatState::Degraded => "unsteady",
        SatState::Hung => "not answering",
        SatState::Down => "disconnected",
        SatState::Unknown => return String::new(),
    };
    lasted.map_or_else(String::new, |lasted| format!(" ({was} for {lasted} before)"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations() {
        for (seconds, text) in [
            (-5, "0 s"),
            (59, "59 s"),
            (60, "1 min"),
            (997, "17 min"),
            (5399, "90 min"),
            (5400, "2 h"),
            (86_400, "24 h"),
            (200_000, "2 days"),
            (i64::from(i32::MAX), "24855 days"),
        ] {
            assert_eq!(duration(seconds), text);
        }
    }
}
