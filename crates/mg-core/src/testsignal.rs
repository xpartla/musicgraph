//! Deterministic test signals.
//!
//! Every generator returns mono samples at [`SAMPLE_RATE`]. Durations are in
//! seconds and round to the nearest sample; negative ones count as zero.
//! Amplitudes are linear peak values.

use std::f64::consts::{PI, TAU};

use crate::{SAMPLE_RATE, Seconds};

const RATE: f64 = SAMPLE_RATE as f64;

fn sample_count(duration: Seconds) -> usize {
    (duration * RATE).round() as usize
}

/// Iterates over the time of each sample in `duration`.
fn times(duration: Seconds) -> impl Iterator<Item = f64> {
    (0..sample_count(duration)).map(|i| i as f64 / RATE)
}

/// A sine wave starting at phase zero.
pub fn sine(freq_hz: f64, amp: f32, duration: Seconds) -> Vec<f32> {
    times(duration)
        .map(|t| amp * (TAU * freq_hz * t).sin() as f32)
        .collect()
}

/// A sine whose frequency moves linearly from `start_hz` to `end_hz`.
pub fn chirp(start_hz: f64, end_hz: f64, amp: f32, duration: Seconds) -> Vec<f32> {
    times(duration)
        .map(|t| {
            let cycles = start_hz * t + (end_hz - start_hz) * t * t / (2.0 * duration);
            amp * (TAU * cycles).sin() as f32
        })
        .collect()
}

/// Sinusoidal pitch modulation.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Vibrato {
    /// Modulation rate.
    pub rate_hz: f64,
    /// Peak deviation: 50 means ±50 cents.
    pub depth_cents: f64,
}

/// A tone made of whole-number multiples of one fundamental.
///
/// ```
/// use mg_core::testsignal::{HarmonicTone, Vibrato};
///
/// let tone = HarmonicTone {
///     vibrato: Some(Vibrato { rate_hz: 6.0, depth_cents: 50.0 }),
///     ..HarmonicTone::new(220.0, &[0.5, 0.25, 0.125])
/// };
/// assert_eq!(tone.render(1.0).len(), 44_100);
/// ```
#[derive(Debug, Clone, PartialEq)]
pub struct HarmonicTone {
    /// Fundamental frequency at the start.
    pub f0_hz: f64,
    /// Peak amplitude of each harmonic; the first entry is the fundamental.
    pub amps: Vec<f32>,
    /// When set, the pitch glides to this fundamental by the end, at a constant
    /// number of cents per second.
    pub glide_to_hz: Option<f64>,
    /// When set, modulates the pitch around the glide.
    pub vibrato: Option<Vibrato>,
}

impl HarmonicTone {
    /// A steady tone with the given harmonic amplitudes.
    pub fn new(f0_hz: f64, amps: &[f32]) -> Self {
        Self {
            f0_hz,
            amps: amps.to_vec(),
            glide_to_hz: None,
            vibrato: None,
        }
    }

    /// Fundamental frequency at time `t` of a tone lasting `duration`.
    pub fn f0_at(&self, t: Seconds, duration: Seconds) -> f64 {
        let glide = match self.glide_to_hz {
            Some(end) if duration > 0.0 => (end / self.f0_hz).powf(t / duration),
            _ => 1.0,
        };
        let cents = self
            .vibrato
            .map_or(0.0, |v| v.depth_cents * (TAU * v.rate_hz * t).sin());
        self.f0_hz * glide * (cents / 1200.0).exp2()
    }

    /// Renders the tone. Harmonics are left out while they are at or above half
    /// the sample rate, so nothing aliases.
    pub fn render(&self, duration: Seconds) -> Vec<f32> {
        let mut cycles = 0.0_f64;
        times(duration)
            .map(|t| {
                let f0 = self.f0_at(t, duration);
                let sample = (1u32..)
                    .zip(&self.amps)
                    .take_while(|(n, _)| f0 * f64::from(*n) < RATE / 2.0)
                    .map(|(n, amp)| f64::from(*amp) * (TAU * cycles * f64::from(n)).sin())
                    .sum::<f64>();
                cycles += f0 / RATE;
                sample as f32
            })
            .collect()
    }
}

