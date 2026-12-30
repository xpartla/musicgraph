//! The sinusoidal model behind "the equation": a sound as a sum of `k` terms
//! `A·cos(2πft + φ)`, and how much of the sound that leaves out.

use std::f64::consts::TAU;
use std::sync::Mutex;
use std::{iter, thread};

use mg_core::Partial;
use mg_dsp::peaks::spectral_peaks_into;
use mg_dsp::stft::{Complex, Stft, hann, istft, stft};

/// Frame length and hop of [`resynthesize`], in samples.
const N_FFT: usize = 4096;
const HOP: usize = 1024;

/// Samples resynthesized at a time, which limits the memory for spectra. A
/// multiple of the hop, so that the frames are the same as in one piece.
const PIECE: usize = 256 * HOP;

/// Half the width of a Hann window's main lobe, in bins of `rate / window`.
const LOBE: f64 = 2.0;

/// Peaks this far below the strongest sound (−100 dB) are rounding errors.
const FLOOR: f64 = 1e-5;

/// How far a side lobe may be above its calculated height, because it was
/// measured as if it were a main lobe.
const SIDE_LOBE_MARGIN: f64 = 1.4;

/// Sound this close to 0 Hz, in bins of `rate / window`, may have no peak of its
/// own. Its side lobes are up to `LOW_MARGIN` times as high as those of a peak at
/// this place that is as high as the spectrum near 0 Hz.
const LOW: f64 = 1.5;
const LOW_MARGIN: f64 = 4.5;

/// How much weaker than another peak one must be so that it is not the stronger one
/// after all. Between two bins of a spectrum with zero-padding, a peak is up to 4 %
/// higher than at the nearest bin.
const SURELY_WEAKER: f64 = 0.9;

/// Samples that [`turned_sum`] turns at once.
const BLOCK: usize = 8;

/// Samples are limited to this level, far beyond any sound, because a sum of
/// larger ones could be infinite.
const LOUDEST: f32 = 1e30;

/// Threads that resynthesize. More would compete with the rest of the program.
const MAX_THREADS: usize = 4;

/// Terms used to continue a signal beyond its ends, and how well they must fit
/// it there, in dB.
const CONTINUATION_TERMS: usize = 32;
const CONTINUATION_FIT_DB: f32 = -20.0;

/// Estimates the `k` strongest sinusoids in a window, strongest first.
///
/// Each partial is `amp · cos(2π · freq_hz · t + phase)` with `t = 0` at the
/// first sample. The window is weighted with a Hann window, so the result
/// describes its middle best. Sinusoids closer than about four times
/// `sr / window.len()` disturb each other.
///
/// Returns fewer than `k` when there are fewer: the side lobes that every
/// sinusoid has in a spectrum are not counted, nor is anything 100 dB below the
/// strongest.
///
/// The window must hold two periods of a sinusoid. A lower one is left out or has
/// the wrong frequency, and an offset is left out. Both hide weak sinusoids that
/// are a few times `sr / window.len()` away.
pub fn analyze_frame(window: &[f32], sr: u32, k: usize) -> Vec<Partial> {
    if k == 0 {
        return Vec::new();
    }
    let len = window.len();
    let n_fft = len.saturating_mul(2).next_power_of_two();
    let mut plan = Stft::zero_padded(len, n_fft);
    let spectrum = plan.forward(window);

    let bin_hz = f64::from(sr) / len as f64;
    // Height of the spectrum from 0 Hz to one bin of the window.
    let low = spectrum
        .iter()
        .enumerate()
        .take_while(|(i, _)| i * len <= n_fft)
        .map(|(_, bin)| 4.0 * f64::from(bin.norm()) / len as f64)
        .fold(0.0, f64::max);

    // Noise has thousands of peaks, and measuring them all takes longer than the
    // rest. So look at the strongest ones first, and at more only if one of those
    // could belong to the result.
    let mut peaks = Vec::new();
    let mut max = k.saturating_mul(4);
    loop {
        spectral_peaks_into(spectrum, sr, n_fft, len, max, &mut peaks);
        let (found, limit) = select(&peaks, bin_hz, low, k);
        let weakest = peaks.last().map_or(0.0, |peak| f64::from(peak.amp));
        if peaks.len() < max || weakest.total_cmp(&(SURELY_WEAKER * limit)).is_lt() {
            return found;
        }
        max = max.saturating_mul(4);
    }
}

/// The first `k` of `peaks` that are not side lobes, and the level below which no
/// further peak would change that. `low` is the height of the spectrum near 0 Hz.
fn select(peaks: &[Partial], bin_hz: f64, low: f64, k: usize) -> (Vec<Partial>, f64) {
    let strongest = peaks.first().map_or(0.0, |peak| f64::from(peak.amp));
    let floor = FLOOR * strongest.max(low);
    let mut found: Vec<Partial> = Vec::new();
    for peak in peaks {
        let side_lobes: f64 = found
            .iter()
            .map(|p| {
                // A real signal has the same spectrum below 0 Hz, mirrored.
                let [near, mirrored] = [peak.freq_hz - p.freq_hz, peak.freq_hz + p.freq_hz]
                    .map(|hz| side_lobe(f64::from(hz) / bin_hz));
                f64::from(p.amp) * (near + mirrored)
            })
            .sum();
        let from_low = (f64::from(peak.freq_hz) / bin_hz - LOW).max(LOBE);
        let limit = floor
            .max(SIDE_LOBE_MARGIN * side_lobes)
            .max(LOW_MARGIN * low * side_lobe_height(from_low));
        if limit.total_cmp(&f64::from(peak.amp)).is_lt() {
            found.push(*peak);
            if found.len() == k {
                return (found, f64::from(peak.amp));
            }
        }
    }
    (found, floor)
}

