//! Spectrogram with one row per semitone.
//!
//! This is not a true constant-Q transform, which would have a window length of
//! its own for every note. Two window lengths are enough for display and for
//! matching chords: a long one below C3, where semitones are only a few hertz
//! apart, and a short one above, where notes change faster.
//!
//! A note that sounds alone gets the right row. Neighbouring semitones
//! that sound together melt into one band at the bottom of each window's range,
//! from C1 and from C3 up, and come apart about an octave and a half higher. Where
//! the two windows meet, a note more than about 20 cents above B2 shows up as C3.

use std::f64::consts::PI;
use std::ops::Range;

use mg_core::{Seconds, hz_to_midi, midi_to_hz};

use crate::stft::{Complex, Stft};

/// Distance between neighbouring frames, in samples.
pub const HOP: usize = 1024;

/// The level given to everything at or below it, silence included. Quieter than
/// the last bit of a 16-bit recording.
pub const FLOOR_DB: f32 = -100.0;

/// The first note that is measured with the short window: C3.
const FIRST_SHORT_NOTE: u8 = 48;
const SHORT_WINDOW: usize = 4_096;

/// The long window is 16 384 samples. Only the lowest 140 Hz are needed from it,
/// so it is applied to a signal with one sample for every 16.
const THINNING: usize = 16;
const LONG_WINDOW: usize = 16_384 / THINNING;

/// Zero-padding factor. Without it the lowest notes of each window have one or
/// two bins each, and a note that is out of tune can end up in the wrong row.
const PADDING: usize = 2;

/// Which notes a [`SemitoneGram`] has.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SemitoneConfig {
    /// MIDI number of the lowest note. Below C0 (12) notes are closer together than
    /// the spectrum's bins, and some have nothing to show.
    pub midi_lo: u8,
    /// MIDI number of the highest note, which is included.
    pub midi_hi: u8,
}

impl Default for SemitoneConfig {
    /// C1 to C8.
    fn default() -> Self {
        Self {
            midi_lo: 24,
            midi_hi: 108,
        }
    }
}

/// Level per semitone over time.
#[derive(Debug, Clone, PartialEq)]
pub struct SemitoneGram {
    /// Time between neighbouring frames.
    pub hop_s: Seconds,
    /// Position of the first frame in the whole signal, in frames. Frame `i` is
    /// centred on the time `(first_frame + i) · hop_s`.
    pub first_frame: usize,
    /// MIDI number of the lowest note.
    pub midi_lo: u8,
    /// Notes per frame.
    pub bins: usize,
    /// Number of frames.
    pub frames: usize,
    /// Levels in dB, frame after frame, lowest note first. A steady sine of
    /// amplitude `A`, exactly on a note, reads `20·log₁₀ A` in that note's bin,
    /// to within 0.2 dB.
    /// Always finite and never below [`FLOOR_DB`].
    pub data: Vec<f32>,
}

impl SemitoneGram {
    /// The levels of frame `i`, lowest note first; empty when there is no such
    /// frame.
    pub fn frame(&self, i: usize) -> &[f32] {
        let start = i.saturating_mul(self.bins);
        self.data
            .get(start..start.saturating_add(self.bins))
            .unwrap_or_default()
    }
}

/// The semitone spectrogram of a whole signal, one frame per [`HOP`] samples.
/// The signal counts as silent before its start and after its end.
pub fn compute(mono: &[f32], sr: u32, cfg: &SemitoneConfig) -> SemitoneGram {
    compute_range(mono, sr, 0.0, f64::INFINITY, cfg)
}

