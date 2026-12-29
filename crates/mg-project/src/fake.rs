use mg_core::{AudioBuffer, SeparateError, Separator, StemId};
use mg_dsp::filters::{BUTTERWORTH_Q, Biquad};

use crate::STEMS;

/// Stands in for a separation model: every stem is the mix with only one band
/// of frequencies left. Fast, repeatable, and needs no download.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FakeSeparator;

impl FakeSeparator {
    /// Model name to use with it in [`crate::StemSource::Model`].
    pub const MODEL_ID: &'static str = "fake";
}

fn band(id: StemId, sr: u32) -> Biquad {
    match id {
        StemId::Mix | StemId::Bass => Biquad::low_pass(sr, 200.0, BUTTERWORTH_Q),
        StemId::Guitar => Biquad::band_pass(sr, 400.0, 1.0),
        StemId::Vocals => Biquad::band_pass(sr, 1_000.0, 1.0),
        StemId::Piano => Biquad::band_pass(sr, 2_000.0, 1.0),
        StemId::Other => Biquad::band_pass(sr, 4_000.0, 1.0),
        StemId::Drums => Biquad::high_pass(sr, 8_000.0, BUTTERWORTH_Q),
    }
}

impl Separator for FakeSeparator {
    fn separate(
        &self,
        mix: &AudioBuffer,
        progress: &mut dyn FnMut(f32),
    ) -> Result<Vec<(StemId, AudioBuffer)>, SeparateError> {
        if mix.frames() == 0 {
            return Err(SeparateError::InvalidInput("there is no audio".into()));
        }
        let mut stems = Vec::with_capacity(STEMS.len());
        for id in STEMS {
            let mut stem = mix.clone();
            let mut filters = vec![band(id, mix.sample_rate); usize::from(mix.channels)];
            for frame in stem.samples.chunks_mut(filters.len()) {
                for (sample, filter) in frame.iter_mut().zip(&mut filters) {
                    *sample = filter.process(*sample);
                }
            }
            stems.push((id, stem));
            progress(stems.len() as f32 / STEMS.len() as f32);
        }
        Ok(stems)
    }
}

#[cfg(test)]
mod tests {
    use mg_core::SAMPLE_RATE;
    use mg_core::testsignal::sine;

    use super::*;

    fn peak(samples: &[f32]) -> f32 {
        samples.iter().fold(0.0, |max, s| max.max(s.abs()))
    }

    /// A tone in the middle of each band is loudest in the stem it belongs to,
    /// and the silent right channel stays silent.
    #[test]
    fn each_stem_has_its_own_band() {
        for (expected, hz) in [
            (StemId::Bass, 60.0),
            (StemId::Guitar, 400.0),
            (StemId::Vocals, 1_000.0),
            (StemId::Piano, 2_000.0),
            (StemId::Other, 4_000.0),
            (StemId::Drums, 14_000.0),
        ] {
            let samples = sine(hz, 0.5, 0.2)
                .into_iter()
                .flat_map(|s| [s, 0.0])
                .collect();
            let mix = AudioBuffer::new(SAMPLE_RATE, 2, samples);
            let mut seen = Vec::new();
            let stems = FakeSeparator
                .separate(&mix, &mut |fraction| seen.push(fraction))
                .unwrap();
            assert_eq!(stems.len(), 6);
            assert_eq!(seen.last(), Some(&1.0));
            assert!(seen.is_sorted() && seen[0] > 0.0 && seen[0] < 0.2);
            let loudest = stems
                .iter()
                .max_by(|a, b| peak(&a.1.channel(0)).total_cmp(&peak(&b.1.channel(0))))
                .unwrap();
            assert_eq!(loudest.0, expected);
            for (id, stem) in &stems {
                assert_eq!(stem.frames(), mix.frames(), "{id}");
                assert_eq!(peak(&stem.channel(1)), 0.0, "{id}");
            }
        }
    }

    #[test]
    fn refuses_empty_audio() {
        let empty = AudioBuffer::new(SAMPLE_RATE, 2, Vec::new());
        assert!(FakeSeparator.separate(&empty, &mut |_| {}).is_err());
    }
}
