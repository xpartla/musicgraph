//! The engine on the silent backend.

// Helpers outside test functions may unwrap too.
#![allow(clippy::unwrap_used)]

use std::sync::Arc;

use mg_core::{AudioBuffer, SAMPLE_RATE, StemId, testsignal};
use mg_playback::engine::MAX_GAIN;
use mg_playback::{Backend, Engine, NullBackend, PlaybackError, RAMP_FRAMES, RenderFn, Track};
use proptest::prelude::*;

const SECOND: usize = SAMPLE_RATE as usize;

/// Stereo noise, different for every seed.
fn noise(seed: u64, seconds: f64) -> Arc<AudioBuffer> {
    let samples = testsignal::white_noise(seed, 0.3, seconds * 2.0);
    Arc::new(AudioBuffer::new(SAMPLE_RATE, 2, samples))
}

fn track(id: StemId, audio: &Arc<AudioBuffer>) -> Track {
    Track {
        id,
        audio: Arc::clone(audio),
    }
}

fn engine(mix: Option<&Arc<AudioBuffer>>, tracks: Vec<Track>) -> (Engine, NullBackend) {
    let output = NullBackend::new().with_capture();
    let engine = Engine::new(output.clone(), mix.cloned(), tracks).unwrap();
    (engine, output)
}

fn render(output: &NullBackend, frames: usize) -> Vec<f32> {
    output.take_captured();
    output.advance(frames);
    output.take_captured().samples
}

/// Everything after the ramp of a block that starts with a change.
fn settled(samples: &[f32]) -> &[f32] {
    &samples[RAMP_FRAMES * 2..]
}

/// The frames of `audio` heard after the ramp when `len` samples are rendered
/// from frame `from`.
fn expected(audio: &AudioBuffer, from: usize, len: usize) -> &[f32] {
    settled(&audio.samples[from * 2..from * 2 + len])
}

fn largest_step(samples: &[f32]) -> f32 {
    samples
        .windows(2)
        .map(|pair| (pair[1] - pair[0]).abs())
        .fold(0.0, f32::max)
}

/// Mono constant, which makes any click visible as a step.
fn level(value: f32, frames: usize) -> Arc<AudioBuffer> {
    Arc::new(AudioBuffer::new(SAMPLE_RATE, 1, vec![value; frames]))
}

fn left(samples: &[f32]) -> Vec<f32> {
    samples.iter().copied().step_by(2).collect()
}

#[test]
fn the_position_counts_rendered_frames() {
    let (engine, output) = engine(None, vec![track(StemId::Mix, &noise(1, 3.0))]);
    assert_eq!(engine.duration(), 3.0);
    assert!(!engine.is_playing());
    engine.play();
    assert!(engine.is_playing());
    output.advance(SECOND);
    assert_eq!(engine.position(), 1.0);
}

#[test]
fn a_paused_engine_is_silent_and_stands_still() {
    let (engine, output) = engine(None, vec![track(StemId::Mix, &noise(1, 3.0))]);
    assert_eq!(render(&output, 500), vec![0.0; 1_000]);
    assert_eq!(engine.position(), 0.0);

    engine.play();
    output.advance(SECOND);
    engine.pause();
    assert!(!engine.is_playing());
    let tail = render(&output, SECOND);
    assert_eq!(engine.position(), 1.0);
    // The sound fades out and then stops completely.
    assert!(tail[..200].iter().any(|x| x.abs() > 0.01));
    assert!(settled(&tail).iter().all(|&x| x == 0.0));
}

#[test]
fn resuming_continues_where_it_paused() {
    let audio = noise(1, 3.0);
    let (engine, output) = engine(None, vec![track(StemId::Mix, &audio)]);
    engine.play();
    output.advance(10_000);
    engine.pause();
    output.advance(5_000);
    engine.play();
    let out = render(&output, 5_000);
    assert_eq!(settled(&out), expected(&audio, 10_000, out.len()));
}