/// The frames of [`compute`] whose times are in `t0..t1`.
///
/// They are exactly the frames the whole signal has there, so neighbouring
/// ranges join without a gap, an overlap or a seam.
pub fn compute_range(
    mono: &[f32],
    sr: u32,
    t0: Seconds,
    t1: Seconds,
    cfg: &SemitoneConfig,
) -> SemitoneGram {
    let hop_s = HOP as f64 / f64::from(sr.max(1));
    // A time meant to be that of a frame can be a rounding error past it.
    let index = |t: Seconds| ((t / hop_s - 1e-6).ceil() as usize).min(mono.len().div_ceil(HOP));
    let range = index(t0)..index(t1);

    let rate = f64::from(sr);
    let low_rate = rate / THINNING as f64;
    let mut low = Rows::new(low_rate, LONG_WINDOW, cfg, |note| note < FIRST_SHORT_NOTE);
    let mut high = Rows::new(rate, SHORT_WINDOW, cfg, |note| note >= FIRST_SHORT_NOTE);
    let thinned = thin(mono, range.clone());
    let mut data = Vec::new();
    for (n, i) in range.clone().enumerate() {
        low.append(&thinned, (n * HOP / THINNING) as isize, &mut data);
        let start = (i * HOP) as isize - (SHORT_WINDOW / 2) as isize;
        high.append(mono, start, &mut data);
    }
    SemitoneGram {
        hop_s,
        first_frame: range.start,
        midi_lo: cfg.midi_lo,
        bins: low.notes.len() + high.notes.len(),
        frames: range.len(),
        data,
    }
}

/// One sample for every [`THINNING`] of the signal, for the long windows of the
/// given frames. The window of the first of them starts at the first sample.
///
/// The filter is a running average, four times in a row. That takes away more than
/// 100 dB of everything that would otherwise turn up below 140 Hz, and less than
/// 0.2 dB of what belongs there.
fn thin(mono: &[f32], frames: Range<usize>) -> Vec<f32> {
    let mut filter = vec![1.0_f32];
    for _ in 0..4 {
        let average = |i: usize| {
            let from = (i + 1).saturating_sub(THINNING);
            let to = i.min(filter.len() - 1);
            filter[from..=to].iter().sum::<f32>() / THINNING as f32
        };
        filter = (0..filter.len() + THINNING - 1).map(average).collect();
    }
    let first = (frames.start * HOP) as isize - (LONG_WINDOW * THINNING / 2) as isize;
    let count = frames.len() * HOP / THINNING + LONG_WINDOW;
    let mut around = vec![0.0; filter.len()];
    let samples = (0..count).map(|i| {
        let centre = first + (i * THINNING) as isize;
        copy_padded(mono, centre - (filter.len() / 2) as isize, &mut around);
        around.iter().zip(&filter).map(|(x, w)| x * w).sum()
    });
    samples.collect()
}

/// The notes that share one window length.
struct Rows {
    plan: Stft,
    window: Vec<f32>,
    notes: Vec<Pool>,
}

/// How to add up the power in the spectrum around one note.
struct Pool {
    first_bin: usize,
    weights: Vec<f32>,
}

impl Rows {
    fn new(rate: f64, window_len: usize, cfg: &SemitoneConfig, has: impl Fn(u8) -> bool) -> Self {
        let n_fft = window_len * PADDING;
        Self {
            plan: Stft::zero_padded(window_len, n_fft),
            window: vec![0.0; window_len],
            notes: (cfg.midi_lo..=cfg.midi_hi)
                .filter(|&note| has(note))
                .map(|note| Pool::new(note, rate, window_len, n_fft))
                .collect(),
        }
    }

    /// Adds the levels of the window that begins at `start` to `out`.
    fn append(&mut self, signal: &[f32], start: isize, out: &mut Vec<f32>) {
        copy_padded(signal, start, &mut self.window);
        let spectrum = self.plan.forward(&self.window);
        out.extend(self.notes.iter().map(|pool| pool.level_db(spectrum)));
    }
}

