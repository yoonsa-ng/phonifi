//! Whether the router is too hot. Its chip slows itself down from 95 °C on, so
//! the warning comes a little earlier.

use crate::model::{EventKind, Ts};

pub const HOT_C: f32 = 90.0;
/// Not the same as `HOT_C`, or it would be hot and cool in turns.
const COOL_C: f32 = 85.0;
/// One reading is no reason for a warning.
const FOR_S: i64 = 60;

#[derive(Debug, Default)]
pub struct Heat {
    pub hot: bool,
    /// Since when it has been beyond the limit that would change `hot`.
    since: Option<Ts>,
    highest: f32,
}

impl Heat {
    /// Takes a reading. `Some`: what to write down, and for which time.
    pub fn read(&mut self, now: Ts, celsius: Option<f32>) -> Option<(Ts, EventKind, String)> {
        // Without a reading, nothing is known, and nothing changes.
        let t = celsius?;
        if self.hot {
            self.highest = self.highest.max(t);
        }
        let turning = if self.hot { t < COOL_C } else { t >= HOT_C };
        if !turning {
            self.since = None;
            return None;
        }
        let since = *self.since.get_or_insert(now);
        if now - since < FOR_S {
            return None;
        }
        self.since = None;
        self.hot = !self.hot;
        if self.hot {
            self.highest = t;
            return Some((since, EventKind::RouterHot, format!("The router is hot: {t:.0} °C")));
        }
        let text = format!("The router has cooled down to {t:.0} °C. It was up to {:.0} °C", self.highest);
        Some((since, EventKind::RouterCooled, text))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_takes_a_minute_and_a_clear_difference() {
        let mut heat = Heat::default();
        let mut said = vec![];
        let readings = [
            (0, 91.0),
            (30, 89.0), // not for a minute yet
            (60, 90.0),
            (110, 96.0),
            (120, 93.0),
            (130, 97.4),
            (200, 86.0), // neither hot nor cool
            (300, 86.0),
            (310, 84.0),
            (320, 86.0),
            (400, 84.0),
            (470, 70.0),
            (600, 65.0),
        ];
        for (at, t) in readings {
            said.extend(heat.read(at, Some(t)));
            assert!(heat.read(at, None).is_none());
        }
        assert_eq!(
            said,
            [
                (60, EventKind::RouterHot, "The router is hot: 93 °C".to_string()),
                (400, EventKind::RouterCooled, "The router has cooled down to 70 °C. It was up to 97 °C".to_string()),
            ]
        );
        assert!(!heat.hot);
    }
}
