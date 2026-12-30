//! Chord labels over time.
//!
//! The twelve pitch classes of every beat are compared with the 24 major and minor
//! triads. Sevenths and power chords have no template of their own: they get the
//! label of the triad that is closest, or `"N"`.

use mg_core::{BeatGrid, ChordSegment, Seconds};
use mg_dsp::chroma;
use mg_dsp::semitone::{self, SemitoneConfig, SemitoneGram};

/// C0 to G9: everything from below what can be heard to 12.5 kHz. With fewer notes,
/// one outside would leave traces at the edge that look like another note.
const NOTES: SemitoneConfig = SemitoneConfig {
    midi_lo: 12,
    midi_hi: 127,
};

/// C6. Notes above it are mostly overtones, which do not belong to the chord. They
/// count less, but one that sounds alone is still found.
const HIGHEST_FULL: u8 = 84;

/// What every semitone above [`HIGHEST_FULL`] takes away.
const DAMPING_DB: f32 = 2.0;

/// The least share of a block's power that has to be in [`NOTES`]. With less, the
/// profile is made of traces of something else, such as a constant offset.
const MIN_SHARE: f64 = 0.01;

/// Length of a block where there are no beats.
const BLOCK_S: Seconds = 0.25;

/// Blocks with a lower RMS than this (-60 dB) have no chord.
const SILENCE: f64 = 0.001;

/// Similarity a chord has to exceed. A flat profile has 0.5 with every triad, a
/// single note without overtones 0.58, a triad without overtones 1. Distorted
/// guitars in a real mix are between 0.55 and 0.8.
const NO_CHORD: f32 = 0.55;

/// Similarity of a flat profile with every triad.
const FLAT: f32 = 0.5;

/// What a change of chord costs, in seconds times similarity: a chord that fits
/// better by 0.1 has to last 0.4 s to be worth one change.
const CHANGE_COST: f64 = 0.04;

const ROOTS: [&str; 12] = [
    "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
];

/// Semitones from the root to the other notes of a major and a minor triad.
const TRIADS: [[usize; 2]; 2] = [[4, 7], [3, 7]];

/// The label after the 24 triads: no chord.
const NONE: usize = 24;

/// How well each label fits. First the major triads from C up, then the minor
/// ones, then [`NONE`].
type Scores = [f32; NONE + 1];

/// Labels the chords, changing them on beats when a grid is given.
///
/// The segments follow one another without a gap from 0 to the end of the signal;
/// there are none for an empty signal. Before the first and after the last beat,
/// and without a grid, a chord can change every 0.25 s.
///
/// The confidence is how much more similar the chord is than the second best label,
/// averaged over the segment. Two triads can share two of their three notes, so it
/// cannot get above about 0.33 for a chord. Only silence reaches 1.
pub fn detect(mono: &[f32], sr: u32, beats: Option<&BeatGrid>) -> Vec<ChordSegment> {
    let rate = f64::from(sr.max(1));
    if mono.is_empty() {
        return Vec::new();
    }
    let mut gram = semitone::compute(mono, sr, &NOTES);
    let powers: Vec<f64> = (0..gram.frames).map(|i| power(gram.frame(i))).collect();
    damp(&mut gram);
    let chroma = chroma::fold(&gram);
    let edges = edges(mono.len() as f64 / rate, beats);
    let blocks = edges.windows(2).map(|edge| {
        let (start, end) = (edge[0], edge[1]);
        let level = rms(span(start, end, 1.0 / rate, mono));
        let powers = span(start, end, gram.hop_s, &powers);
        let power = powers.iter().sum::<f64>() / powers.len() as f64;
        let profiles = span(start, end, chroma.hop_s, &chroma.data);
        let scores = scores(level, power, profiles);
        (end - start, scores)
    });
    let blocks: Vec<_> = blocks.collect();
    segments(&edges, &blocks, &smooth(&blocks))
}

