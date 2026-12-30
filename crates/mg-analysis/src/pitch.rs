//! Fundamental-frequency tracking and vibrato.
//!
//! The tracker is a form of probabilistic YIN (Mauch and Dixon, 2014). YIN
//! compares a frame with itself, shifted by every possible period, and takes the
//! first shift at which the difference falls below a threshold. The probabilistic
//! form tries all thresholds, each with its own weight, which gives several
//! candidates with probabilities. The path of least cost through the candidates
//! of all frames is the contour.
//!
//! The windows for that are long, so they blur a pitch that moves. Once it is known
//! roughly, it is measured again on the short stretch around the frame.

use std::sync::Arc;

use mg_core::{PitchFrame, PitchTrack, VibratoEstimate};
use realfft::num_complex::Complex;
use realfft::{ComplexToReal, RealFftPlanner, RealToComplex};

/// Frames quieter than this, relative to the loudest one, have no pitch: −50 dB.
const QUIET: f64 = 0.003_162_277_660_168_379_5;

/// Frames with a lower confidence are unvoiced.
const VOICED: f32 = 0.5;

/// The most confidence reported for an unvoiced frame.
const UNVOICED: f32 = 0.49;

/// The thresholds follow a beta distribution with the parameters 2 and this, so
/// their mean is 0.25. A frame then counts as voiced while about a quarter of its
/// energy, or less, does not repeat. The stems of real songs need that much.
const THRESHOLD_SHAPE: i32 = 6;

/// What a change between voiced and unvoiced costs, as a negative log
/// probability like all costs.
const SWITCH_COST: f64 = 2.0;

/// What a change of pitch costs per semitone between neighbouring frames ...
const COST_PER_SEMITONE: f64 = 0.5;

/// ... and the most it costs: any interval can be played.
const LEAP_COST: f64 = 3.0;

/// What a leap of whole octaves costs on top. It is the usual mistake. With much
/// more, a path would rather have an unvoiced frame in the middle of a true one.
const OCTAVE_COST: f64 = 2.0;

/// How close to whole octaves a leap has to be for that, in semitones.
const OCTAVE_WIDTH: f64 = 0.5;

/// The pitch of a frame is measured over about this many samples, 23 ms, and one
/// period.
const STRETCH: f64 = 1_024.0;

/// How far that measurement may move a period: down to this share of it, and up by
/// the same factor. This is about a semitone.
const NEARBY: f64 = 0.94;

/// That measurement counts in full up to the first of these mismatches (see
/// [`mismatch`]) and not at all from the second one on. Where a string is plucked
/// again, the short stretch does not repeat, and its best period means nothing.
const MISMATCH: (f64, f64) = (0.02, 0.04);

/// What the largest allowed move adds to a mismatch; smaller ones add less, by the
/// square of the interval. So the further a move, the better it has to match. Where
/// notes sound together, several periods can match alike, or the beating between
/// them can look like another pitch for a moment.
const MOVE_COST: f64 = 0.04;

/// Search range and framing of the pitch tracker.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PitchConfig {
    /// Lowest fundamental to look for, in Hz.
    pub fmin: f32,
    /// Highest fundamental to look for, in Hz.
    pub fmax: f32,
    /// Analysis window, in samples. Periods longer than half of it are not found.
    pub frame: usize,
    /// Distance between frames, in samples.
    pub hop: usize,
}

impl PitchConfig {
    /// The usual framing for a search range: a hop of 512 and a window of 2048
    /// samples, or 4096 when `fmin` is below 60 Hz.
    pub const fn for_range(fmin: f32, fmax: f32) -> Self {
        Self {
            fmin,
            fmax,
            frame: if fmin < 60.0 { 4_096 } else { 2_048 },
            hop: 512,
        }
    }
}

/// Tracks the pitch of a monophonic signal.
///
/// Frame `i` is centred on sample `i · hop`, and there is one for every such
/// sample. Near the ends of the signal, where a centred window would reach
/// outside, the first or last whole window is used instead. `cfg.frame` is the
/// window that finds the pitch. Its value is then measured over a shorter one, of
/// 25 to 70 ms, so that it follows vibrato and slides.
///
/// `confidence` is the probability that the frame has a pitch inside the
/// configured range. It is below 0.5 exactly where `f0_hz` is 0.0, and zero where
/// the frame is more than 50 dB quieter than the loudest one. Samples that are not
/// finite count as silence. A configuration that makes no sense, such as an empty
/// range, finds no pitch; a hop of zero gives no frames.
pub fn track(mono: &[f32], sr: u32, cfg: &PitchConfig) -> PitchTrack {
    let threads = std::thread::available_parallelism().map_or(1, usize::from);
    track_with(mono, sr, cfg, threads)
}

/// The number of threads makes no difference to the result.
fn track_with(mono: &[f32], sr: u32, cfg: &PitchConfig, threads: usize) -> PitchTrack {
    let mut contour = find(mono, sr, cfg, threads);
    in_parts(&mut contour, threads, |first, part| {
        for (i, frame) in (first..).zip(part) {
            sharpen(frame, mono, i * cfg.hop, sr, cfg);
        }
    });
    PitchTrack {
        hop_s: cfg.hop as f64 / f64::from(sr.max(1)),
        frames: contour,
    }
}

/// The contour as the long windows see it.
fn find(mono: &[f32], sr: u32, cfg: &PitchConfig, threads: usize) -> Vec<PitchFrame> {
    let mut frames = observe(mono, sr, cfg, threads);
    let loudest = frames.iter().fold(0.0, |max, f| f.level.max(max));
    for frame in &mut frames {
        if !is_audible(frame.level, loudest) {
            frame.candidates.clear();
        }
    }
    smooth(&frames)
}

/// Works on equal parts of `items` at the same time. `work` also gets the index of
/// the first item of its part.
fn in_parts<T: Send>(items: &mut [T], threads: usize, work: impl Fn(usize, &mut [T]) + Sync) {
    let share = items.len().div_ceil(threads.max(1)).max(1);
    let work = &work;
    std::thread::scope(|scope| {
        for (part, items) in items.chunks_mut(share).enumerate() {
            scope.spawn(move || work(part * share, items));
        }
    });
}

/// What one frame says on its own.
#[derive(Debug, Clone, Default, PartialEq)]
struct Observation {
    level: f64,
    candidates: Vec<Candidate>,
}

