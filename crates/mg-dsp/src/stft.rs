//! Short-time Fourier transform and its inverse.
//!
//! Spectra are not scaled: a sine of amplitude `A` in the middle of a bin has
//! magnitude `A · window length / 4`. [`crate::peaks`] undoes that.

use std::cell::RefCell;
use std::sync::Arc;

use realfft::{RealFftPlanner, RealToComplex};

pub use realfft::num_complex::Complex;

/// Squared-window sums below this are treated as this much, so that the first
/// and last few samples of an inverse fade instead of amplifying errors.
const MIN_OVERLAP: f32 = 1e-3;

thread_local! {
    /// Keeps the plans it has made, because making one takes longer than using it.
    static PLANNER: RefCell<RealFftPlanner<f32>> = RefCell::new(RealFftPlanner::new());
}

/// Plans a transform. Plans for powers of two are kept for the rest of the thread;
/// there are only a few of them, but any number of other lengths.
fn plan_forward(n_fft: usize) -> Arc<dyn RealToComplex<f32>> {
    if n_fft.is_power_of_two() {
        PLANNER.with_borrow_mut(|planner| planner.plan_fft_forward(n_fft))
    } else {
        RealFftPlanner::new().plan_fft_forward(n_fft)
    }
}

/// A periodic Hann window: `0.5 − 0.5·cos(2πi/n)`.
pub fn hann(n: usize) -> Vec<f32> {
    let step = std::f64::consts::TAU / n as f64;
    (0..n)
        .map(|i| (0.5 - 0.5 * (step * i as f64).cos()) as f32)
        .collect()
}

/// A reusable forward transform of one Hann-windowed frame.
///
/// Creating one plans the transform and allocates every buffer; after that,
/// [`forward`](Self::forward) does not allocate.
pub struct Stft {
    fft: Arc<dyn RealToComplex<f32>>,
    window: Vec<f32>,
    input: Vec<f32>,
    scratch: Vec<Complex<f32>>,
    spectrum: Vec<Complex<f32>>,
}

impl Stft {
    /// Plans a transform of `n_fft` samples with a window of the same length.
    pub fn new(n_fft: usize) -> Self {
        Self::zero_padded(n_fft, n_fft)
    }

    /// Plans a transform of `window_len` samples followed by zeros up to
    /// `n_fft`. This gives more closely spaced bins for the same stretch of
    /// signal. A window longer than `n_fft` is shortened to it.
    ///
    /// Pass the same `window_len` to [`crate::peaks::spectral_peaks_into`].
    pub fn zero_padded(window_len: usize, n_fft: usize) -> Self {
        let fft = plan_forward(n_fft.max(1));
        Self {
            window: hann(window_len.min(n_fft)),
            input: fft.make_input_vec(),
            scratch: fft.make_scratch_vec(),
            spectrum: fft.make_output_vec(),
            fft,
        }
    }

    /// The spectrum of the start of `frame`: `n_fft / 2 + 1` bins from 0 Hz to
    /// half the sample rate. Samples beyond the window length are ignored.
    ///
    /// Empty when the frame is shorter than the window, or the window is empty.
    pub fn forward(&mut self, frame: &[f32]) -> &[Complex<f32>] {
        let frame = match frame.get(..self.window.len()) {
            Some(frame) if !frame.is_empty() => frame,
            _ => return &[],
        };
        // The transform uses its input as working space, padding included.
        self.input.fill(0.0);
        for ((dst, x), w) in self.input.iter_mut().zip(frame).zip(&self.window) {
            *dst = x * w;
        }
        // Fails only for buffers of the wrong size, and the plan made these.
        self.fft
            .process_with_scratch(&mut self.input, &mut self.spectrum, &mut self.scratch)
            .map_or(&[], |()| &self.spectrum)
    }
}