/// Where a chord may change, with the start and the end of the signal.
fn edges(duration: Seconds, beats: Option<&BeatGrid>) -> Vec<Seconds> {
    let every_block = |from: Seconds, to: Seconds| {
        let times = (0u32..).map(move |i| from + f64::from(i) * BLOCK_S);
        times.take_while(move |t| *t < to)
    };
    let beats = beats.map_or(&[][..], |grid| &grid.beats);
    let mut beats: Vec<Seconds> = beats
        .iter()
        .copied()
        .filter(|beat| (0.0..duration).contains(beat))
        .collect();
    // They are in order, unless the file they come from was damaged.
    beats.sort_by(f64::total_cmp);
    beats.dedup();

    let first = beats.first().copied().unwrap_or(duration);
    let mut edges: Vec<Seconds> = every_block(0.0, first).collect();
    let last = beats.pop();
    edges.extend(beats);
    edges.extend(last.into_iter().flat_map(|t| every_block(t, duration)));
    edges.push(duration);
    edges
}

/// The part of a series that covers a stretch of time. Never empty while the
/// stretch begins inside the series.
fn span<T>(start: Seconds, end: Seconds, step: Seconds, series: &[T]) -> &[T] {
    let from = (start / step) as usize;
    let to = ((end / step) as usize).max(from + 1).min(series.len());
    series.get(from..to).unwrap_or_default()
}

/// The power of all notes of a frame together, as the mean square of the samples.
fn power(levels: &[f32]) -> f64 {
    let squares = levels.iter().map(|db| 10.0_f64.powf(f64::from(*db) / 10.0));
    squares.sum::<f64>() / 2.0
}

/// Makes the notes above [`HIGHEST_FULL`] quieter.
fn damp(gram: &mut SemitoneGram) {
    for frame in gram.data.chunks_mut(gram.bins) {
        for (note, level) in (gram.midi_lo..).zip(frame) {
            *level -= DAMPING_DB * f32::from(note.saturating_sub(HIGHEST_FULL));
        }
    }
}

fn rms(samples: &[f32]) -> f64 {
    let energy: f64 = samples.iter().map(|s| f64::from(*s).powi(2)).sum();
    (energy / samples.len() as f64).sqrt()
}

/// Compares the average of some chroma frames with every triad. `power` is the
/// part of the block's mean square that is in the notes.
fn scores(rms: f64, power: f64, frames: &[[f32; 12]]) -> Scores {
    let mut scores = [0.0; NONE + 1];
    // A block with NaN in it counts as silent, too.
    let audible = rms >= SILENCE;
    scores[NONE] = if audible { NO_CHORD } else { 1.0 };

    let sums: [f32; 12] = std::array::from_fn(|note| frames.iter().map(|f| f[note]).sum());
    let size = sums.iter().map(|x| x * x).sum::<f32>().sqrt();
    if audible && (power < MIN_SHARE * rms.powi(2) || size == 0.0) {
        // Whatever it is, it fits every chord equally badly.
        scores[..NONE].fill(FLAT);
    } else if audible {
        for (label, score) in scores[..NONE].iter_mut().enumerate() {
            let root = label % 12;
            let [third, fifth] = TRIADS[label / 12].map(|step| (root + step) % 12);
            *score = (sums[root] + sums[third] + sums[fifth]) / (3.0_f32.sqrt() * size);
        }
    }
    scores
}

/// The labels that fit best on the whole, when every change costs
/// [`CHANGE_COST`] (Viterbi decoding).
fn smooth(blocks: &[(Seconds, Scores)]) -> Vec<usize> {
    let mut totals = [0.0_f64; NONE + 1];
    // For every block and label, the best label for the block before.
    let mut origins = Vec::with_capacity(blocks.len());
    for (length, scores) in blocks {
        let best = highest(&totals);
        let changed = totals[best] - CHANGE_COST;
        let mut origin = [best; NONE + 1];
        for (label, total) in totals.iter_mut().enumerate() {
            if *total >= changed {
                origin[label] = label;
            } else {
                *total = changed;
            }
            *total += length * f64::from(scores[label]);
        }
        origins.push(origin);
    }
    let mut label = highest(&totals);
    let mut path = Vec::with_capacity(origins.len());
    for origin in origins.iter().rev() {
        path.push(label);
        label = origin[label];
    }
    path.reverse();
    path
}