impl Observation {
    /// The probability that the frame has any pitch.
    fn voiced(&self) -> f64 {
        self.candidates.iter().map(|c| c.probability).sum()
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Candidate {
    f0_hz: f32,
    probability: f64,
}

fn is_audible(level: f64, loudest: f64) -> bool {
    level > loudest * QUIET
}

/// Looks at every frame by itself, on several threads.
fn observe(mono: &[f32], sr: u32, cfg: &PitchConfig, threads: usize) -> Vec<Observation> {
    if mono.is_empty() || cfg.hop == 0 {
        return Vec::new();
    }
    let window = cfg.frame.min(mono.len());
    let mut frames = vec![Observation::default(); mono.len().div_ceil(cfg.hop)];
    in_parts(&mut frames, threads, |first, part| {
        let mut yin = Yin::new(window, sr, cfg);
        for (i, frame) in (first..).zip(part) {
            let start = (i * cfg.hop)
                .saturating_sub(window / 2)
                .min(mono.len() - window);
            *frame = yin.observe(&mono[start..start + window]);
        }
    });
    frames
}

/// The analysis of single windows, with its transforms and buffers.
struct Yin {
    forward: Arc<dyn RealToComplex<f64>>,
    inverse: Arc<dyn ComplexToReal<f64>>,
    /// The window, followed by as many zeros so that no shift wraps around.
    padded: Vec<f64>,
    spectrum: Vec<Complex<f64>>,
    products: Vec<f64>,
    /// `differences[i]` belongs to a shift of `i + 1` samples.
    differences: Vec<f64>,
    window: usize,
    rate: f64,
    fmin: f32,
    fmax: f32,
}

impl Yin {
    fn new(window: usize, sr: u32, cfg: &PitchConfig) -> Self {
        let mut planner = RealFftPlanner::new();
        let size = (2 * window).max(2);
        let forward = planner.plan_fft_forward(size);
        let inverse = planner.plan_fft_inverse(size);
        Self {
            padded: forward.make_input_vec(),
            spectrum: forward.make_output_vec(),
            products: inverse.make_output_vec(),
            forward,
            inverse,
            differences: Vec::new(),
            window,
            rate: f64::from(sr),
            fmin: cfg.fmin,
            fmax: cfg.fmax,
        }
    }

    fn observe(&mut self, window: &[f32]) -> Observation {
        self.padded.fill(0.0);
        for (dst, x) in self.padded.iter_mut().zip(window) {
            *dst = usable(*x);
        }
        // The quieter half counts, so that a note does not begin before its first
        // sample or go on after its last.
        let (before, after) = self.padded[..self.window].split_at(self.window / 2);
        let level = level(before).min(level(after));
        if level == 0.0 {
            return Observation::default();
        }
        self.compare();
        let mut candidates = candidates(&troughs(&self.differences), self.rate);
        // One outside the range keeps its share: a note that is too high must not
        // appear an octave lower.
        candidates.retain(|c| (self.fmin..=self.fmax).contains(&c.f0_hz));
        Observation { level, candidates }
    }

    /// Fills in the differences between the window and itself, for every shift up to
    /// half of it and one more.
    /// Each is relative to the average over all shorter shifts, so 0 is a perfect
    /// period and noise is around 1.
    fn compare(&mut self) {
        let mut both = 2.0 * self.padded.iter().map(|x| x * x).sum::<f64>();
        let ends: Vec<f64> = (0..=self.window / 2)
            .map(|i| self.padded[i].powi(2) + self.padded[self.window - 1 - i].powi(2))
            .collect();

        // The transforms fail only for buffers of the wrong size, and the plans made
        // these.
        let _ = self.forward.process(&mut self.padded, &mut self.spectrum);
        for x in &mut self.spectrum {
            *x = Complex::new(x.norm_sqr(), 0.0);
        }
        let _ = self.inverse.process(&mut self.spectrum, &mut self.products);

        let size = self.products.len() as f64;
        let mut sum = 0.0;
        self.differences.clear();
        for (i, (end, product)) in ends.iter().zip(&self.products[1..]).enumerate() {
            let shift = i + 1;
            // The energy of the samples that have a partner at this shift.
            both -= end;
            let pairs = (self.window - shift) as f64;
            let difference = ((both - 2.0 * product / size) / pairs).max(0.0);
            sum += difference;
            self.differences
                .push(difference * shift as f64 / sum.max(f64::MIN_POSITIVE));
        }
    }
}

/// A sample that is not finite counts as silence.
fn usable(sample: f32) -> f64 {
    if sample.is_finite() {
        f64::from(sample)
    } else {
        0.0
    }
}

/// Measures the pitch of a voiced frame again, close to its centre. Leaves it alone
/// where the signal does not clearly repeat near the period found before.
fn sharpen(frame: &mut PitchFrame, mono: &[f32], centre: usize, sr: u32, cfg: &PitchConfig) {
    if frame.f0_hz == 0.0 {
        return;
    }
    let rate = f64::from(sr);
    if let Some(period) = period_near(mono, centre, rate / f64::from(frame.f0_hz)) {
        let f0_hz = (rate / period) as f32;
        if (cfg.fmin..=cfg.fmax).contains(&f0_hz) {
            frame.f0_hz = f0_hz;
        }
    }
}

/// The shift close to `period` at which the signal around `centre` repeats best, or
/// `period` itself where it does not repeat well.
///
/// `None` when there is no best shift, or when the signal is too short.
fn period_near(mono: &[f32], centre: usize, period: f64) -> Option<f64> {
    let length = stretch(period);
    let (shortest, longest) = (
        (period * NEARBY) as usize,
        (period / NEARBY).ceil() as usize,
    );
    let latest = mono.len().checked_sub(length + longest)?;
    let start = centre
        .saturating_sub((length + period as usize) / 2)
        .min(latest);
    let samples: Vec<f64> = mono[start..start + length + longest]
        .iter()
        .map(|x| usable(*x))
        .collect();
    let mismatches: Vec<f64> = (shortest..=longest)
        .map(|shift| mismatch(&samples[..length], &samples[shift..]))
        .collect();
    let (second, cost) = troughs(&mismatches)
        .into_iter()
        .map(|(position, depth)| {
            let second = shortest as f64 + position;
            (second, depth + move_cost(second / period))
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))?;
    Some(blend(period, second, cost))
}

/// What is added to the mismatch of a period that is `ratio` times the first one.
fn move_cost(ratio: f64) -> f64 {
    MOVE_COST * (ratio.ln() / NEARBY.ln()).powi(2)
}

/// The second measurement of a period, or the first where the mismatch of the second
/// is large. In between it changes gradually, so that the contour has no steps.
fn blend(first: f64, second: f64, mismatch: f64) -> f64 {
    let (full, none) = MISMATCH;
    let trust = ((none - mismatch) / (none - full)).clamp(0.0, 1.0);
    first + (second - first) * trust
}

/// How many samples are compared with those one period later: whole periods, at
/// least one, and close to `STRETCH`.
fn stretch(period: f64) -> usize {
    (period * (STRETCH / period).round().max(1.0)).round() as usize
}

/// The energy of the difference between two stretches, relative to that of both.
/// Samples of the longer one without a partner are left out.
fn mismatch(a: &[f64], b: &[f64]) -> f64 {
    let (difference, energy) = a
        .iter()
        .zip(b)
        .fold((0.0, 0.0), |(difference, energy), (a, b)| {
            (difference + (a - b).powi(2), energy + a * a + b * b)
        });
    difference / f64::max(energy, f64::MIN_POSITIVE)
}

/// How far samples stray from their mean, as RMS, less what rounding could account
/// for. Zero for silence and for any constant.
fn level(samples: &[f64]) -> f64 {
    let count = samples.len().max(1) as f64;
    let mean = samples.iter().sum::<f64>() / count;
    let energy = samples.iter().map(|x| (x - mean).powi(2)).sum::<f64>();
    ((energy / count).sqrt() - 1e-9 * mean.abs()).max(0.0)
}

/// Position and depth of every local minimum. Position 0 is the first value.
fn troughs(values: &[f64]) -> Vec<(f64, f64)> {
    let mut found = Vec::new();
    for (i, w) in values.windows(3).enumerate() {
        let (before, here, after) = (w[0], w[1], w[2]);
        if before > here && here <= after {
            // The lowest point of the parabola through the three values.
            let slope = (after - before) / 2.0;
            let offset = -slope / (before - 2.0 * here + after);
            let depth = here + slope * offset / 2.0;
            found.push(((i + 1) as f64 + offset, depth.max(0.0)));
        }
    }
    found
}

/// The candidates among the troughs of the differences, by rising period.
///
/// A trough is chosen by all thresholds above it that no earlier trough is below.
/// Its probability is the weight of those thresholds.
fn candidates(troughs: &[(f64, f64)], rate: f64) -> Vec<Candidate> {
    let mut lowest = 1.0;
    let mut found = Vec::new();
    for &(position, depth) in troughs {
        let probability = thresholds_below(lowest) - thresholds_below(depth);
        if probability > 0.0 {
            lowest = depth;
            found.push(Candidate {
                f0_hz: (rate / (position + 1.0)) as f32,
                probability,
            });
        }
    }
    found
}

/// The weight of all thresholds below `x`: the cumulative beta distribution with
/// the parameters 2 and `THRESHOLD_SHAPE`.
fn thresholds_below(x: f64) -> f64 {
    let x = x.min(1.0);
    1.0 - (1.0 - x).powi(THRESHOLD_SHAPE) * (1.0 + f64::from(THRESHOLD_SHAPE) * x)
}

/// What it costs to go from one pitch to the next. `None` is unvoiced.
fn step_cost(from: Option<f32>, to: Option<f32>) -> f64 {
    let (Some(from), Some(to)) = (from, to) else {
        return if from == to { 0.0 } else { SWITCH_COST };
    };
    leap_cost((12.0 * (f64::from(to) / f64::from(from)).log2()).abs())
}

/// What it costs to change the pitch by a number of semitones, up or down.
fn leap_cost(leap: f64) -> f64 {
    let octaves = (leap / 12.0).round();
    let from_octave = (leap - 12.0 * octaves).abs();
    let octave = if octaves > 0.0 && from_octave < OCTAVE_WIDTH {
        OCTAVE_COST
    } else {
        0.0
    };
    (COST_PER_SEMITONE * leap).min(LEAP_COST) + octave
}

/// A pitch a frame may have, or none, on the cheapest path to it.
struct State {
    f0_hz: Option<f32>,
    cost: f64,
    /// Index of the state before it.
    from: usize,
}

/// Finds the cheapest path through the candidates (the Viterbi algorithm).
fn smooth(frames: &[Observation]) -> Vec<PitchFrame> {
    let mut steps: Vec<Vec<State>> = Vec::with_capacity(frames.len());
    for frame in frames {
        let before = steps.last().map_or(&[][..], Vec::as_slice);
        let unvoiced = (None, 1.0 - frame.voiced());
        let voiced = frame
            .candidates
            .iter()
            .map(|c| (Some(c.f0_hz), c.probability));
        let states = std::iter::once(unvoiced)
            .chain(voiced)
            .map(|(f0_hz, probability)| {
                let (from, cost) = cheapest(
                    before
                        .iter()
                        .map(|state| state.cost + step_cost(state.f0_hz, f0_hz)),
                );
                // Rounding can take the rest just below zero.
                let cost = cost - probability.max(0.0).ln();
                State { f0_hz, cost, from }
            })
            .collect();
        steps.push(states);
    }

    let mut at = cheapest(steps.iter().rev().take(1).flatten().map(|s| s.cost)).0;
    let mut path = Vec::with_capacity(frames.len());
    for (states, frame) in steps.iter().zip(frames).rev() {
        path.push(decide(states[at].f0_hz, frame.voiced() as f32));
        at = states[at].from;
    }
    path.reverse();
    path
}

/// Index and value of the lowest cost; zeros when there are none.
fn cheapest(costs: impl Iterator<Item = f64>) -> (usize, f64) {
    costs
        .enumerate()
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .unwrap_or_default()
}

/// The result for a frame, from its place on the path and its own probability.
fn decide(f0_hz: Option<f32>, voiced: f32) -> PitchFrame {
    match f0_hz {
        Some(f0_hz) if voiced >= VOICED => PitchFrame {
            f0_hz,
            confidence: voiced.min(1.0),
        },
        _ => PitchFrame {
            f0_hz: 0.0,
            confidence: voiced.min(UNVOICED),
        },
    }
}

/// Length of the stretch that is searched for vibrato, in seconds.
const VIBRATO_WINDOW_S: f64 = 0.5;

/// Contours with fewer values than this in the window are too coarse.
const MIN_WINDOW: usize = 10;

/// The modulation rates that are tried, in tenths of 1 Hz. They go beyond those of
/// a vibrato, so that a slower or faster movement is recognised as such.
const TENTHS_OF_HZ: std::ops::RangeInclusive<u8> = 30..=90;

/// Finds the stretches of a contour that have a clear vibrato.
///
/// Looks at the 0.5 s around every frame. There is an estimate for its centre when
/// all of it is voiced and one sine between 4 and 8 Hz explains most of the
/// movement around a straight line. The estimates are in time order, one hop
/// apart while the vibrato lasts, and there are none in the first and last 0.25 s
/// of a note.
///
/// The depth comes out a little too small, by up to 7 cents in 50 for a fast one on a
/// low note, because the tracker averages the pitch over a stretch of 25 to 70 ms.
/// It is smaller still where the note is not clean, such as next to noise.
pub fn vibrato(track: &PitchTrack) -> Vec<VibratoEstimate> {
    let window = (VIBRATO_WINDOW_S / track.hop_s).round() as usize;
    if !(MIN_WINDOW..=track.frames.len()).contains(&window) {
        return Vec::new();
    }
    let middle = (window - 1) as f64 / 2.0;
    let line: Vec<f64> = (0..window).map(|i| i as f64 - middle).collect();
    let waves: Vec<Wave> = TENTHS_OF_HZ
        .map(|tenths| Wave::new(f32::from(tenths) / 10.0, track.hop_s, &line))
        .collect();
    let cents: Vec<f64> = track
        .frames
        .iter()
        .map(|f| 1200.0 * f64::from(f.f0_hz).log2())
        .collect();
    (0..)
        .zip(cents.windows(window))
        // The logarithm of an unvoiced 0 Hz is not finite.
        .filter(|(_, cents)| cents.iter().all(|c| c.is_finite()))
        .filter_map(|(start, cents)| {
            let fit = Fit::best(cents, &line, &waves)?;
            fit.is_vibrato().then(|| VibratoEstimate {
                t: (f64::from(start) + middle) * track.hop_s,
                rate_hz: fit.rate_hz,
                depth_cents: fit.depth_cents as f32,
            })
        })
        .collect()
}

fn dot(a: &[f64], b: &[f64]) -> f64 {
    a.iter().zip(b).map(|(a, b)| a * b).sum()
}

/// Takes the mean and the straight line that fits best off `values`. The line is
/// given as times whose mean is zero.
fn level_out(values: &mut [f64], line: &[f64]) {
    let mean = values.iter().sum::<f64>() / values.len() as f64;
    let slope = dot(values, line) / dot(line, line);
    for (value, t) in values.iter_mut().zip(line) {
        *value -= mean + slope * t;
    }
}

/// A cosine and a sine of one rate, levelled out. They stay at right angles to
/// each other, because one is even and the other odd about the middle.
struct Wave {
    rate_hz: f32,
    parts: [Vec<f64>; 2],
}

impl Wave {
    fn new(rate_hz: f32, hop_s: f64, line: &[f64]) -> Self {
        let step = std::f64::consts::TAU * f64::from(rate_hz) * hop_s;
        let parts = [f64::cos, f64::sin].map(|wave| {
            let mut part: Vec<f64> = line.iter().map(|t| wave(step * t)).collect();
            level_out(&mut part, line);
            part
        });
        Self { rate_hz, parts }
    }
}

/// The sine that explains a stretch of the contour best.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Fit {
    rate_hz: f32,
    depth_cents: f64,
    /// How much of the movement it explains, from 0 to 1.
    share: f64,
}

impl Fit {
    fn best(cents: &[f64], line: &[f64], waves: &[Wave]) -> Option<Self> {
        let mut cents = cents.to_vec();
        level_out(&mut cents, line);
        let movement = dot(&cents, &cents);
        waves
            .iter()
            .map(|wave| {
                let mut explained = 0.0;
                let mut depth_squared = 0.0;
                for part in &wave.parts {
                    let (along, size) = (dot(&cents, part), dot(part, part));
                    explained += along.powi(2) / size;
                    depth_squared += (along / size).powi(2);
                }
                Self {
                    rate_hz: wave.rate_hz,
                    depth_cents: depth_squared.sqrt(),
                    share: explained / movement.max(f64::MIN_POSITIVE),
                }
            })
            .max_by(|a, b| a.share.total_cmp(&b.share))
    }