impl Pool {
    /// Weights that fall in a straight line from the note to its two neighbours,
    /// scaled so that a sine of amplitude 1 on the note adds up to a power of 1.
    fn new(note: u8, rate: f64, window_len: usize, n_fft: usize) -> Self {
        let bin_hz = rate / n_fft as f64;
        let bin_of = |note: f32| f64::from(midi_to_hz(note)) / bin_hz;
        let note = f32::from(note);
        let first_bin = bin_of(note - 1.0).ceil() as usize;
        let last_bin = (bin_of(note + 1.0) as usize).min(n_fft / 2);

        let bins = first_bin..=last_bin;
        let triangle = bins.map(|bin| {
            let weight = 1.0 - (hz_to_midi((bin as f64 * bin_hz) as f32) - note).abs();
            let distance = (bin as f64 - bin_of(note)) * window_len as f64 / n_fft as f64;
            (
                f64::from(weight),
                hann_response(distance) * window_len as f64 / 4.0,
            )
        });
        let of_a_sine: f64 = triangle.clone().map(|(w, height)| w * height.powi(2)).sum();
        Self {
            first_bin,
            weights: triangle.map(|(w, _)| (w / of_a_sine) as f32).collect(),
        }
    }

    fn level_db(&self, spectrum: &[Complex<f32>]) -> f32 {
        let power: f32 = spectrum
            .iter()
            .skip(self.first_bin)
            .zip(&self.weights)
            .map(|(bin, weight)| weight * bin.norm_sqr())
            .sum();
        // In this order the limits also turn NaN and infinity into numbers.
        10.0 * power.log10().max(FLOOR_DB / 10.0).min(f32::MAX.log10())
    }
}

/// Magnitude of the Hann window's spectrum `x` bins from its centre, relative to
/// the centre.
fn hann_response(x: f64) -> f64 {
    let sinc = |x: f64| {
        if x == 0.0 {
            1.0
        } else {
            (PI * x).sin() / (PI * x)
        }
    };
    sinc(x) + 0.5 * (sinc(x - 1.0) + sinc(x + 1.0))
}

/// Fills `out` with the samples from position `start` on, which may be negative.
/// There are zeros where the signal has no samples.
pub(crate) fn copy_padded(mono: &[f32], start: isize, out: &mut [f32]) {
    out.fill(0.0);
    let missing = start.min(0).unsigned_abs();
    let samples = mono.iter().skip(start.max(0).unsigned_abs());
    for (y, x) in out.iter_mut().skip(missing).zip(samples) {
        *y = *x;
    }
}

#[cfg(test)]
mod tests {
    use mg_core::testsignal::{sine, white_noise};
    use proptest::prelude::*;

    use super::*;

    const SR: u32 = 44_100;

    fn midi_sine(note: f64, amp: f32, duration: f64) -> Vec<f32> {
        sine(440.0 * ((note - 69.0) / 12.0).exp2(), amp, duration)
    }

    /// The levels a quarter of a second into half a second of a sine.
    fn levels(note: f64, amp: f32) -> Vec<f32> {
        let x = midi_sine(note, amp, 0.5);
        let gram = compute_range(&x, SR, 0.24, 0.26, &SemitoneConfig::default());
        assert_eq!((gram.frames, gram.bins, gram.midi_lo), (1, 85, 24));
        gram.data
    }

    fn loudest_note(levels: &[f32]) -> usize {
        24 + (0..levels.len())
            .max_by(|&a, &b| levels[a].total_cmp(&levels[b]))
            .unwrap()
    }

    #[test]
    fn a4_is_note_69() {
        assert_eq!(loudest_note(&levels(69.0, 0.5)), 69);
        let gram = compute(&sine(440.0, 0.5, 1.0), SR, &SemitoneConfig::default());
        for i in 5..gram.frames - 5 {
            assert_eq!(loudest_note(gram.frame(i)), 69, "{i}");
        }
    }

    #[test]
    fn low_e_and_f_are_in_neighbouring_rows() {
        for (hz, note) in [(41.20, 28), (43.65, 29)] {
            let gram = compute(&sine(hz, 0.5, 1.0), SR, &SemitoneConfig::default());
            for i in 10..gram.frames - 10 {
                assert_eq!(loudest_note(gram.frame(i)), note, "{hz} {i}");
            }
        }
    }

