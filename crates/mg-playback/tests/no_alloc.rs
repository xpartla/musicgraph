//! The audio callback must not touch the allocator, not even to free memory.
//!
//! The checking allocator aborts the whole program on a violation, so this test
//! has a file of its own. The default features of `assert_no_alloc` are off because
//! they turn the check off in release builds.

// Helpers outside test functions may unwrap too.
#![allow(clippy::unwrap_used)]

use std::sync::{Arc, Mutex};

use assert_no_alloc::{AllocDisabler, assert_no_alloc};
use mg_core::{AudioBuffer, SAMPLE_RATE, StemId};
use mg_playback::{Backend, Engine, PlaybackError, RenderFn, Track};

#[global_allocator]
static ALLOCATOR: AllocDisabler = AllocDisabler;

/// Calls the render function the way a device would, with allocation forbidden.
#[derive(Clone, Default)]
struct Strict(Arc<Mutex<Option<RenderFn>>>);

impl Backend for Strict {
    fn start(&mut self, render: &dyn Fn() -> RenderFn) -> Result<(), PlaybackError> {
        *self.0.lock().unwrap() = Some(render());
        Ok(())
    }
}

impl Strict {
    fn render(&self) -> f32 {
        let mut out = [0.0; 1_024];
        let mut render = self.0.lock().unwrap();
        let render = render.as_mut().unwrap();
        assert_no_alloc(|| render(&mut out, 700));
        out.iter().map(|x| x.abs()).sum()
    }

    /// `arc-swap` allocates once per thread, on its first use.
    fn first_call(&self) {
        let mut render = self.0.lock().unwrap();
        render.as_mut().unwrap()(&mut [0.0; 2], 0);
    }
}

fn level(value: f32) -> Arc<AudioBuffer> {
    Arc::new(AudioBuffer::new(
        SAMPLE_RATE,
        1,
        vec![value; SAMPLE_RATE as usize],
    ))
}

#[test]
fn the_callback_neither_allocates_nor_frees() {
    let output = Strict::default();
    let track = |id, value| Track {
        id,
        audio: level(value),
    };
    let tracks = vec![track(StemId::Vocals, 0.1), track(StemId::Drums, 0.2)];
    let engine = Engine::new(output.clone(), Some(level(0.3)), tracks).unwrap();
    output.first_call();

    engine.play();
    assert!(output.render() > 0.0);
    engine.set_mute(StemId::Vocals, true);
    assert!(output.render() > 0.0);
    engine.set_solo(StemId::Vocals, true);
    engine.set_gain(StemId::Vocals, 0.5);
    assert!(output.render() > 0.0);
    // The engine gets the only reference to each buffer, so letting go of one
    // in the callback would free it there.
    for i in 0..20 {
        engine
            .replace_audio(StemId::Vocals, level(i as f32 / 20.0 + 0.01))
            .unwrap();
        for _ in 0..i % 4 {
            assert!(output.render() > 0.0);
        }
    }
    // The same buffer again and again, let go of by the caller at the end.
    let cached = level(0.4);
    for _ in 0..3 {
        engine
            .replace_audio(StemId::Vocals, Arc::clone(&cached))
            .unwrap();
        assert!(output.render() > 0.0);
        engine.restore_audio(StemId::Vocals).unwrap();
        assert!(output.render() > 0.0);
    }
    engine.replace_audio(StemId::Vocals, cached).unwrap();
    assert!(output.render() > 0.0);
    engine.restore_audio(StemId::Vocals).unwrap();
    assert!(output.render() > 0.0);
    engine.seek(0.2);
    assert!(output.render() > 0.0);
    engine.pause();
    assert!(output.render() > 0.0);
    assert_eq!(output.render(), 0.0);
    engine.play();
    engine.seek(0.99);
    assert!(output.render() > 0.0);
    assert_eq!(output.render(), 0.0);
    assert!(!engine.is_playing());
}