#[test]
fn a_seek_renders_from_the_target_frame() {
    let audio = noise(1, 5.0);
    let (engine, output) = engine(None, vec![track(StemId::Mix, &audio)]);
    // While paused, and visible before the backend asks for audio.
    engine.seek(3.0);
    assert_eq!(engine.position(), 3.0);
    engine.play();
    let out = render(&output, 4_000);
    assert_eq!(settled(&out), expected(&audio, 132_300, out.len()));
    assert_eq!(engine.position(), 3.0 + 4_000.0 / 44_100.0);

    // While playing.
    engine.seek(1.0);
    assert_eq!(engine.position(), 1.0);
    let out = render(&output, 4_000);
    assert_eq!(settled(&out), expected(&audio, 44_100, out.len()));
    assert_eq!(engine.position(), 1.0 + 4_000.0 / 44_100.0);
}

#[test]
fn seeks_outside_the_audio_are_limited() {
    let (engine, _output) = engine(None, vec![track(StemId::Mix, &noise(1, 2.0))]);
    for (target, landed) in [
        (-1.0, 0.0),
        (99.0, 2.0),
        (f64::INFINITY, 2.0),
        (f64::NAN, 0.0),
    ] {
        engine.seek(1.0);
        engine.seek(target);
        assert_eq!(engine.position(), landed, "seek({target})");
    }
}

#[test]
fn the_end_pauses_at_the_end() {
    let (engine, output) = engine(None, vec![track(StemId::Mix, &level(0.5, SECOND))]);
    engine.play();
    output.advance(SECOND - 1);
    assert!(engine.is_playing());
    output.advance(1);
    assert!(!engine.is_playing());
    assert_eq!(engine.position(), 1.0);
    assert_eq!(render(&output, 1_000), vec![0.0; 2_000]);

    // Playing on at the end stops again, and a seek back plays normally.
    engine.play();
    assert_eq!(render(&output, 1_000), vec![0.0; 2_000]);
    assert!(!engine.is_playing());
    engine.seek(0.5);
    engine.play();
    let out = render(&output, 1_000);
    assert!(settled(&out).iter().all(|&x| x == 0.5));
    assert!(engine.is_playing());
}

#[test]
fn a_muted_track_leaves_the_other_untouched() {
    let (a, b) = (noise(1, 2.0), noise(2, 2.0));
    let (engine, output) = engine(
        None,
        vec![track(StemId::Vocals, &a), track(StemId::Drums, &b)],
    );
    engine.set_mute(StemId::Vocals, true);
    assert!(engine.is_muted(StemId::Vocals) && !engine.is_muted(StemId::Drums));
    engine.play();
    let out = render(&output, 10_000);
    assert_eq!(settled(&out), expected(&b, 0, out.len()));

    engine.set_mute(StemId::Vocals, false);
    let out = render(&output, 10_000);
    let sum: Vec<f32> = expected(&a, 10_000, out.len())
        .iter()
        .zip(expected(&b, 10_000, out.len()))
        .map(|(a, b)| a + b)
        .collect();
    assert_eq!(settled(&out), sum);
}

#[test]
fn a_solo_silences_the_rest_and_overrides_mute() {
    let stems = [noise(1, 3.0), noise(2, 3.0), noise(3, 3.0)];
    let ids = [StemId::Vocals, StemId::Drums, StemId::Bass];
    let tracks = ids
        .iter()
        .zip(&stems)
        .map(|(&id, a)| track(id, a))
        .collect();
    let (engine, output) = engine(Some(&noise(4, 3.0)), tracks);
    engine.play();
    engine.set_solo(StemId::Vocals, true);
    assert!(engine.is_soloed(StemId::Vocals) && !engine.is_soloed(StemId::Drums));
    let out = render(&output, 10_000);
    assert_eq!(settled(&out), expected(&stems[0], 0, out.len()));

    engine.set_mute(StemId::Vocals, true);
    let out = render(&output, 10_000);
    assert_eq!(settled(&out), expected(&stems[0], 10_000, out.len()));

    engine.set_solo(StemId::Vocals, false);
    engine.set_mute(StemId::Drums, true);
    let out = render(&output, 10_000);
    assert_eq!(settled(&out), expected(&stems[2], 20_000, out.len()));
}