    /// Also shows that the change from the long to the short window is no step.
    #[test]
    fn every_note_has_its_own_row_and_its_true_level() {
        for note in 24..=108 {
            // Where the windows change, the wider row of C3 takes some of B2's.
            let sharp = if note == 47 { 0.2 } else { 0.4 };
            for detune in [-0.4, 0.0, sharp] {
                let levels = levels(f64::from(note) + detune, 0.5);
                assert_eq!(loudest_note(&levels), note as usize, "{detune}");
                if detune == 0.0 {
                    let level = levels[note as usize - 24];
                    assert!((level - -6.02).abs() < 0.15, "{note}: {level}");
                }
            }
        }
    }

    #[test]
    fn a_tone_between_two_notes_is_shared_between_them() {
        for (part, lower, upper) in [(0.5, 0.5_f32, 0.5_f32), (0.25, 0.75, 0.25)] {
            let levels = levels(100.0 + part, 1.0);
            for (row, share) in [(76, lower), (77, upper)] {
                let error = levels[row] - 10.0 * share.log10();
                assert!(error.abs() < 0.15, "{part} {row}: {error} dB off");
            }
            assert!(levels[75] < -40.0 && levels[78] < -40.0);
        }
    }

    /// Sound that would fold onto low notes when only every 16th sample is kept.
    #[test]
    fn high_sounds_do_not_turn_up_in_the_low_rows() {
        let low_rate = f64::from(SR) / 16.0;
        for hz in [low_rate - 100.0, low_rate + 100.0, 3.0 * low_rate - 60.0] {
            let x = sine(hz, 1.0, 1.0);
            let gram = compute_range(&x, SR, 0.4, 0.6, &SemitoneConfig::default());
            for i in 0..gram.frames {
                let loudest = gram.frame(i)[..24].iter().copied().fold(-200.0, f32::max);
                assert!(loudest < -95.0, "{hz}: {loudest}");
            }
        }
    }

    #[test]
    fn thinning_keeps_every_sample_in_its_place() {
        for at in 1000..1017 {
            let mut x = vec![0.0; 3 * HOP];
            x[at] = 16.0;
            let thinned = thin(&x, 1..3);
            assert_eq!(thinned.len(), 2 * 64 + 1024);
            assert!((thinned.iter().sum::<f32>() - 1.0).abs() < 1e-5);
            // The first is half a window before the middle of frame 1.
            let centre: f32 = (0..).zip(&thinned).map(|(i, x)| 16.0 * i as f32 * x).sum();
            let expected = (at + 8192 - 1024) as f32;
            assert!((centre - expected).abs() < 0.05, "{centre} {expected}");
        }
    }

    #[test]
    fn hann_response_has_the_known_values() {
        for (x, expected) in [
            (0.0, 1.0),
            (0.5, 0.848_826),
            (1.0, 0.5),
            (1.5, 0.169_765),
            (2.0, 0.0),
            (3.0, 0.0),
        ] {
            assert!((hann_response(x) - expected).abs() < 1e-5, "{x}");
            assert!((hann_response(-x) - expected).abs() < 1e-5, "-{x}");
        }
    }

    #[test]
    fn notes_use_no_bins_above_half_the_sample_rate() {
        for note in 0..=255 {
            let pool = Pool::new(note, 8_000.0, 1024, 2048);
            assert!(pool.weights.is_empty() || pool.first_bin + pool.weights.len() <= 1025);
            assert!(
                note < 40 || pool.weights.is_empty() == (note > 108),
                "{note}"
            );
        }
    }

    #[test]
    fn frames_are_centred_on_their_time() {
        for (frame, note) in [(40, 80.0), (41, 40.0)] {
            let burst = midi_sine(note, 0.5, 1024.0 / 44_100.0);
            let mut x = vec![0.0; frame * HOP - burst.len() / 2];
            x.extend(burst);
            x.resize(80 * HOP, 0.0);
            let gram = compute(&x, SR, &SemitoneConfig::default());
            let row = note as usize - 24;
            let level = |i: usize| gram.frame(i)[row];
            for i in (0..80).filter(|&i| i != frame) {
                assert!(level(i) < level(frame), "{note} {i}");
            }
            // The same on both sides.
            assert!((level(frame - 1) - level(frame + 1)).abs() < 0.2);
            // Silent once the window no longer reaches the burst.
            let reach = if note < 48.0 { 9 } else { 3 };
            assert_eq!(level(frame + reach), FLOOR_DB);
            assert_eq!(level(frame - reach), FLOOR_DB);
            assert!(level(frame + reach - 2) > FLOOR_DB);
        }
    }

