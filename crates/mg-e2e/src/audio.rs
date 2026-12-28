//! Checks for bounced audio.
//!
//! Except for [`read_wav`], these take plain samples. For levels and tones give
//! them one channel at a time, from `AudioBuffer::channel` or `to_mono`.
//!
//! When a sample is NaN or infinite the results are NaN, which fails every
//! comparison, so broken audio passes neither as silence nor as sound.

use std::f64::consts::TAU;
use std::path::Path;

use hound::{SampleFormat, WavReader};
use mg_core::AudioBuffer;

use crate::{Error, Result};

/// Reads a WAV file of any sample rate, integer or float, without resampling.
pub fn read_wav(path: impl AsRef<Path>) -> Result<AudioBuffer> {
    let path = path.as_ref();
    let read = || -> hound::Result<AudioBuffer> {
        let mut reader = WavReader::open(path)?;
        let spec = reader.spec();
        let samples = match spec.sample_format {
            SampleFormat::Float => reader.samples::<f32>().collect::<hound::Result<_>>()?,
            SampleFormat::Int => {
                let full_scale = f64::from(spec.bits_per_sample - 1).exp2();
                reader
                    .samples::<i32>()
                    .map(|s| Ok((f64::from(s?) / full_scale) as f32))
                    .collect::<hound::Result<_>>()?
            }
        };
        Ok(AudioBuffer::new(spec.sample_rate, spec.channels, samples))
    };
    read().map_err(|source| Error::Wav {
        path: path.into(),
        source,
    })
}

/// RMS level in dB, where a constant 1.0 is 0 dB and a full-scale sine is
/// -3 dB. Silence, and no samples at all, are negative infinity.
pub fn rms_db(samples: &[f32]) -> f64 {
    if samples.is_empty() {
        return f64::NEG_INFINITY;
    }
    if !all_finite(samples) {
        return f64::NAN;
    }
    let energy: f64 = samples.iter().map(|s| f64::from(*s).powi(2)).sum();
    10.0 * (energy / samples.len() as f64).log10()
}

/// How alike two signals are, sample by sample: 1 for the same shape at any
/// level, 0 for unrelated signals or when one is constant, -1 for inverted ones.
///
/// It does not search for a delay; even a small one lowers the result.
///
/// # Panics
///
/// When the lengths differ. Check the length of a bounce on its own, then
/// compare slices.
pub fn correlation(a: &[f32], b: &[f32]) -> f64 {
    assert_eq!(a.len(), b.len(), "signals of different lengths");
    if !all_finite(a) || !all_finite(b) {
        return f64::NAN;
    }
    let mean = |x: &[f32]| x.iter().map(|s| f64::from(*s)).sum::<f64>() / x.len() as f64;
    let (mean_a, mean_b) = (mean(a), mean(b));
    let (mut ab, mut aa, mut bb) = (0.0, 0.0, 0.0);
    for (x, y) in a.iter().zip(b) {
        let (x, y) = (f64::from(*x) - mean_a, f64::from(*y) - mean_b);
        ab += x * y;
        aa += x * x;
        bb += y * y;
    }
    if aa == 0.0 || bb == 0.0 {
        return 0.0;
    }
    ab / (aa.sqrt() * bb.sqrt())
}

/// Level of one frequency in dB, by the Goertzel algorithm. A sine with peak
/// amplitude 1 is 0 dB, one with 0.5 is -6 dB. No samples at all are negative
/// infinity.
///
/// A Hann window keeps other tones out as long as they are at least
/// `2 * sr / samples.len()` Hz away: 20 Hz for a tenth of a second.
///
/// # Panics
///
/// When `freq` is not between zero and half of `sr`.
pub fn tone_level_db(samples: &[f32], sr: u32, freq: f64) -> f64 {
    assert!(
        freq > 0.0 && freq < f64::from(sr) / 2.0,
        "{freq} Hz cannot be measured at a sample rate of {sr}"
    );
    if samples.is_empty() {
        return f64::NEG_INFINITY;
    }
    // The maths below would turn NaN into silence.
    if !all_finite(samples) {
        return f64::NAN;
    }
    let step = TAU / samples.len() as f64;
    let coefficient = 2.0 * (TAU * freq / f64::from(sr)).cos();
    let (mut s1, mut s2, mut total) = (0.0, 0.0, 0.0);
    for (i, sample) in samples.iter().enumerate() {
        let window = 0.5 - 0.5 * (step * (i as f64 + 0.5)).cos();
        let s0 = window * f64::from(*sample) + coefficient * s1 - s2;
        (s1, s2) = (s0, s1);
        total += window;
    }
    // Rounding can push the power of silence just below zero.
    let power = (s1 * s1 + s2 * s2 - coefficient * s1 * s2).max(0.0);
    20.0 * (2.0 * power.sqrt() / total).log10()
}

fn all_finite(samples: &[f32]) -> bool {
    samples.iter().all(|s| s.is_finite())
}

#[cfg(test)]
mod tests {
    use super::*;
    use hound::{WavSpec, WavWriter};
    use mg_core::SAMPLE_RATE;
    use mg_core::testsignal::{sine, white_noise};

    fn assert_near(actual: f64, expected: f64, tolerance: f64) {
        assert!(
            (actual - expected).abs() <= tolerance,
            "{actual} is not within {tolerance} of {expected}"
        );
    }