#[test]
fn the_original_mix_plays_only_while_nothing_is_changed() {
    let (mix, a, b) = (noise(1, 5.0), noise(2, 5.0), noise(3, 5.0));
    let (engine, output) = engine(
        Some(&mix),
        vec![track(StemId::Vocals, &a), track(StemId::Drums, &b)],
    );
    engine.play();
    let mut from = 0;
    let mut plays = |engine_plays_mix: bool, why: &str| {
        let out = render(&output, 2_000);
        let same = settled(&out) == expected(&mix, from, out.len());
        assert_eq!(same, engine_plays_mix, "{why}");
        from += 2_000;
    };
    plays(true, "untouched");
    engine.set_mute(StemId::Drums, true);
    plays(false, "muted");
    engine.set_mute(StemId::Drums, false);
    plays(true, "unmuted");
    engine.set_solo(StemId::Drums, true);
    plays(false, "solo");
    engine.set_solo(StemId::Drums, false);
    plays(true, "no solo");
    engine.set_gain(StemId::Drums, 0.5);
    plays(false, "gain");
    engine.set_gain(StemId::Drums, 1.0);
    plays(true, "gain back at 1");
    engine.replace_audio(StemId::Drums, noise(9, 5.0)).unwrap();
    plays(false, "replaced");
    engine.restore_audio(StemId::Drums).unwrap();
    plays(true, "restored");
}

#[test]
fn a_mix_without_tracks_plays() {
    let mix = noise(1, 1.0);
    let (engine, output) = engine(Some(&mix), vec![]);
    assert_eq!(engine.duration(), 1.0);
    engine.play();
    let out = render(&output, 2_000);
    assert_eq!(settled(&out), expected(&mix, 0, out.len()));
}

#[test]
fn gains_scale_and_are_limited() {
    let (engine, output) = engine(None, vec![track(StemId::Bass, &level(0.5, SECOND))]);
    engine.play();
    for (gain, heard) in [
        (0.5, 0.25),
        (f32::NAN, 0.25),
        (-1.0, 0.0),
        (f32::INFINITY, 0.5 * MAX_GAIN),
    ] {
        engine.set_gain(StemId::Bass, gain);
        let out = render(&output, 1_000);
        assert!(settled(&out).iter().all(|&x| x == heard), "gain {gain}");
    }
}

#[test]
fn a_replacement_plays_from_the_same_position_and_can_be_undone() {
    let (a, b) = (noise(1, 3.0), noise(2, 3.0));
    let (engine, output) = engine(None, vec![track(StemId::Guitar, &a)]);
    engine.play();
    output.advance(10_000);
    engine
        .replace_audio(StemId::Guitar, Arc::clone(&b))
        .unwrap();
    let out = render(&output, 10_000);
    assert_eq!(settled(&out), expected(&b, 10_000, out.len()));
    engine.restore_audio(StemId::Guitar).unwrap();
    let out = render(&output, 10_000);
    assert_eq!(settled(&out), expected(&a, 20_000, out.len()));
    assert_eq!(engine.duration(), 3.0);
}

#[test]
fn a_shorter_replacement_ends_in_silence() {
    let (engine, output) = engine(None, vec![track(StemId::Guitar, &level(0.5, SECOND))]);
    engine
        .replace_audio(StemId::Guitar, level(0.25, 1_000))
        .unwrap();
    engine.play();
    let out = left(&render(&output, 2_000));
    assert!(out[RAMP_FRAMES..1_000].iter().all(|&x| x == 0.25));
    assert!(out[1_000..].iter().all(|&x| x == 0.0));
    assert!(engine.is_playing());
}

#[test]
fn replaced_buffers_are_freed_later() {
    let (engine, output) = engine(None, vec![track(StemId::Guitar, &level(0.5, SECOND))]);
    let old = level(0.1, SECOND);
    let watch = Arc::downgrade(&old);
    engine.replace_audio(StemId::Guitar, old).unwrap();
    output.advance(10);
    engine.restore_audio(StemId::Guitar).unwrap();
    assert!(watch.upgrade().is_some(), "still in use by the callback");
    output.advance(10);
    output.advance(10);
    engine.restore_audio(StemId::Guitar).unwrap();
    assert!(watch.upgrade().is_none());
}

