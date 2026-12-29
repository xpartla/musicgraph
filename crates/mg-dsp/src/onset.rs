//! Onset envelopes and peak picking: where notes and hits begin.

use mg_core::Seconds;

use crate::semitone::copy_padded;
use crate::stft::Stft;

/// Distance between neighbouring frames, in samples (5.8 ms).
const HOP: usize = 256;
const WINDOW: usize = 1024;

/// Where the window of a frame starts, in samples before the time of the frame.
///
/// With a logarithm, most of the rise happens while a hit is still in the last
/// third of the window, not when it reaches the middle. This puts the peak of the
/// envelope on the hit itself.
const LOOK_BACK: usize = 704;

/// How many frames back a level must be new to count as a rise. The window holds
/// little more than one period of a low bass note, so the measured level of a
/// steady one goes up and down with every half period (10 ms at 50 Hz).
const MEMORY: usize = 3;

/// Amplitudes well above one thousandth (−60 dB) are compared by ratio, those
/// well below it hardly count.
const COMPRESSION: f32 = 1000.0;

/// How much louder the spectrum gets from one moment to the next.
#[derive(Debug, Clone, PartialEq)]
pub struct OnsetEnvelope {
    /// Time between neighbouring values. Value `i` belongs to the time `i · hop_s`.
    pub hop_s: Seconds,
    /// Never negative. The rise of `ln(1 + 1000 · amplitude)` above the highest
    /// of the last three values, averaged over the frequencies so that every
    /// octave counts the same. Frequencies that get quieter count as zero.
    pub values: Vec<f32>,
}

/// The onset envelope of a signal, of all frequencies or only of those from
/// `band.0` to `band.1` in hertz.
///
/// The band is rounded to whole bins of 43 Hz (at 44.1 kHz), with one at least.
/// Its edges are not sharp: a loud sound up to two bins outside is still heard.
///
/// The signal counts as silent before its start, so one that starts in the
/// middle of a sound has an onset at zero. Ending in the middle of a sound makes
/// no onset.
pub fn onset_envelope(mono: &[f32], sr: u32, band: Option<(f32, f32)>) -> OnsetEnvelope {
    let sr = sr.max(1) as f32;
    let (lo, hi) = band.unwrap_or((0.0, sr));
    let bin_of = |hz: f32| (hz * WINDOW as f32 / sr).round() as usize;
    let bins = bin_of(lo)..bin_of(hi).min(WINDOW / 2) + 1;
    // Bins are evenly spaced, so an octave has more of them the higher it is.
    let weights: Vec<f32> = bins.clone().map(|bin| 1.0 / bin.max(1) as f32).collect();
    let total: f32 = weights.iter().sum();

    let mut plan = Stft::new(WINDOW);
    let mut window = vec![0.0; WINDOW];
    let mut recent = vec![[0.0_f32; MEMORY]; bins.len()];
    // Past the end a window would hear the sound break off, which is a click.
    let last_start = mono.len() as isize - WINDOW as isize;
    let values = (0..mono.len().div_ceil(HOP)).map(|i| {
        let start = (i * HOP) as isize - LOOK_BACK as isize;
        copy_padded(mono, start.min(last_start), &mut window);
        let spectrum = plan.forward(&window).iter().skip(bins.start);
        let mut sum = 0.0;
        for ((bin, weight), recent) in spectrum.zip(&weights).zip(&mut recent) {
            let amp = bin.norm_sqr().sqrt() * 4.0 / WINDOW as f32;
            let level = (1.0 + COMPRESSION * amp).ln();
            let before = recent.iter().copied().fold(0.0, f32::max);
            // `max` also drops the NaN that broken samples lead to.
            sum += weight * (level - before).max(0.0);
            recent[i % MEMORY] = level;
        }
        // A band without any bins has no weight at all.
        (sum / total.max(f32::MIN_POSITIVE)).min(f32::MAX)
    });
    OnsetEnvelope {
        values: values.collect(),
        hop_s: HOP as f64 / f64::from(sr),
    }
}

/// What counts as a peak for [`pick_peaks`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PeakConfig {
    /// A peak must stand out from the average this far to both sides of it.
    pub context_s: Seconds,
    /// By how much it must stand out, as a share of the highest value of all.
    pub threshold: f32,
    /// Peaks lower than this are never reported, however quiet the rest is.
    pub min_strength: f32,
    /// Of peaks closer together than this, only the highest is reported.
    pub min_spacing_s: Seconds,
}