/// Upper limit of a Hann window's spectrum `bins` from the centre of its main
/// lobe, relative to the top. Zero inside the main lobe.
fn side_lobe(bins: f64) -> f64 {
    let x = bins.abs();
    if x > LOBE { side_lobe_height(x) } else { 0.0 }
}

/// The same for `x` greater than 1, wherever the main lobe ends.
fn side_lobe_height(x: f64) -> f64 {
    2.0 / (TAU * x * (x * x - 1.0))
}

/// Sets a sample that is not finite to zero and limits its level.
fn sane(sample: f32) -> f32 {
    if sample.is_finite() {
        sample.clamp(-LOUDEST, LOUDEST)
    } else {
        0.0
    }
}

/// Rebuilds a signal from the `k` strongest sinusoids of each frame.
///
/// Every frame of 4096 samples keeps the main lobes of its `k` largest spectral
/// peaks and loses everything else. The result has the length and the timing of
/// the input, and comes closer to it as `k` grows; a frame with fewer than `k`
/// peaks is kept whole.
///
/// Samples that are not finite count as zero.
pub fn resynthesize(mono: &[f32], sr: u32, k: usize) -> Vec<f32> {
    let extended = extend(mono, sr);
    let mut out = vec![0.0; mono.len()];
    let pieces = Mutex::new(out.chunks_mut(PIECE).enumerate());
    let work = || {
        while let Some((i, piece)) = pieces.lock().ok().and_then(|mut rest| rest.next()) {
            // All frames that touch the piece, which starts at N_FFT in here.
            let start = i * PIECE;
            let around = &extended[start..start + piece.len() + 2 * N_FFT];
            let model = keep_strongest(around, sr, k);
            piece.copy_from_slice(&model[N_FFT..N_FFT + piece.len()]);
        }
    };
    let threads = thread::available_parallelism().map_or(1, |n| n.get().min(MAX_THREADS));
    thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(work);
        }
    });
    out
}

/// The part of `signal` in the main lobes of the `k` largest peaks of each frame.
fn keep_strongest(signal: &[f32], sr: u32, k: usize) -> Vec<f32> {
    let mut spectra = stft(signal, N_FFT, HOP);
    let mut peaks = Vec::new();
    for spectrum in spectra.frames_mut() {
        spectral_peaks_into(spectrum, sr, N_FFT, N_FFT, k, &mut peaks);
        if peaks.len() == k {
            for (bin, keep) in spectrum.iter_mut().zip(main_lobes(&peaks, sr, N_FFT)) {
                if !keep {
                    *bin = Complex::default();
                }
            }
        }
    }
    istft(&spectra)
}

/// For each bin of a spectrum, whether it is in the main lobe of a peak.
fn main_lobes(peaks: &[Partial], sr: u32, n_fft: usize) -> Vec<bool> {
    let mut keep = vec![false; n_fft / 2 + 1];
    let bins_per_hz = n_fft as f64 / f64::from(sr);
    for peak in peaks {
        let centre = f64::from(peak.freq_hz) * bins_per_hz;
        let first = (centre - LOBE).ceil() as usize;
        let last = (centre + LOBE).floor() as usize;
        for keep in keep.iter_mut().take(last + 1).skip(first) {
            *keep = true;
        }
    }
    keep
}

/// The signal with `N_FFT` more samples at both ends.
///
/// Where the signal is steady at an end, it is continued, because a tone that
/// starts suddenly is not a few sinusoids. Elsewhere silence is added.
fn extend(mono: &[f32], sr: u32) -> Vec<f32> {
    let mut extended = vec![0.0; N_FFT];
    extended.extend(mono.iter().map(|x| sane(*x)));
    extended.resize(mono.len() + 2 * N_FFT, 0.0);

    let len = mono.len().min(N_FFT);
    let edge = len.min(HOP);

    let start = &extended[N_FFT..N_FFT + len];
    let partials = analyze_frame(start, sr, CONTINUATION_TERMS);
    if fits(&start[..edge], &evaluate(&partials, sr, 0.0, edge)) {
        let before = evaluate(&partials, sr, -(N_FFT as f64), N_FFT);
        extended[..N_FFT].copy_from_slice(&before);
    }

    let after = N_FFT + mono.len();
    let end = &extended[after - len..after];
    let partials = analyze_frame(end, sr, CONTINUATION_TERMS);
    let last = len - edge;
    if fits(&end[last..], &evaluate(&partials, sr, last as f64, edge)) {
        extended[after..].copy_from_slice(&evaluate(&partials, sr, len as f64, N_FFT));
    }
    extended
}

/// Whether a model describes the end of a signal well enough to continue it.
fn fits(signal: &[f32], model: &[f32]) -> bool {
    residual_db(signal, model) < CONTINUATION_FIT_DB
}

/// `len` samples of the sum of `partials`, starting `from` samples after `t = 0`.
fn evaluate(partials: &[Partial], sr: u32, from: f64, len: usize) -> Vec<f32> {
    let mut sum = vec![0.0_f64; len];
    for p in partials {
        let step = TAU * f64::from(p.freq_hz) / f64::from(sr);
        for (i, sum) in sum.iter_mut().enumerate() {
            let angle = step * (from + i as f64) + f64::from(p.phase);
            *sum += f64::from(p.amp) * angle.cos();
        }
    }
    sum.into_iter().map(|x| x as f32).collect()
}