/// The index of the highest value, the first of them if there are several.
fn highest(values: &[f64]) -> usize {
    (0..values.len()).fold(0, |best, i| if values[i] > values[best] { i } else { best })
}

/// Joins neighbouring blocks with the same label.
fn segments(
    edges: &[Seconds],
    blocks: &[(Seconds, Scores)],
    labels: &[usize],
) -> Vec<ChordSegment> {
    let mut from = 0;
    let runs = labels.chunk_by(|a, b| a == b).map(|run| {
        let range = from..from + run.len();
        from = range.end;
        let margins = blocks[range.clone()]
            .iter()
            .map(|(length, scores)| length * f64::from(margin(scores, run[0])));
        let (start, end) = (edges[range.start], edges[range.end]);
        ChordSegment {
            start,
            end,
            label: name(run[0]),
            confidence: (margins.sum::<f64>() / (end - start)).clamp(0.0, 1.0) as f32,
        }
    });
    runs.collect()
}

/// How much better this label fits than the best of the others. Negative where the
/// smoothing kept it although another one fits better.
fn margin(scores: &Scores, label: usize) -> f32 {
    let others = scores.iter().enumerate().filter(|(i, _)| *i != label);
    scores[label] - others.map(|(_, score)| *score).fold(0.0, f32::max)
}

fn name(label: usize) -> String {
    if label == NONE {
        return "N".to_owned();
    }
    let minor = if label >= 12 { "m" } else { "" };
    format!("{}{minor}", ROOTS[label % 12])
}

#[cfg(test)]
mod tests {
    use mg_core::testsignal::{HarmonicTone, sine, white_noise};
    use mg_core::{SAMPLE_RATE, midi_to_hz};
    use proptest::prelude::*;

    use super::*;

    const SR: u32 = SAMPLE_RATE;

    /// Overtones like those of a plucked string.
    const STRING: [f32; 6] = [0.2, 0.1, 0.07, 0.05, 0.04, 0.03];

    fn add(x: &mut [f32], y: &[f32]) {
        x.iter_mut().zip(y).for_each(|(x, y)| *x += y);
    }

    /// Notes with these MIDI numbers, sounding together.
    fn notes(midi: &[u8], amps: &[f32], duration: Seconds) -> Vec<f32> {
        let mut sum = sine(0.0, 0.0, duration);
        for note in midi {
            let f0 = f64::from(midi_to_hz(f32::from(*note)));
            add(&mut sum, &HarmonicTone::new(f0, amps).render(duration));
        }
        sum
    }

    /// C, G, Am and F, two seconds each.
    fn progression() -> Vec<f32> {
        let triads = [[48, 52, 55], [43, 47, 50], [45, 48, 52], [41, 45, 48]];
        triads.map(|triad| notes(&triad, &STRING, 2.0)).concat()
    }

    fn grid(beats: &[Seconds]) -> BeatGrid {
        BeatGrid {
            bpm: 120.0,
            beats: beats.to_vec(),
            ..BeatGrid::default()
        }
    }

    fn labels(segments: &[ChordSegment]) -> Vec<&str> {
        segments.iter().map(|s| s.label.as_str()).collect()
    }

    /// What must be true for any input.
    fn assert_valid(segments: &[ChordSegment], frames: usize) {
        let ends = segments.iter().map(|s| s.end);
        let starts = segments.iter().map(|s| s.start);
        let duration = frames as f64 / f64::from(SR);
        let expected = std::iter::once(0.0).chain(ends);
        assert!(starts.chain([duration]).eq(expected), "{segments:?}");
        for s in segments {
            assert!(s.start < s.end, "{s:?}");
            assert!((0.0..=1.0).contains(&s.confidence), "{s:?}");
            assert!((0..=NONE).any(|label| name(label) == s.label), "{s:?}");
        }
        assert!(segments.windows(2).all(|w| w[0].label != w[1].label));
    }