    fn is_vibrato(&self) -> bool {
        (4.0..=8.0).contains(&self.rate_hz) && self.depth_cents >= 10.0 && self.share >= 0.75
    }
}

#[cfg(test)]
mod tests {
    use std::f64::consts::TAU;

    use mg_core::SAMPLE_RATE as SR;
    use mg_core::testsignal::{self, HarmonicTone, sine, white_noise};
    use proptest::prelude::*;

    use super::*;

    const LEAD: PitchConfig = PitchConfig::for_range(70.0, 1_400.0);
    const BASS: PitchConfig = PitchConfig::for_range(30.0, 1_000.0);
    const HOP_S: f64 = 512.0 / 44_100.0;

    fn cents(f0_hz: f32, truth: f64) -> f64 {
        1200.0 * (f64::from(f0_hz) / truth).log2()
    }

    fn voiced(track: &PitchTrack) -> Vec<f32> {
        let f0 = track.frames.iter().map(|f| f.f0_hz);
        f0.filter(|f0| *f0 > 0.0).collect()
    }

    fn voiced_share(track: &PitchTrack) -> f64 {
        voiced(track).len() as f64 / track.frames.len() as f64
    }

    fn sum(a: &[f32], b: &[f32]) -> Vec<f32> {
        a.iter().zip(b).map(|(a, b)| a + b).collect()
    }