/// Uniform white noise between `-amp` and `amp`. The same seed always gives the
/// same samples.
pub fn white_noise(seed: u64, amp: f32, duration: Seconds) -> Vec<f32> {
    // SplitMix64: tiny, well distributed, and stable across dependency updates.
    let mut state = seed;
    (0..sample_count(duration))
        .map(|_| {
            state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut z = state;
            z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            z ^= z >> 31;
            let unit = (z >> 11) as f64 / (1u64 << 53) as f64;
            amp * (2.0 * unit - 1.0) as f32
        })
        .collect()
}

/// Clicks at 0, 60/bpm, 2·60/bpm and so on. Each peaks on its first sample, is
/// silent after 5 ms, and starts on the sample nearest its exact time. Silent
/// when `bpm` is not positive.
pub fn click_track(bpm: f64, duration: Seconds) -> Vec<f32> {
    let mut out = vec![0.0; sample_count(duration)];
    if bpm.is_nan() || bpm <= 0.0 {
        return out;
    }
    let click: Vec<f32> = times(0.005)
        .map(|t| (0.9 * (TAU * 2_000.0 * t).cos() * (-t / 0.001).exp()) as f32)
        .collect();
    for beat in 0u32.. {
        let start = sample_count(f64::from(beat) * 60.0 / bpm);
        if start >= out.len() {
            break;
        }
        for (dst, src) in out[start..].iter_mut().zip(&click) {
            *dst = *src;
        }
    }
    out
}

/// A kick drum: 300 ms of a decaying sine that falls from 120 Hz to 50 Hz.
pub fn kick() -> Vec<f32> {
    // Frequency is 50 + 70·exp(-t / 30 ms); this is its integral.
    times(0.3)
        .map(|t| {
            let cycles = 50.0 * t + 70.0 * 0.03 * (1.0 - (-t / 0.03).exp());
            (0.9 * (TAU * cycles).sin() * (-t / 0.08).exp()) as f32
        })
        .collect()
}

/// A snare drum: 200 ms of decaying noise over a 200 Hz tone.
pub fn snare() -> Vec<f32> {
    times(0.2)
        .zip(white_noise(0x534E, 0.5, 0.2))
        .map(|(t, noise)| {
            let tone = 0.35 * (TAU * 200.0 * t).sin() * (-t / 0.05).exp();
            (tone + f64::from(noise) * (-t / 0.04).exp()) as f32
        })
        .collect()
}

/// A closed hi-hat: 60 ms of decaying noise above about 8 kHz.
pub fn hat() -> Vec<f32> {
    let mut noise = white_noise(0x4841, 0.6, 0.06);
    high_pass(&mut noise, 8_000.0);
    high_pass(&mut noise, 8_000.0);
    times(0.06)
        .zip(noise)
        .map(|(t, sample)| sample * (-t / 0.012).exp() as f32)
        .collect()
}

