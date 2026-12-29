//! Tempo, beats and bars.

use mg_core::{BeatGrid, Seconds};
use mg_dsp::onset::{OnsetEnvelope, PeakConfig, onset_envelope, pick_peaks};

/// The slowest and the fastest tempo that is looked for, in beats per minute.
const TEMPO_RANGE: (f64, f64) = (60.0, 200.0);

/// Of tempos that fit equally well, such as one and its double, the one closer
/// to this wins.
const LIKELY_TEMPO: f64 = 120.0;

/// Width (one standard deviation) of the bell curve around [`LIKELY_TEMPO`], in
/// octaves.
const TEMPO_SPREAD: f64 = 0.7;

/// Width (one standard deviation) of the bell curve that smooths the onsets, so
/// that hits a little beside each other still count as periodic.
const SMOOTHING_S: Seconds = 0.02;

/// What a beat loses for coming early or late: this times the square of the
/// logarithm of its distance over the period, where an onset of typical size
/// earns about 1.
const TIGHTNESS: f32 = 100.0;

/// The band that tells the first beat of a bar, in hertz: kick and bass.
const LOW_BAND: (f32, f32) = (0.0, 150.0);

/// What counts as an onset for where the beats start and end. A lone hat is
/// little more than a twentieth of a kick.
const AUDIBLE: PeakConfig = PeakConfig {
    context_s: 0.1,
    threshold: 0.05,
    min_strength: 0.02,
    min_spacing_s: 0.05,
};

/// How far a beat may be before the first onset or after the last one.
const MARGIN_S: Seconds = 0.05;

const BEATS_PER_BAR: usize = 4;

/// Finds the tempo and beat times. Returns an empty grid with tempo zero when
/// there are no two onsets a beat apart, as in silence or a steady tone. Sound
/// without a clear beat still gets the grid that fits best.
///
/// One tempo is chosen for the whole signal; the beats then follow the onsets
/// around it, so a tempo that drifts slowly is no problem. It may be half or
/// twice the tempo a listener would tap. Bars are a guess: four beats each, with
/// the first on the beats that have the strongest low onsets.
///
/// The beats reach from the first onset to the last one.
pub fn track(mono: &[f32], sr: u32) -> BeatGrid {
    let env = onset_envelope(mono, sr, None);
    let onsets = pick_peaks(&env, &AUDIBLE);
    let ([first, .., last], hop_s) = (onsets.as_slice(), env.hop_s) else {
        return BeatGrid::default();
    };
    let strength = smooth(&env);
    let period = tempo_period(&strength, hop_s);
    let mut frames = follow(&strength, period);
    // Before and after all sound a beat is only a guess.
    let sounding = first - MARGIN_S..=last + MARGIN_S;
    frames.retain(|i| sounding.contains(&(*i as f64 * hop_s)));

    let beats: Vec<Seconds> = frames.iter().map(|i| top(&strength, *i) * hop_s).collect();
    let Some(bpm) = median_tempo(&beats) else {
        return BeatGrid::default();
    };
    let low = smooth(&onset_envelope(mono, sr, Some(LOW_BAND)));
    let low_at_beats: Vec<f32> = frames.iter().map(|i| low[*i]).collect();
    let downbeats = (first_downbeat(&low_at_beats)..beats.len()).step_by(BEATS_PER_BAR);
    BeatGrid {
        bpm,
        downbeats: downbeats.map(|i| i as u32).collect(),
        beats,
        beats_per_bar: BEATS_PER_BAR as u8,
    }
}

/// The beat closest to `t`, and how much later than it `t` is (negative when
/// earlier). `None` when the grid is empty or `t` is not finite.
pub fn nearest_beat(grid: &BeatGrid, t: Seconds) -> Option<(usize, Seconds)> {
    if !t.is_finite() {
        return None;
    }
    let deviations = grid.beats.iter().map(|beat| t - beat).enumerate();
    deviations.min_by(|(_, a), (_, b)| a.abs().total_cmp(&b.abs()))
}

