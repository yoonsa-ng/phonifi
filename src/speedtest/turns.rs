//! Two speed tests at once would measure each other, so they take turns.

use std::sync::{Mutex, MutexGuard, PoisonError};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Who {
    Satellite,
    Internet,
}

impl Who {
    /// Why the other one has to wait.
    pub fn is_testing(self) -> String {
        match self {
            Who::Satellite => {
                "The speed of the satellite link is being tested right now. Try again in a moment.".into()
            }
            Who::Internet => "The speed of the internet is being tested right now. Try again in a moment.".into(),
        }
    }
}

#[derive(Default)]
pub struct Turns(Mutex<Option<Who>>);

impl Turns {
    fn now(&self) -> MutexGuard<'_, Option<Who>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// `false`: somebody else has it.
    pub fn take(&self, who: Who) -> bool {
        *self.now().get_or_insert(who) == who
    }

    /// Says nothing if somebody else has it.
    pub fn done(&self, who: Who) {
        let mut now = self.now();
        if *now == Some(who) {
            *now = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_after_the_other() {
        let t = Turns::default();
        assert!(t.take(Who::Satellite) && !t.take(Who::Internet));
        // Whoever was refused gives nothing back.
        t.done(Who::Internet);
        assert!(!t.take(Who::Internet));
        t.done(Who::Satellite);
        assert!(t.take(Who::Internet) && !t.take(Who::Satellite));
    }
}