#[test]
fn a_replacement_used_again_and_again_is_still_freed() {
    let original = level(0.5, 5 * SECOND);
    let (engine, output) = engine(None, vec![track(StemId::Guitar, &original)]);
    engine.play();
    let toggle = |audio: &Arc<AudioBuffer>| {
        engine
            .replace_audio(StemId::Guitar, Arc::clone(audio))
            .unwrap();
        output.advance(1_000);
        engine.restore_audio(StemId::Guitar).unwrap();
        output.advance(1_000);
    };
    let cached = level(0.1, 5 * SECOND);
    let watch = Arc::downgrade(&cached);
    toggle(&cached);
    let references = (Arc::strong_count(&cached), Arc::strong_count(&original));
    for _ in 0..5 {
        toggle(&cached);
    }
    let now = (Arc::strong_count(&cached), Arc::strong_count(&original));
    assert_eq!(now, references, "references pile up");

    drop(cached);
    toggle(&level(0.2, 5 * SECOND));
    assert!(watch.upgrade().is_none());
}

/// Every change moves the output by no more than a ramp between full levels
/// does, however quickly changes follow each other.
#[test]
fn no_change_clicks() {
    let tracks = vec![
        track(StemId::Vocals, &level(0.5, 5 * SECOND)),
        track(StemId::Drums, &level(-0.25, 5 * SECOND)),
    ];
    let (engine, output) = engine(Some(&level(0.4, 5 * SECOND)), tracks);
    let replacement = level(-0.5, 5 * SECOND);
    let changes: [&dyn Fn(); 10] = [
        &|| engine.play(),
        &|| engine.set_mute(StemId::Vocals, true),
        &|| engine.set_mute(StemId::Vocals, false),
        &|| engine.set_solo(StemId::Vocals, true),
        &|| {
            engine
                .replace_audio(StemId::Vocals, Arc::clone(&replacement))
                .unwrap()
        },
        &|| engine.seek(2.0),
        &|| engine.pause(),
        &|| engine.play(),
        &|| engine.set_gain(StemId::Vocals, 0.5),
        &|| engine.seek(4.99),
    ];
    for gap in [1, 50, 150, 1_000] {
        engine.seek(0.0);
        engine.set_gain(StemId::Vocals, 1.0);
        engine.set_solo(StemId::Vocals, false);
        engine.restore_audio(StemId::Vocals).unwrap();
        output.advance(1_000);
        output.take_captured();
        for change in changes {
            change();
            output.advance(gap);
        }
        output.advance(1_000);
        assert!(!engine.is_playing(), "the last seek runs into the end");
        let out = left(&output.take_captured().samples);
        // At most a handful of ramps can overlap, each between levels of at
        // most 0.5 and 0.5.
        let limit = if gap > RAMP_FRAMES { 1.01 } else { 5.0 } / RAMP_FRAMES as f32;
        let step = largest_step(&out);
        assert!(step <= limit, "gap {gap}: step {step} over {limit}");
        assert!(out.iter().any(|x| x.abs() > 0.1));
    }
}

#[test]
fn a_crossfade_keeps_unchanged_tracks_level() {
    let tracks = vec![
        track(StemId::Vocals, &level(0.5, SECOND)),
        track(StemId::Drums, &level(0.0, SECOND)),
    ];
    let (engine, output) = engine(None, tracks);
    engine.play();
    output.advance(1_000);
    engine.set_mute(StemId::Drums, true);
    let out = render(&output, 1_000);
    assert!(out.iter().all(|x| (x - 0.5).abs() < 1e-6));
}