/// Level of what the model misses, in dB relative to the original. More
/// negative is better; minus infinity means that nothing is missing.
///
/// A model that is shorter than the original counts as silent after its end.
/// Returns 0 dB, which means nothing is explained, for a silent original and
/// for samples that are not finite.
pub fn residual_db(original: &[f32], model: &[f32]) -> f32 {
    let model = model.iter().copied().chain(iter::repeat(0.0));
    let missed = original.iter().zip(model).map(|(x, y)| {
        let missed = f64::from(*x) - f64::from(y);
        missed * missed
    });
    let energy: f64 = original.iter().map(|x| f64::from(*x).powi(2)).sum();
    ratio_db(missed.sum(), energy)
}

/// Level of what the `k` strongest sinusoids miss in a single window, in dB.
/// More negative is better, and it never gets worse as `k` grows.
///
/// The energy of the Hann-weighted window outside the main lobes of its `k`
/// largest spectral peaks, relative to all of its energy. Fast enough to call
/// for every picture.
///
/// Side lobes count as missing. A steady tone has none when the window holds a
/// whole number of its periods, and at least two; otherwise even a pure sine can
/// leave as much as −31 dB.
///
/// Returns 0 dB for silence and for an empty window.
pub fn frame_residual_db(window: &[f32], sr: u32, k: usize) -> f32 {
    let n_fft = window.len();
    let mut plan = Stft::new(n_fft);
    let spectrum = plan.forward(window);
    let mut peaks = Vec::new();
    spectral_peaks_into(spectrum, sr, n_fft, n_fft, k, &mut peaks);

    let (mut missed, mut energy) = (0.0, 0.0);
    for ((i, bin), keep) in spectrum
        .iter()
        .enumerate()
        .zip(main_lobes(&peaks, sr, n_fft))
    {
        // Every bin but the outermost ones also stands for its mirror image.
        let count = if i == 0 || 2 * i == n_fft { 1.0 } else { 2.0 };
        let bin = count * (f64::from(bin.re).powi(2) + f64::from(bin.im).powi(2));
        energy += bin;
        if !keep {
            missed += bin;
        }
    }
    ratio_db(missed, energy)
}

fn ratio_db(missed: f64, energy: f64) -> f32 {
    if energy > 0.0 && missed.is_finite() {
        (10.0 * (missed / energy).log10()) as f32
    } else {
        0.0
    }
}

/// Writes partials as one line of text at most `max_width` columns wide.
///
/// Terms that do not fit are left out from the end and counted, as in
/// `x(t) ≈ 0.31·cos(2π·440.2t + 0.40) … +7 more`. When not even the count fits,
/// the line is cut and ends in `…`.
pub fn format_equation(partials: &[Partial], max_width: usize) -> String {
    let terms: Vec<String> = partials.iter().map(term).collect();
    let mut line = String::new();
    for shown in (0..=terms.len()).rev() {
        line = format!("x(t) ≈ {}", terms[..shown].join(" + "));
        match terms.len() - shown {
            0 if shown == 0 => line.push('0'),
            0 => {}
            dropped if shown == 0 => line += &format!("… +{dropped} more"),
            dropped => line += &format!(" … +{dropped} more"),
        }
        if width(&line) <= max_width {
            return line;
        }
    }
    let Some(room) = max_width.checked_sub(1) else {
        return String::new();
    };
    line.chars().take(room).chain(['…']).collect()
}

fn term(partial: &Partial) -> String {
    let Partial {
        freq_hz,
        amp,
        phase,
    } = partial;
    let phase = format!("{phase:.2}");
    let (sign, digits) = match phase.strip_prefix('-') {
        Some("0.00") => ('+', "0.00"),
        Some(digits) => ('−', digits),
        None => ('+', phase.as_str()),
    };
    format!("{amp:.2}·cos(2π·{freq_hz:.1}t {sign} {digits})")
}

/// Display columns. Every character of an equation takes one.
fn width(line: &str) -> usize {
    line.chars().count()
}

/// Amplitude at the first `n` multiples of a known fundamental.
///
/// Entry 0 belongs to `f0` itself. Multiples at or above half the sample rate
/// are 0, as is everything when `f0` is not positive (an unvoiced
/// [`PitchFrame`](mg_core::PitchFrame)). Neighbouring harmonics are only told
/// apart when the window holds at least two periods. Samples that are not finite
/// count as zero.
pub fn harmonic_amplitudes(window: &[f32], sr: u32, f0: f32, n: usize) -> Vec<f32> {
    let weights = hann(window.len());
    let sum: f64 = weights.iter().map(|w| f64::from(*w)).sum();
    let weighted: Vec<f64> = window
        .iter()
        .zip(&weights)
        .map(|(x, w)| f64::from(sane(*x) * w))
        .collect();
    (1..=n)
        .map(|harmonic| {
            let cycles = harmonic as f64 * f64::from(f0) / f64::from(sr);
            if !(cycles > 0.0 && cycles < 0.5 && sum > 0.0) {
                return 0.0;
            }
            // Only the magnitude counts, so the direction of rotation does not.
            let bin = turned_sum(&weighted, TAU * cycles);
            (2.0 * bin.norm() / sum) as f32
        })
        .collect()
}

