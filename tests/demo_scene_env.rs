//! `PHONIQUITI_DEMO_SCENE`. Alone in its file, because the environment is
//! shared by every test of a process.

use phoniquiti::demo::{DemoSource, Scene};
use phoniquiti::source::Source;

#[tokio::test]
async fn the_environment_picks_a_scene() {
    const NOW: i64 = 1_768_440_000;
    let text = |s: &DemoSource| s.at(NOW + 400).map(|p| p.text);
    for (value, scene) in [
        ("", Scene::Story),
        ("calm", Scene::Calm),
        ("hung", Scene::Hung),
        ("down", Scene::Down),
        ("degraded", Scene::Degraded),
        ("unreachable", Scene::Unreachable),
        ("new-device", Scene::NewDevice),
        ("no such scene", Scene::Story),
    ] {
        std::env::set_var("PHONIQUITI_DEMO_SCENE", value);
        let chosen = DemoSource::new(NOW);
        // It is read once: a later change does nothing.
        std::env::set_var("PHONIQUITI_DEMO_SCENE", "calm");
        assert_eq!(text(&chosen), text(&DemoSource::with_scene(NOW, scene)), "{value:?}");
    }
    std::env::remove_var("PHONIQUITI_DEMO_SCENE");
    let mut live = DemoSource::new(chrono::Utc::now().timestamp());
    let poll = live.poll().await.unwrap();
    assert!((chrono::Utc::now().timestamp() - poll.taken_at) < 5 && poll.canary_ok == Some(true));
}
