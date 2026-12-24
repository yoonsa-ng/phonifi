//! A fictional network. The only data that may ever appear in screenshots or
//! other public material. LANE D. `demo/README.md` tells its story.

mod net;
mod seed;
mod story;
mod text;

use crate::history::History;
use crate::model::Ts;
use crate::source::{RawPoll, Source, SourceError};
pub use story::Scene;
use story::Story;

pub struct DemoSource {
    start: Ts,
    story: Story,
}

impl DemoSource {
    /// `start` is the demo's "now"; its story runs from there, or the scene
    /// named in `PHONIQUITI_DEMO_SCENE` is held for ever.
    pub fn new(start: Ts) -> Self {
        let scene = match std::env::var("PHONIQUITI_DEMO_SCENE").as_deref() {
            Err(std::env::VarError::NotPresent) | Ok("") => Scene::Story,
            Ok(name) => Scene::named(name).unwrap_or_else(|| {
                tracing::warn!("PHONIQUITI_DEMO_SCENE={name:?} is not a scene; showing the whole story");
                Scene::Story
            }),
            Err(e) => {
                tracing::warn!("PHONIQUITI_DEMO_SCENE: {e}; showing the whole story");
                Scene::Story
            }
        };
        Self::with_scene(start, scene)
    }

    pub fn with_scene(start: Ts, scene: Scene) -> Self {
        Self { start, story: Story { scene } }
    }

    /// The raw poll at a given moment. `poll` calls this with the real time.
    /// The same `start` and `now` always give the same bytes.
    pub fn at(&self, now: Ts) -> Result<RawPoll, SourceError> {
        // A clock that steps back must not lead before the beginning.
        let t = (now - self.start).max(0);
        if !self.story.reachable(t) {
            return Err(SourceError::Unreachable);
        }
        let canary_ok = Some(!self.story.state(net::Unit::Upstairs, t).is_dark());
        Ok(RawPoll { taken_at: now, text: text::poll(&self.story, self.start, t), canary_ok })
    }
}

impl Source for DemoSource {
    async fn poll(&mut self) -> Result<RawPoll, SourceError> {
        self.at(chrono::Utc::now().timestamp())
    }
}

/// Fill an empty store with the days before `now`.
pub fn seed_history(history: &dyn History, now: Ts) -> anyhow::Result<()> {
    // Evenings should be evenings where the demo is looked at.
    let here = chrono::DateTime::from_timestamp(now, 0).unwrap_or_default().with_timezone(&chrono::Local);
    seed::seed(history, now, 30, here.offset().local_minus_utc().into())
}