/// Second-order Butterworth high-pass filter, in place.
fn high_pass(samples: &mut [f32], cutoff_hz: f64) {
    let k = (PI * cutoff_hz / RATE).tan();
    let norm = 1.0 / (1.0 + std::f64::consts::SQRT_2 * k + k * k);
    let a1 = 2.0 * (k * k - 1.0) * norm;
    let a2 = (1.0 - std::f64::consts::SQRT_2 * k + k * k) * norm;
    let (mut z1, mut z2) = (0.0, 0.0);
    for sample in samples {
        let x = f64::from(*sample);
        let y = norm * x + z1;
        z1 = -2.0 * norm * x - a1 * y + z2;
        z2 = norm * x - a2 * y;
        *sample = y as f32;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rising_crossings(x: &[f32]) -> usize {
        x.windows(2).filter(|w| w[0] < 0.0 && w[1] >= 0.0).count()
    }

    fn peak(x: &[f32]) -> f32 {
        x.iter().fold(0.0, |m, s| m.max(s.abs()))
    }

    fn rms(x: &[f32]) -> f64 {
        (x.iter().map(|s| f64::from(*s).powi(2)).sum::<f64>() / x.len() as f64).sqrt()
    }

    /// Peak amplitude of the component at `freq_hz`, by correlation.
    fn amplitude_at(x: &[f32], freq_hz: f64) -> f64 {
        let (mut re, mut im) = (0.0, 0.0);
        for (i, s) in x.iter().enumerate() {
            let phase = TAU * freq_hz * i as f64 / RATE;
            re += f64::from(*s) * phase.cos();
            im += f64::from(*s) * phase.sin();
        }
        2.0 * re.hypot(im) / x.len() as f64
    }

    #[test]
    fn sine_has_the_expected_crossings_and_level() {
        let x = sine(440.0, 0.5, 1.0);
        assert_eq!(x.len(), 44_100);
        assert_eq!(x[0], 0.0);
        // The first cycle starts at zero rather than crossing it.
        assert_eq!(rising_crossings(&x), 439);
        assert!((peak(&x) - 0.5).abs() < 1e-3);
        assert!((amplitude_at(&x, 440.0) - 0.5).abs() < 1e-4);
    }

    #[test]
    fn negative_duration_is_empty() {
        assert!(sine(440.0, 0.5, -1.0).is_empty());
    }

    #[test]
    fn chirp_sweeps_between_its_ends() {
        let x = chirp(100.0, 1_000.0, 0.8, 2.0);
        // 1100 cycles in total; each tenth of a second holds its mean frequency.
        assert!(rising_crossings(&x).abs_diff(1_100) <= 1);
        assert!(rising_crossings(&x[..4_410]).abs_diff(12) <= 1);
        assert!(rising_crossings(&x[x.len() - 4_410..]).abs_diff(98) <= 1);
        assert!((peak(&x) - 0.8).abs() < 1e-3);
    }

    #[test]
    fn chirp_reaches_its_end_whatever_the_duration() {
        for (duration, cycles) in [(0.5, 275), (1.0, 550), (3.0, 1_650)] {
            let x = chirp(100.0, 1_000.0, 0.8, duration);
            assert!(rising_crossings(&x).abs_diff(cycles) <= 1, "{duration} s");
        }
    }

    #[test]
    fn harmonic_tone_has_the_requested_amplitudes() {
        let x = HarmonicTone::new(110.0, &[0.05, 0.4, 0.0, 0.2]).render(1.0);
        for (n, amp) in [(1.0, 0.05), (2.0, 0.4), (3.0, 0.0), (4.0, 0.2), (5.0, 0.0)] {
            assert!((amplitude_at(&x, 110.0 * n) - amp).abs() < 1e-3, "{n}");
        }
    }

    #[test]
    fn steady_tone_with_one_harmonic_is_a_sine() {
        let tone = HarmonicTone::new(440.0, &[0.5]).render(0.1);
        for (i, (a, b)) in tone.iter().zip(sine(440.0, 0.5, 0.1)).enumerate() {
            assert!((a - b).abs() < 1e-6, "sample {i}: {a} instead of {b}");
        }
    }

    #[test]
    fn harmonic_exactly_at_nyquist_is_dropped() {
        // Two octaves in 4410 samples: the pitch is exactly 22 050 Hz, half the
        // sample rate, at sample 2205.
        let tone = HarmonicTone {
            glide_to_hz: Some(44_100.0),
            ..HarmonicTone::new(11_025.0, &[1.0])
        };
        assert_eq!(tone.f0_at(2_205.0 / RATE, 0.1), 22_050.0);
        let x = tone.render(0.1);
        assert!(x[2_204].abs() > 0.01, "{}", x[2_204]);
        assert_eq!(x[2_205..], [0.0; 2_205]);
    }

    #[test]
    fn harmonics_above_nyquist_are_dropped() {
        let x = HarmonicTone::new(15_000.0, &[0.5, 0.5]).render(0.1);
        assert!((amplitude_at(&x, 15_000.0) - 0.5).abs() < 1e-3);
        // 30 kHz would alias to 14.1 kHz.
        assert!(amplitude_at(&x, 14_100.0) < 1e-3);
    }

    #[test]
    fn glide_covers_equal_cents_in_equal_time() {
        let tone = HarmonicTone {
            glide_to_hz: Some(880.0),
            ..HarmonicTone::new(220.0, &[1.0])
        };
        assert_eq!(tone.f0_at(0.0, 2.0), 220.0);
        assert!((tone.f0_at(1.0, 2.0) - 440.0).abs() < 1e-9);
        assert!((tone.f0_at(2.0, 2.0) - 880.0).abs() < 1e-9);
        // Cycles are the integral of frequency: 660 · 2 / ln 4.
        assert!(rising_crossings(&tone.render(2.0)).abs_diff(952) <= 1);
    }

    #[test]
    fn glide_without_a_duration_stays_at_the_start() {
        let tone = HarmonicTone {
            glide_to_hz: Some(880.0),
            ..HarmonicTone::new(220.0, &[1.0])
        };
        assert_eq!(tone.f0_at(0.0, 0.0), 220.0);
        assert_eq!(tone.f0_at(0.5, -1.0), 220.0);
    }

    #[test]
    fn vibrato_swings_by_its_depth_at_its_rate() {
        let tone = HarmonicTone {
            vibrato: Some(Vibrato {
                rate_hz: 5.0,
                depth_cents: 50.0,
            }),
            ..HarmonicTone::new(4_400.0, &[1.0])
        };
        let cents = |t| 1200.0 * (tone.f0_at(t, 1.0) / 4_400.0).log2();
        assert!(cents(0.0).abs() < 1e-9);
        assert!((cents(0.05) - 50.0).abs() < 1e-9);
        assert!((cents(0.15) + 50.0).abs() < 1e-9);
        // The sharp half of a vibrato cycle averages 4481.8 Hz over 0.1 s, the
        // flat half 4320.0 Hz.
        let x = tone.render(0.2);
        assert!(rising_crossings(&x[..4_410]).abs_diff(448) <= 1);
        assert!(rising_crossings(&x[4_410..]).abs_diff(432) <= 1);
    }

    #[test]
    fn noise_is_reproducible_uniform_and_seeded() {
        let x = white_noise(7, 0.5, 1.0);
        assert_eq!(x, white_noise(7, 0.5, 1.0));
        assert_ne!(x, white_noise(8, 0.5, 1.0));
        let mean = x.iter().sum::<f32>() / x.len() as f32;
        assert!(mean.abs() < 0.01, "{mean}");
        assert!(peak(&x) <= 0.5);
        // Uniform on ±a has an RMS of a/√3.
        assert!((rms(&x) - 0.5 / 3.0_f64.sqrt()).abs() < 0.005);
        // Neighbouring samples are uncorrelated.
        let lag1: f32 = x.windows(2).map(|w| w[0] * w[1]).sum::<f32>() / x.len() as f32;
        assert!(lag1.abs() < 0.002, "{lag1}");
    }

    #[test]
    fn noise_is_the_published_splitmix64_sequence() {
        // An output z of the generator becomes the sample 2z / 2^64 - 1.
        let sample = |z: u64| 2.0 * (z as f64 / 2.0_f64.powi(64)) - 1.0;
        // The reference outputs for seed 0.
        let reference = [
            0xE220_A839_7B1D_CDAF,
            0x6E78_9E6A_A1B9_65F4,
            0x06C4_5D18_8009_454F,
            0xF88B_B8A8_724C_81EC,
            0x1B39_896A_51A8_749B,
        ];
        let x = white_noise(0, 1.0, 5.0 / RATE);
        assert_eq!(x.len(), reference.len());
        for (x, z) in x.iter().zip(reference) {
            assert!((f64::from(*x) - sample(z)).abs() < 1e-7, "{z:#x}: {x}");
        }
        // Only a sample near zero has the precision to show the low half of z.
        // This seed was worked out backwards from the output it must give.
        let x = white_noise(0xBD85_E0AB_7367_4ABD, 1.0, 1.0 / RATE);
        let error = f64::from(x[0]) - sample(0x7FFF_FFF0_1234_5678);
        assert!(error.abs() < 1e-14, "{error:e}");
    }

    #[test]
    fn clicks_are_exactly_one_beat_apart() {
        for (bpm, spacing) in [(120.0, 22_050), (140.0, 18_900), (90.0, 29_400)] {
            let x = click_track(bpm, 4.0);
            let onsets: Vec<usize> = (0..x.len())
                .filter(|&i| x[i] != 0.0 && x[i.saturating_sub(200)..i].iter().all(|s| *s == 0.0))
                .collect();
            let expected: Vec<usize> = (0..x.len()).step_by(spacing).collect();
            assert_eq!(onsets, expected, "{bpm} BPM");
            assert_eq!(peak(&x), x[spacing]);
        }
    }

    #[test]
    fn clicks_do_not_drift_when_a_beat_is_not_a_whole_sample() {
        // 60/110 s is 24054.54 samples; the 100th beat must not gather error.
        let x = click_track(110.0, 60.0);
        assert_eq!(x[2_405_455], 0.9);
        assert_eq!(x[2_405_454], 0.0);
    }

    /// Checks single samples against values worked out separately.
    fn assert_samples(x: &[f32], expected: &[(usize, f64)]) {
        for &(i, value) in expected {
            let error = f64::from(x[i]) - value;
            assert!(error.abs() < 1e-6, "sample {i}: {} not {value}", x[i]);
        }
    }

    #[test]
    fn click_is_a_2_khz_ring_that_fades_within_5_ms() {
        // 0.9 cos(2π · 2000 t) e^(-t / 1 ms)
        let x = click_track(60.0, 0.1);
        assert_samples(
            &x,
            &[
                (0, 0.9),
                (5, 0.116_929_2),
                (11, -0.701_300_4),
                (22, 0.546_441_4),
                (44, 0.331_708_4),
                (110, 0.074_108_0),
                (209, -0.007_798_9),
                (220, 0.006_071_2),
            ],
        );
        assert!(x[221..].iter().all(|s| *s == 0.0));
    }

    #[test]
    fn click_track_without_a_tempo_is_silent() {
        for bpm in [0.0, -120.0, f64::NAN] {
            assert_eq!(click_track(bpm, 0.1), vec![0.0; 4_410]);
        }
    }

    /// Share of the energy that is left after a high-pass filter at `hz`.
    fn share_above(x: &[f32], hz: f64) -> f64 {
        let mut filtered = x.to_vec();
        high_pass(&mut filtered, hz);
        (rms(&filtered) / rms(x)).powi(2)
    }

    #[test]
    fn high_pass_is_flat_above_and_steep_below_its_cutoff() {
        let gain = |freq: f64| {
            let mut x = sine(freq, 1.0, 0.5);
            high_pass(&mut x, 1_000.0);
            amplitude_at(&x[2_205..], freq)
        };
        assert!((gain(10_000.0) - 1.0).abs() < 0.01);
        assert!((gain(1_000.0) - 0.5_f64.sqrt()).abs() < 0.01);
        assert!((gain(100.0) - 0.01).abs() < 0.002);
    }

    #[test]
    fn drums_sit_in_their_bands_and_decay() {
        let (kick, snare, hat) = (kick(), snare(), hat());
        assert!(share_above(&kick, 300.0) < 0.02);
        let snare_high = share_above(&snare, 2_500.0);
        assert!((0.3..0.95).contains(&snare_high), "{snare_high}");
        assert!(amplitude_at(&snare, 200.0) > 4.0 * amplitude_at(&snare, 400.0));
        assert!(share_above(&hat, 6_000.0) > 0.8);

        for (drum, length) in [(&kick, 13_230), (&snare, 8_820), (&hat, 2_646)] {
            assert_eq!(drum.len(), length);
            assert!((0.1..=1.0).contains(&peak(drum)), "{}", peak(drum));
            let tail = &drum[length * 9 / 10..];
            assert!(rms(tail) < 0.1 * rms(&drum[..length / 10]));
        }
    }

    #[test]
    fn kick_falls_from_120_to_50_hz() {
        // 0.9 sin(2π c) e^(-t / 80 ms), after c = 50 t + 2.1 (1 - e^(-t / 30 ms))
        // cycles.
        assert_samples(
            &kick(),
            &[
                (0, 0.0),
                (100, 0.870_287_2),
                (441, 0.447_605_7),
                (1_000, 0.677_788_6),
                (2_205, 0.461_199_0),
                (4_410, 0.040_472_7),
                (8_820, 0.042_413_8),
            ],
        );
    }

    #[test]
    fn snare_is_its_noise_added_to_its_tone() {
        // Tone 0.35 sin(2π · 200 t) e^(-t / 50 ms); noise faded by e^(-t / 40 ms).
        let noise = white_noise(0x534E, 0.5, 0.2);
        let expected = [
            (0, 0.0, 1.0),
            (55, 0.341_375_7, 0.969_301_9),
            (500, 0.277_290_9, 0.753_183_3),
            (1_000, -0.048_713_2, 0.567_285_0),
            (3_000, -0.055_225_1, 0.182_559_3),
        ]
        .map(|(i, tone, fade)| (i, tone + fade * f64::from(noise[i])));
        assert_samples(&snare(), &expected);
    }

    #[test]
    fn hat_is_fading_noise_above_8_khz() {
        // Worked out with a textbook second-order Butterworth high-pass at 8 kHz,
        // applied twice to the noise, then faded by e^(-t / 12 ms).
        assert_samples(
            &hat(),
            &[
                (0, -0.102_997_8),
                (1, 0.300_295_6),
                (2, -0.313_726_6),
                (3, 0.142_478_3),
                (51, -0.245_265_3),
                (200, 0.370_254_1),
                (501, 0.126_119_5),
                (1_002, -0.045_574_4),
            ],
        );
    }
}
