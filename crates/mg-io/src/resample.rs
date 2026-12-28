//! Conversion to the canonical sample rate.

use mg_core::{AudioBuffer, SAMPLE_RATE};
use rubato::audioadapter_buffers::direct::InterleavedSlice;
use rubato::{Fft, FixedSync, Resampler, WindowFunction};

use crate::{Error, Result};

/// Sample rates that can be converted. Damaged headers can claim anything, and
/// the memory the resampler needs grows with the rate.
pub(crate) const SUPPORTED_RATES: std::ops::RangeInclusive<u32> = 1_000..=768_000;

/// Input frames per block. Longer blocks give a sharper filter, so more of the
/// top octave survives.
const BLOCK_FRAMES: usize = 4_096;

/// Converts a buffer to 44.1 kHz. The channels stay as they are, and a buffer
/// that is already at 44.1 kHz is returned untouched.
///
/// The result has `frames * 44 100 / rate` frames, rounded to the nearest.
/// Fails when the buffer has no channels or a sample rate outside 1 kHz to
/// 768 kHz.
pub fn to_canonical(buffer: AudioBuffer) -> Result<AudioBuffer> {
    if buffer.channels == 0 {
        return Err(Error::InvalidAudio("no channels".to_owned()));
    }
    if buffer.sample_rate == SAMPLE_RATE {
        return Ok(buffer);
    }
    if !SUPPORTED_RATES.contains(&buffer.sample_rate) {
        let rate = buffer.sample_rate;
        return Err(Error::InvalidAudio(format!("sample rate of {rate} Hz")));
    }
    let frames = buffer.frames();
    let channels = usize::from(buffer.channels);
    let mut samples = if frames == 0 {
        Vec::new()
    } else {
        convert(&buffer.samples, channels, frames, buffer.sample_rate)
            .map_err(|error| Error::InvalidAudio(error.to_string()))?
    };
    let ratio = f64::from(SAMPLE_RATE) / f64::from(buffer.sample_rate);
    let wanted = (frames as f64 * ratio).round() as usize;
    // The resampler rounds up, so there is never too little.
    samples.truncate(wanted * channels);
    Ok(AudioBuffer::new(SAMPLE_RATE, buffer.channels, samples))
}

fn convert(
    samples: &[f32],
    channels: usize,
    frames: usize,
    rate: u32,
) -> std::result::Result<Vec<f32>, Box<dyn std::error::Error>> {
    let mut resampler = Fft::<f32>::new_custom(
        rate as usize,
        SAMPLE_RATE as usize,
        BLOCK_FRAMES,
        1,
        channels,
        WindowFunction::BlackmanHarris2,
        FixedSync::Both,
    )?;
    let input = InterleavedSlice::new(samples, channels, frames)?;
    Ok(resampler.process_all(&input, frames, None)?.take_data())
}

#[cfg(test)]
mod tests {
    use std::f64::consts::TAU;

    use proptest::prelude::*;

    use super::*;

    fn sine_at(rate: u32, freq_hz: f64, frames: usize) -> Vec<f32> {
        (0..frames)
            .map(|n| (0.5 * (TAU * freq_hz * n as f64 / f64::from(rate)).sin()) as f32)
            .collect()
    }

    /// Amplitude and frequency of a sine, from the phase it gains between two
    /// halves of the signal. The edges, where the filter runs in, are ignored.
    fn measure(samples: &[f32], near_hz: f64) -> (f64, f64) {
        let rate = f64::from(SAMPLE_RATE);
        let half = (samples.len() - 8_000) / 2;
        let phasor = |start: usize| {
            let (mut re, mut im, mut weight) = (0.0, 0.0, 0.0);
            for n in 0..half {
                let window = 0.5 - 0.5 * (TAU * n as f64 / half as f64).cos();
                let angle = TAU * near_hz * (start + n) as f64 / rate;
                let sample = window * f64::from(samples[start + n]);
                re += sample * angle.cos();
                im -= sample * angle.sin();
                weight += window;
            }
            (2.0 * re.hypot(im) / weight, im.atan2(re))
        };
        let (amp, first) = phasor(4_000);
        let (_, second) = phasor(4_000 + half);
        let turn = (second - first + TAU / 2.0).rem_euclid(TAU) - TAU / 2.0;
        (amp, near_hz + turn / TAU * rate / half as f64)
    }