impl Default for PeakConfig {
    fn default() -> Self {
        Self {
            context_s: 0.1,
            threshold: 0.1,
            min_strength: 0.02,
            min_spacing_s: 0.05,
        }
    }
}

/// The times of the peaks of an onset envelope, in order.
///
/// The times are finer than the envelope's own steps: each is the top of the
/// parabola through a peak and its two neighbours.
pub fn pick_peaks(env: &OnsetEnvelope, cfg: &PeakConfig) -> Vec<Seconds> {
    let values = &env.values;
    let steps = |s: Seconds| (s / env.hop_s).round() as usize;
    let (spacing, context) = (steps(cfg.min_spacing_s).max(1), steps(cfg.context_s));
    let highest = values.iter().copied().fold(0.0, f32::max);
    // The values up to `reach` steps before and after a position.
    let around = |i: usize, reach: usize| {
        let end = i.saturating_add(reach).min(values.len() - 1);
        (&values[i.saturating_sub(reach)..i], &values[i + 1..=end])
    };
    let is_peak = |&(i, &x): &(usize, &f32)| {
        let (before, after) = around(i, spacing);
        // Of equal values the first one wins.
        before.iter().all(|y| *y < x) && after.iter().all(|y| *y <= x) && {
            let (before, after) = around(i, context);
            let sum = before.iter().sum::<f32>() + x + after.iter().sum::<f32>();
            let average = sum / (before.len() + 1 + after.len()) as f32;
            x >= cfg.min_strength && x > average + cfg.threshold * highest
        }
    };
    let top = |(i, &x): (usize, &f32)| {
        let (before, after) = around(i, 1);
        // How far it falls on both sides. Taking what is beyond the ends as zero
        // keeps the time inside the signal.
        let [left, right] = [before, after].map(|side| x - side.first().unwrap_or(&0.0));
        i as f64 + f64::from(0.5 * (left - right) / (left + right))
    };
    let peaks = values.iter().enumerate().filter(is_peak).map(top);
    peaks.map(|position| position * env.hop_s).collect()
}

#[cfg(test)]
mod tests {
    use mg_core::testsignal::{click_track, hat, kick, sine, snare, white_noise};
    use proptest::prelude::*;

    use super::*;

    const SR: u32 = 44_100;
    const LOW: Option<(f32, f32)> = Some((0.0, 150.0));

    /// `sound` at the given times in otherwise silent audio.
    fn at(times: &[f64], sound: &[f32], duration: f64) -> Vec<f32> {
        let mut out = vec![0.0; (duration * f64::from(SR)) as usize];
        for t in times {
            let start = (t * f64::from(SR)).round() as usize;
            for (y, x) in out[start..].iter_mut().zip(sound) {
                *y += x;
            }
        }
        out
    }

    fn highest(env: &OnsetEnvelope) -> f32 {
        env.values.iter().copied().fold(0.0, f32::max)
    }

    fn envelope(values: &[f32]) -> OnsetEnvelope {
        OnsetEnvelope {
            hop_s: 0.01,
            values: values.to_vec(),
        }
    }

    fn picked(values: &[f32], cfg: &PeakConfig) -> Vec<f64> {
        pick_peaks(&envelope(values), cfg)
    }

    fn assert_times(actual: &[f64], expected: &[f64], tolerance: f64) {
        assert_eq!(actual.len(), expected.len(), "{actual:?} {expected:?}");
        for (a, b) in actual.iter().zip(expected) {
            assert!((a - b).abs() <= tolerance, "{actual:?} {expected:?}");
        }
    }

    #[test]
    fn clicks_at_120_bpm_are_found_once_each_and_in_time() {
        let env = onset_envelope(&click_track(120.0, 10.0), SR, None);
        assert_eq!(env.values.len(), 441_000_usize.div_ceil(256));
        for beat in 0..20 {
            // The highest value of the half second around each click.
            let click = f64::from(beat) * 0.5;
            let centre = (click / env.hop_s) as usize;
            let range = centre.saturating_sub(40)..(centre + 40).min(env.values.len());
            let peak = range
                .max_by(|&a, &b| env.values[a].total_cmp(&env.values[b]))
                .unwrap();
            let error = (peak as f64 * env.hop_s - click).abs();
            assert!(error <= env.hop_s, "click {beat}: {error}");
        }
        let clicks: Vec<f64> = (0..20).map(|beat| f64::from(beat) * 0.5).collect();
        let found = pick_peaks(&env, &PeakConfig::default());
        assert_times(&found, &clicks, 0.003);
    }