/// How much later `t` is than the closest line of the grid when every beat is
/// split into `subdivisions` equal parts (2 for eighths, 4 for sixteenths);
/// negative when earlier.
///
/// Before the first beat and after the last one the grid goes on with the length
/// of the nearest beat. `None` with fewer than two beats or no subdivisions, or
/// when `t` is not finite.
pub fn subdivision_deviation(grid: &BeatGrid, t: Seconds, subdivisions: u32) -> Option<Seconds> {
    if subdivisions == 0 || !t.is_finite() {
        return None;
    }
    let last_pair = grid.beats.len().checked_sub(2)?;
    let after = grid.beats.partition_point(|beat| *beat <= t);
    let pair = after.saturating_sub(1).min(last_pair);
    let start = grid.beats[pair];
    let step = (grid.beats[pair + 1] - start) / f64::from(subdivisions);
    let steps = (t - start) / step;
    Some((steps - steps.round()) * step)
}

/// The envelope under a bell curve, scaled to an RMS of 1.
fn smooth(env: &OnsetEnvelope) -> Vec<f32> {
    let width = SMOOTHING_S / env.hop_s;
    let reach = (3.0 * width).ceil() as usize;
    let weights: Vec<f32> = (0..=2 * reach)
        .map(|i| (-0.5 * ((i as f64 - reach as f64) / width).powi(2)).exp() as f32)
        .collect();
    let mut padded = vec![0.0; reach];
    padded.extend(&env.values);
    padded.resize(padded.len() + reach, 0.0);
    let dot = |part: &[f32]| part.iter().zip(&weights).map(|(x, w)| x * w).sum();
    let mut out: Vec<f32> = padded.windows(weights.len()).map(dot).collect();
    let energy: f64 = out.iter().map(|x| f64::from(*x).powi(2)).sum();
    let rms = (energy / out.len() as f64).sqrt() as f32;
    // All zero when there is nothing below 150 Hz, for example.
    out.iter_mut()
        .for_each(|x| *x /= rms.max(f32::MIN_POSITIVE));
    out
}

/// The distance between beats in frames that fits the whole signal best.
fn tempo_period(strength: &[f32], hop_s: Seconds) -> usize {
    let frames = |bpm: f64| ((60.0 / bpm / hop_s).round() as usize).max(1);
    let mean = strength.iter().sum::<f32>() / strength.len() as f32;
    let varying: Vec<f32> = strength.iter().map(|x| x - mean).collect();
    let (slowest, fastest) = TEMPO_RANGE;
    let fits = (frames(fastest)..=frames(slowest)).map(|lag| (lag, fit(&varying, lag, hop_s)));
    let best = fits.max_by(|(_, a), (_, b)| a.total_cmp(b));
    best.map_or(1, |(lag, _)| lag)
}

/// How well beats that are `lag` frames apart fit: how much the signal is like
/// itself half a beat, one beat, two beats and four beats later.
///
/// With one beat alone, a rhythm of dotted notes passes for a tempo.
fn fit(varying: &[f32], lag: usize, hop_s: Seconds) -> f64 {
    let alike = |lag: usize| -> f32 {
        let later = varying.iter().skip(lag);
        varying.iter().zip(later).map(|(a, b)| a * b).sum()
    };
    let sum = alike(lag / 2) + alike(lag) + alike(2 * lag) + alike(4 * lag);
    let octaves = (60.0 / (lag as f64 * hop_s) / LIKELY_TEMPO).log2();
    f64::from(sum) * (-0.5 * (octaves / TEMPO_SPREAD).powi(2)).exp()
}

