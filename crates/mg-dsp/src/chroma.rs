//! Pitch-class profiles: how strong each of the twelve notes is, whatever its
//! octave.

use mg_core::Seconds;

use crate::semitone::{FLOOR_DB, SemitoneGram};

/// Twelve pitch classes over time, from C (0) to B (11).
#[derive(Debug, Clone, PartialEq)]
pub struct Chroma {
    /// Time between neighbouring frames.
    pub hop_s: Seconds,
    /// One profile per frame of the [`SemitoneGram`]. The squares of its values
    /// add up to 1, so the product of two profiles is their cosine similarity.
    /// All zero where every note is at [`FLOOR_DB`].
    ///
    /// The loudness is gone: noise that is just above the floor looks as strong
    /// as music. Take the level from the signal where that matters.
    pub data: Vec<[f32; 12]>,
}

/// Adds up the amplitudes of all octaves of each note, and scales every frame to
/// the same size.
///
/// Amplitudes rather than powers, so that one loud note does not hide the others.
pub fn fold(gram: &SemitoneGram) -> Chroma {
    Chroma {
        hop_s: gram.hop_s,
        data: (0..gram.frames)
            .map(|i| profile(gram.midi_lo, gram.frame(i)))
            .collect(),
    }
}

fn profile(midi_lo: u8, levels: &[f32]) -> [f32; 12] {
    let mut sums = [0.0_f64; 12];
    for (note, &db) in (usize::from(midi_lo)..).zip(levels) {
        if db > FLOOR_DB {
            sums[note % 12] += 10.0_f64.powf(f64::from(db) / 20.0);
        }
    }
    let size = sums.iter().map(|x| x * x).sum::<f64>().sqrt();
    // Silence has no size to divide by.
    sums.map(|x| if size > 0.0 { (x / size) as f32 } else { 0.0 })
}

#[cfg(test)]
mod tests {
    use mg_core::testsignal::HarmonicTone;
    use proptest::prelude::*;

    use super::*;
    use crate::semitone::{SemitoneConfig, compute};

    fn gram(midi_lo: u8, bins: usize, data: Vec<f32>) -> SemitoneGram {
        SemitoneGram {
            hop_s: 0.5,
            first_frame: 3,
            midi_lo,
            bins,
            frames: data.len() / bins,
            data,
        }
    }

    /// The three largest classes of each frame, in ascending order.
    fn top_three(profile: &[f32; 12]) -> Vec<usize> {
        let mut order: Vec<usize> = (0..12).collect();
        order.sort_by(|&a, &b| profile[b].total_cmp(&profile[a]));
        order.truncate(3);
        order.sort_unstable();
        order
    }

    #[test]
    fn triads_show_their_three_notes() {
        for (root, third, expected) in [(60, 4, [0, 4, 7]), (57, 3, [0, 4, 9]), (48, 4, [0, 4, 7])]
        {
            let mut x = vec![0.0; 44_100];
            for note in [root, root + third, root + 7] {
                let hz = 440.0 * ((f64::from(note) - 69.0) / 12.0).exp2();
                let tone = HarmonicTone::new(hz, &[0.2, 0.1, 0.05, 0.03]).render(1.0);
                x.iter_mut().zip(tone).for_each(|(x, y)| *x += y);
            }
            let chroma = fold(&compute(&x, 44_100, &SemitoneConfig::default()));
            assert_eq!(chroma.data.len(), 44);
            for profile in &chroma.data[3..41] {
                assert_eq!(top_three(profile), expected, "{root}: {profile:?}");
            }
        }
    }

    #[test]
    fn octaves_add_up_as_amplitudes() {
        // B2 to B4: B at 0 dB and twice at -20 dB, F# at -6.02 dB.
        let mut levels = vec![FLOOR_DB; 25];
        (levels[0], levels[12], levels[24], levels[7]) = (0.0, -20.0, -20.0, -6.0206);
        let chroma = fold(&gram(47, 25, levels));
        let size = (1.2_f32.powi(2) + 0.25).sqrt();
        let mut expected = [0.0; 12];
        (expected[11], expected[6]) = (1.2 / size, 0.5 / size);
        for (actual, expected) in chroma.data[0].iter().zip(expected) {
            assert!((actual - expected).abs() < 1e-5, "{:?}", chroma.data);
        }
        assert_eq!(chroma.hop_s, 0.5);
    }

    #[test]
    fn silence_is_all_zero() {
        let chroma = fold(&gram(24, 85, vec![FLOOR_DB; 170]));
        assert_eq!(chroma.data, [[0.0; 12]; 2]);
    }

    proptest! {
        #[test]
        fn frames_are_normalised(
            midi_lo in 0u8..=255,
            data in prop::collection::vec(prop_oneof![Just(FLOOR_DB), -100.0f32..385.0], 40..200),
        ) {
            let gram = gram(midi_lo, 20, data);
            let chroma = fold(&gram);
            prop_assert_eq!(chroma.data.len(), gram.frames);
            for (i, profile) in chroma.data.iter().enumerate() {
                let size: f32 = profile.iter().map(|x| x * x).sum();
                let silent = gram.frame(i).iter().all(|db| *db == FLOOR_DB);
                let expected = if silent { 0.0 } else { 1.0 };
                prop_assert!((size - expected).abs() < 1e-5, "{}", size);
                prop_assert!(profile.iter().all(|x| (0.0..=1.0).contains(x)));
            }
        }
    }
}