    #[test]
    fn describes_its_own_shape() {
        let cfg = SemitoneConfig::default();
        for (len, frames) in [(0, 0), (1, 1), (1024, 1), (1025, 2), (10_240, 10)] {
            let gram = compute(&vec![0.0; len], SR, &cfg);
            assert_eq!((gram.frames, gram.first_frame), (frames, 0), "{len}");
            assert_eq!(gram.data, vec![FLOOR_DB; frames * 85]);
            assert!((gram.hop_s - 1024.0 / 44_100.0).abs() < 1e-12);
            assert!(gram.frame(frames).is_empty());
            assert!(gram.frame(usize::MAX).is_empty());
        }
    }

    #[test]
    fn a_narrower_range_gives_the_same_rows() {
        let x = white_noise(3, 0.5, 0.2);
        let all = compute(&x, SR, &SemitoneConfig::default());
        for (midi_lo, midi_hi) in [(40, 55), (48, 48), (47, 47), (30, 40), (60, 70)] {
            let some = compute(&x, SR, &SemitoneConfig { midi_lo, midi_hi });
            assert_eq!(some.bins, usize::from(midi_hi - midi_lo) + 1);
            assert_eq!((some.midi_lo, some.frames), (midi_lo, all.frames));
            for i in 0..all.frames {
                let rows = usize::from(midi_lo) - 24..=usize::from(midi_hi) - 24;
                assert_eq!(some.frame(i), &all.frame(i)[rows]);
            }
        }
    }

    #[test]
    fn unusual_requests_do_no_harm() {
        let x = white_noise(3, 0.5, 0.1);
        let nothing = SemitoneConfig {
            midi_lo: 60,
            midi_hi: 59,
        };
        let gram = compute(&x, SR, &nothing);
        assert_eq!((gram.bins, gram.frames, gram.data.len()), (0, 5, 0));
        assert!(gram.frame(0).is_empty());

        // Notes above half the sample rate have nothing to show.
        let everything = SemitoneConfig {
            midi_lo: 0,
            midi_hi: 255,
        };
        let gram = compute(&x, 8_000, &everything);
        assert_eq!(gram.bins, 256);
        assert!(gram.data.iter().all(|db| db.is_finite()));
        assert!(gram.frame(2)[100] > FLOOR_DB);
        assert!(gram.frame(2)[130..].iter().all(|db| *db == FLOOR_DB));
        assert!(compute(&x, 0, &everything).hop_s.is_finite());

        let cfg = SemitoneConfig::default();
        for (t0, t1) in [(1.0, 2.0), (0.05, 0.01), (f64::NAN, f64::NAN), (-2.0, -1.0)] {
            assert_eq!(compute_range(&x, SR, t0, t1, &cfg).frames, 0, "{t0} {t1}");
        }
        assert_eq!(
            compute_range(&x, SR, -1.0, 9.0, &cfg),
            compute(&x, SR, &cfg)
        );
    }

    #[test]
    fn broken_samples_give_finite_levels() {
        for (bad, level) in [
            (f32::NAN, FLOOR_DB),
            (f32::INFINITY, FLOOR_DB),
            (1e30, 385.0),
        ] {
            let mut x = white_noise(3, 0.5, 0.5);
            x[11_000] = bad;
            let gram = compute(&x, SR, &SemitoneConfig::default());
            assert!(gram.data.iter().all(|db| db.is_finite()));
            assert!((gram.frame(11)[60] - level).abs() < 1.0);
        }
    }