    #[test]
    fn low_ranges_get_a_longer_window() {
        for (fmin, frame) in [(59.9, 4_096), (60.0, 2_048), (70.0, 2_048)] {
            let expected = PitchConfig {
                fmin,
                fmax: 500.0,
                frame,
                hop: 512,
            };
            assert_eq!(PitchConfig::for_range(fmin, 500.0), expected);
        }
    }

    #[test]
    fn steady_tones_are_exact_and_voiced() {
        let bright: Vec<f32> = (1..=12).map(|n| 0.4 / n as f32).collect();
        for freq in [41.2, 110.0, 440.0, 880.0] {
            for tone in [
                sine(freq, 0.5, 1.0),
                HarmonicTone::new(freq, &[0.4, 0.2, 0.1]).render(1.0),
                HarmonicTone::new(freq, &bright).render(1.0),
            ] {
                let track = track(&tone, SR, &BASS);
                assert_eq!(track.frames.len(), 87);
                assert!(voiced_share(&track) >= 0.98, "{freq}");
                let mut errors: Vec<f64> = voiced(&track)
                    .iter()
                    .map(|f0| cents(*f0, freq).abs())
                    .collect();
                errors.sort_by(f64::total_cmp);
                let median = errors[errors.len() / 2];
                println!(
                    "{freq} Hz: median error {median:.2} cents, at most {:.2}",
                    errors.last().unwrap()
                );
                assert!(median < 5.0, "{freq}: {median}");
                assert!(errors.iter().all(|e| *e < 20.0), "{freq}: {errors:?}");
            }
        }
    }

    /// The range and window the bass stem is tracked with.
    const BASS_STEM: PitchConfig = PitchConfig::for_range(30.0, 400.0);

    #[test]
    fn a_glide_is_followed_with_the_long_window() {
        for (from, to) in [(220.0, 330.0), (41.2, 61.8)] {
            let tone = HarmonicTone {
                glide_to_hz: Some(to),
                ..HarmonicTone::new(from, &[0.4, 0.2, 0.1])
            };
            let track = track(&tone.render(1.0), SR, &BASS_STEM);
            assert_eq!(voiced_share(&track), 1.0, "{from}");
            for (i, frame) in track.frames.iter().enumerate() {
                let t = i as f64 * track.hop_s;
                let error = cents(frame.f0_hz, tone.f0_at(t, 1.0));
                assert!(error.abs() < 20.0, "{from}: frame {i} is {error} cents off");
                if (0.05..0.95).contains(&t) {
                    assert!(error.abs() < 5.0, "{from}: frame {i} is {error} cents off");
                }
            }
        }
    }

    #[test]
    fn a_note_that_is_plucked_again_stays_steady() {
        for freq in [82.4, 110.0, 146.8] {
            // Every pluck starts somewhere else in the wave, and fades.
            let mut x = Vec::new();
            for pluck in 0..5 {
                let tone = HarmonicTone::new(freq, &[0.4, 0.2, 0.1]).render(0.27);
                let start = (pluck * 37) % 400;
                let fading = tone[start..start + 11_025].iter().enumerate();
                x.extend(fading.map(|(i, x)| x * (-(i as f32) / 5_292.0).exp()));
            }
            let track = track(&x, SR, &BASS_STEM);
            assert!(
                voiced_share(&track) > 0.8,
                "{freq}: {}",
                voiced_share(&track)
            );
            for (i, f0) in track.frames.iter().map(|f| f.f0_hz).enumerate() {
                let error = if f0 > 0.0 { cents(f0, freq) } else { 0.0 };
                assert!(error.abs() < 30.0, "{freq}: frame {i} is {error} cents off");
            }
        }
    }

    #[test]
    fn vibrato_of_a_bass_is_measured() {
        for freq in [41.2, 55.0, 110.0, 220.0] {
            for rate_hz in [4.0, 5.0, 6.0, 7.0, 8.0] {
                let tone = HarmonicTone {
                    vibrato: Some(testsignal::Vibrato {
                        rate_hz,
                        depth_cents: 50.0,
                    }),
                    ..HarmonicTone::new(freq, &[0.4, 0.2, 0.1])
                };
                let found = vibrato(&track(&tone.render(1.0), SR, &BASS_STEM));
                let depths = found.iter().map(|v| v.depth_cents);
                let (least, most) =
                    depths.fold((f32::MAX, 0.0f32), |(a, b), d| (a.min(d), b.max(d)));
                println!("{freq} Hz, vibrato {rate_hz} Hz: depth {least:.1} to {most:.1}");
                // At the ends of the range, some estimates may fall outside it.
                assert!(found.len() > 30, "{freq}, {rate_hz}: {}", found.len());
                for v in found {
                    let rate_error = f64::from(v.rate_hz) - rate_hz;
                    let depth_error = f64::from(v.depth_cents) - 50.0;
                    assert!(rate_error.abs() < 0.5, "{freq}, {rate_hz}: {v:?}");
                    assert!(depth_error.abs() < 10.0, "{freq}, {rate_hz}: {v:?}");
                }
            }
        }
    }

    #[test]
    fn a_glide_is_followed() {
        let tone = HarmonicTone {
            glide_to_hz: Some(330.0),
            ..HarmonicTone::new(220.0, &[0.4, 0.2, 0.1])
        };
        for (name, x, truth) in [
            (
                "harmonic",
                tone.render(1.0),
                &(|t| tone.f0_at(t, 1.0)) as &dyn Fn(f64) -> f64,
            ),
            ("sine", testsignal::chirp(220.0, 330.0, 0.5, 1.0), &|t| {
                220.0 + 110.0 * t
            }),
        ] {
            let track = track(&x, SR, &LEAD);
            assert_eq!(voiced_share(&track), 1.0, "{name}");
            for (i, frame) in track.frames.iter().enumerate() {
                let error = cents(frame.f0_hz, truth(i as f64 * track.hop_s));
                assert!(error.abs() < 20.0, "{name}: frame {i} is {error} cents off");
            }
        }
    }

    #[test]
    fn a_weak_fundamental_is_not_an_octave_error() {
        for freq in [82.4, 110.0, 220.0, 440.0] {
            for amps in [
                vec![0.03, 0.3, 0.3, 0.3],
                vec![0.05, 0.5, 0.25, 0.125, 0.06],
                vec![0.02, 0.2, 0.15, 0.1, 0.1, 0.05, 0.05],
            ] {
                let track = track(&HarmonicTone::new(freq, &amps).render(1.0), SR, &LEAD);
                let wrong = track
                    .frames
                    .iter()
                    .filter(|f| f.f0_hz == 0.0 || cents(f.f0_hz, freq).abs() > 50.0)
                    .count();
                assert!(
                    (wrong as f64) < 0.02 * track.frames.len() as f64,
                    "{freq} {amps:?}: {wrong}"
                );
            }
        }
    }

    #[test]
    fn silence_and_constants_are_unvoiced() {
        for level in [0.0, 0.3, -1.0, 1e-30] {
            let track = track(&vec![level; 44_100], SR, &BASS);
            let nothing = PitchFrame {
                f0_hz: 0.0,
                confidence: 0.0,
            };
            assert_eq!(track.frames, vec![nothing; 87], "{level}");
        }
    }

