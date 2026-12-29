//! Tests that run the real model. They download it, so they are ignored by
//! default: `cargo test -p mg-separate -- --ignored`.
//!
//! The model needs a lot of memory. The separator itself makes sure that only
//! one is loaded at a time, also when the tests run on several threads.
#![allow(clippy::unwrap_used)]

use mg_core::testing::real_recordings;
use mg_core::testsignal::{HarmonicTone, white_noise};
use mg_core::{AudioBuffer, SAMPLE_RATE, Separator, StemId};
use mg_separate::OnnxSeparator;

fn separate(mix: &AudioBuffer) -> Vec<(StemId, AudioBuffer)> {
    let mut seen = Vec::new();
    let stems = OnnxSeparator::new()
        .unwrap()
        .separate(mix, &mut |done| seen.push(done))
        .unwrap();
    assert!(seen.is_sorted() && seen.last() == Some(&1.0), "{seen:?}");
    let names: Vec<StemId> = stems.iter().map(|(name, _)| *name).collect();
    assert_eq!(
        names,
        [
            StemId::Drums,
            StemId::Bass,
            StemId::Other,
            StemId::Vocals,
            StemId::Guitar,
            StemId::Piano
        ]
    );
    for (name, stem) in &stems {
        assert_eq!((stem.sample_rate, stem.channels), (SAMPLE_RATE, 2));
        assert_eq!(stem.frames(), mix.frames(), "{name}");
        assert!(stem.samples.iter().all(|s| s.is_finite()), "{name}");
    }
    stems
}

fn mono(stems: &[(StemId, AudioBuffer)], wanted: StemId) -> Vec<f32> {
    let (_, stem) = stems.iter().find(|(name, _)| *name == wanted).unwrap();
    stem.to_mono()
}

fn energy(samples: &[f32]) -> f64 {
    samples.iter().map(|&s| f64::from(s).powi(2)).sum()
}

/// Between -1 and 1; how alike two signals are, whatever their levels.
fn correlation(a: &[f32], b: &[f32]) -> f64 {
    let product: f64 = a
        .iter()
        .zip(b)
        .map(|(&a, &b)| f64::from(a) * f64::from(b))
        .sum();
    product / (energy(a) * energy(b)).sqrt()
}

/// The shift of `b`, in frames, at which it matches `a` best.
fn best_shift(a: &[f32], b: &[f32]) -> i32 {
    let limit = 200;
    let middle = &a[limit..a.len() - limit];
    (-(limit as i32)..=limit as i32)
        .map(|shift| {
            let from = (limit as i32 + shift) as usize;
            (shift, correlation(middle, &b[from..from + middle.len()]))
        })
        .max_by(|x, y| x.1.total_cmp(&y.1))
        .unwrap()
        .0
}

/// A bass line on A1 (55 Hz), and noise bursts twice a second.
fn bass_and_bursts(seconds: f64) -> (Vec<f32>, Vec<f32>) {
    let amps = [0.3, 0.15, 0.08, 0.04, 0.02];
    let mut bass = HarmonicTone::new(55.0, &amps).render(seconds);
    let mut bursts = white_noise(7, 0.6, seconds);
    let rate = f64::from(SAMPLE_RATE);
    for (i, (bass, burst)) in bass.iter_mut().zip(&mut bursts).enumerate() {
        let t = i as f64 / rate;
        // Notes of half a second, halfway between the bursts.
        *bass *= (-3.0 * ((t + 0.25) % 0.5)).exp() as f32;
        *burst *= (-40.0 * (t % 0.5)).exp() as f32;
    }
    (bass, bursts)
}

#[test]
#[ignore = "downloads the separation model"]
fn needs_model_bass_and_drums_go_to_their_own_stems() {
    // Longer than one segment, so that joining is part of the test.
    let (bass, bursts) = bass_and_bursts(10.0);
    let samples = bass.iter().zip(&bursts).flat_map(|(a, b)| [a + b; 2]);
    let mix = AudioBuffer::new(SAMPLE_RATE, 2, samples.collect());
    let stems = separate(&mix);

    let bass_stem = mono(&stems, StemId::Bass);
    let drums_stem = mono(&stems, StemId::Drums);
    let table = [
        correlation(&bass_stem, &bass),
        correlation(&bass_stem, &bursts),
        correlation(&drums_stem, &bursts),
        correlation(&drums_stem, &bass),
    ];
    println!("bass stem with bass, with bursts; drums stem with bursts, with bass: {table:.3?}");
    assert!(
        table[0] > 0.7 && table[0] > table[1].abs() + 0.5,
        "{table:?}"
    );
    assert!(
        table[2] > 0.7 && table[2] > table[3].abs() + 0.5,
        "{table:?}"
    );
    assert_eq!(best_shift(&drums_stem, &bursts), 0, "alignment");

    // The same again, bit for bit.
    assert!(separate(&mix) == stems, "a second run gave other stems");
}

#[test]
#[ignore = "downloads the separation model"]
fn needs_model_tiny_silent_and_mono_inputs_work() {
    // One frame says nothing about instruments, so only the shape is checked,
    // which `separate` does.
    separate(&AudioBuffer::new(SAMPLE_RATE, 2, vec![0.25, -0.25]));

    for (name, stem) in separate(&AudioBuffer::new(SAMPLE_RATE, 1, vec![0.0; 4_410])) {
        let peak = stem.samples.iter().fold(0.0f32, |max, s| max.max(s.abs()));
        assert!(peak < 1e-3, "{name}: {peak} out of silence");
    }

    let (bass, bursts) = bass_and_bursts(1.0);
    let mixed: Vec<f32> = bass.iter().zip(&bursts).map(|(a, b)| a + b).collect();
    let mut sum = vec![0.0; mixed.len()];
    for (_, stem) in separate(&AudioBuffer::new(SAMPLE_RATE, 1, mixed.clone())) {
        for (sum, sample) in sum.iter_mut().zip(stem.to_mono()) {
            *sum += sample;
        }
    }
    let alike = correlation(&sum, &mixed);
    assert!(
        alike > 0.9,
        "the stems of a short mono mix add up to {alike}"
    );
}

/// Passes without doing anything when there are no recordings, because the
/// model tests in CI have none. `scripts/test-real.sh` fails in that case.
#[test]
#[ignore = "needs MUSICGRAPH_ASSETS and the separation model"]
fn real_stems_are_aligned_and_add_up_to_the_mix() {
    for path in real_recordings() {
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let mix = mg_io::decode::load(&path, Some((60.0, 70.0))).unwrap();
        let stems = separate(&mix);

        let mut sum = vec![0.0f32; mix.samples.len()];
        for (_, stem) in &stems {
            for (sum, sample) in sum.iter_mut().zip(&stem.samples) {
                *sum += sample;
            }
        }
        let rest: Vec<f32> = sum.iter().zip(&mix.samples).map(|(a, b)| b - a).collect();
        let level = 10.0 * (energy(&rest) / energy(&mix.samples)).log10();
        println!("{name}: the mix minus all stems is {level:.1} dB below the mix");
        assert!(level < -12.0, "{name}: {level} dB");
        let sum = AudioBuffer::new(SAMPLE_RATE, 2, sum).to_mono();
        assert_eq!(best_shift(&mix.to_mono(), &sum), 0, "{name}: alignment");

        assert!(separate(&mix) == stems, "{name}: a second run differs");
    }
}