    #[test]
    fn hits_are_in_time_whatever_the_sound_and_its_level() {
        let times = [0.1003, 0.4, 0.777, 1.25];
        for sound in [kick(), snare(), hat()] {
            for gain in [1.0, 0.1, 0.03] {
                let x: Vec<f32> = at(&times, &sound, 1.6).iter().map(|x| gain * x).collect();
                let found = pick_peaks(&onset_envelope(&x, SR, None), &PeakConfig::default());
                assert_times(&found, &times, 0.006);
            }
        }
    }

    #[test]
    fn a_band_hears_only_its_own_sounds() {
        let kicks = at(&[0.2, 0.7], &kick(), 1.2);
        let hats = at(&[0.45, 0.95], &hat(), 1.2);
        let low = |x: &[f32]| onset_envelope(x, SR, LOW);
        assert!(highest(&low(&kicks)) > 2.0);
        assert!(highest(&low(&hats)) < 0.02 * highest(&low(&kicks)));
        assert_eq!(pick_peaks(&low(&hats), &PeakConfig::default()), []);

        let both: Vec<f32> = kicks.iter().zip(&hats).map(|(a, b)| a + b).collect();
        let cfg = PeakConfig::default();
        assert_times(&pick_peaks(&low(&both), &cfg), &[0.2, 0.7], 0.005);
        let high = onset_envelope(&hats, SR, Some((6_000.0, 20_000.0)));
        assert_times(&pick_peaks(&high, &cfg), &[0.45, 0.95], 0.005);
    }

    /// Follows the definition, with a tone in the middle of bin 20.
    #[test]
    fn values_are_the_average_rise_of_the_logarithm() {
        let bin = |k: f64| k * f64::from(SR) / 1024.0;
        let x = sine(bin(20.0), 0.5, 0.2);
        let sum = |a: f64, b: f64| {
            let band = (bin(a) as f32, bin(b) as f32);
            onset_envelope(&x, SR, Some(band))
                .values
                .iter()
                .sum::<f32>()
        };
        // From silence, the rises add up to the final level. A Hann window
        // shows half the amplitude in the two neighbouring bins.
        let (full, half) = (501.0_f32.ln(), 251.0_f32.ln());
        for (a, b, expected) in [
            (20.0, 20.0, full),
            (20.4, 19.6, full),
            (19.0, 19.0, half),
            (
                20.0,
                21.0,
                (full / 20.0 + half / 21.0) / (1.0 / 20.0 + 1.0 / 21.0),
            ),
        ] {
            // The start of the tone is not steady, so it rises a little more.
            let error = sum(a, b) - expected;
            assert!((-0.01..0.3).contains(&error), "{a} {b}: {error}");
        }
    }

    /// The same step at a low and a high frequency, one octave each.
    #[test]
    fn every_octave_counts_the_same() {
        let highest_in = |tones: &[usize]| {
            let mut x = vec![0.0; 22_050];
            for bin in tones {
                let hz = *bin as f64 * f64::from(SR) / 1024.0;
                let tone = sine(hz, 0.05, 0.5);
                x.iter_mut().zip(tone).for_each(|(x, y)| *x += y);
            }
            let env = onset_envelope(&x, SR, None);
            env.values.iter().sum::<f32>()
        };
        let low: Vec<usize> = (16..32).step_by(2).collect();
        let high: Vec<usize> = (128..256).step_by(2).collect();
        let ratio = highest_in(&high) / highest_in(&low);
        assert!((0.8..1.25).contains(&ratio), "{ratio}");
    }

    /// Low notes too, of which the window holds little more than one period.
    #[test]
    fn a_steady_sound_has_no_onset_after_its_start() {
        for hz in [41.2, 55.0, 82.4, 440.0, 5_000.0] {
            let x = sine(hz, 0.5, 1.0);
            for band in [None, Some((0.0, 6_000.0)), LOW] {
                let env = onset_envelope(&x, SR, band);
                // From 41 ms on, when the whole window hears the tone. Half of
                // what the default threshold would take for an onset.
                let later = env.values[7..].iter().copied().fold(0.0, f32::max);
                assert!(
                    later < 0.05 * highest(&env).max(1.0),
                    "{hz} {band:?}: {later}"
                );
            }
            let found = pick_peaks(&onset_envelope(&x, SR, None), &PeakConfig::default());
            assert_times(&found, &[0.0], 0.006);
        }
    }