    #[test]
    fn noise_is_unvoiced() {
        for seed in 0..4 {
            for config in [LEAD, BASS] {
                let track = track(&white_noise(seed, 0.5, 4.0), SR, &config);
                println!("noise {seed}: {:.3} voiced", voiced_share(&track));
                assert!(voiced_share(&track) <= 0.05, "{seed}");
            }
        }
    }

    #[test]
    fn a_tone_starts_and_ends_on_time() {
        for (freq, config) in [(110.0, LEAD), (440.0, LEAD), (880.0, LEAD), (55.0, BASS)] {
            let tone = HarmonicTone::new(freq, &[0.4, 0.2, 0.1]).render(1.0);
            let x = [vec![0.0; 44_100], tone, vec![0.0; 44_100]].concat();
            let track = track(&x, SR, &config);
            for (i, frame) in track.frames.iter().enumerate() {
                let t = i as f64 * track.hop_s;
                if !(1.0..=2.0).contains(&t) {
                    assert_eq!(frame.f0_hz, 0.0, "{freq}: voiced at {t}");
                }
                if (1.05..=1.95).contains(&t) {
                    assert!(
                        cents(frame.f0_hz, freq).abs() < 10.0,
                        "{freq}: {frame:?} at {t}"
                    );
                }
            }
        }
    }

    #[test]
    fn loudness_makes_no_difference() {
        let tone = HarmonicTone::new(196.0, &[0.4, 0.2, 0.1]).render(0.5);
        let expected = track(&tone, SR, &LEAD);
        assert_eq!(voiced_share(&expected), 1.0);
        for gain in [1e-30, 1e-3, 1e30] {
            let scaled: Vec<f32> = tone.iter().map(|x| x * gain).collect();
            for (a, b) in track(&scaled, SR, &LEAD)
                .frames
                .iter()
                .zip(&expected.frames)
            {
                assert!((a.f0_hz - b.f0_hz).abs() < 0.01, "{gain}: {a:?} not {b:?}");
                assert!((a.confidence - b.confidence).abs() < 0.001, "{gain}");
            }
        }
    }

    #[test]
    fn far_quieter_frames_have_no_pitch() {
        // A second at each level, the first one the loudest.
        let levels = [0.0, -45.0, -55.0];
        let x: Vec<f32> = levels
            .iter()
            .flat_map(|db| sine(220.0, 0.8 * 10.0_f32.powf(db / 20.0), 1.0))
            .collect();
        let track = track(&x, SR, &LEAD);
        let at = |t: f64| track.frames[(t / HOP_S).round() as usize];
        assert!(at(0.5).f0_hz > 0.0 && at(1.5).f0_hz > 0.0);
        let quiet = at(2.5);
        assert_eq!((quiet.f0_hz, quiet.confidence), (0.0, 0.0));
    }

    #[test]
    fn a_constant_offset_does_not_hide_silence() {
        let tone = sine(220.0, 0.1, 0.5);
        let x: Vec<f32> = [vec![0.0; 22_050], tone]
            .concat()
            .iter()
            .map(|x| x + 0.7)
            .collect();
        let track = track(&x, SR, &LEAD);
        assert!(track.frames[..43].iter().all(|f| f.confidence == 0.0));
        assert!(
            track.frames[48..]
                .iter()
                .all(|f| cents(f.f0_hz, 220.0).abs() < 5.0)
        );
    }

    #[test]
    fn a_note_outside_the_range_is_not_moved_into_it() {
        let narrow = PitchConfig::for_range(200.0, 500.0);
        // 800 Hz repeats at 400 Hz as well.
        let above = track(&sine(800.0, 0.5, 0.5), SR, &narrow);
        assert!(above.frames.iter().all(|f| f.confidence < 0.01));
        let below = track(&sine(120.0, 0.5, 0.5), SR, &narrow);
        assert!(voiced(&below).is_empty());
        let inside = track(&sine(400.0, 0.5, 0.5), SR, &narrow);
        assert_eq!(voiced_share(&inside), 1.0);
    }

    #[test]
    fn notes_and_true_octave_leaps_are_followed() {
        let notes = [110.0, 220.0, 440.0, 220.0, 146.8, 110.0];
        let x: Vec<f32> = notes
            .iter()
            .flat_map(|f0| HarmonicTone::new(*f0, &[0.4, 0.2, 0.15, 0.1]).render(0.25))
            .collect();
        let track = track(&x, SR, &LEAD);
        for (i, freq) in notes.iter().enumerate() {
            let from = ((i as f64 * 0.25 + 0.05) / HOP_S).ceil() as usize;
            let to = ((i as f64 * 0.25 + 0.2) / HOP_S).floor() as usize;
            for frame in &track.frames[from..to] {
                assert!(
                    cents(frame.f0_hz, *freq).abs() < 10.0,
                    "note {i}: {frame:?}"
                );
            }
        }
    }

    #[test]
    fn noise_under_a_tone_lowers_the_confidence() {
        let tone = sine(220.0, 0.5, 1.0);
        let mean = |noise: f32| {
            let track = track(&sum(&tone, &white_noise(3, noise, 1.0)), SR, &LEAD);
            let total: f32 = track.frames.iter().map(|f| f.confidence).sum();
            total / track.frames.len() as f32
        };
        let (clean, noisy, buried) = (mean(0.0), mean(0.2), mean(1.5));
        assert!(clean > 0.99, "{clean}");
        assert!((0.55..0.95).contains(&noisy), "{noisy}");
        assert!(buried < 0.2, "{buried}");
    }

    #[test]
    fn very_short_and_odd_inputs_are_handled() {
        for length in 0..40 {
            let track = track(&white_noise(1, 0.5, 1.0)[..length], SR, &LEAD);
            assert_eq!(track.frames.len(), length.min(1));
        }
        let tone = sine(440.0, 0.5, 0.1);
        for (sr, config) in [
            (0, LEAD),
            (SR, PitchConfig { fmin: 0.0, ..LEAD }),
            (SR, PitchConfig { fmin: -5.0, ..LEAD }),
            (
                SR,
                PitchConfig {
                    fmin: f32::NAN,
                    ..LEAD
                },
            ),
            (
                SR,
                PitchConfig {
                    fmin: f32::INFINITY,
                    ..LEAD
                },
            ),
            (
                SR,
                PitchConfig {
                    fmax: f32::NAN,
                    ..LEAD
                },
            ),
            (
                SR,
                PitchConfig {
                    fmin: 500.0,
                    fmax: 400.0,
                    ..LEAD
                },
            ),
            (SR, PitchConfig { frame: 0, ..LEAD }),
            (
                SR,
                PitchConfig {
                    frame: usize::MAX,
                    ..LEAD
                },
            ),
            (
                SR,
                PitchConfig {
                    hop: usize::MAX,
                    ..LEAD
                },
            ),
        ] {
            let track = track(&tone, sr, &config);
            assert!(track.hop_s.is_finite());
            assert_eq!(track.frames.len(), tone.len().div_ceil(config.hop));
            assert!(track.frames.iter().all(|f| f.confidence.is_finite()));
        }
        let standing = track(&tone, SR, &PitchConfig { hop: 0, ..LEAD });
        assert_eq!((standing.hop_s, standing.frames.len()), (0.0, 0));
    }

    #[test]
    fn samples_that_are_not_finite_count_as_silence() {
        let tone = sine(220.0, 0.5, 0.5);
        let (mut damaged, mut silenced) = (tone.clone(), tone);
        for (i, bad) in [
            (5_000, f32::NAN),
            (5_001, f32::INFINITY),
            (9_000, f32::NEG_INFINITY),
        ] {
            damaged[i] = bad;
            silenced[i] = 0.0;
        }
        let track = |x: &[f32]| track(x, SR, &LEAD);
        assert_eq!(track(&damaged), track(&silenced));
        assert!(!voiced(&track(&damaged)).is_empty());
    }