/// The chain of frames with the most onset strength at distances close to
/// `period` (dynamic programming, after Ellis, "Beat Tracking by Dynamic
/// Programming", 2007).
fn follow(strength: &[f32], period: usize) -> Vec<usize> {
    let distances = (period / 2).max(1)..=2 * period;
    let penalties: Vec<(usize, f32)> = distances
        .map(|d| (d, TIGHTNESS * (d as f32 / period as f32).ln().powi(2)))
        .collect();
    // The best chain that ends at each frame: what it is worth, and its last
    // beat but one.
    let mut chains: Vec<(f32, Option<usize>)> = Vec::with_capacity(strength.len());
    for (i, own) in strength.iter().enumerate() {
        let mut best = (0.0, None);
        for (distance, penalty) in penalties.iter().take_while(|(d, _)| *d <= i) {
            let worth = chains[i - distance].0 - penalty;
            if worth > best.0 {
                best = (worth, Some(i - distance));
            }
        }
        chains.push((own + best.0, best.1));
    }
    let end = (0..chains.len()).max_by(|a, b| chains[*a].0.total_cmp(&chains[*b].0));
    let mut beats: Vec<usize> = std::iter::successors(end, |i| chains[*i].1).collect();
    beats.reverse();
    beats
}

/// The position of the top near frame `i`, between the frames: that of the
/// parabola through it and its neighbours. `i` itself where there is no top.
fn top(strength: &[f32], i: usize) -> f64 {
    let around = i
        .checked_sub(1)
        .and_then(|before| strength.get(before..=i + 1));
    let offset = match around {
        Some(&[a, b, c]) if b > a && b > c => 0.5 * (c - a) / (2.0 * b - a - c),
        _ => 0.0,
    };
    i as f64 + f64::from(offset)
}

/// The median of the tempos between neighbouring beats. `None` without any.
fn median_tempo(beats: &[Seconds]) -> Option<f32> {
    let mut tempos: Vec<f64> = beats.windows(2).map(|t| 60.0 / (t[1] - t[0])).collect();
    tempos.sort_by(f64::total_cmp);
    let upper = tempos.get(tempos.len() / 2)?;
    let lower = tempos[(tempos.len() - 1) / 2];
    Some((0.5 * (lower + upper)) as f32)
}