    #[test]
    fn a_hit_just_before_the_end_is_found() {
        let x = at(&[0.3, 0.995], &snare(), 1.0);
        let found = pick_peaks(&onset_envelope(&x, SR, None), &PeakConfig::default());
        assert_times(&found, &[0.3, 0.995], 0.008);
    }

    #[test]
    fn silence_and_empty_input_have_no_onsets() {
        let cfg = PeakConfig::default();
        for (len, frames) in [(0, 0), (1, 1), (256, 1), (257, 2)] {
            let env = onset_envelope(&vec![0.0; len], SR, None);
            assert_eq!(env.values, vec![0.0; frames]);
            assert!((env.hop_s - 256.0 / 44_100.0).abs() < 1e-9);
            assert_eq!(pick_peaks(&env, &cfg), []);
        }
        // The noise of 16-bit rounding is as good as silence.
        let env = onset_envelope(&white_noise(1, 1.0 / 32_768.0, 1.0), SR, None);
        assert_eq!(pick_peaks(&env, &cfg), []);
    }

    #[test]
    fn unusual_input_gives_finite_values() {
        for bad in [f32::NAN, f32::INFINITY, 1e30] {
            let mut x = white_noise(3, 0.5, 0.3);
            x[5_000] = bad;
            let env = onset_envelope(&x, SR, None);
            assert!(env.values.iter().all(|x| x.is_finite() && *x >= 0.0));
        }
        let x = white_noise(3, 0.5, 0.1);
        for band in [(500.0, 100.0), (30_000.0, 40_000.0), (f32::NAN, f32::NAN)] {
            let env = onset_envelope(&x, SR, Some(band));
            assert_eq!(env.values.len(), 18);
            assert!(env.values.iter().all(|x| x.is_finite()), "{band:?}");
        }
        let all = onset_envelope(&x, SR, None);
        assert_eq!(all, onset_envelope(&x, SR, Some((-5.0, f32::INFINITY))));
        assert_eq!(all, onset_envelope(&x, SR, Some((0.0, 22_050.0))));
        assert!(onset_envelope(&x, 0, None).hop_s.is_finite());
    }

    const STRICT: PeakConfig = PeakConfig {
        context_s: 0.03,
        threshold: 0.25,
        min_strength: 0.5,
        min_spacing_s: 0.02,
    };

    #[test]
    fn peak_times_are_refined_between_frames() {
        // Samples of 4 - (x - 5.3)^2, whose top is at 5.3.
        let mut values = [0.0; 12];
        for (i, value) in values.iter_mut().enumerate() {
            *value = (4.0 - (i as f32 - 5.3).powi(2)).max(0.0);
        }
        assert_times(&picked(&values, &STRICT), &[0.053], 1e-6);
        // At the ends the time stays inside.
        assert_times(
            &picked(&[4.0, 2.0, 0.0, 0.0], &STRICT),
            &[1.0 / 600.0],
            1e-6,
        );
        assert_times(
            &picked(&[0.0, 0.0, 2.0, 4.0], &STRICT),
            &[0.03 - 1.0 / 600.0],
            1e-6,
        );
        assert_times(&picked(&[4.0], &STRICT), &[], 0.0);
    }

    #[test]
    fn of_close_peaks_the_highest_is_reported() {
        let (o, x) = (0.0, 4.0);
        assert_times(
            &picked(&[o, 3.0, o, x, o, 3.0, o, o], &STRICT),
            &[0.03],
            1e-6,
        );
        assert_times(
            &picked(&[o, x, o, o, x, o, o, o], &STRICT),
            &[0.01, 0.04],
            1e-6,
        );
        // Equal ones: the first.
        assert_times(&picked(&[o, x, o, x, o, o, o, o], &STRICT), &[0.01], 1e-6);
        assert_times(&picked(&[o, o, x, x, o, o, o, o], &STRICT), &[0.025], 1e-6);
        // Without a spacing, a peak is still higher than its neighbours.
        let none = PeakConfig {
            min_spacing_s: 0.0,
            ..STRICT
        };
        assert_eq!(picked(&[o, x, 3.9, o, o, x, o], &none).len(), 2);
    }