/// The spectra of a whole signal, one per hop.
#[derive(Debug, Clone, PartialEq)]
pub struct Spectrogram {
    n_fft: usize,
    hop: usize,
    data: Vec<Complex<f32>>,
}

impl Spectrogram {
    /// Transform length in samples.
    pub fn n_fft(&self) -> usize {
        self.n_fft
    }

    /// Distance between the starts of neighbouring frames, in samples.
    pub fn hop(&self) -> usize {
        self.hop
    }

    /// Bins per frame, `n_fft / 2 + 1`.
    pub fn bins(&self) -> usize {
        self.n_fft / 2 + 1
    }

    /// The spectra in time order. Frame `i` starts at sample `i · hop`.
    pub fn frames(&self) -> std::slice::ChunksExact<'_, Complex<f32>> {
        self.data.chunks_exact(self.bins())
    }

    /// The same as [`frames`](Self::frames), for changing the spectra before
    /// [`istft`].
    pub fn frames_mut(&mut self) -> std::slice::ChunksExactMut<'_, Complex<f32>> {
        let bins = self.bins();
        self.data.chunks_exact_mut(bins)
    }
}

/// Transforms every whole frame of `signal`.
///
/// Frame `i` covers samples `i · hop .. i · hop + n_fft`; there is no padding,
/// and samples after the last whole frame are left out. Pad the signal with
/// `n_fft` zeros at both ends to have all of it covered evenly.
///
/// Has no frames when the signal is shorter than `n_fft`, or when `n_fft` or
/// `hop` is zero. The result takes about `8 · n_fft / (2 · hop)` bytes per
/// sample; use [`Stft`] directly when one frame at a time is enough.
pub fn stft(signal: &[f32], n_fft: usize, hop: usize) -> Spectrogram {
    let mut data = Vec::new();
    if n_fft > 0 && hop > 0 {
        let mut plan = Stft::new(n_fft);
        for frame in signal.windows(n_fft).step_by(hop) {
            data.extend_from_slice(plan.forward(frame));
        }
    }
    Spectrogram { n_fft, hop, data }
}

/// Rebuilds a signal by windowed overlap-add, divided by the summed squares of
/// the overlapping windows.
///
/// Undoes [`stft`] for the samples its frames cover, as long as `hop` is at
/// most half of `n_fft`. The window is zero at the very ends, so the first and
/// last few samples fade out.
pub fn istft(spectra: &Spectrogram) -> Vec<f32> {
    let Some(last) = spectra.frames().len().checked_sub(1) else {
        return Vec::new();
    };
    let (n_fft, hop) = (spectra.n_fft, spectra.hop);
    let fft = RealFftPlanner::<f32>::new().plan_fft_inverse(n_fft);
    let mut input = fft.make_input_vec();
    let mut frame = fft.make_output_vec();
    let mut scratch = fft.make_scratch_vec();
    let window = hann(n_fft);

    let mut out = vec![0.0_f32; last * hop + n_fft];
    let mut overlap = vec![0.0_f32; out.len()];
    for (i, spectrum) in spectra.frames().enumerate() {
        input.copy_from_slice(spectrum);
        // The only possible error says that the first or last bin was not real.
        // The transform then ignores the imaginary part, which is what we want.
        let _ = fft.process_with_scratch(&mut input, &mut frame, &mut scratch);
        let start = i * hop;
        for (((y, sum), x), w) in out[start..]
            .iter_mut()
            .zip(&mut overlap[start..])
            .zip(&frame)
            .zip(&window)
        {
            *y += x * w;
            *sum += w * w;
        }
    }
    let scale = 1.0 / n_fft as f32;
    for (y, sum) in out.iter_mut().zip(&overlap) {
        *y *= scale / sum.max(MIN_OVERLAP);
    }
    out
}

#[cfg(test)]
mod tests {
    use mg_core::testsignal::{HarmonicTone, sine, white_noise};
    use proptest::prelude::*;

    use super::*;