    #[test]
    fn threads_make_no_difference() {
        let x = sum(
            &HarmonicTone::new(130.8, &[0.3, 0.2, 0.1]).render(0.5),
            &white_noise(5, 0.2, 0.5),
        );
        let one = track_with(&x, SR, &LEAD, 1);
        assert!(!voiced(&one).is_empty());
        for threads in [0, 2, 3, 7, 1_000] {
            assert_eq!(track_with(&x, SR, &LEAD, threads), one, "{threads}");
        }
    }

    #[test]
    fn audible_is_strictly_above_minus_50_db() {
        assert!((20.0 * QUIET.log10() + 50.0).abs() < 1e-9);
        assert!(!is_audible(0.0, 0.0));
        assert!(!is_audible(QUIET, 1.0));
        assert!(is_audible(QUIET * 1.001, 1.0));
        assert!(!is_audible(QUIET * 1.001, 2.0));
    }

    #[test]
    fn level_is_the_rms_around_the_mean() {
        assert_eq!(level(&[]), 0.0);
        assert!((level(&[1.0, -1.0, 1.0, -1.0]) - 1.0).abs() < 1e-9);
        assert!((level(&[5.0, 1.0, 5.0, 1.0]) - 2.0).abs() < 1e-7);
        assert_eq!(level(&[0.1; 7]), 0.0);
        // Less than rounding could account for, next to an offset of 1.
        assert_eq!(level(&[1.0 + 1e-10, 1.0 - 1e-10]), 0.0);
    }

    #[test]
    fn differences_equal_a_direct_calculation() {
        for length in [4, 5, 10, 101, 512] {
            let x: Vec<f32> = white_noise(9, 0.5, 1.0)[..length]
                .iter()
                .map(|x| x + 0.2)
                .collect();
            let mut yin = Yin::new(length, SR, &LEAD);
            yin.observe(&x);
            assert_eq!(yin.differences.len(), length / 2 + 1);
            let mut sum = 0.0;
            for (i, found) in yin.differences.iter().enumerate() {
                let shift = i + 1;
                let pairs = x.iter().zip(&x[shift..]);
                let squares = pairs.map(|(a, b)| (f64::from(*a) - f64::from(*b)).powi(2));
                let mean = squares.sum::<f64>() / (length - shift).max(1) as f64;
                sum += mean;
                let expected = mean * shift as f64 / sum;
                assert!(
                    (found - expected).abs() < 1e-9,
                    "{length}, {shift}: {found} not {expected}"
                );
            }
        }
    }

    #[test]
    fn stretches_are_whole_periods() {
        for (period, length) in [
            (1_400.0, 1_400),
            (1_070.0, 1_070),
            (401.0, 1_203),
            (100.0, 1_000),
            (33.4, 1_035),
        ] {
            assert_eq!(stretch(period), length, "{period}");
        }
    }

    #[test]
    fn mismatch_is_relative_to_the_energy() {
        assert_eq!(mismatch(&[1.0, 2.0], &[1.0, 2.0, 9.0]), 0.0);
        assert_eq!(mismatch(&[1.0, 2.0], &[-1.0, -2.0]), 2.0);
        assert_eq!(mismatch(&[3.0, 0.0], &[1.0, 0.0]), 0.4);
        assert_eq!(mismatch(&[0.0], &[0.0]), 0.0);
    }

    #[test]
    fn a_period_is_measured_only_close_by() {
        let x = sine(441.0, 0.5, 0.1);
        for near in [97.0, 100.0, 103.0] {
            let period = period_near(&x, 2_000, near).unwrap();
            assert!((period - 100.0).abs() < 0.01, "{near}: {period}");
        }
        for far in [80.0, 125.0] {
            assert_eq!(period_near(&x, 2_000, far), None, "{far}");
        }
        assert_eq!(period_near(&x[..1_100], 500, 100.0), None);
        assert!(period_near(&x[..1_107], 500, 100.0).is_some());
    }

    #[test]
    fn the_nearest_of_equal_periods_is_measured() {
        // 14 waves are 630 samples, 13 are 585, and both repeat perfectly.
        let x = sine(980.0, 0.5, 0.1);
        for (near, expected) in [(620.0, 630.0), (595.0, 585.0)] {
            let period = period_near(&x, 2_000, near).unwrap();
            assert!((period - expected).abs() < 2.0, "{near}: {period}");
        }
    }

    #[test]
    fn moves_cost_by_the_square_of_the_interval() {
        for (ratio, expected) in [
            (1.0, 0.0),
            (NEARBY, 0.04),
            (1.0 / NEARBY, 0.04),
            (NEARBY.sqrt(), 0.01),
        ] {
            assert!((move_cost(ratio) - expected).abs() < 1e-12, "{ratio}");
        }
    }

    #[test]
    fn a_bad_match_does_not_count() {
        for (mismatch, expected) in [
            (0.0, 110.0),
            (0.02, 110.0),
            (0.025, 107.5),
            (0.03, 105.0),
            (0.04, 100.0),
            (0.5, 100.0),
        ] {
            let period = blend(100.0, 110.0, mismatch);
            assert!((period - expected).abs() < 1e-9, "{mismatch}: {period}");
        }
    }

    #[test]
    fn a_measurement_does_not_leave_the_range() {
        let x = sine(441.0, 0.5, 0.1);
        for (fmax, expected) in [(500.0, 441.0), (440.0, 435.0)] {
            let mut frame = PitchFrame {
                f0_hz: 435.0,
                confidence: 1.0,
            };
            let config = PitchConfig::for_range(100.0, fmax);
            sharpen(&mut frame, &x, 2_000, SR, &config);
            assert!((frame.f0_hz - expected).abs() < 0.1, "{fmax}: {frame:?}");
        }
    }

    #[test]
    fn troughs_are_the_lowest_points_of_parabolas() {
        // (x - 2.25)² + 0.5
        let parabola: Vec<f64> = (0..5)
            .map(|x| (f64::from(x) - 2.25).powi(2) + 0.5)
            .collect();
        let found = troughs(&parabola);
        assert_eq!(found.len(), 1);
        assert!((found[0].0 - 2.25).abs() < 1e-12 && (found[0].1 - 0.5).abs() < 1e-12);

        assert_eq!(troughs(&[3.0, 1.0, 3.0, 0.5, 2.5]).len(), 2);
        // A flat bottom counts once.
        assert_eq!(troughs(&[3.0, 1.0, 1.0, 3.0]), [(1.5, 0.75)]);
        // The parabola goes below zero here, which no difference does.
        assert_eq!(troughs(&[1.0, 0.0, 0.5])[0].1, 0.0);
        for none in [
            &[1.0, 1.0, 1.0][..],
            &[3.0, 2.0, 1.0],
            &[1.0, 2.0, 3.0],
            &[1.0, 0.0],
        ] {
            assert!(troughs(none).is_empty(), "{none:?}");
        }
    }

    #[test]
    fn threshold_weights_are_a_beta_distribution() {
        assert_eq!((thresholds_below(0.0), thresholds_below(1.0)), (0.0, 1.0));
        assert_eq!(thresholds_below(2.5), 1.0);
        // The density is 6 · 7 · x (1 - x)^5; add it up in small steps.
        let mut total = 0.0;
        for i in 0..10_000 {
            let x = (f64::from(i) + 0.5) / 10_000.0;
            assert!((thresholds_below(f64::from(i) / 10_000.0) - total).abs() < 1e-6);
            total += 42.0 * x * (1.0 - x).powi(5) / 10_000.0;
        }
    }

    #[test]
    fn candidates_share_the_thresholds() {
        let found = candidates(
            &[(99.0, 0.3), (199.0, 0.4), (299.0, 0.1), (399.0, 0.1)],
            1_000.0,
        );
        let f0: Vec<f32> = found.iter().map(|c| c.f0_hz).collect();
        // The second and the fourth are never the first below a threshold.
        assert_eq!(f0, [10.0, 1_000.0 / 300.0]);
        let (high, low) = (1.0 - thresholds_below(0.3), 1.0 - thresholds_below(0.1));
        assert!((found[0].probability - high).abs() < 1e-12);
        assert!((found[1].probability - (low - high)).abs() < 1e-12);
        assert!(candidates(&[(99.0, 1.0), (199.0, 1.5)], 1_000.0).is_empty());
    }