/// The sum of `samples`, each turned by `step` more than the one before.
///
/// All samples of a block are turned like its first one, and the rest of the turn is
/// made up for at the end. That is many times faster than a sine for every sample.
fn turned_sum(samples: &[f64], step: f64) -> Complex<f64> {
    let mut turn = Complex::new(1.0, 0.0);
    let block_step = Complex::from_polar(1.0, step * BLOCK as f64);
    let mut sums = [Complex::<f64>::default(); BLOCK];
    for block in samples.chunks(BLOCK) {
        for (sum, x) in sums.iter_mut().zip(block) {
            *sum += turn * *x;
        }
        turn *= block_step;
    }
    let rest = |i: usize| Complex::from_polar(1.0, step * i as f64);
    sums.iter().enumerate().map(|(i, sum)| sum * rest(i)).sum()
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use mg_core::testing::real_recordings;
    use mg_core::testsignal::{HarmonicTone, sine, white_noise};
    use mg_core::{SAMPLE_RATE, Separator};
    use proptest::prelude::*;

    use super::*;

    const SR: u32 = SAMPLE_RATE;
    const TEN_HARMONICS: [f32; 10] = [0.3, 0.2, 0.15, 0.1, 0.08, 0.06, 0.05, 0.04, 0.03, 0.02];

    /// Share of a signal's energy by which the error of the rebuilt sound may rise
    /// when terms are added.
    const ALLOWED_RISE: f64 = 0.005;

    fn partial(freq_hz: f32, amp: f32, phase: f32) -> Partial {
        Partial {
            freq_hz,
            amp,
            phase,
        }
    }

    fn residual_at(x: &[f32], k: usize) -> f32 {
        residual_db(x, &resynthesize(x, SR, k))
    }

    /// Share of the energy that is missing: 1 at 0 dB.
    fn share(db: f32) -> f64 {
        10f64.powf(f64::from(db) / 10.0)
    }

    #[test]
    fn one_sine_is_one_partial() {
        for k in [1, 8] {
            let found = analyze_frame(&sine(440.0, 0.5, 0.05), SR, k);
            assert_eq!(found.len(), 1, "{found:?}");
            assert!((found[0].freq_hz - 440.0).abs() < 0.1, "{found:?}");
            assert!((found[0].amp - 0.5).abs() < 0.01, "{found:?}");
        }
        assert!(analyze_frame(&sine(440.0, 0.5, 0.05), SR, 0).is_empty());
    }

    #[test]
    fn partials_evaluated_from_the_window_start_give_the_signal() {
        let two = [partial(440.2, 0.31, 0.4), partial(1_234.5, 0.12, -1.1)];
        let x = evaluate(&two, SR, 0.0, 4096);
        assert!((x[0] - (0.31 * 0.4f32.cos() + 0.12 * 1.1f32.cos())).abs() < 1e-6);
        let found = analyze_frame(&x, SR, 8);
        assert_eq!(found.len(), 2, "{found:?}");
        // By hand, not with `evaluate`: this is what the printed line says.
        let model: Vec<f32> = (0..4096)
            .map(|i| {
                let t = f64::from(i) / f64::from(SR);
                let term = |p: &Partial| {
                    f64::from(p.amp) * (TAU * f64::from(p.freq_hz) * t + f64::from(p.phase)).cos()
                };
                found.iter().map(term).sum::<f64>() as f32
            })
            .collect();
        let error = residual_db(&x, &model);
        assert!(error < -40.0, "{error}");
    }

    /// A weak partial that is above the side lobes next to it is kept.
    #[test]
    fn side_lobes_are_told_from_partials() {
        let bin = SR as f32 / 4096.0;
        for (level, expected) in [(2.0, true), (0.5, false)] {
            let weak = 0.5 * level * side_lobe(7.0) as f32;
            let both = [
                partial(100.0 * bin, 0.5, 0.0),
                partial(107.0 * bin, weak, 0.0),
            ];
            let found = analyze_frame(&evaluate(&both, SR, 0.0, 4096), SR, 9);
            let kept = found
                .iter()
                .any(|p| (p.freq_hz - 107.0 * bin).abs() < 0.5 * bin);
            assert_eq!(kept, expected, "{level}: {found:?}");
        }
    }

    /// Sound too low for the window has no peak, but its side lobes have.
    #[test]
    fn sound_near_zero_hertz_invents_no_partials() {
        for len in [401, 882, 2_048, 4_096] {
            let bin = SR as f32 / len as f32;
            for periods in [0.0, 0.1, 0.3, 0.5, 0.8, 1.0, 1.2, 1.5, 1.8] {
                for phase in [0.0, 0.7, 1.57, 2.5, -2.3] {
                    let low = partial(periods * bin, 0.5, phase);
                    let found = analyze_frame(&evaluate(&[low], SR, 0.0, len), SR, 8);
                    // At most the tone itself, not quite where it should be.
                    assert!(
                        found.len() <= 1 && found.iter().all(|p| p.freq_hz < 2.5 * bin),
                        "{len}, {periods} periods, phase {phase}: {found:?}"
                    );
                }
            }
        }
        // Without anything low, a weak partial there is kept.
        let bin = SR as f32 / 4096.0;
        let both = [
            partial(300.0 * bin, 0.5, 0.0),
            partial(6.0 * bin, 0.004, 0.0),
        ];
        let found = analyze_frame(&evaluate(&both, SR, 0.0, 4096), SR, 8);
        assert_eq!(found.len(), 2, "{found:?}");
        // The cases of the review.
        let low = evaluate(&[partial(41.2, 0.5, 0.7)], SR, 0.0, 882);
        assert!(analyze_frame(&low, SR, 8).is_empty());
        let offset = [partial(880.0, 0.1, 0.0), partial(0.0, 0.1, 0.0)];
        let found = analyze_frame(&evaluate(&offset, SR, 0.0, 882), SR, 4);
        assert_eq!(found.len(), 1, "{found:?}");
        assert!((found[0].freq_hz - 880.0).abs() < 0.5, "{found:?}");
    }

    /// An offset hides only what its side lobes could be, and those fall quickly.
    #[test]
    fn weak_partials_far_above_an_offset_are_kept() {
        let bin = SR as f32 / 4096.0;
        let both = [partial(0.0, 0.5, 0.0), partial(20.0 * bin, 4e-4, 0.0)];
        let found = analyze_frame(&evaluate(&both, SR, 0.0, 4096), SR, 8);
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(
            (found[0].freq_hz - 20.0 * bin).abs() < 0.5 * bin,
            "{found:?}"
        );
    }

    #[test]
    fn quiet_sound_has_the_same_partials() {
        for amp in [1.0, 1e-3, 1e-6] {
            let found = analyze_frame(&sine(440.0, amp, 0.05), SR, 8);
            assert_eq!(found.len(), 1, "{amp}: {found:?}");
            assert!((found[0].amp / amp - 1.0).abs() < 0.01, "{amp}: {found:?}");
        }
    }

    #[test]
    fn side_lobe_heights_match_the_window() {
        let window = hann(1024);
        for x in [2.5, 3.5, 7.5] {
            // Halfway between two zeros, close to the top of a side lobe.
            let direct: Complex<f64> = (0u32..)
                .zip(&window)
                .map(|(i, w)| Complex::from_polar(f64::from(*w), TAU * x * f64::from(i) / 1024.0))
                .sum();
            let ratio = direct.norm() / 512.0 / side_lobe(x);
            assert!((ratio - 1.0).abs() < 1e-3, "{x}: {ratio}");
            assert_eq!(side_lobe(-x), side_lobe(x));
        }
        assert_eq!([0.0, 1.0, 2.0].map(side_lobe), [0.0; 3]);
    }

    #[test]
    fn main_lobes_are_two_bins_to_each_side() {
        let kept = |freqs: &[f32]| -> Vec<usize> {
            let peaks: Vec<Partial> = freqs.iter().map(|f| partial(*f, 1.0, 0.0)).collect();
            let keep = main_lobes(&peaks, 64, 32);
            assert_eq!(keep.len(), 17);
            (0..17).filter(|i| keep[*i]).collect()
        };
        // Bins are 2 Hz apart.
        assert_eq!(kept(&[12.0]), [4, 5, 6, 7, 8]);
        assert_eq!(kept(&[12.5]), [5, 6, 7, 8]);
        assert_eq!(kept(&[2.0, 31.0]), [0, 1, 2, 3, 14, 15, 16]);
        assert!(kept(&[]).is_empty());
    }

    #[test]
    fn one_term_is_enough_for_a_sine() {
        for (freq, phase) in [(440.0, 0.0), (440.0, 1.0), (1_000.0, 2.5)] {
            let x = evaluate(&[partial(freq, 0.5, phase)], SR, 0.0, 44_100);
            let residual = residual_at(&x, 1);
            assert!(residual < -60.0, "{freq} Hz, {phase}: {residual}");
        }
        // Between two bins the lobe holds a little less.
        for i in 0..10 {
            let residual = residual_at(&sine(440.0 + 1.1 * f64::from(i), 0.5, 0.5), 1);
            assert!(residual < -59.0, "{i}: {residual}");
        }
    }

    #[test]
    fn more_terms_come_closer_to_a_harmonic_tone() {
        let x = HarmonicTone::new(110.0, &TEN_HARMONICS).render(1.0);
        let residuals = [1, 2, 4, 8, 16].map(|k| residual_at(&x, k));
        assert!(residuals.is_sorted_by(|a, b| a >= b), "{residuals:?}");
        assert!(residuals[0] > -10.0, "{residuals:?}");
        assert!(residuals[4] < -40.0, "{residuals:?}");
    }

    #[test]
    fn noise_is_not_a_few_sinusoids_but_all_peaks_give_it_back() {
        let x = white_noise(3, 0.5, 1.0);
        let few = residual_at(&x, 8);
        assert!(few > -3.0 && few < 0.0, "{few}");
        assert!(residual_at(&x, 4096) < -100.0);
        assert!(resynthesize(&x, SR, 0).iter().all(|y| *y == 0.0));
    }

    /// A short signal from the review whose error rises by 0.094 % from K = 2 to 4.
    #[test]
    fn a_known_rise_with_k_stays_small() {
        let mut x = white_noise(6_242_574_030_313_069_604, 0.462_271_1f32.powi(4), 0.3);
        x.truncate(49);
        // Both tones start with the signal.
        let tones = [
            partial(6_759.108, 0.427_252_38, -2.952_628),
            partial(1_262.643_2, 0.029_190_643, -1.262_081_7),
        ];
        for (x, y) in x.iter_mut().zip(evaluate(&tones, SR, 0.0, 49)) {
            *x += y;
        }
        let [two, four] = [2, 4].map(|k| share(residual_at(&x, k)));
        assert!(four > two, "no longer an example: {two} {four}");
        assert!(four < two + ALLOWED_RISE, "{two} {four}");
    }

    /// Joining pieces changes nothing, and the frames are where they should be.
    #[test]
    fn pieces_equal_the_whole() {
        let mut x = HarmonicTone::new(220.0, &[0.3, 0.2, 0.1]).render(6.5);
        for (x, noise) in x.iter_mut().zip(white_noise(5, 0.2, 6.5)) {
            *x += noise;
        }
        assert!(x.len() > PIECE);
        let whole = keep_strongest(&extend(&x, SR), SR, 6);
        let joined = resynthesize(&x, SR, 6);
        let error = residual_db(&whole[N_FFT..N_FFT + x.len()], &joined);
        assert!(error < -100.0, "{error}");
    }

    /// Sound that starts and ends in silence is not continued into the padding.
    #[test]
    fn only_steady_ends_are_continued() {
        let steady = sine(500.0, 0.5, 0.2);
        let extended = extend(&steady, SR);
        assert_eq!(extended.len(), steady.len() + 2 * N_FFT);
        assert_eq!(extended[N_FFT..N_FFT + steady.len()], steady);
        let expected = evaluate(
            &[partial(500.0, 0.5, -std::f32::consts::FRAC_PI_2)],
            SR,
            -(N_FFT as f64),
            extended.len(),
        );
        let error = residual_db(&expected, &extended);
        assert!(error < -35.0, "{error}");

        let mut hit = steady;
        hit[..2_000].fill(0.0);
        let last = hit.len() - 2_000;
        hit[last..].fill(0.0);
        let extended = extend(&hit, SR);
        assert!(extended[..N_FFT].iter().all(|x| *x == 0.0));
        assert!(extended[N_FFT + hit.len()..].iter().all(|x| *x == 0.0));
    }

    #[test]
    fn a_model_fits_below_minus_twenty_decibels() {
        assert_eq!(residual_db(&[10.0], &[9.0]), -20.0);
        assert!(!fits(&[10.0], &[9.0]));
        assert!(fits(&[10.0], &[9.1]));
        assert!(!fits(&[10.0], &[8.0]));
    }

    #[test]
    fn residual_is_relative_to_the_original() {
        assert_eq!(residual_db(&[1.0, -1.0], &[1.0, -1.0]), f32::NEG_INFINITY);
        assert_eq!(residual_db(&[2.0, 2.0], &[0.0, 0.0]), 0.0);
        assert!((residual_db(&[3.0, 4.0], &[3.0]) - 10.0 * 0.64f32.log10()).abs() < 1e-6);
        assert!((residual_db(&[1.0], &[-1.0]) - 6.0206).abs() < 1e-4);
        for silent in [&[][..], &[0.0, 0.0]] {
            assert_eq!(residual_db(silent, &[1.0, 1.0]), 0.0);
        }
        assert_eq!(residual_db(&[1.0, 1.0], &[f32::NAN, 1.0]), 0.0);
        assert_eq!(residual_db(&[f32::NAN], &[1.0]), 0.0);
    }

    #[test]
    fn frame_residual_of_whole_periods_is_low() {
        // Four periods, as the Cycle view shows them.
        let four_periods = &sine(440.0, 0.5, 0.05)[..401];
        assert!(frame_residual_db(four_periods, SR, 1) < -60.0);
        // 8.8 periods: side lobes are left.
        let between = frame_residual_db(&sine(440.0, 0.5, 0.05)[..882], SR, 1);
        assert!((-40.0..-30.0).contains(&between), "{between}");
        assert_eq!(frame_residual_db(four_periods, SR, 0), 0.0);
        for silent in [&[][..], &[0.0; 1], &[1.0; 1], &[0.0; 100], &[f32::NAN; 100]] {
            assert_eq!(frame_residual_db(silent, SR, 4), 0.0);
        }
    }

    /// Parseval: a sine well apart from an offset and from the highest frequency.
    #[test]
    fn frame_residual_counts_every_bin_once() {
        let x: Vec<f32> = (0..64)
            .map(|i| {
                let middle = (TAU * 16.0 * f64::from(i) / 64.0).cos() as f32;
                let highest = if i % 2 == 0 { 0.5 } else { -0.5 };
                0.25 + middle + highest
            })
            .collect();
        // Energies: 0.25² and 0.5² outside, 1²/2 for the sine. The highest
        // frequency and the offset are at the ends, so they are not peaks.
        let expected = 10.0 * (0.3125f32 / 0.8125).log10();
        let residual = frame_residual_db(&x, 64, 1);
        assert!((residual - expected).abs() < 1e-3, "{residual} {expected}");
    }

    #[test]
    fn equation_text() {
        let two = [partial(440.2, 0.31, 0.4), partial(880.4, 0.123, -1.1)];
        let full = "x(t) ≈ 0.31·cos(2π·440.2t + 0.40) + 0.12·cos(2π·880.4t − 1.10)";
        assert_eq!(format_equation(&two, 200), full);
        assert_eq!(format_equation(&two, 62), full);
        let one = "x(t) ≈ 0.31·cos(2π·440.2t + 0.40) … +1 more";
        assert_eq!(format_equation(&two, 61), one);
        assert_eq!(format_equation(&two, 43), one);
        assert_eq!(format_equation(&two, 42), "x(t) ≈ … +2 more");
        assert_eq!(format_equation(&two, 16), "x(t) ≈ … +2 more");
        assert_eq!(format_equation(&two, 15), "x(t) ≈ … +2 mo…");
        assert_eq!(format_equation(&two, 1), "…");
        assert_eq!(format_equation(&two, 0), "");
        assert_eq!(format_equation(&[], 9), "x(t) ≈ 0");
        assert_eq!(format_equation(&[], 8), "x(t) ≈ 0");
        // No "minus zero".
        assert_eq!(
            format_equation(&[partial(50.0, 1.0, -0.001)], 99),
            "x(t) ≈ 1.00·cos(2π·50.0t + 0.00)"
        );
    }

    #[test]
    fn turned_sums_match_the_definition() {
        let x: Vec<f64> = white_noise(5, 1.0, 0.1)
            .iter()
            .map(|x| f64::from(*x))
            .collect();
        for len in [0, 1, 7, 8, 9, 23, 4_096] {
            for step in [0.004, 0.3, 3.1] {
                let turned = |(i, x): (usize, &f64)| Complex::from_polar(*x, step * i as f64);
                let direct: Complex<f64> = x[..len].iter().enumerate().map(turned).sum();
                let sum = turned_sum(&x[..len], step);
                assert!((sum - direct).norm() < 1e-9, "{len} {step}: {sum} {direct}");
            }
        }
    }

    /// Four sines are higher at their nearest bins than a fifth, which is halfway
    /// between two bins, but the fifth is the strongest.
    #[test]
    fn the_strongest_is_found_between_two_bins() {
        let bin_hz = f64::from(SR) / 4_096.0;
        let sines = [
            (200.5, 0.1),
            (300.0, 0.099),
            (400.0, 0.099),
            (500.0, 0.099),
            (600.0, 0.099),
        ]
        .map(|(bin, amp)| sine(bin * bin_hz, amp, 0.1));
        let x: Vec<f32> = (0..2_048)
            .map(|i| sines.iter().map(|x| x[i]).sum())
            .collect();
        let found = analyze_frame(&x, SR, 1);
        assert_eq!(found.len(), 1);
        let bin = f64::from(found[0].freq_hz) / bin_hz;
        assert!((bin - 200.5).abs() < 0.1, "{bin}");
    }

    #[test]
    fn harmonics_have_their_levels() {
        for (f0, len) in [(110.0, 1_604), (110.0, 4_096), (83.0, 2_125)] {
            let x = HarmonicTone::new(f64::from(f0), &TEN_HARMONICS).render(0.1);
            let found = harmonic_amplitudes(&x[..len], SR, f0, 12);
            assert_eq!(found.len(), 12);
            for (found, expected) in found.iter().zip(TEN_HARMONICS) {
                let db = 20.0 * (found / expected).log10();
                assert!(db.abs() < 1.0, "{f0} Hz, {len}: {db} dB");
            }
            assert!(found[10] < 0.002 && found[11] < 0.002, "{found:?}");
        }
    }

    #[test]
    fn harmonics_that_do_not_exist_are_zero() {
        // An offset, and the alternating signal at exactly half the rate.
        let x: Vec<f32> = (0..100).map(|i| [1.5, -0.5][i % 2]).collect();
        assert_eq!(harmonic_amplitudes(&x, SR, 22_050.0, 2), [0.0; 2]);
        for f0 in [0.0, -5.0, f32::NAN] {
            assert_eq!(harmonic_amplitudes(&x, SR, f0, 2), [0.0; 2]);
        }
        assert_eq!(harmonic_amplitudes(&[], SR, 440.0, 2), [0.0; 2]);
        assert_eq!(harmonic_amplitudes(&[1.0], SR, 440.0, 2), [0.0; 2]);
        assert!(harmonic_amplitudes(&x, SR, 440.0, 0).is_empty());
    }

    #[test]
    fn samples_that_are_not_finite_count_as_zero() {
        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            let mut x = sine(440.0, 0.5, 0.05);
            x[700] = bad;
            let mut expected = x.clone();
            expected[700] = 0.0;
            assert_eq!(
                harmonic_amplitudes(&x, SR, 440.0, 3),
                harmonic_amplitudes(&expected, SR, 440.0, 3)
            );
            assert_eq!(resynthesize(&x, SR, 4), resynthesize(&expected, SR, 4));
        }
    }

    #[test]
    fn extreme_levels_stay_finite() {
        let x: Vec<f32> = (0..9_000)
            .map(|i| if i / 50 % 2 == 0 { f32::MAX } else { f32::MIN })
            .collect();
        for k in [1, 64, 4_096] {
            assert!(resynthesize(&x, SR, k).iter().all(|y| y.is_finite()), "{k}");
        }
        assert!(
            harmonic_amplitudes(&x, SR, 441.0, 9)
                .iter()
                .all(|a| a.is_finite())
        );
    }

    #[test]
    fn odd_input_is_harmless() {
        for x in [&[][..], &[0.5], &[0.0; 5_000], &[f32::NAN; 5_000]] {
            for sr in [0, SR] {
                for k in [0, 1, 64] {
                    let y = resynthesize(x, sr, k);
                    assert_eq!(y.len(), x.len());
                    assert!(y.iter().all(|y| y.is_finite()));
                    assert!(analyze_frame(x, sr, k).is_empty());
                }
            }
        }
    }

    prop_compose! {
        /// Noise with up to five sinusoids, some of which start later.
        fn any_signal()(
            len in 0usize..9_000,
            seed in any::<u64>(),
            noise in 0.0f32..1.0,
            sines in prop::collection::vec((20.0f32..20_000.0, 0.0f32..0.5, -3.0f32..3.0, 0.0f32..1.0), 0..5),
        ) -> Vec<f32> {
            let mut x = white_noise(seed, noise.powi(4), 0.3);
            x.truncate(len);
            for (freq, amp, phase, from) in sines {
                let from = (from.powi(3) * len as f32) as usize;
                let tone = evaluate(&[partial(freq, amp, phase)], SR, 0.0, len);
                for (x, y) in x.iter_mut().zip(tone).skip(from) {
                    *x += y;
                }
            }
            x
        }
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(24))]

        /// Frames overlap, and what one of them drops can cancel what another
        /// one drops. So an extra term can cost a trace of energy: up to 0.094 %
        /// in 60 000 of these signals. `ALLOWED_RISE` is what the owner accepts.
        #[test]
        fn residual_does_not_grow_with_k(x in any_signal()) {
            let mut lowest = 1.0;
            for k in [1, 2, 4, 16, 64] {
                let y = resynthesize(&x, SR, k);
                prop_assert_eq!(y.len(), x.len());
                prop_assert!(y.iter().all(|y| y.is_finite()));
                let missed = share(residual_db(&x, &y));
                prop_assert!(missed <= lowest + ALLOWED_RISE, "k {}: {} after {}", k, missed, lowest);
                lowest = missed.min(lowest);
            }
        }
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(64))]

        /// With enough terms every peak is measured at once.
        #[test]
        fn fewer_terms_are_the_first_of_many(x in any_signal()) {
            let x = &x[..x.len().min(3_000)];
            let all = analyze_frame(x, SR, 10_000);
            for k in [1, 2, 7, 64] {
                prop_assert_eq!(&analyze_frame(x, SR, k)[..], &all[..k.min(all.len())]);
            }
        }

        #[test]
        fn frame_residual_never_grows_with_k(x in any_signal()) {
            let x = &x[..x.len().min(4_096)];
            let residuals = [0, 1, 2, 3, 4, 8, 16, 32, 64].map(|k| frame_residual_db(x, SR, k));
            prop_assert!(residuals.iter().all(|db| *db <= 0.0), "{:?}", residuals);
            prop_assert!(residuals.is_sorted_by(|a, b| a >= b), "{:?}", residuals);
        }

        #[test]
        fn any_sine_is_one_partial(
            periods in 3.0f64..200.0,
            len in 600usize..4_096,
            phase in -3.0f32..3.0,
        ) {
            let freq = periods * f64::from(SR) / len as f64;
            prop_assume!(freq < 20_000.0);
            let x = evaluate(&[partial(freq as f32, 0.5, phase)], SR, 0.0, len);
            let found = analyze_frame(&x, SR, 8);
            prop_assert_eq!(found.len(), 1, "{:?}", found);
        }

        #[test]
        fn partials_are_sane(x in any_signal(), k in 0usize..70) {
            let found = analyze_frame(&x[..x.len().min(4_096)], SR, k);
            prop_assert!(found.len() <= k);
            prop_assert!(found.is_sorted_by(|a, b| a.amp >= b.amp));
            prop_assert!(found.iter().all(|p| (0.0..=22_050.0).contains(&p.freq_hz)));
            prop_assert!(found.iter().all(|p| p.amp.is_finite() && p.phase.is_finite()));
        }

        #[test]
        fn equation_never_exceeds_the_width(
            terms in prop::collection::vec((any::<f32>(), any::<f32>(), any::<f32>()), 0..20),
            max in 0usize..300,
        ) {
            let partials: Vec<Partial> = terms.iter().map(|t| partial(t.0, t.1, t.2)).collect();
            prop_assert!(format_equation(&partials, max).chars().count() <= max);
        }
    }

    #[test]
    #[ignore = "performance; run in release"]
    fn ten_minutes_are_fast() {
        let x = white_noise(1, 0.5, 600.0);
        for k in [1, 64] {
            let started = std::time::Instant::now();
            assert_eq!(resynthesize(&x, SR, k).len(), x.len());
            let elapsed = started.elapsed();
            println!("ten minutes of noise, k = {k}: {elapsed:?}");
            assert!(elapsed.as_millis() < 2_000);
        }
        let started = std::time::Instant::now();
        for _ in 0..100 {
            std::hint::black_box(frame_residual_db(&x[..4_095], SR, 64));
            std::hint::black_box(analyze_frame(&x[..4_095], SR, 64));
            std::hint::black_box(harmonic_amplitudes(&x[..4_095], SR, 110.0, 16));
        }
        let elapsed = started.elapsed() / 100;
        println!("one picture: {elapsed:?}");
        assert!(elapsed.as_millis() < 8);
    }

    #[test]
    #[ignore = "needs MUSICGRAPH_ASSETS and the separation model"]
    fn real_stems_are_better_with_more_terms() {
        let recordings = real_recordings();
        assert!(!recordings.is_empty());
        let separator = mg_separate::OnnxSeparator::new().unwrap();
        for path in recordings {
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            let mix = mg_io::decode::load(&path, Some((60.0, 70.0))).unwrap();
            for (stem, audio) in separator.separate(&mix, &mut |_| {}).unwrap() {
                let x = audio.to_mono();
                let models = [1, 8, 64].map(|k| resynthesize(&x, SR, k));
                assert!(models.iter().all(|y| y.len() == x.len()));
                assert!(models.iter().flatten().all(|y| y.is_finite()));
                assert!(models[1] == resynthesize(&x, SR, 8), "{name}: {stem} twice");
                let [one, eight, many] = models.map(|y| residual_db(&x, &y));
                println!("{name}: {stem}: {one:.1}, {eight:.1}, {many:.1} dB for k = 1, 8, 64");
                assert!(many < one && eight <= one, "{name}: {stem}");
                let frame = &x[220_500..224_596];
                assert!(frame_residual_db(frame, SR, 64) <= frame_residual_db(frame, SR, 1));
            }
        }
    }
}