    #[test]
    fn a_progression_is_labelled() {
        let x = progression();
        let found = detect(&x, SR, None);
        assert_valid(&found, x.len());
        for (i, label) in ["C", "G", "Am", "F"].into_iter().enumerate() {
            let (from, to) = (2.0 * i as f64, 2.0 * i as f64 + 2.0);
            let right = found.iter().filter(|s| s.label == label);
            let covered: f64 = right
                .map(|s| (s.end.min(to) - s.start.max(from)).max(0.0))
                .sum();
            assert!(covered >= 1.8, "{label}: {covered} s of {found:?}");
        }
        assert!(found.iter().all(|s| s.confidence > 0.05), "{found:?}");
    }

    #[test]
    fn chords_change_on_beats() {
        let x = progression();
        let on_the_beat: Vec<Seconds> = (0..16).map(|i| f64::from(i) * 0.5).collect();
        let found = detect(&x, SR, Some(&grid(&on_the_beat)));
        assert_valid(&found, x.len());
        assert_eq!(labels(&found), ["C", "G", "Am", "F"]);
        for (segment, change) in found.iter().zip([0.0, 2.0, 4.0, 6.0]) {
            assert_eq!(segment.start, change);
        }

        // Beats that are nowhere near a change still decide where it is shown.
        let beside: Vec<Seconds> = on_the_beat.iter().map(|t| t + 0.2).collect();
        let found = detect(&x, SR, Some(&grid(&beside)));
        assert_eq!(labels(&found), ["C", "G", "Am", "F"]);
        for (segment, change) in found.iter().zip([0.0, 2.0, 4.0, 6.0]).skip(1) {
            assert!(beside.contains(&segment.start), "{segment:?}");
            assert!((segment.start - change).abs() <= 0.5, "{segment:?}");
        }
    }

    #[test]
    fn every_triad_has_its_label() {
        let expected = [
            "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B", "Cm", "C#m", "Dm",
            "D#m", "Em", "Fm", "F#m", "Gm", "G#m", "Am", "A#m", "Bm",
        ];
        for (label, expected) in expected.into_iter().enumerate() {
            let root = 60 + label as u8 % 12;
            let third = if label < 12 { 4 } else { 3 };
            let x = notes(&[root, root + third, root + 7], &STRING, 1.0);
            assert_eq!(labels(&detect(&x, SR, None)), [expected]);
        }
    }

    #[test]
    fn silence_and_noise_have_no_chord() {
        let expect = |x: &[f32], beats: Option<&BeatGrid>| {
            let found = detect(x, SR, beats);
            assert_valid(&found, x.len());
            assert_eq!(labels(&found), ["N"]);
            found[0].confidence
        };
        let silence = vec![0.0; 3 * SR as usize];
        assert_eq!(expect(&silence, None), 1.0);
        assert_eq!(expect(&silence, Some(&grid(&[0.5, 1.0, 1.5]))), 1.0);
        // A chord nobody can hear.
        assert_eq!(expect(&notes(&[60, 64, 67], &[1e-4], 1.0), None), 1.0);
        assert!(expect(&white_noise(1, 0.5, 5.0), None) < 0.1);
        assert_eq!(expect(&[f32::NAN; 9_000], None), 1.0);
    }

    #[test]
    fn a_chord_after_silence_starts_where_it_starts() {
        let mut x = vec![0.0; SR as usize];
        x.extend(notes(&[60, 64, 67], &STRING, 1.0));
        let found = detect(&x, SR, None);
        assert_eq!(labels(&found), ["N", "C"]);
        assert_eq!(found[1].start, 1.0);
    }

    #[test]
    fn nothing_has_no_segments() {
        assert_eq!(detect(&[], SR, None), []);
        assert_eq!(detect(&[], SR, Some(&grid(&[0.0, 1.0]))), []);
        assert_valid(&detect(&[0.5], SR, None), 1);
    }

    #[test]
    fn other_sample_rates_work() {
        let x = HarmonicTone::new(440.0, &STRING).render(1.0);
        for rate in [0, 1, 8_000, 96_000] {
            let found = detect(&x, rate, None);
            assert_eq!(found[0].start, 0.0);
            let end = found[found.len() - 1].end;
            assert_eq!(end, x.len() as f64 / f64::from(rate.max(1)));
        }
    }