    #[test]
    fn step_costs_punish_octaves_most() {
        let cost = |semitones: f32| step_cost(Some(200.0), Some(200.0 * (semitones / 12.0).exp2()));
        // Exactly half a semitone away is too far.
        assert_eq!((leap_cost(11.5), leap_cost(12.5)), (LEAP_COST, LEAP_COST));
        assert_eq!(step_cost(None, None), 0.0);
        assert_eq!(step_cost(None, Some(200.0)), SWITCH_COST);
        assert_eq!(step_cost(Some(200.0), None), SWITCH_COST);
        for (semitones, expected) in [
            (0.0, 0.0),
            (0.2, 0.1),
            (-2.0, 1.0),
            (7.0, 3.0),
            (11.4, 3.0),
            (11.6, 5.0),
            (12.0, 5.0),
            (-12.0, 5.0),
            (12.6, 3.0),
            (24.0, 5.0),
            (-18.0, 3.0),
        ] {
            assert!(
                (cost(semitones) - expected).abs() < 1e-5,
                "{semitones}: {}",
                cost(semitones)
            );
        }
    }

    fn observation(candidates: &[(f32, f64)]) -> Observation {
        Observation {
            level: 1.0,
            candidates: candidates
                .iter()
                .map(|&(f0_hz, probability)| Candidate { f0_hz, probability })
                .collect(),
        }
    }

    #[test]
    fn a_brief_octave_error_is_smoothed_over() {
        let right = observation(&[(220.0, 0.8), (110.0, 0.15)]);
        let wrong = observation(&[(220.0, 0.15), (110.0, 0.8)]);
        let mut frames = vec![right; 20];
        frames[9] = wrong.clone();
        frames[10] = wrong.clone();
        let path = smooth(&frames);
        assert!(path.iter().all(|f| f.f0_hz == 220.0), "{path:?}");
        assert!(path.iter().all(|f| (f.confidence - 0.95).abs() < 1e-6));
        // One that lasts is a leap.
        for frame in &mut frames[9..] {
            *frame = wrong.clone();
        }
        let f0: Vec<f32> = smooth(&frames).iter().map(|f| f.f0_hz).collect();
        assert_eq!(f0, [[220.0; 9].as_slice(), &[110.0; 11]].concat());
    }

    #[test]
    fn the_path_can_have_gaps() {
        let (tone, none) = (observation(&[(220.0, 0.9)]), observation(&[]));
        let frames = [vec![none.clone(); 3], vec![tone; 5], vec![none; 2]].concat();
        let f0: Vec<f32> = smooth(&frames).iter().map(|f| f.f0_hz).collect();
        assert_eq!(
            f0,
            [0.0, 0.0, 0.0, 220.0, 220.0, 220.0, 220.0, 220.0, 0.0, 0.0]
        );
        // One uncertain frame alone is not worth a change.
        let mut frames = vec![observation(&[]); 5];
        frames[2] = observation(&[(220.0, 0.8)]);
        let path = smooth(&frames);
        assert_eq!((path[2].f0_hz, path[2].confidence), (0.0, UNVOICED));
        assert!(smooth(&[]).is_empty());
    }

    #[test]
    fn confidence_and_pitch_agree() {
        let frame = |f0_hz, confidence| PitchFrame { f0_hz, confidence };
        assert_eq!(decide(Some(220.0), 0.5), frame(220.0, 0.5));
        assert_eq!(decide(Some(220.0), 1.000_1), frame(220.0, 1.0));
        assert_eq!(decide(Some(220.0), 0.499_9), frame(0.0, 0.49));
        assert_eq!(decide(Some(220.0), 0.2), frame(0.0, 0.2));
        assert_eq!(decide(None, 0.9), frame(0.0, 0.49));
        assert_eq!(decide(None, 0.1), frame(0.0, 0.1));
    }

    /// A contour around 220 Hz, given in cents at each time.
    fn contour(hop_s: f64, duration: f64, cents: impl Fn(f64) -> f64) -> PitchTrack {
        let frames = (0..(duration / hop_s) as usize)
            .map(|i| PitchFrame {
                f0_hz: (220.0 * (cents(i as f64 * hop_s) / 1200.0).exp2()) as f32,
                confidence: 1.0,
            })
            .collect();
        PitchTrack { hop_s, frames }
    }

    #[test]
    fn vibrato_of_a_tone_is_measured() {
        for (freq, rate_hz, depth_cents) in [
            (440.0, 6.0, 50.0),
            (220.0, 6.0, 50.0),
            (440.0, 4.5, 80.0),
            (330.0, 7.5, 30.0),
        ] {
            let tone = HarmonicTone {
                vibrato: Some(testsignal::Vibrato {
                    rate_hz,
                    depth_cents,
                }),
                ..HarmonicTone::new(freq, &[0.4, 0.2, 0.1])
            };
            let found = vibrato(&track(&tone.render(2.0), SR, &LEAD));
            assert!(found.len() > 120, "{rate_hz}: {}", found.len());
            for v in found {
                assert!(
                    (f64::from(v.rate_hz) - rate_hz).abs() < 0.5,
                    "{rate_hz}: {v:?}"
                );
                assert!(
                    (f64::from(v.depth_cents) - depth_cents).abs() < 10.0,
                    "{depth_cents}: {v:?}"
                );
            }
        }
    }

    #[test]
    fn vibrato_on_a_slide_is_exact() {
        let modulated = contour(HOP_S, 2.0, |t| {
            300.0 * t + 40.0 * (TAU * 5.5 * t + 1.0).sin()
        });
        let found = vibrato(&modulated);
        // One for every whole window of 43 frames, at its middle.
        assert_eq!(found.len(), modulated.frames.len() - 42);
        for (i, v) in found.iter().enumerate() {
            assert!((v.t - (i as f64 + 21.0) * HOP_S).abs() < 1e-9);
            assert_eq!(v.rate_hz, 5.5);
            assert!((v.depth_cents - 40.0).abs() < 0.01, "{v:?}");
        }
    }

    #[test]
    fn other_movement_is_not_vibrato() {
        let none = |name: &str, cents: &dyn Fn(f64) -> f64| {
            let found = vibrato(&contour(HOP_S, 2.0, cents));
            assert!(found.is_empty(), "{name}: {:?}", found[0]);
        };
        none("steady", &|_| 0.0);
        none("slide", &|t| 500.0 * t);
        none("bend", &|t| 100.0 * (4.0 * (t - 1.0)).tanh());
        none("step", &|t| if t < 1.0 { 0.0 } else { 200.0 });
        none("slow", &|t| 50.0 * (TAU * 2.5 * t).sin());
        none("fast", &|t| 50.0 * (TAU * 9.5 * t).sin());
        none("shallow", &|t| 8.0 * (TAU * 6.0 * t).sin());
        // Two rates at once: neither explains the movement.
        none("mixed", &|t| {
            30.0 * (TAU * 6.0 * t).sin() + 40.0 * (TAU * 14.0 * t).sin()
        });
    }

    #[test]
    fn vibrato_needs_the_whole_window_voiced() {
        let mut gap = contour(HOP_S, 2.0, |t| 40.0 * (TAU * 6.0 * t).sin());
        let all = vibrato(&gap).len();
        gap.frames[80].f0_hz = 0.0;
        let found = vibrato(&gap);
        assert_eq!(found.len(), all - 43);
        assert!(found.iter().all(|v| (v.t / HOP_S - 80.0).abs() > 21.5));
    }