    #[test]
    fn tone_level_is_accurate_and_selective() {
        for amp in [1.0_f32, 0.5, 0.01] {
            let x = sine(440.0, amp, 1.0);
            let true_level = 20.0 * f64::from(amp).log10();
            let level = tone_level_db(&x, SAMPLE_RATE, 440.0);
            assert_near(level, true_level, 0.5);
            assert!(tone_level_db(&x, SAMPLE_RATE, 880.0) <= level - 40.0);
        }
    }

    #[test]
    fn tone_level_holds_for_short_and_uneven_lengths() {
        // 4001 samples hold neither tone a whole number of times.
        let x: Vec<f32> = sine(441.7, 0.5, 1.0)
            .iter()
            .zip(sine(1_234.5, 0.05, 1.0))
            .map(|(a, b)| a + b)
            .take(4_001)
            .collect();
        assert_near(tone_level_db(&x, SAMPLE_RATE, 441.7), -6.02, 0.1);
        assert_near(tone_level_db(&x, SAMPLE_RATE, 1_234.5), -26.02, 0.1);
        assert!(tone_level_db(&x, SAMPLE_RATE, 5_000.0) < -80.0);
    }

    #[test]
    fn tone_level_uses_the_given_sample_rate() {
        // The same samples played at half the rate sound an octave lower.
        let x = sine(440.0, 0.5, 1.0);
        assert_near(tone_level_db(&x, SAMPLE_RATE / 2, 220.0), -6.02, 0.1);
    }

    #[test]
    fn silence_has_no_level() {
        for x in [&[][..], &[0.0; 1_000]] {
            assert_eq!(rms_db(x), f64::NEG_INFINITY);
            assert_eq!(tone_level_db(x, SAMPLE_RATE, 440.0), f64::NEG_INFINITY);
        }
    }

    #[test]
    fn broken_audio_has_no_measurement() {
        let good = sine(440.0, 0.5, 1.0);
        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            let mut x = good.clone();
            x[100] = bad;
            // NaN fails every comparison, so neither "is silent" nor "is loud"
            // can pass.
            assert!(tone_level_db(&x, SAMPLE_RATE, 440.0).is_nan(), "{bad}");
            assert!(rms_db(&x).is_nan(), "{bad}");
            assert!(correlation(&x, &good).is_nan(), "{bad}");
            assert!(correlation(&x, &vec![0.0; x.len()]).is_nan(), "{bad}");
        }
    }

    #[test]
    #[should_panic(expected = "cannot be measured")]
    fn a_tone_above_half_the_sample_rate_is_refused() {
        tone_level_db(&[0.0; 10], SAMPLE_RATE, 30_000.0);
    }

    #[test]
    fn rms_level_of_known_signals() {
        assert_near(rms_db(&[1.0, -1.0, 1.0]), 0.0, 1e-9);
        assert_near(rms_db(&sine(440.0, 1.0, 1.0)), -3.01, 0.01);
        assert_near(rms_db(&sine(440.0, 0.1, 1.0)), -23.01, 0.01);
    }

    #[test]
    fn correlation_compares_shape_not_level() {
        let x = white_noise(1, 0.5, 1.0);
        let quieter: Vec<f32> = x.iter().map(|s| 0.1 * s + 0.2).collect();
        let inverted: Vec<f32> = x.iter().map(|s| -s).collect();
        assert_near(correlation(&x, &x), 1.0, 1e-9);
        assert_near(correlation(&x, &quieter), 1.0, 1e-6);
        assert_near(correlation(&x, &inverted), -1.0, 1e-9);
        assert_near(correlation(&x, &white_noise(2, 0.5, 1.0)), 0.0, 0.02);
        assert_near(correlation(&x[1..], &x[..x.len() - 1]), 0.0, 0.02);
        assert_eq!(correlation(&x, &vec![0.0; x.len()]), 0.0);
        assert_eq!(correlation(&[], &[]), 0.0);
    }

    #[test]
    #[should_panic(expected = "different lengths")]
    fn correlation_refuses_different_lengths() {
        correlation(&[0.0; 3], &[0.0; 2]);
    }

    #[test]
    fn reads_integer_and_float_files() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("x.wav");
        for (bits_per_sample, sample_format) in [
            (8, SampleFormat::Int),
            (16, SampleFormat::Int),
            (24, SampleFormat::Int),
            (32, SampleFormat::Int),
            (32, SampleFormat::Float),
        ] {
            let spec = WavSpec {
                channels: 2,
                sample_rate: 48_000,
                bits_per_sample,
                sample_format,
            };
            let mut writer = WavWriter::create(&path, spec).unwrap();
            for sample in [0.5_f32, -0.5, 0.0, -1.0] {
                if sample_format == SampleFormat::Float {
                    writer.write_sample(sample).unwrap();
                } else {
                    let full_scale = f64::from(bits_per_sample - 1).exp2();
                    let value = (f64::from(sample) * full_scale) as i32;
                    writer.write_sample(value).unwrap();
                }
            }
            writer.finalize().unwrap();
            let audio = read_wav(&path).unwrap();
            assert_eq!((audio.sample_rate, audio.channels), (48_000, 2));
            assert_eq!(audio.samples, [0.5, -0.5, 0.0, -1.0], "{bits_per_sample}");
        }
    }

    #[test]
    fn a_file_that_cannot_be_read_is_named_in_the_error() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("missing.wav");
        assert!(
            read_wav(&path)
                .unwrap_err()
                .to_string()
                .contains("missing.wav")
        );
        std::fs::write(&path, b"not a wav file").unwrap();
        assert!(
            read_wav(&path)
                .unwrap_err()
                .to_string()
                .contains("missing.wav")
        );
    }
}