#[test]
fn the_ramp_lasts_five_milliseconds() {
    assert_eq!(RAMP_FRAMES, 220);
    let (engine, output) = engine(None, vec![track(StemId::Mix, &level(1.0, SECOND))]);
    engine.play();
    let out = left(&render(&output, SECOND));
    assert_eq!(out.len(), SECOND);
    for (i, &heard) in out.iter().enumerate() {
        let from_edge = i.min(SECOND - i);
        let gain = (from_edge as f32 / RAMP_FRAMES as f32).min(1.0);
        assert_eq!(heard, gain, "frame {i}");
    }
}

#[test]
fn the_old_sound_fades_out_from_where_it_was() {
    let audio = noise(1, 3.0);
    let (engine, output) = engine(None, vec![track(StemId::Mix, &audio)]);
    engine.play();
    output.advance(10_000);
    engine.pause();
    let out = render(&output, 1_000);
    for (i, frame) in out.chunks(2).enumerate() {
        let gain = (1.0 - i as f32 / RAMP_FRAMES as f32).max(0.0);
        let source = &audio.samples[(10_000 + i) * 2..][..2];
        assert!((frame[0] - source[0] * gain).abs() < 1e-6, "frame {i}");
        assert!((frame[1] - source[1] * gain).abs() < 1e-6, "frame {i}");
    }
}

#[test]
fn the_offset_shifts_the_position_only() {
    let audio = noise(1, 3.0);
    let (engine, output) = engine(None, vec![track(StemId::Mix, &audio)]);
    engine.play();
    output.advance(SECOND);
    engine.set_offset_ms(100);
    assert!((engine.position() - 0.9).abs() < 1e-9);
    engine.set_offset_ms(-100);
    assert!((engine.position() - 1.1).abs() < 1e-9);
    let out = render(&output, 1_000);
    assert_eq!(out, audio.samples[SECOND * 2..][..2_000]);

    engine.set_offset_ms(i32::MAX);
    assert_eq!(engine.position(), 0.0);
    engine.set_offset_ms(i32::MIN);
    assert_eq!(engine.position(), 3.0);
}

#[test]
fn capture_holds_every_frame_in_order() {
    let audio = noise(1, 3.0);
    let run = |blocks: &[usize]| {
        let (engine, output) = engine(
            None,
            vec![track(StemId::Mix, &audio), track(StemId::Bass, &audio)],
        );
        engine.play();
        let mut parts = Vec::new();
        for change in 0..3 {
            match change {
                1 => engine.seek(2.0),
                2 => engine.set_mute(StemId::Bass, true),
                _ => {}
            }
            for &frames in blocks {
                output.advance(frames);
            }
            if blocks.len() > 1 {
                parts.extend(output.take_captured().samples);
            }
        }
        parts.extend(output.take_captured().samples);
        parts
    };
    let whole = run(&[6_000]);
    assert_eq!(whole.len(), 3 * 6_000 * 2);
    assert_eq!(whole, run(&[1, 999, 5_000]));
    let doubled: Vec<f32> = audio.samples.iter().map(|x| x + x).collect();
    assert_eq!(settled(&whole[..12_000]), settled(&doubled[..12_000]));
    assert_eq!(
        settled(&whole[12_000..24_000]),
        settled(&doubled[4 * SECOND..][..12_000])
    );
    assert_eq!(
        settled(&whole[24_000..]),
        settled(&audio.samples[4 * SECOND + 12_000..][..12_000])
    );
}

#[test]
fn capture_is_off_by_default_and_has_the_engine_format() {
    let output = NullBackend::new();
    output.advance(100); // nothing to render yet
    let engine = Engine::new(output.clone(), Some(noise(1, 1.0)), vec![]).unwrap();
    engine.play();
    output.advance(100);
    assert_eq!(output.take_captured().frames(), 0);
    let output = output.with_capture();
    output.advance(100);
    let captured = output.take_captured();
    assert_eq!((captured.sample_rate, captured.channels), (44_100, 2));
    assert_eq!(captured.frames(), 100);
    assert_eq!(output.take_captured().frames(), 0);
}