    #[test]
    fn vibrato_needs_enough_frames() {
        let count = |hop_s, duration| {
            vibrato(&contour(hop_s, duration, |t| 40.0 * (TAU * 6.0 * t).sin())).len()
        };
        // Ten frames in half a second are just enough.
        assert_eq!((count(0.05, 0.5), count(0.05, 0.46)), (1, 0));
        assert_eq!(count(0.06, 3.0), 0);
        let mut track = contour(HOP_S, 1.0, |t| 40.0 * (TAU * 6.0 * t).sin());
        for hop_s in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            track.hop_s = hop_s;
            assert!(vibrato(&track).is_empty(), "{hop_s}");
        }
        assert!(vibrato(&PitchTrack::default()).is_empty());
    }

    #[test]
    fn limits_of_vibrato_are_inclusive() {
        let clear = Fit {
            rate_hz: 6.0,
            depth_cents: 10.0,
            share: 0.75,
        };
        assert!(clear.is_vibrato());
        for (rate_hz, expected) in [(3.9, false), (4.0, true), (8.0, true), (8.1, false)] {
            assert_eq!(Fit { rate_hz, ..clear }.is_vibrato(), expected, "{rate_hz}");
        }
        assert!(
            !Fit {
                depth_cents: 9.9,
                ..clear
            }
            .is_vibrato()
        );
        assert!(
            !Fit {
                share: 0.74,
                ..clear
            }
            .is_vibrato()
        );
    }

    fn any_sample() -> impl Strategy<Value = f32> {
        prop_oneof![8 => -1.0f32..1.0, 1 => any::<f32>()]
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(64))]

        #[test]
        fn every_result_is_in_range(
            samples in prop::collection::vec(any_sample(), 0..3_000),
            (fmin, fmax) in (20.0f32..500.0, 50.0f32..3_000.0),
            frame in 0usize..3_000,
            hop in 1usize..1_000,
        ) {
            let config = PitchConfig { fmin, fmax, frame, hop };
            let track = track(&samples, SR, &config);
            prop_assert_eq!(track.frames.len(), samples.len().div_ceil(hop));
            prop_assert_eq!(track.hop_s, hop as f64 / 44_100.0);
            for f in &track.frames {
                prop_assert!((0.0..=1.0).contains(&f.confidence), "{:?}", f);
                prop_assert!(f.f0_hz == 0.0 || (fmin..=fmax).contains(&f.f0_hz), "{:?}", f);
                prop_assert_eq!(f.f0_hz == 0.0, f.confidence < 0.5, "{:?}", f);
            }
            for v in vibrato(&track) {
                prop_assert!((4.0..=8.0).contains(&v.rate_hz) && v.depth_cents.is_finite());
            }
        }

        #[test]
        fn any_tone_is_found(freq in 75.0f64..1_300.0, second in 0.0f32..0.4, third in 0.05f32..0.4) {
            let tone = HarmonicTone::new(freq, &[0.4, second, third]).render(0.25);
            let track = track(&tone, SR, &LEAD);
            for frame in &track.frames {
                prop_assert!(cents(frame.f0_hz, freq).abs() < 10.0, "{:?}", frame);
            }
        }
    }

    #[test]
    #[ignore = "performance; run in release"]
    fn ten_minutes_are_fast() {
        let phrase = HarmonicTone {
            vibrato: Some(testsignal::Vibrato {
                rate_hz: 5.0,
                depth_cents: 40.0,
            }),
            ..HarmonicTone::new(82.4, &[0.3, 0.2, 0.1])
        };
        let x = sum(&phrase.render(600.0), &white_noise(1, 0.05, 600.0));
        for config in [LEAD, BASS] {
            let started = std::time::Instant::now();
            let track = track(&x, SR, &config);
            let tracked = started.elapsed();
            let found = vibrato(&track).len();
            println!(
                "{} samples per window: {tracked:?}; {found} vibrato estimates in {:?}",
                config.frame,
                started.elapsed() - tracked
            );
            assert!(started.elapsed().as_secs_f64() < 30.0);
        }
    }

    /// Share of the frames in which two contours agree.
    fn agreement(a: &[PitchFrame], b: &[PitchFrame]) -> f64 {
        let same = a.iter().zip(b).filter(|(a, b)| {
            (a.f0_hz == 0.0 && b.f0_hz == 0.0) || cents(a.f0_hz, b.f0_hz.into()).abs() < 1.0
        });
        same.count() as f64 / a.len() as f64
    }

    /// How far a contour is from steady stretches of `rough`, in cents, in rising
    /// order. Steady are nine frames that stay within 60 cents, and the middle one is
    /// compared with their median.
    fn distances_when_steady(rough: &[PitchFrame], contour: &[PitchFrame]) -> Vec<f64> {
        let mut distances = Vec::new();
        for (around, frame) in rough.windows(9).zip(&contour[4..]) {
            let mut f0: Vec<f32> = around.iter().map(|f| f.f0_hz).collect();
            f0.sort_by(f32::total_cmp);
            if f0[0] > 0.0 && cents(f0[8], f0[0].into()) < 60.0 {
                distances.push(cents(frame.f0_hz, f0[4].into()).abs());
            }
        }
        distances.sort_by(f64::total_cmp);
        distances
    }

    #[test]
    #[ignore = "needs MUSICGRAPH_ASSETS and the separation model"]
    fn real_stems_have_sane_contours() {
        use mg_core::{Separator, StemId};

        let files = mg_core::testing::real_recordings();
        assert!(!files.is_empty(), "no recordings");
        for file in files {
            let mix = mg_io::decode::load(&file, Some((60.0, 70.0))).unwrap();
            let stems = mg_separate::OnnxSeparator::new()
                .unwrap()
                .separate(&mix, &mut |_| {})
                .unwrap();
            for (id, config) in [
                (StemId::Bass, PitchConfig::for_range(30.0, 400.0)),
                (StemId::Vocals, PitchConfig::for_range(70.0, 1_100.0)),
                (StemId::Guitar, LEAD),
            ] {
                let name = format!("{} {id}", file.file_name().unwrap().display());
                let (_, stem) = stems.iter().find(|(stem, _)| *stem == id).unwrap();
                let mono = stem.to_mono();
                let whole = track(&mono, SR, &config);
                assert_eq!(whole.frames.len(), mono.len().div_ceil(512), "{name}");
                for f in &whole.frames {
                    assert!((0.0..=1.0).contains(&f.confidence), "{name}: {f:?}");
                    assert_eq!(f.f0_hz == 0.0, f.confidence < 0.5, "{name}: {f:?}");
                    let range = config.fmin..=config.fmax;
                    assert!(f.f0_hz == 0.0 || range.contains(&f.f0_hz), "{name}: {f:?}");
                }
                for threads in [1, 3, 16] {
                    assert!(track_with(&mono, SR, &config, threads) == whole, "{name}");
                }
                // A cut disturbs only what is close to it.
                let middle = whole.frames.len() / 2;
                let (first, second) = mono.split_at(middle * 512);
                let halves = [first, second]
                    .map(|x| track(x, SR, &config).frames)
                    .concat();
                let same = agreement(&halves, &whole.frames);
                let vibratos = vibrato(&whole);
                assert!(vibratos.windows(2).all(|v| v[0].t < v[1].t), "{name}");
                println!(
                    "{name}: {:.0} % voiced, {:.1} % the same in halves, {} vibrato estimates",
                    100.0 * voiced_share(&whole),
                    100.0 * same,
                    vibratos.len()
                );
                assert!(same > 0.95, "{name}: {same}");

                let rough = find(&mono, SR, &config, 16);
                let distances = distances_when_steady(&rough, &whole.frames);
                let far = distances.iter().filter(|d| **d > 20.0).count();
                println!(
                    "    steady: {far} of {} frames more than 20 cents off, at most {:.1}",
                    distances.len(),
                    distances.last().unwrap_or(&0.0)
                );
                if id == StemId::Bass {
                    assert!(!distances.is_empty(), "{name}: nothing is steady");
                    assert!(far as f64 <= 0.02 * distances.len() as f64, "{name}: {far}");
                }
            }
        }
    }
}