    #[test]
    fn blocks_follow_the_beats_and_fill_the_rest() {
        assert_eq!(edges(1.0, None), [0.0, 0.25, 0.5, 0.75, 1.0]);
        assert_eq!(edges(0.6, Some(&grid(&[]))), [0.0, 0.25, 0.5, 0.6]);
        assert_eq!(
            edges(3.0, Some(&grid(&[0.5, 1.0, 1.75, 2.5]))),
            [0.0, 0.25, 0.5, 1.0, 1.75, 2.5, 2.75, 3.0]
        );
        assert_eq!(edges(0.2, Some(&grid(&[0.0]))), [0.0, 0.2]);
        // Not what a beat grid should look like.
        let damaged = grid(&[0.5, f64::NAN, -1.0, 0.1, 0.5, 0.7, 9.0]);
        assert_eq!(edges(0.7, Some(&damaged)), [0.0, 0.1, 0.5, 0.7]);
    }

    #[test]
    fn a_span_has_the_values_in_its_time() {
        let series = [0, 1, 2, 3, 4, 5];
        assert_eq!(span(0.0, 1.0, 0.5, &series), [0, 1]);
        assert_eq!(span(1.0, 2.0, 0.5, &series), [2, 3]);
        assert_eq!(span(1.1, 1.2, 0.5, &series), [2]);
        assert_eq!(span(2.0, 9.0, 0.5, &series), [4, 5]);
        assert_eq!(span(9.0, 10.0, 0.5, &series), []);
    }

    #[test]
    fn the_level_and_the_profile_decide_about_no_chord() {
        assert!((rms(&[0.5, -0.5, 0.1, 0.7]) - 0.5).abs() < 1e-6);
        let one_note = |note: usize| {
            let mut profile = [0.0; 12];
            profile[note] = 1.0;
            profile
        };
        // The three notes of D minor one after the other are D minor, too.
        let d_minor = [one_note(2), one_note(5), one_note(9)];
        let loud = scores(SILENCE, 1.0, &d_minor);
        assert!((loud[14] - 1.0).abs() < 1e-6, "{loud:?}");
        // D, F and A# major share two notes with it, C major none.
        for label in [2, 5, 10] {
            assert!((loud[label] - 2.0 / 3.0).abs() < 1e-6, "{loud:?}");
        }
        assert_eq!((loud[0], loud[NONE]), (0.0, NO_CHORD));

        let mut nothing = [0.0; NONE + 1];
        nothing[NONE] = 1.0;
        for quiet in [0.0, 0.99 * SILENCE, f64::NAN] {
            assert_eq!(scores(quiet, 1.0, &d_minor), nothing);
        }
        // Loud, but with no notes, or only traces of them.
        let mut unknown = [FLAT; NONE + 1];
        unknown[NONE] = NO_CHORD;
        assert_eq!(scores(1.0, 1.0, &[[0.0; 12]]), unknown);
        assert_eq!(scores(1.0, 0.99 * MIN_SHARE, &d_minor), unknown);
        assert_eq!(scores(1.0, MIN_SHARE, &d_minor), loud);
        // Half the level is a quarter of the power.
        assert_eq!(scores(0.5, 0.24 * MIN_SHARE, &d_minor), unknown);
        assert_eq!(scores(0.5, 0.26 * MIN_SHARE, &d_minor), loud);
    }

    #[test]
    fn high_notes_count_less() {
        let mut gram = SemitoneGram {
            hop_s: 0.5,
            first_frame: 0,
            midi_lo: 83,
            bins: 4,
            frames: 2,
            data: vec![-10.0, -10.0, -10.0, -10.0, 0.0, -20.0, 0.0, -20.0],
        };
        // A sine of amplitude 1 has a mean square of a half.
        assert!((power(gram.frame(1)) - 1.01).abs() < 1e-9);
        damp(&mut gram);
        assert_eq!(
            gram.data,
            [-10.0, -10.0, -12.0, -14.0, 0.0, -20.0, -2.0, -24.0]
        );
    }