    /// A time computed as a multiple of the hop means exactly that frame.
    #[test]
    fn ranges_start_at_the_first_frame_not_before_t0() {
        let x = vec![0.0; 500 * HOP];
        let cfg = SemitoneConfig {
            midi_lo: 60,
            midi_hi: 60,
        };
        let hop_s = HOP as f64 / f64::from(SR);
        for i in (0..499).step_by(31) {
            let t = i as f64 * hop_s;
            let gram = compute_range(&x, SR, t, t + hop_s, &cfg);
            assert_eq!((gram.first_frame, gram.frames), (i, 1));
            let gram = compute_range(&x, SR, t + 0.01 * hop_s, 1.0e9, &cfg);
            assert_eq!((gram.first_frame, gram.frames), (i + 1, 499 - i));
        }
    }

    #[test]
    fn padding_stands_in_for_missing_samples() {
        let x = [1.0, 2.0, 3.0];
        for (start, expected) in [
            (-5, [0.0; 4]),
            (-2, [0.0, 0.0, 1.0, 2.0]),
            (0, [1.0, 2.0, 3.0, 0.0]),
            (2, [3.0, 0.0, 0.0, 0.0]),
            (7, [0.0; 4]),
        ] {
            let mut out = [9.0; 4];
            copy_padded(&x, start, &mut out);
            assert_eq!(out, expected, "{start}");
        }
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(16))]
        #[test]
        fn neighbouring_ranges_join_without_a_seam(seed: u64, cut in -0.1f64..0.6) {
            let x = white_noise(seed, 0.5, 0.5);
            let cfg = SemitoneConfig::default();
            let whole = compute(&x, SR, &cfg);
            let left = compute_range(&x, SR, 0.0, cut, &cfg);
            let right = compute_range(&x, SR, cut, 1.0, &cfg);
            prop_assert_eq!(right.first_frame, left.frames);
            prop_assert_eq!(whole.data, [left.data, right.data].concat());
        }
    }

    #[test]
    #[ignore = "performance; run in release"]
    fn ten_minutes_are_fast() {
        let x = white_noise(1, 0.5, 600.0);
        let started = std::time::Instant::now();
        let gram = compute(&x, SR, &SemitoneConfig::default());
        let elapsed = started.elapsed();
        println!("{} frames: {elapsed:?}", gram.frames);
        assert!(elapsed.as_secs_f64() < 3.0);
    }

    #[test]
    #[ignore = "needs MUSICGRAPH_ASSETS"]
    fn real_semitones_and_chroma_are_sane() {
        let files = mg_core::testing::real_recordings();
        assert!(!files.is_empty(), "no recordings");
        for file in files {
            let mono = mg_io::decode::load(&file, None).unwrap().to_mono();
            let cfg = SemitoneConfig::default();
            let gram = compute(&mono, SR, &cfg);
            assert_eq!(gram.frames, mono.len().div_ceil(HOP));
            assert!(gram.data.iter().all(|db| (FLOOR_DB..20.0).contains(db)));
            assert_eq!(gram, compute(&mono, SR, &cfg));

            let mut joined = Vec::new();
            for tile in 0..200 {
                let t = f64::from(tile) * 3.7;
                joined.extend(compute_range(&mono, SR, t, t + 3.7, &cfg).data);
            }
            assert!(gram.data == joined, "tiles differ from the whole");

            let chroma = crate::chroma::fold(&gram);
            let mut total = [0.0; 12];
            for frame in &chroma.data {
                let size: f32 = frame.iter().map(|x| x * x).sum();
                assert!(size == 0.0 || (size - 1.0).abs() < 1e-3);
                assert!(frame.iter().all(|x| (0.0..=1.0).contains(x)));
                total.iter_mut().zip(frame).for_each(|(t, x)| *t += x);
            }
            let sounding = chroma.data.iter().filter(|f| f[0] > 0.0).count();
            assert!(sounding * 10 > gram.frames * 9);
            println!(
                "{}: {} frames, chroma {total:.0?}",
                file.display(),
                gram.frames
            );
        }
    }
}