    #[test]
    fn keeps_the_pitch_and_level_of_a_sine() {
        for (rate, freq_hz) in [
            (48_000, 1_000.0),
            (48_000, 18_000.0),
            (96_000, 1_000.0),
            (22_050, 1_000.0),
            (8_000, 1_000.0),
        ] {
            let input = sine_at(rate, freq_hz, 2 * rate as usize);
            let output = to_canonical(AudioBuffer::new(rate, 1, input)).unwrap();
            assert_eq!(output.sample_rate, SAMPLE_RATE);
            assert_eq!(output.frames(), 88_200);
            let (amp, measured) = measure(&output.samples, freq_hz);
            assert!((measured - freq_hz).abs() < 0.1, "{rate}: {measured} Hz");
            let change_db = 20.0 * (amp / 0.5).log10();
            assert!(change_db.abs() < 0.1, "{rate}: {change_db} dB");
        }
    }

    #[test]
    fn the_result_lines_up_with_the_input() {
        let input = sine_at(48_000, 440.0, 48_000);
        let output = to_canonical(AudioBuffer::new(48_000, 1, input)).unwrap();
        let expected = sine_at(SAMPLE_RATE, 440.0, 44_100);
        for (n, (a, b)) in output.samples.iter().zip(&expected).enumerate() {
            if (4_000..40_000).contains(&n) {
                assert!((a - b).abs() < 1e-3, "frame {n}: {a} and {b}");
            }
        }
    }

    #[test]
    fn frequencies_that_do_not_fit_are_removed() {
        let input = sine_at(96_000, 30_000.0, 96_000);
        let output = to_canonical(AudioBuffer::new(96_000, 1, input)).unwrap();
        let loudest = output.samples[4_000..40_000]
            .iter()
            .fold(0.0f32, |max, s| max.max(s.abs()));
        assert!(loudest < 1e-3, "{loudest}");
    }

    #[test]
    fn channels_stay_apart() {
        let left = sine_at(48_000, 500.0, 48_000);
        let samples = left.iter().flat_map(|&s| [s, 0.0]).collect();
        let output = to_canonical(AudioBuffer::new(48_000, 2, samples)).unwrap();
        assert_eq!(output.channels, 2);
        assert!((measure(&output.channel(0), 500.0).0 - 0.5).abs() < 1e-3);
        assert!(output.channel(1).iter().all(|s| s.abs() < 1e-6));
    }

    #[test]
    fn canonical_audio_is_untouched() {
        let buffer = AudioBuffer::new(SAMPLE_RATE, 2, vec![0.1, -0.7, 0.3, 0.2]);
        assert_eq!(to_canonical(buffer.clone()).unwrap(), buffer);
    }

    #[test]
    fn unusable_buffers_are_rejected() {
        for (rate, channels) in [(0, 2), (999, 2), (768_001, 2), (u32::MAX, 1), (44_100, 0)] {
            let result = to_canonical(AudioBuffer::new(rate, channels, vec![0.0; 8]));
            assert!(matches!(result, Err(Error::InvalidAudio(_))), "{rate}");
        }
        for rate in [1_000, 768_000] {
            assert!(to_canonical(AudioBuffer::new(rate, 1, vec![0.0; 800])).is_ok());
        }
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(64))]

        #[test]
        fn length_matches_the_rate_ratio(
            rate in prop_oneof![
                Just(8_000u32), Just(22_050), Just(48_000), Just(96_000), 1_000u32..200_000
            ],
            frames in 0usize..20_000,
            channels in 1u16..4,
        ) {
            let samples = vec![0.25; frames * usize::from(channels)];
            let output = to_canonical(AudioBuffer::new(rate, channels, samples)).unwrap();
            let exact = frames as f64 * 44_100.0 / f64::from(rate);
            prop_assert!((output.frames() as f64 - exact).abs() <= 0.5);
            prop_assert_eq!(output.samples.len(), output.frames() * usize::from(channels));
            prop_assert!(output.samples.iter().all(|s| s.is_finite() && s.abs() < 1.0));
        }
    }
}