    /// Blocks in which one label has this score and the others none.
    fn blocks(list: &[(Seconds, usize, f32)]) -> Vec<(Seconds, Scores)> {
        let block = |&(length, label, score): &(Seconds, usize, f32)| {
            let mut scores = [0.0; NONE + 1];
            scores[label] = score;
            (length, scores)
        };
        list.iter().map(block).collect()
    }

    #[test]
    fn a_change_must_be_worth_its_cost() {
        assert_eq!(smooth(&[]), []);
        // Two changes cost 0.08.
        let short = blocks(&[(1.0, 5, 1.0), (0.07, 7, 1.0), (1.0, 5, 1.0)]);
        assert_eq!(smooth(&short), [5, 5, 5]);
        let long = blocks(&[(1.0, 5, 1.0), (0.09, 7, 1.0), (1.0, 5, 1.0)]);
        assert_eq!(smooth(&long), [5, 7, 5]);
        // The same time in smaller pieces makes no difference.
        let split = blocks(&[
            (1.0, 5, 1.0),
            (0.045, 7, 1.0),
            (0.045, 7, 1.0),
            (1.0, 5, 1.0),
        ]);
        assert_eq!(smooth(&split), [5, 7, 7, 5]);
        // One change costs 0.04. When it just pays for itself, nothing changes.
        let even = blocks(&[(CHANGE_COST, 5, 1.0), (1.0, 7, 1.0)]);
        assert_eq!(smooth(&even), [7, 7]);
        assert_eq!(highest(&[1.0, 3.0, 2.0, 3.0]), 1);
    }

    #[test]
    fn confidence_is_the_average_margin() {
        let mut blocks = blocks(&[(1.0, 21, 0.9), (0.5, 21, 0.3), (0.5, NONE, 1.0)]);
        blocks[0].1[0] = 0.7;
        blocks[2].1[3] = 0.25;
        let edges = [0.0, 1.0, 1.5, 2.0];
        let found = segments(&edges, &blocks, &[21, 21, NONE]);
        assert_valid(&found, 2 * SR as usize);
        assert_eq!(labels(&found), ["Am", "N"]);
        assert!((found[0].confidence - (0.2 + 0.5 * 0.3) / 1.5).abs() < 1e-6);
        assert!((found[1].confidence - 0.75).abs() < 1e-6);

        // Kept by the smoothing although something else fits better.
        let found = segments(&edges, &blocks, &[0, 0, 0]);
        assert_eq!(found[0].confidence, 0.0);
    }

    /// A note alone is no chord, or one that contains it, and never a sure one.
    fn assert_single_note(note: u8, cents: f32, amps: &[f32]) {
        let f0 = f64::from(midi_to_hz(f32::from(note) + cents / 100.0));
        for s in detect(&HarmonicTone::new(f0, amps).render(0.5), SR, None) {
            assert!(s.confidence < 0.3, "{note}: {s:?}");
            let label = (0..=NONE).find(|label| name(*label) == s.label).unwrap();
            let steps = (usize::from(note) + 12 - label % 12) % 12;
            let inside = |label: usize| steps == 0 || TRIADS[label / 12].contains(&steps);
            assert!(label == NONE || inside(label), "{note}: {s:?}");
        }
    }

    #[test]
    fn single_notes_of_all_heights_are_no_sure_chords() {
        // From 20 Hz to 12.5 kHz.
        for note in 16..=127 {
            for amps in [&[0.3][..], &[0.3, 0.03, 0.02], &STRING] {
                assert_single_note(note, 0.0, amps);
            }
            // A square wave has the fifth and the third, but no octaves.
            let square = [0.3, 0.0, 0.1, 0.0, 0.06, 0.0, 0.04];
            assert_single_note(note, 0.0, &square);
        }
    }

    #[test]
    fn sounds_that_are_no_notes_have_no_chord() {
        let sounds = [
            ("constant", vec![0.5; 2 * SR as usize]),
            ("10 Hz", sine(10.0, 0.3, 2.0)),
            ("14 kHz", sine(14_000.0, 0.3, 2.0)),
            ("20 kHz", sine(20_000.0, 0.3, 2.0)),
        ];
        for (sound, x) in sounds {
            let found = detect(&x, SR, None);
            assert_eq!(labels(&found), ["N"], "{sound}");
            assert!(found[0].confidence < 0.1, "{sound}: {found:?}");
        }
    }