    fn max_error(a: &[f32], b: &[f32]) -> f32 {
        a.iter().zip(b).fold(0.0, |m, (a, b)| m.max((a - b).abs()))
    }

    fn energy(x: impl IntoIterator<Item = f32>) -> f64 {
        x.into_iter().map(|x| f64::from(x).powi(2)).sum()
    }

    /// Energy of a real signal from the half of its spectrum that is stored.
    fn spectral_energy(spectrum: &[Complex<f32>], n_fft: usize) -> f64 {
        let twice = spectrum.iter().map(|c| 2.0 * f64::from(c.norm_sqr()));
        let once = [0, n_fft / 2].map(|k| f64::from(spectrum[k].norm_sqr()));
        (twice.sum::<f64>() - once.iter().sum::<f64>()) / n_fft as f64
    }

    #[test]
    fn hann_is_periodic() {
        let expected = [0.0, 0.146_446_6, 0.5, 0.853_553_4, 1.0];
        assert!(max_error(&hann(8)[..5], &expected) < 1e-7);
        assert!(max_error(&hann(8)[5..], &[0.853_553_4, 0.5, 0.146_446_6]) < 1e-7);
        assert!(hann(0).is_empty());
    }

    /// Compares with the definition of the transform, evaluated directly.
    #[test]
    fn forward_matches_the_definition() {
        for (window_len, n_fft) in [(16, 16), (15, 15), (10, 16), (1, 1)] {
            let x = white_noise(3, 1.0, 0.001);
            let window = hann(window_len);
            let mut plan = Stft::zero_padded(window_len, n_fft);
            // Twice, because the buffers are reused.
            plan.forward(&x[5..]);
            let spectrum = plan.forward(&x);
            assert_eq!(spectrum.len(), n_fft / 2 + 1);
            for (k, bin) in spectrum.iter().enumerate() {
                let direct: Complex<f32> = (0..window_len)
                    .map(|i| {
                        let angle = -std::f32::consts::TAU * (k * i) as f32 / n_fft as f32;
                        Complex::from_polar(x[i] * window[i], angle)
                    })
                    .sum();
                assert!((bin - direct).norm() < 1e-5, "{n_fft} {k}: {bin} {direct}");
            }
        }
    }

    #[test]
    fn round_trip_of_music_like_signals() {
        for x in [
            sine(440.2, 0.9, 0.5),
            HarmonicTone::new(110.0, &[0.4, 0.3, 0.2]).render(0.5),
            white_noise(1, 1.0, 0.5),
        ] {
            let spectra = stft(&x, 4096, 1024);
            assert_eq!(spectra.frames().len(), (x.len() - 4096) / 1024 + 1);
            let y = istft(&spectra);
            assert_eq!(y.len(), (spectra.frames().len() - 1) * 1024 + 4096);
            let inside = 1024..y.len() - 1024;
            let error = max_error(&x[inside.clone()], &y[inside]);
            assert!(error < 1e-5, "{error}");
        }
    }

    #[test]
    fn padding_covers_the_whole_signal() {
        let x = white_noise(2, 1.0, 0.05);
        let mut padded = vec![0.0; 256];
        padded.extend_from_slice(&x);
        padded.resize(padded.len() + 256, 0.0);
        let y = istft(&stft(&padded, 256, 64));
        assert!(max_error(&x, &y[256..256 + x.len()]) < 1e-5);
    }

    #[test]
    fn ends_fade_instead_of_blowing_up() {
        let mut spectra = stft(&white_noise(4, 1.0, 0.1), 1024, 256);
        // Keep a few bins only, as resynthesis does. Each frame then no longer
        // tapers to zero, which is what makes a plain division blow up.
        for frame in spectra.frames_mut() {
            frame[40..].fill(Complex::new(0.0, 0.0));
        }
        let y = istft(&spectra);
        assert_eq!(y[0], 0.0);
        let peak = |x: &[f32]| x.iter().fold(0.0_f32, |m, s| m.max(s.abs()));
        assert!(peak(&y[..64]) < 4.0, "{}", peak(&y[..64]));
        assert!(peak(&y) > 0.1);
    }