#[test]
fn any_channel_count_plays_as_stereo() {
    for (channels, samples, heard) in [
        (1, vec![0.5], [0.5, 0.5]),
        (2, vec![0.5, 0.25], [0.5, 0.25]),
        (3, vec![0.5, 0.25, 0.75], [0.5, 0.25]),
    ] {
        let audio = AudioBuffer::new(SAMPLE_RATE, channels, samples.repeat(2_000));
        let (engine, output) = engine(None, vec![track(StemId::Mix, &Arc::new(audio))]);
        engine.play();
        let out = render(&output, 1_000);
        assert!(settled(&out).chunks(2).all(|frame| frame == heard));
    }
}

#[test]
fn an_engine_without_audio_does_not_panic() {
    let empty = Arc::new(AudioBuffer::new(SAMPLE_RATE, 0, vec![]));
    for tracks in [vec![], vec![track(StemId::Mix, &empty)]] {
        let (engine, output) = engine(None, tracks);
        engine.play();
        engine.seek(1.0);
        assert_eq!(render(&output, 10), vec![0.0; 20]);
        assert_eq!((engine.position(), engine.duration()), (0.0, 0.0));
        assert!(!engine.is_playing());
    }
}

#[test]
fn bad_input_is_refused() {
    let wrong = Arc::new(AudioBuffer::new(48_000, 2, vec![0.0; 10]));
    let good = noise(1, 0.1);
    let open = |mix, tracks| Engine::new(NullBackend::new(), mix, tracks).err();
    let rate = PlaybackError::SampleRate(48_000);
    assert_eq!(open(Some(Arc::clone(&wrong)), vec![]), Some(rate.clone()));
    assert_eq!(
        open(None, vec![track(StemId::Bass, &wrong)]),
        Some(rate.clone())
    );
    assert_eq!(
        open(
            None,
            vec![track(StemId::Bass, &good), track(StemId::Bass, &good)]
        ),
        Some(PlaybackError::DuplicateTrack(StemId::Bass))
    );

    let (engine, _output) = engine(None, vec![track(StemId::Bass, &good)]);
    let unknown = Err(PlaybackError::UnknownTrack(StemId::Piano));
    assert_eq!(engine.replace_audio(StemId::Bass, wrong), Err(rate));
    assert_eq!(engine.replace_audio(StemId::Piano, good), unknown);
    assert_eq!(engine.restore_audio(StemId::Piano), unknown);
    engine.set_mute(StemId::Piano, true);
    engine.set_solo(StemId::Piano, true);
    engine.set_gain(StemId::Piano, 2.0);
    assert!(!engine.is_muted(StemId::Piano) && !engine.is_soloed(StemId::Piano));
}

/// A backend that cannot start, or that fails once it has.
struct Broken {
    starts: bool,
}

impl Backend for Broken {
    fn start(&mut self, _: &dyn Fn() -> RenderFn) -> Result<(), PlaybackError> {
        if self.starts {
            Ok(())
        } else {
            Err(PlaybackError::NoDevice)
        }
    }
    fn take_error(&mut self) -> Option<PlaybackError> {
        Some(PlaybackError::Device("gone".into()))
    }
}

#[test]
fn device_errors_reach_the_caller_who_can_fall_back() {
    let audio = noise(1, 1.0);
    let open = |starts| Engine::new(Broken { starts }, Some(Arc::clone(&audio)), vec![]);
    assert_eq!(open(false).err(), Some(PlaybackError::NoDevice));
    let failed = open(true).unwrap().take_error();
    assert_eq!(failed, Some(PlaybackError::Device("gone".into())));

    let (engine, output) = engine(Some(&audio), vec![]);
    engine.play();
    output.advance(100);
    assert!(engine.position() > 0.0);
    assert_eq!(engine.take_error(), None);
}

#[derive(Debug, Clone)]
enum Action {
    Play,
    Pause,
    Seek(f64),
    Mute(usize, bool),
    Solo(usize, bool),
    Gain(usize, f32),
    Replace(usize),
    Restore(usize),
    Offset(i32),
    Advance(usize),
}

const IDS: [StemId; 3] = [StemId::Vocals, StemId::Drums, StemId::Bass];