    #[test]
    fn low_chords_are_found() {
        for root in 28..=52 {
            for (minor, third) in [(0, 4), (12, 3)] {
                let expected = name(usize::from(root) % 12 + minor);
                let x = notes(&[root, root + third, root + 7], &STRING, 1.0);
                assert_eq!(labels(&detect(&x, SR, None)), [expected], "{root}");
            }
        }
        // The lowest power chord of a guitar in drop D.
        let found = detect(&notes(&[38, 45], &STRING, 1.0), SR, None);
        assert!(["D", "Dm"].contains(&found[0].label.as_str()), "{found:?}");
        assert_eq!(found.len(), 1);
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(48))]

        #[test]
        fn a_single_note_is_no_sure_chord(
            note in 16u8..=127,
            cents in -30.0f32..30.0,
            overtones in prop::collection::vec(0.0f32..1.0, 0..8),
        ) {
            // As strong as in a sawtooth, or weaker.
            let mut amps = vec![0.3];
            amps.extend(overtones.iter().zip(2u8..).map(|(x, n)| 0.3 * x / f32::from(n)));
            assert_single_note(note, cents, &amps);
        }

        #[test]
        fn segments_cover_any_signal(
            chords in prop::collection::vec((40u8..80, 0usize..9_000, 0.0f32..0.3), 0..12),
            noise in 0.0f32..0.1,
            beats in prop::option::of(prop::collection::vec(-0.5f64..3.0, 0..12)),
        ) {
            let mut x = Vec::new();
            for (root, length, amp) in chords {
                let part = notes(&[root, root + 4, root + 7], &[amp, amp / 2.0], 0.25);
                x.extend_from_slice(&part[..length]);
            }
            let hiss = white_noise(1, noise, x.len() as f64 / f64::from(SR));
            add(&mut x, &hiss);
            let grid = beats.map(|beats| grid(&beats));
            let found = detect(&x, SR, grid.as_ref());
            if x.is_empty() {
                prop_assert_eq!(found, []);
            } else {
                assert_valid(&found, x.len());
            }
        }
    }

    #[test]
    #[ignore = "performance; run in release"]
    fn ten_minutes_are_fast() {
        let x = white_noise(1, 0.5, 600.0);
        let started = std::time::Instant::now();
        let count = detect(&x, SR, None).len();
        println!("{count} segments in {:?}", started.elapsed());
        assert!(started.elapsed().as_secs_f64() < 5.0);
    }

    #[test]
    #[ignore = "needs MUSICGRAPH_ASSETS and the separation model"]
    fn real_stems_have_sane_chords() {
        use mg_core::{Separator, StemId};

        let recordings = mg_core::testing::real_recordings();
        assert!(!recordings.is_empty(), "no recordings");
        let separator = mg_separate::OnnxSeparator::new().unwrap();
        for path in recordings {
            let mix = mg_io::decode::load(&path, Some((60.0, 80.0))).unwrap();
            let mut x = vec![0.0; mix.frames()];
            for (stem, audio) in separator.separate(&mix, &mut |_| {}).unwrap() {
                if [StemId::Guitar, StemId::Other].contains(&stem) {
                    add(&mut x, &audio.to_mono());
                }
            }
            let half_seconds: Vec<Seconds> = (0..40).map(|i| 0.1 + f64::from(i) * 0.5).collect();
            let grid = grid(&half_seconds);
            for beats in [None, Some(&grid)] {
                let found = detect(&x, SR, beats);
                println!("{}:", path.display());
                for s in &found {
                    println!(
                        "{:5.2} {:5.2} {} {:.2}",
                        s.start, s.end, s.label, s.confidence
                    );
                }
                assert_valid(&found, x.len());
                assert_eq!(found, detect(&x, SR, beats));
                assert!(found.iter().any(|s| s.label != "N"), "no chord at all");
            }
        }
    }
}