/// Which of the first four beats starts a bar: the one from which every fourth
/// beat has the strongest low onsets on average.
fn first_downbeat(low_at_beats: &[f32]) -> usize {
    let average = |phase: usize| {
        let of_bar = low_at_beats.iter().skip(phase).step_by(BEATS_PER_BAR);
        of_bar.clone().sum::<f32>() / of_bar.count() as f32
    };
    // Of equal ones the first.
    let phases = (0..BEATS_PER_BAR.min(low_at_beats.len())).rev();
    phases
        .max_by(|a, b| average(*a).total_cmp(&average(*b)))
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use mg_core::testsignal::{click_track, hat, kick, sine, snare, white_noise};
    use proptest::prelude::*;

    use super::*;

    const SR: u32 = 44_100;

    /// `sound` at the given times in otherwise silent audio.
    fn at(times: &[Seconds], sound: &[f32], duration: Seconds) -> Vec<f32> {
        let mut out = vec![0.0; (duration * f64::from(SR)) as usize];
        for t in times {
            let start = (t * f64::from(SR)).round() as usize;
            for (y, x) in out[start..].iter_mut().zip(sound) {
                *y += x;
            }
        }
        out
    }

    /// `count` times that are `step` apart, from `start` on.
    fn every(step: Seconds, start: Seconds, count: u32) -> Vec<Seconds> {
        (0..count).map(|i| start + f64::from(i) * step).collect()
    }

    /// Exactly the expected beats, each within `tolerance`.
    fn assert_beats(grid: &BeatGrid, expected: &[Seconds], tolerance: Seconds) {
        let beats = &grid.beats;
        assert_eq!(beats.len(), expected.len(), "{beats:?}\n{expected:?}");
        let errors = beats.iter().zip(expected).map(|(a, b)| (a - b).abs());
        let worst = errors.fold(0.0, f64::max);
        println!("{} BPM, worst beat {:.1} ms off", grid.bpm, worst * 1e3);
        assert!(worst <= tolerance, "{worst}: {beats:?}\n{expected:?}");
    }

    fn assert_near(actual: f64, expected: f64, tolerance: f64) {
        assert!(
            (actual - expected).abs() <= tolerance,
            "{actual} {expected}"
        );
    }

    fn assert_valid(grid: &BeatGrid, duration: Seconds) {
        let (beats, bars) = (&grid.beats, &grid.downbeats);
        assert_eq!(grid.beats_per_bar, 4);
        assert!(beats.windows(2).all(|t| t[0] < t[1]), "{beats:?}");
        assert!(beats.iter().all(|t| (0.0..duration).contains(t)));
        assert!(bars.windows(2).all(|bar| bar[1] - bar[0] == 4));
        assert!(bars.iter().all(|i| (*i as usize) < beats.len()));
        assert_eq!(bars.is_empty(), beats.is_empty());
        assert!(grid.bpm.is_finite());
        assert_eq!(grid.bpm > 0.0, beats.len() >= 2);
    }

    #[test]
    fn clicks_give_their_tempo_and_times() {
        for bpm in [90.0, 120.0, 140.0] {
            let grid = track(&click_track(bpm, 20.0), SR);
            let clicks = every(60.0 / bpm, 0.0, (20.0 * bpm / 60.0_f64).ceil() as u32);
            assert_beats(&grid, &clicks, 0.02);
            assert_near(f64::from(grid.bpm), bpm, 0.01 * bpm);
            assert_valid(&grid, 20.0);
        }
    }

    /// The bars start on a kick, of which there are two in each.
    #[test]
    fn a_drum_pattern_gives_beats_and_bars() {
        // The second pattern starts on beat 2.
        for skipped in [0, 1] {
            let start = f64::from(skipped) * 0.6;
            let (beats, eighths) = (every(0.6, start, 32), every(0.3, start, 64));
            let on = |phase: u32| -> Vec<Seconds> {
                let hit = (skipped..).zip(&beats).filter(|(i, _)| i % 2 == phase);
                hit.map(|(_, t)| *t).collect()
            };
            let tracks = [(eighths, hat()), (on(0), kick()), (on(1), snare())];
            let mut x = vec![0.0; 21 * SR as usize];
            for (times, sound) in tracks {
                let hits = at(&times, &sound, 21.0);
                x.iter_mut().zip(hits).for_each(|(x, y)| *x += y);
            }
            let grid = track(&x, SR);
            assert_beats(&grid, &beats, 0.03);
            assert_near(f64::from(grid.bpm), 100.0, 1.0);
            assert_eq!(grid.downbeats.len(), 8);
            for bar in &grid.downbeats {
                assert_eq!((bar + skipped) % 2, 0, "{:?}", grid.downbeats);
            }
        }
    }

    #[test]
    fn the_first_beat_of_a_bar_is_the_one_with_the_kick() {
        for phase in 0..4 {
            let beats = every(0.5, 0.25, 24);
            let ones: Vec<Seconds> = beats.iter().skip(phase).step_by(4).copied().collect();
            let mut x = at(&beats, &hat(), 13.0);
            let kicks = at(&ones, &kick(), 13.0);
            x.iter_mut().zip(kicks).for_each(|(x, y)| *x += y);
            let grid = track(&x, SR);
            assert_beats(&grid, &beats, 0.02);
            let bars: Vec<u32> = (phase as u32..24).step_by(4).collect();
            assert_eq!(grid.downbeats, bars);
        }
    }

    /// From 100 to 110 BPM over 20 s: beat `n` is where the beats so far,
    /// (100 t + t² / 4) / 60, add up to `n`.
    #[test]
    fn a_tempo_that_rises_is_followed() {
        let beat = |n: u32| 2.0 * ((10_000.0 + 60.0 * f64::from(n)).sqrt() - 100.0);
        let beats: Vec<Seconds> = (0..35).map(beat).collect();
        assert!(beats[34] < 20.0 && beat(35) >= 20.0);
        let grid = track(&at(&beats, &click_track(60.0, 0.1), 20.0), SR);
        assert_beats(&grid, &beats, 0.04);
        assert_near(f64::from(grid.bpm), 105.0, 1.05);
    }

    #[test]
    fn beats_reach_from_the_first_onset_to_the_last() {
        let clicks = every(0.5, 5.0, 16);
        let x = at(&clicks, &click_track(60.0, 0.1), 20.0);
        assert_beats(&track(&x, SR), &clicks, 0.02);
        // They go on where a break leaves some out.
        let some: Vec<Seconds> = clicks[..5].iter().chain(&clicks[11..]).copied().collect();
        let x = at(&some, &click_track(60.0, 0.1), 20.0);
        assert_beats(&track(&x, SR), &clicks, 0.02);
    }

    #[test]
    fn without_a_beat_the_grid_is_empty() {
        for seconds in [0.0, 0.001, 1.0, 10.0] {
            assert_eq!(track(&at(&[], &[], seconds), SR), BeatGrid::default());
        }
        for hz in [41.2, 55.0, 220.0, 5_000.0] {
            for amp in [0.5, 0.01] {
                assert_eq!(track(&sine(hz, amp, 30.0), SR), BeatGrid::default());
            }
        }
        assert_eq!(track(&at(&[0.3], &snare(), 2.0), SR), BeatGrid::default());
    }

    #[test]
    fn unusual_input_gives_a_valid_grid() {
        for bad in [f32::NAN, f32::INFINITY, 1e30] {
            let mut x = click_track(120.0, 4.0);
            x[70_000] = bad;
            assert_valid(&track(&x, SR), 4.0);
        }
        let x = white_noise(3, 0.5, 1.0);
        for sr in [0, 1, 100, 1_000, 192_000] {
            assert_valid(&track(&x, sr), x.len() as f64 / f64::from(sr.max(1)));
        }
    }

    fn grid(beats: &[Seconds]) -> BeatGrid {
        BeatGrid {
            beats: beats.to_vec(),
            ..BeatGrid::default()
        }
    }

    #[test]
    fn the_nearest_beat_and_the_deviation_from_it() {
        let grid = grid(&[1.0, 1.5, 2.25]);
        for (t, index, deviation) in [
            (0.25, 0, -0.75),
            (1.0, 0, 0.0),
            (1.125, 0, 0.125),
            (1.25, 0, 0.25),
            (1.375, 1, -0.125),
            (2.0, 2, -0.25),
            (3.0, 2, 0.75),
        ] {
            assert_eq!(nearest_beat(&grid, t), Some((index, deviation)), "{t}");
        }
        assert_eq!(nearest_beat(&grid, f64::NAN), None);
        assert_eq!(nearest_beat(&BeatGrid::default(), 1.0), None);
    }

    #[test]
    fn the_deviation_from_a_split_beat() {
        // Eighths are 0.25 s apart in the first beat, and 0.375 s in the second.
        // All times are 0.1 s later than written, so that no beat is a multiple
        // of its own length.
        let grid = grid(&[1.1, 1.6, 2.35]);
        for (t, subdivisions, deviation) in [
            (1.0, 1, 0.0),
            (1.1875, 1, 0.1875),
            (1.1875, 2, -0.0625),
            (1.15625, 4, 0.03125),
            (1.5, 2, 0.0),
            (1.9375, 2, 0.0625),
            // Outside, the first and the last beat are repeated.
            (0.3125, 2, 0.0625),
            (0.6875, 2, -0.0625),
            (2.6875, 2, 0.0625),
            (2.9375, 1, -0.0625),
        ] {
            let found = subdivision_deviation(&grid, t + 0.1, subdivisions).unwrap();
            assert_near(found, deviation, 1e-9);
        }
        assert_eq!(subdivision_deviation(&grid, 1.0, 0), None);
        assert_eq!(subdivision_deviation(&grid, f64::INFINITY, 2), None);
        for beats in [&[][..], &[1.0]] {
            assert_eq!(subdivision_deviation(&self::grid(beats), 1.0, 2), None);
        }
    }

    #[test]
    fn smoothing_is_a_bell_curve_of_20_ms() {
        let mut values = vec![0.0; 61];
        values[30] = 7.0;
        let out = smooth(&OnsetEnvelope {
            hop_s: 0.005,
            values,
        });
        assert_eq!(out.len(), 61);
        let ratio = |i: usize| f64::from(out[i] / out[30]);
        for (steps, expected) in [(4, -0.5_f64), (8, -2.0), (12, -4.5)] {
            assert_near(ratio(30 + steps), expected.exp(), 1e-5);
            assert_near(ratio(30 - steps), expected.exp(), 1e-5);
        }
        assert_eq!((out[17], out[43]), (0.0, 0.0));
        let energy: f32 = out.iter().map(|x| x * x).sum();
        assert_near(f64::from(energy), 61.0, 1e-3);
    }

    #[test]
    fn a_tempo_fits_when_its_beats_halves_and_bars_repeat() {
        // Two hits 40 frames apart, seen with 10 ms per frame.
        let mut hits = vec![0.0; 60];
        (hits[10], hits[50]) = (2.0, 3.0);
        let bell = |octaves: f64| 6.0 * (-0.5 * octaves * octaves / 0.49).exp();
        for (lag, bpm) in [(80, 75.0), (40, 150.0), (20, 300.0), (10, 600.0)] {
            let expected = bell((bpm / 120.0_f64).log2());
            assert_near(fit(&hits, lag, 0.01), expected, 1e-5);
        }
        assert_eq!(fit(&hits, 50, 0.01), 0.0);
    }

    #[test]
    fn the_period_does_not_depend_on_a_steady_level() {
        for (period, level) in [(80, 0.0), (80, 10.0), (43, 0.0), (43, 10.0)] {
            let mut strength = vec![level; 2_000];
            strength.iter_mut().step_by(period).for_each(|x| *x += 1.0);
            assert_eq!(tempo_period(&strength, 0.01), period);
        }
    }

    /// The best chain for a period of 20 frames, with these strengths.
    fn chain(len: usize, hits: &[(usize, f32)]) -> Vec<usize> {
        let mut strength = vec![0.0; len];
        for (i, x) in hits {
            strength[*i] = *x;
        }
        follow(&strength, 20)
    }

    #[test]
    fn beats_weigh_strength_against_distance() {
        assert_eq!(chain(100, &[(50, 1.0), (70, 1.0), (90, 1.0)]), [50, 70, 90]);
        // Being 4 frames late costs 100 · ln(1.2)² = 3.32.
        assert_eq!(chain(30, &[(0, 9.0), (20, 1.0), (24, 4.2)]), [0, 20]);
        assert_eq!(chain(30, &[(0, 9.0), (20, 1.0), (24, 4.5)]), [0, 24]);
        // Half a period costs 48, less than that is never bridged.
        assert_eq!(chain(30, &[(0, 99.0), (10, 99.0)]), [0, 10]);
        assert_eq!(chain(30, &[(0, 99.0), (9, 99.5)]), [9, 29]);
        assert_eq!(chain(0, &[]), []);
    }

    #[test]
    fn the_top_is_found_between_frames() {
        // Samples of 9 - (x - 2.3)².
        let values: Vec<f32> = (0..5).map(|i| 9.0 - (i as f32 - 2.3).powi(2)).collect();
        assert_near(top(&values, 2), 2.3, 1e-6);
        // Beside a top, on a flat or an edge, the frame itself.
        for (values, i) in [
            ([1.0, 2.0, 4.0], 1),
            ([4.0, 2.0, 1.0], 1),
            ([2.0, 2.0, 1.0], 1),
            ([1.0, 2.0, 2.0], 1),
            ([2.0, 1.0, 0.0], 0),
            ([0.0, 1.0, 2.0], 2),
        ] {
            assert_eq!(top(&values, i), i as f64, "{values:?}");
        }
    }

    #[test]
    fn the_tempo_is_a_median() {
        assert_eq!(median_tempo(&[1.0, 1.5]), Some(120.0));
        assert_eq!(median_tempo(&[1.0, 1.5, 2.25]), Some(100.0));
        assert_eq!(median_tempo(&[1.0, 1.5, 2.0, 5.0]), Some(120.0));
        for beats in [&[][..], &[1.0]] {
            assert_eq!(median_tempo(beats), None);
        }
    }

    #[test]
    fn bars_start_where_the_low_onsets_are_strongest() {
        assert_eq!(first_downbeat(&[0.0, 1.0, 3.0, 2.0, 0.0, 1.0, 3.0]), 2);
        // The first beat of a bar comes twice here, but is weaker.
        assert_eq!(first_downbeat(&[1.0, 1.5, 0.0, 0.0, 1.0]), 1);
        assert_eq!(first_downbeat(&[1.0; 9]), 0);
        assert_eq!(first_downbeat(&[1.0, 2.0]), 1);
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(48))]
        #[test]
        fn beats_are_in_order_and_inside(
            hits in prop::collection::vec((0.0f64..1.0, 0.01f32..1.0), 0..30),
            seconds in 0.0f64..6.0,
            noise in 0.0f32..0.1,
        ) {
            let mut x = white_noise(1, noise, seconds);
            for (position, gain) in hits {
                let start = (position * x.len() as f64) as usize;
                x[start..].iter_mut().zip(snare()).for_each(|(y, s)| *y += gain * s);
            }
            assert_valid(&track(&x, SR), x.len() as f64 / f64::from(SR));
        }
    }

    #[test]
    #[ignore = "performance; run in release"]
    fn ten_minutes_are_fast() {
        let x = white_noise(1, 0.5, 600.0);
        let started = std::time::Instant::now();
        let beats = track(&x, SR).beats.len();
        println!("{beats} beats in {:?}", started.elapsed());
        assert!(started.elapsed().as_secs_f64() < 5.0);
    }

    #[test]
    #[ignore = "needs MUSICGRAPH_ASSETS"]
    fn real_grids_are_plausible_and_agree() {
        let files = mg_core::testing::real_recordings();
        assert!(!files.is_empty(), "no recordings");
        for file in files {
            let mono = mg_io::decode::load(&file, None).unwrap().to_mono();
            let analyse = |name: &str, part: &[f32]| {
                let grid = track(part, SR);
                assert_valid(&grid, part.len() as f64 / f64::from(SR));
                assert!((60.0..=200.0).contains(&grid.bpm), "{}", grid.bpm);
                assert_eq!(grid, track(part, SR));
                let (count, bpm) = (grid.beats.len(), f64::from(grid.bpm));
                println!("{} {name}: {bpm:.1} BPM, {count} beats", file.display());
                bpm
            };
            analyse("whole", &mono);
            // The songs may begin in another tempo.
            for start in [60, 90, 120, 150] {
                let [first, second] = [start, start + 30].map(|from| {
                    let range = from * SR as usize..(from + 60) * SR as usize;
                    analyse(&format!("from {from} s"), &mono[range])
                });
                let agree = |factor: f64| (factor * second / first - 1.0).abs() <= 0.02;
                assert!(agree(1.0) || agree(2.0) || agree(0.5), "{first} {second}");
            }
        }
    }
}
