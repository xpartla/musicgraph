//! Plays a one-second tone on the default output device.
//!
//! `cargo run -p mg-playback --example beep`

use std::error::Error;
use std::sync::Arc;
use std::thread::sleep;
use std::time::{Duration, Instant};

use mg_core::{AudioBuffer, SAMPLE_RATE, StemId, testsignal};
use mg_playback::{CpalBackend, Engine, Track};

fn main() -> Result<(), Box<dyn Error>> {
    let tone = AudioBuffer::new(SAMPLE_RATE, 1, testsignal::sine(440.0, 0.2, 1.0));
    let track = Track {
        id: StemId::Mix,
        audio: Arc::new(tone),
    };
    let engine = Engine::new(CpalBackend::new(), None, vec![track])?;
    println!("Playing 440 Hz for one second.");
    engine.play();
    let started = Instant::now();
    // The position reaches the end when the last frame has been heard.
    while engine.position() < engine.duration() {
        if let Some(error) = engine.take_error() {
            return Err(error.into());
        }
        if started.elapsed() > Duration::from_secs(5) {
            return Err("the device stopped asking for audio".into());
        }
        sleep(Duration::from_millis(10));
    }
    println!("Done after {:.2} s.", started.elapsed().as_secs_f64());
    Ok(())
}
