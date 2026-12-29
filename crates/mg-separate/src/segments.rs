//! Runs a model with a fixed input length over audio of any length.
//!
//! This follows `demucs/apply.py` and `demucs/api.py` of Demucs (MIT licence),
//! without the random time shifts, so the result is always the same.

use mg_core::{AudioBuffer, SeparateError};

/// Share of a segment that the next one covers again.
const OVERLAP: f64 = 0.25;

/// Model inputs and outputs always have two channels.
pub(crate) const CHANNELS: usize = 2;

/// Turns one segment into its stems.
pub(crate) type RunSegment<'a> = dyn FnMut(&[f32], &mut Vec<f32>) -> Result<(), SeparateError> + 'a;

/// Splits `mix` into stems with a model that takes `segment` frames at a time.
///
/// `run` receives one segment, first the whole left channel and then the right,
/// and fills its second argument with the stems, one after another in the same
/// layout. The stems come back in the order in which `run` gives them, in
/// stereo, exactly as long as the mix.
///
/// `mix` must have one or two channels and at least one frame.
pub(crate) fn separate(
    mix: &AudioBuffer,
    segment: usize,
    run: &mut RunSegment<'_>,
    progress: &mut dyn FnMut(f32),
) -> Result<Vec<AudioBuffer>, SeparateError> {
    let frames = mix.frames();
    let stride = (((1.0 - OVERLAP) * segment as f64) as usize).max(1);
    let level = Level::of(mix);
    let fade = triangle(segment);

    let mut stems: Vec<Vec<f32>> = Vec::new();
    let mut weights = vec![0.0f32; frames];
    let mut input = vec![0.0; segment * CHANNELS];
    let mut output = Vec::new();
    let count = frames.div_ceil(stride);
    for index in 0..count {
        let start = index * stride;
        let length = segment.min(frames - start);
        // A shorter piece, usually the last, goes in the middle of the segment.
        // What fits before and after it is the music around it, or silence
        // beyond the ends.
        let before = (segment - length) / 2;
        fill(&mut input, mix, start, before, &level);

        run(&input, &mut output)?;
        if stems.is_empty() {
            let stem_count = output.len() / (segment * CHANNELS);
            stems = vec![vec![0.0; frames * CHANNELS]; stem_count];
        }
        if output.len() != stems.len() * segment * CHANNELS {
            let reason = "the model changed the size of its output";
            return Err(SeparateError::Inference(reason.into()));
        }

        for (stem, planes) in stems.iter_mut().zip(output.chunks(segment * CHANNELS)) {
            let (left, right) = planes.split_at(segment);
            let target = &mut stem[start * CHANNELS..][..length * CHANNELS];
            for (i, frame) in target.as_chunks_mut::<CHANNELS>().0.iter_mut().enumerate() {
                frame[0] += fade[i] * left[before + i];
                frame[1] += fade[i] * right[before + i];
            }
        }
        for (weight, share) in weights[start..].iter_mut().zip(&fade) {
            *weight += share;
        }
        progress((index + 1) as f32 / count as f32);
    }

    for stem in &mut stems {
        for (frame, weight) in stem.as_chunks_mut::<CHANNELS>().0.iter_mut().zip(&weights) {
            for sample in frame {
                *sample = *sample / weight * level.scale + level.mean;
                if !sample.is_finite() {
                    let reason = "the model gave values that are not numbers";
                    return Err(SeparateError::Inference(reason.into()));
                }
            }
        }
    }
    Ok(stems
        .into_iter()
        .map(|samples| AudioBuffer::new(mix.sample_rate, CHANNELS as u16, samples))
        .collect())
}

/// Rises evenly to 1 in the middle and falls again, never reaching 0.
fn triangle(length: usize) -> Vec<f32> {
    let peak = length.div_ceil(2) as f32;
    (0..length)
        .map(|i| (i + 1).min(length - i) as f32 / peak)
        .collect()
}

/// Mean and spread of the mix. The model expects them to be 0 and 1.
struct Level {
    mean: f32,
    scale: f32,
}