    #[test]
    fn imaginary_parts_of_the_outer_bins_are_ignored() {
        let mut spectra = stft(&white_noise(5, 1.0, 0.05), 256, 64);
        let expected = istft(&spectra);
        for frame in spectra.frames_mut() {
            frame[0].im = 3.0;
            frame[128].im = -2.0;
        }
        assert_eq!(istft(&spectra), expected);
    }

    #[test]
    fn describes_its_own_shape() {
        let spectra = stft(&[0.5; 100], 32, 10);
        assert_eq!(
            (spectra.n_fft(), spectra.hop(), spectra.bins()),
            (32, 10, 17)
        );
        assert_eq!(spectra.frames().len(), 7);
        assert!(spectra.frames().all(|frame| frame.len() == 17));
    }

    #[test]
    fn short_or_impossible_input_gives_nothing() {
        for (len, n_fft, hop) in [
            (0, 64, 16),
            (63, 64, 16),
            (64, 0, 16),
            (64, 64, 0),
            (0, 0, 0),
        ] {
            let spectra = stft(&vec![1.0; len], n_fft, hop);
            assert_eq!(spectra.frames().len(), 0, "{len} {n_fft} {hop}");
            assert!(istft(&spectra).is_empty());
        }
        assert_eq!(stft(&[1.0; 64], 64, 16).frames().len(), 1);
        assert!(Stft::new(64).forward(&[1.0; 63]).is_empty());
        assert!(Stft::new(0).forward(&[]).is_empty());
        assert!(Stft::new(0).forward(&[1.0]).is_empty());
        assert!(Stft::zero_padded(0, 8).forward(&[1.0]).is_empty());
        assert_eq!(Stft::zero_padded(99, 8).forward(&[1.0; 8]).len(), 5);
    }

    proptest! {
        #[test]
        fn inverse_undoes_forward(
            x in prop::collection::vec(-1.0f32..1.0, 0..2_000),
            n_fft in 8usize..300,
            divisor in 2usize..6,
        ) {
            let hop = n_fft / divisor;
            let y = istft(&stft(&x, n_fft, hop));
            if x.len() < n_fft {
                prop_assert!(y.is_empty());
            } else {
                prop_assert!(y.len() <= x.len() && y.len() + hop > x.len());
                let inside = n_fft / 4..y.len() - n_fft / 4;
                prop_assert!(max_error(&x[inside.clone()], &y[inside]) < 1e-5);
            }
        }

        #[test]
        fn energy_is_preserved(
            x in prop::collection::vec(-1.0f32..1.0, 2..1_000),
            padding in 0usize..100,
        ) {
            // Parseval's theorem. An even length has a bin at half the rate.
            let n_fft = (x.len() + padding).next_multiple_of(2);
            let windowed = x.iter().zip(hann(x.len())).map(|(x, w)| x * w);
            let expected = energy(windowed);
            let mut plan = Stft::zero_padded(x.len(), n_fft);
            let actual = spectral_energy(plan.forward(&x), n_fft);
            prop_assert!((actual - expected).abs() <= 1e-5 * expected + 1e-9);
        }
    }

    /// Ten minutes at the resolution step 15 uses, one frame at a time.
    #[test]
    #[ignore = "performance; run in release"]
    fn forward_is_fast() {
        let x = white_noise(1, 1.0, 1.0);
        let mut plan = Stft::new(4096);
        let started = std::time::Instant::now();
        let mut total = 0.0;
        for i in 0..25_800 {
            total += plan.forward(&x[i % 30_000..])[7].re;
        }
        let elapsed = started.elapsed();
        println!("25800 frames of 4096: {elapsed:?} ({total})");
        assert!(elapsed.as_millis() < 2_000);
    }
}
