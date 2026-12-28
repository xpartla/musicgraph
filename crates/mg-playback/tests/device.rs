//! Needs a sound device, so it never runs by default:
//! `cargo test -p mg-playback --test device -- --ignored --nocapture`
//!
//! It plays silence.

use std::sync::Arc;
use std::thread::sleep;
use std::time::{Duration, Instant};

use mg_core::{AudioBuffer, SAMPLE_RATE, StemId};
use mg_playback::{CpalBackend, Engine, Track};

#[test]
#[ignore = "needs a sound device"]
fn needs_device_the_clock_runs_at_real_time() {
    let audio = Arc::new(AudioBuffer::new(
        SAMPLE_RATE,
        2,
        vec![0.0; SAMPLE_RATE as usize * 2 * 6],
    ));
    let track = Track {
        id: StemId::Mix,
        audio,
    };
    let opened = Instant::now();
    let engine = Engine::new(CpalBackend::new(), None, vec![track]).unwrap();
    println!("opened in {:?}", opened.elapsed());
    engine.play();
    let wait = |until: f64| {
        let started = Instant::now();
        while engine.position() < until {
            assert_eq!(engine.take_error(), None);
            assert!(started.elapsed() < Duration::from_secs(10), "stuck");
            sleep(Duration::from_millis(1));
        }
        Instant::now()
    };
    // The clock follows what the device reports, and WSLg's latency has been seen
    // to grow by half a second while playing, so this can only be a rough check.
    let (from, to) = (wait(2.0), wait(5.0));
    let took = (to - from).as_secs_f64();
    println!("3 s of audio took {took:.3} s");
    assert!((took - 3.0).abs() < 0.7, "3 s of audio took {took} s");

    engine.seek(1.0);
    assert_eq!(engine.position(), 1.0);
    engine.pause();
    sleep(Duration::from_millis(500));
    let paused = engine.position();
    sleep(Duration::from_millis(200));
    assert_eq!(engine.position(), paused);

    // The end is reported once it has been heard.
    engine.seek(5.9);
    engine.play();
    wait(6.0);
    assert!(!engine.is_playing());
}