impl Level {
    fn of(mix: &AudioBuffer) -> Self {
        let channels = usize::from(mix.channels);
        let frames = mix.frames() as f64;
        // Both sums run over the average of the channels, as in Demucs, and the
        // last one over every sample.
        let (mut sum, mut squares, mut energy) = (0.0, 0.0, 0.0);
        for frame in mix.samples.chunks_exact(channels) {
            let mono = frame.iter().map(|&s| f64::from(s)).sum::<f64>() / channels as f64;
            sum += mono;
            squares += mono * mono;
            energy += frame.iter().map(|&s| f64::from(s).powi(2)).sum::<f64>();
        }
        let mean = sum / frames;
        let spread = ((squares / frames - mean * mean).max(0.0)).sqrt();
        // Channels that cancel each other out have no average, but are not
        // silent. Music is far from this limit.
        let least = 0.01 * (energy / (frames * channels as f64)).sqrt();
        Self {
            mean: mean as f32,
            scale: (spread.max(least) + 1e-8) as f32,
        }
    }
}

/// Fills `input` with the mix so that frame `start` lands at index `before`,
/// brought to the level the model expects.
fn fill(input: &mut [f32], mix: &AudioBuffer, start: usize, before: usize, level: &Level) {
    let segment = input.len() / CHANNELS;
    let channels = usize::from(mix.channels);
    let (left, right) = input.split_at_mut(segment);
    for (i, (left, right)) in left.iter_mut().zip(right).enumerate() {
        let frame = (start + i)
            .checked_sub(before)
            .and_then(|frame| mix.samples.get(frame * channels..(frame + 1) * channels));
        (*left, *right) = match frame {
            Some(frame) => (
                (frame[0] - level.mean) / level.scale,
                (frame[channels - 1] - level.mean) / level.scale,
            ),
            None => (0.0, 0.0),
        };
    }
}

#[cfg(test)]
mod tests {
    use mg_core::testsignal::white_noise;
    use proptest::prelude::*;

    use super::*;

    fn stereo(samples: Vec<f32>) -> AudioBuffer {
        AudioBuffer::new(44_100, 2, samples)
    }

    /// A model whose stems are fixed shares of its input.
    fn shares(gains: &[f32]) -> impl FnMut(&[f32], &mut Vec<f32>) -> Result<(), SeparateError> {
        move |input, output| {
            output.clear();
            for gain in gains {
                output.extend(input.iter().map(|s| s * gain));
            }
            Ok(())
        }
    }

    fn assert_close(actual: &[f32], expected: impl Iterator<Item = f32>) {
        for (i, (a, e)) in actual.iter().zip(expected).enumerate() {
            assert!((a - e).abs() < 1e-5, "sample {i}: {a} instead of {e}");
        }
    }

    proptest! {
        /// Cutting, fading and joining must not change the audio at any length.
        #[test]
        fn pieces_join_without_a_trace(frames in 1usize..700, segment in 2usize..200) {
            let noise = white_noise(1, 0.5, 0.05);
            let mix = stereo(noise[..frames * 2].to_vec());
            let stems = separate(&mix, segment, &mut shares(&[1.0, 0.25]), &mut |_| {}).unwrap();
            prop_assert_eq!(stems.len(), 2);
            let mean = Level::of(&mix).mean;
            for (stem, gain) in stems.iter().zip([1.0, 0.25]) {
                prop_assert_eq!((stem.frames(), stem.channels), (frames, 2));
                for (a, b) in stem.samples.iter().zip(&mix.samples) {
                    // The mean goes back into every stem in full, as in Demucs.
                    let expected = (b - mean) * gain + mean;
                    prop_assert!((a - expected).abs() < 1e-5, "{} and {}", a, expected);
                }
            }
        }
    }

    #[test]
    fn segments_overlap_by_a_quarter_and_the_last_keeps_its_context() {
        // 100 frames in segments of 40: they start at 0, 30, 60 and 90.
        let mix = stereo((0..200).map(|i| (i / 2) as f32).collect());
        let level = Level::of(&mix);
        let mut firsts = Vec::new();
        let mut lasts = Vec::new();
        let mut identity = shares(&[1.0]);
        let mut run = |input: &[f32], output: &mut Vec<f32>| {
            let frame = |v: f32| (v * level.scale + level.mean).round();
            firsts.push(frame(input[0]));
            lasts.push(input[39]);
            identity(input, output)
        };
        let mut seen = Vec::new();
        separate(&mix, 40, &mut run, &mut |p| seen.push(p)).unwrap();
        // The last ten frames have 15 frames of music before them.
        assert_eq!(firsts, [0.0, 30.0, 60.0, 75.0]);
        // And silence after them.
        assert_eq!(lasts[3], 0.0);
        assert_eq!(seen, [0.25, 0.5, 0.75, 1.0]);
    }