    #[test]
    fn peaks_must_stand_out() {
        // The highest value is 8, so 2 above the average of the seven values
        // around it is needed: here the average is (2 · 6 + x) / 7.
        let with = |x: f32| {
            let mut values = [2.0; 20];
            (values[4], values[14]) = (8.0, x);
            picked(&values, &STRICT).len()
        };
        assert_eq!((with(4.3), with(4.4)), (1, 2));
        // The values around the peak count, those further away do not.
        let near = |i: usize, high: f32| {
            let mut values = [0.0; 20];
            (values[3], values[i], values[14]) = (8.0, high, 2.5);
            picked(&values, &STRICT)
                .iter()
                .any(|t| (t - 0.14).abs() < 0.006)
        };
        assert!(near(10, 2.4) && near(18, 2.4));
        assert!(!near(11, 2.4) && !near(17, 2.4));
        // Reaching the threshold is not enough: this is its own average.
        let alone = PeakConfig {
            context_s: 0.0,
            threshold: 0.0,
            ..STRICT
        };
        assert_eq!(picked(&[0.0, 4.0, 0.0], &alone), []);
        // However quiet the rest is, a peak has a least height.
        assert_eq!(picked(&[0.0, 0.0, 0.49, 0.0, 0.0], &STRICT), []);
        assert_eq!(picked(&[0.0, 0.0, 0.5, 0.0, 0.0], &STRICT).len(), 1);
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(64))]
        #[test]
        fn envelopes_are_never_negative(
            x in prop::collection::vec(-1.0f32..1.0, 0..5_000),
            lo in 0.0f32..20_000.0,
            width in 0.0f32..20_000.0,
        ) {
            for band in [None, Some((lo, lo + width))] {
                let env = onset_envelope(&x, SR, band);
                prop_assert_eq!(env.values.len(), x.len().div_ceil(HOP));
                prop_assert!(env.values.iter().all(|x| x.is_finite() && *x >= 0.0));
            }
        }

        #[test]
        fn peaks_are_in_order_apart_and_inside(
            values in prop::collection::vec(0.0f32..5.0, 0..300),
        ) {
            let found = picked(&values, &STRICT);
            // Two frames apart at least, before each moves by up to half a frame.
            prop_assert!(found.windows(2).all(|t| t[1] - t[0] >= 0.02 - 1e-9));
            prop_assert!(found.iter().all(|t| *t >= 0.0 && *t < 0.01 * values.len() as f64));
        }
    }

    #[test]
    #[ignore = "performance; run in release"]
    fn ten_minutes_are_fast() {
        let x = white_noise(1, 0.5, 600.0);
        let started = std::time::Instant::now();
        let env = onset_envelope(&x, SR, None);
        let envelope = started.elapsed();
        let onsets = pick_peaks(&env, &PeakConfig::default()).len();
        println!(
            "envelope {envelope:?}, {onsets} peaks {:?}",
            started.elapsed() - envelope
        );
        assert!(started.elapsed().as_secs_f64() < 2.0);
    }

    #[test]
    #[ignore = "needs MUSICGRAPH_ASSETS"]
    fn real_onset_envelopes_have_peaks() {
        let files = mg_core::testing::real_recordings();
        assert!(!files.is_empty(), "no recordings");
        for file in files {
            let audio = mg_io::decode::load(&file, None).unwrap();
            let (mono, seconds) = (audio.to_mono(), audio.duration());
            for band in [None, LOW, Some((150.0, 2_500.0)), Some((6_000.0, 20_000.0))] {
                let env = onset_envelope(&mono, SR, band);
                assert!(env.values.iter().all(|x| x.is_finite() && *x >= 0.0));
                assert_eq!(env, onset_envelope(&mono, SR, band));
                let onsets = pick_peaks(&env, &PeakConfig::default());
                assert!(onsets.windows(2).all(|t| t[0] < t[1]));
                assert!(onsets.iter().all(|t| (0.0..seconds).contains(t)));
                let rate = onsets.len() as f64 / seconds;
                println!(
                    "{} {band:?}: highest {:.2}, {rate:.1} onsets per second",
                    file.display(),
                    highest(&env)
                );
                assert!((0.5..20.0).contains(&rate));
            }
        }
    }
}