fn action() -> impl Strategy<Value = Action> {
    prop_oneof![
        2 => Just(Action::Play),
        1 => Just(Action::Pause),
        2 => prop_oneof![-1.0..2.0, any::<f64>()].prop_map(Action::Seek),
        1 => (0..3usize, any::<bool>()).prop_map(|(i, on)| Action::Mute(i, on)),
        1 => (0..3usize, any::<bool>()).prop_map(|(i, on)| Action::Solo(i, on)),
        1 => (0..3usize, any::<f32>()).prop_map(|(i, gain)| Action::Gain(i, gain)),
        1 => (0..3usize).prop_map(Action::Replace),
        1 => (0..3usize).prop_map(Action::Restore),
        1 => any::<i32>().prop_map(Action::Offset),
        4 => (0..5_000usize).prop_map(Action::Advance),
    ]
}

/// Performs one action on the engine or its output.
fn apply(engine: &Engine, output: &NullBackend, action: &Action, replacement: &Arc<AudioBuffer>) {
    match *action {
        Action::Play => engine.play(),
        Action::Pause => engine.pause(),
        Action::Seek(t) => engine.seek(t),
        Action::Mute(i, on) => engine.set_mute(IDS[i], on),
        Action::Solo(i, on) => engine.set_solo(IDS[i], on),
        Action::Gain(i, gain) => engine.set_gain(IDS[i], gain),
        Action::Replace(i) => engine
            .replace_audio(IDS[i], Arc::clone(replacement))
            .unwrap(),
        Action::Restore(i) => engine.restore_audio(IDS[i]).unwrap(),
        Action::Offset(ms) => engine.set_offset_ms(ms),
        Action::Advance(frames) => output.advance(frames),
    }
}

fn tracks(buffers: &[Arc<AudioBuffer>]) -> Vec<Track> {
    IDS.iter()
        .zip(buffers)
        .map(|(&id, audio)| track(id, audio))
        .collect()
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    #[test]
    fn any_sequence_keeps_the_position_inside_and_the_output_finite(
        actions in prop::collection::vec(action(), 1..40),
        with_mix in any::<bool>(),
    ) {
        let mix = noise(9, 0.5);
        let stems = [noise(1, 0.5), noise(2, 0.3), noise(3, 0.4)];
        let (engine, output) = engine(with_mix.then_some(&mix), tracks(&stems));
        let mut frames = 0;
        for action in &actions {
            let was = (engine.is_playing(), engine.position());
            apply(&engine, &output, action, &stems[1]);
            let position = engine.position();
            prop_assert!((0.0..=engine.duration()).contains(&position));
            if let Action::Advance(n) = action {
                frames += n;
                prop_assert!(was.0 || position == was.1, "moved while paused");
                prop_assert!(position >= was.1, "ran backwards");
            }
        }
        let out = output.take_captured();
        prop_assert_eq!(out.frames(), frames);
        prop_assert!(out.samples.iter().all(|x| x.is_finite()));
    }

    /// Playing sums gives the sum of playing the parts, through every ramp.
    #[test]
    fn mixing_is_linear(
        actions in prop::collection::vec(action(), 1..30),
        scale in -2.0f32..2.0,
    ) {
        let x: Vec<_> = (1..5).map(|seed| noise(seed, 0.4)).collect();
        let y: Vec<_> = (5..9).map(|seed| noise(seed, 0.4)).collect();
        let sum: Vec<_> = x.iter().zip(&y).map(|(x, y)| {
            let samples = x.samples.iter().zip(&y.samples).map(|(x, y)| x + scale * y).collect();
            Arc::new(AudioBuffer::new(SAMPLE_RATE, 2, samples))
        }).collect();
        let play = |buffers: &[Arc<AudioBuffer>]| {
            let (engine, output) = engine(None, tracks(&buffers[..3]));
            engine.play();
            for action in &actions {
                apply(&engine, &output, action, &buffers[3]);
            }
            output.advance(500);
            output.take_captured().samples
        };
        let (x, y, sum) = (play(&x), play(&y), play(&sum));
        for ((x, y), sum) in x.iter().zip(&y).zip(&sum) {
            prop_assert!((x + scale * y - sum).abs() < 1e-3);
        }
    }
}
