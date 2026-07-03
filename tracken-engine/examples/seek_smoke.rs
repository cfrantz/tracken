//! Smoke test for transport seek: play, jump, pause/resume, and
//! return-to-zero, asserting the playhead lands where it should.
//!
//! Run: `cargo run -p tracken-engine --example seek_smoke`

use std::thread::sleep;
use std::time::Duration;

fn main() {
    // Reuse the play_demo composition via a tiny local copy of its perf: an
    // empty performance with a fake end is enough — seek doesn't need events.
    let perf = tracken_core::Performance { events: vec![], end: 100.0 };
    let engine =
        tracken_engine::Engine::new(perf, std::path::Path::new("assets/GeneralUser_LV2.sf2"))
            .expect("engine");

    // Seek while paused: playhead reflects the jump.
    engine.seek_seconds(2.0);
    sleep(Duration::from_millis(100));
    let p = engine.playhead_seconds();
    assert!((p - 2.0).abs() < 0.05, "paused seek: expected ~2.0, got {p}");

    // Resume from the paused position (not from zero).
    engine.play();
    sleep(Duration::from_millis(300));
    let p = engine.playhead_seconds();
    assert!(p > 2.2 && p < 2.6, "resume: expected ~2.3-2.4, got {p}");
    assert!(engine.is_playing());

    // Seek while playing: playback continues from the target.
    engine.seek_seconds(10.0);
    sleep(Duration::from_millis(300));
    let p = engine.playhead_seconds();
    assert!(p > 10.2 && p < 10.6, "playing seek: expected ~10.3, got {p}");

    // Stop = pause; playhead holds.
    engine.stop();
    sleep(Duration::from_millis(150));
    let p1 = engine.playhead_seconds();
    sleep(Duration::from_millis(150));
    let p2 = engine.playhead_seconds();
    assert!(!engine.is_playing());
    assert!((p1 - p2).abs() < 0.001, "pause should hold the playhead");

    // play_from_start still rewinds.
    engine.play_from_start();
    sleep(Duration::from_millis(200));
    let p = engine.playhead_seconds();
    assert!(p < 0.5, "play_from_start: expected near 0, got {p}");

    println!("seek smoke test passed");
}