    #[test]
    fn neighbours_fade_into_each_other() {
        // A model that numbers its segments shows the weights directly.
        let mix = stereo(white_noise(2, 1.0, 0.01)[..70 * 2].to_vec());
        let level = Level::of(&mix);
        let mut number = 0.0;
        let mut run = |input: &[f32], output: &mut Vec<f32>| {
            output.clear();
            output.resize(input.len(), number);
            number += 1.0;
            Ok(())
        };
        let stems = separate(&mix, 40, &mut run, &mut |_| {}).unwrap();
        let shown: Vec<f32> = stems[0]
            .channel(0)
            .iter()
            .map(|s| (s - level.mean) / level.scale)
            .collect();
        assert_close(&shown[..30], std::iter::repeat_n(0.0, 30));
        // Weights 10..1 fall while 1..10 rise.
        assert_close(&shown[30..40], (1..=10).map(|i| i as f32 / 11.0));
        assert_close(&shown[40..60], std::iter::repeat_n(1.0, 20));
    }

    #[test]
    fn the_model_gets_a_normalised_mix() {
        let samples: Vec<f32> = white_noise(3, 0.1, 0.1).iter().map(|s| s + 0.3).collect();
        let mix = AudioBuffer::new(44_100, 1, samples);
        let mut first = true;
        let mut run = |input: &[f32], output: &mut Vec<f32>| {
            // The second segment only repeats the end.
            if !std::mem::take(&mut first) {
                return shares(&[1.0])(input, output);
            }
            let count = input.len() as f32;
            let mean = input.iter().sum::<f32>() / count;
            let variance = input.iter().map(|s| (s - mean).powi(2)).sum::<f32>() / count;
            assert!(mean.abs() < 1e-3 && (variance - 1.0).abs() < 1e-2);
            shares(&[1.0])(input, output)
        };
        let stems = separate(&mix, mix.frames(), &mut run, &mut |_| {}).unwrap();
        // A mono mix comes back on both channels.
        assert_close(&stems[0].channel(0), mix.samples.iter().copied());
        assert_eq!(stems[0].channel(0), stems[0].channel(1));
    }

    #[test]
    fn silence_and_opposite_channels_stay_in_range() {
        let silence = stereo(vec![0.0; 100]);
        let stems = separate(&silence, 16, &mut shares(&[1.0]), &mut |_| {}).unwrap();
        assert_eq!(stems[0], silence);

        let opposite = stereo(
            (0..100)
                .flat_map(|i| [(i % 7) as f32, -(i % 7) as f32])
                .collect(),
        );
        let mut run = |input: &[f32], output: &mut Vec<f32>| {
            assert!(input.iter().all(|s| s.abs() < 1e3));
            shares(&[1.0])(input, output)
        };
        let stems = separate(&opposite, 16, &mut run, &mut |_| {}).unwrap();
        assert_close(&stems[0].samples, opposite.samples.iter().copied());
    }

    #[test]
    fn bad_output_and_failures_are_errors() {
        let mix = stereo(vec![0.5; 100]);
        let mut not_a_number = |input: &[f32], output: &mut Vec<f32>| {
            *output = vec![f32::NAN; input.len()];
            Ok(())
        };
        let error = separate(&mix, 16, &mut not_a_number, &mut |_| {}).unwrap_err();
        assert!(matches!(error, SeparateError::Inference(_)), "{error}");

        let mut calls = 0;
        let mut growing = |input: &[f32], output: &mut Vec<f32>| {
            calls += 1;
            output.resize(input.len() * calls, 0.0);
            Ok(())
        };
        let error = separate(&mix, 16, &mut growing, &mut |_| {}).unwrap_err();
        assert!(error.to_string().contains("size"), "{error}");

        let mut failing = |_: &[f32], _: &mut Vec<f32>| Err(SeparateError::Inference("x".into()));
        assert!(separate(&mix, 16, &mut failing, &mut |_| {}).is_err());
    }
}
