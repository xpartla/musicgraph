//! Spectral peak picking: from a spectrum to frequencies, amplitudes and phases.

use std::f64::consts::{PI, TAU};

use mg_core::Partial;

use crate::stft::Complex;

/// The `max` strongest peaks of the spectrum of a full Hann-windowed frame, as
/// [`Stft::new`](crate::stft::Stft::new) and [`stft`](crate::stft::stft) make
/// them, strongest first.
///
/// See [`spectral_peaks_into`], which does the same without allocating.
pub fn spectral_peaks(
    spectrum: &[Complex<f32>],
    sr: u32,
    n_fft: usize,
    max: usize,
) -> Vec<Partial> {
    let mut out = Vec::new();
    spectral_peaks_into(spectrum, sr, n_fft, n_fft, max, &mut out);
    out
}

/// Replaces the contents of `out` with the `max` strongest peaks of a spectrum,
/// strongest first.
///
/// `window_len` is the length of the Hann window; it is less than `n_fft` when
/// the frame was zero-padded. A peak is a local maximum of the magnitude,
/// refined by parabolic interpolation on the log magnitude. A steady sine
/// `A·cos(2πft + φ)`, with `t = 0` at the first sample of the window, is
/// reported as `f`, `A` and `φ` in −π..π.
///
/// Peaks are only as good as they are separate: sines closer than about four
/// bins of `sr / window_len` disturb each other, as does one that close to 0 Hz
/// or to half the sample rate. With zero-padding the side lobes of the window,
/// from −31 dB down, show up as peaks of their own.
///
/// `out` ends up empty when the spectrum does not have `n_fft / 2 + 1` bins or
/// the window length is not in `1..=n_fft`.
pub fn spectral_peaks_into(
    spectrum: &[Complex<f32>],
    sr: u32,
    n_fft: usize,
    window_len: usize,
    max: usize,
    out: &mut Vec<Partial>,
) {
    out.clear();
    if spectrum.len() != n_fft / 2 + 1 || !(1..=n_fft).contains(&window_len) {
        return;
    }
    // Choose by magnitude first, holding the bin number in `freq_hz`, because
    // refining is much slower than comparing and noise is full of peaks.
    out.extend((1..).zip(spectrum.windows(3)).filter_map(|(bin, around)| {
        let [left, centre, right] = [0, 1, 2].map(|i| around[i].norm_sqr());
        (centre > left && centre >= right).then_some(Partial {
            freq_hz: bin as f32,
            amp: centre,
            phase: 0.0,
        })
    }));
    sort_strongest_first(out);
    out.truncate(max);

    let padding = window_len as f64 / n_fft as f64;
    for peak in out.iter_mut() {
        let bin = peak.freq_hz as usize;
        let centre = spectrum[bin];
        let offset = refine(
            [bin - 1, bin, bin + 1].map(|i| magnitude(spectrum[i])),
            padding,
        );
        let height = window_response(offset * padding) * window_len as f64 / 4.0;
        // The window is centred on `window_len / 2`, so its spectrum turns by
        // half a cycle per window bin.
        let phase = f64::from(centre.im).atan2(f64::from(centre.re)) - PI * offset * padding;
        *peak = Partial {
            freq_hz: ((bin as f64 + offset) * f64::from(sr) / n_fft as f64) as f32,
            amp: (magnitude(centre) / height) as f32,
            phase: (phase - TAU * (phase / TAU).round()) as f32,
        };
    }
    sort_strongest_first(out);
}

/// Of peaks with exactly the same height the lowest comes first, so that the order does
/// not depend on how many there are.
fn sort_strongest_first(peaks: &mut [Partial]) {
    peaks.sort_unstable_by(|a, b| {
        let by_height = b.amp.total_cmp(&a.amp);
        by_height.then(a.freq_hz.total_cmp(&b.freq_hz))
    });
}

fn magnitude(bin: Complex<f32>) -> f64 {
    f64::from(bin.re).hypot(f64::from(bin.im))
}

/// Magnitude of the Hann window's spectrum, relative to its top, `x` window
/// bins from the centre.
fn window_response(x: f64) -> f64 {
    let sinc = |x: f64| {
        if x == 0.0 {
            1.0
        } else {
            (PI * x).sin() / (PI * x)
        }
    };
    sinc(x) + 0.5 * (sinc(x - 1.0) + sinc(x + 1.0))
}

/// Top of the parabola through the logarithms of three neighbouring magnitudes,
/// in bins from the middle one, which must be the largest.
fn parabola_top([left, centre, right]: [f64; 3]) -> f64 {
    // A neighbour of zero would have an infinite logarithm.
    let [l, r] = [left, right].map(|x| (x / centre).max(1e-6).ln());
    0.5 * (l - r) / (l + r)
}

/// Distance from the middle of three bins to the true peak, in bins.
///
/// The main lobe is not quite a parabola, which puts the top up to 0.02 bins
/// away from the sine that caused it. The shape of the lobe is known, so look
/// for the offset whose own parabola has its top where the measured one has.
fn refine(magnitudes: [f64; 3], padding: f64) -> f64 {
    let measured = parabola_top(magnitudes);
    let mut offset = measured;
    for _ in 0..3 {
        let predicted = [-1.0, 0.0, 1.0].map(|bin| window_response((bin - offset) * padding));
        offset = (offset + measured - parabola_top(predicted)).clamp(-0.5, 0.5);
    }
    offset
}

#[cfg(test)]
mod tests {
    use mg_core::testsignal::{sine, white_noise};
    use proptest::prelude::*;

    use super::*;
    use crate::stft::{Stft, hann};

    const SR: u32 = 44_100;

    fn cosine(freq: f64, amp: f64, phase: f64, len: usize) -> Vec<f32> {
        (0..len)
            .map(|i| (amp * (TAU * freq * i as f64 / f64::from(SR) + phase).cos()) as f32)
            .collect()
    }

    fn peaks_of(x: &[f32], window_len: usize, n_fft: usize, max: usize) -> Vec<Partial> {
        let mut out = vec![];
        let mut plan = Stft::zero_padded(window_len, n_fft);
        spectral_peaks_into(plan.forward(x), SR, n_fft, window_len, max, &mut out);
        out
    }

    fn phase_error(a: f64, b: f64) -> f64 {
        let turns = (a - b) / TAU;
        TAU * (turns - turns.round()).abs()
    }

    #[test]
    fn one_sine_is_measured_precisely() {
        let x = sine(440.2, 0.5, 0.1);
        let peaks = spectral_peaks(Stft::new(4096).forward(&x), SR, 4096, 1);
        assert_eq!(peaks.len(), 1);
        assert!((peaks[0].freq_hz - 440.2).abs() < 0.05, "{peaks:?}");
        assert!((peaks[0].amp - 0.5).abs() < 0.005, "{peaks:?}");
        // A sine is a cosine a quarter turn late.
        assert!(
            (f64::from(peaks[0].phase) + PI / 2.0).abs() < 0.01,
            "{peaks:?}"
        );
    }

    #[test]
    fn two_sines_give_exactly_two_peaks() {
        let high = sine(660.0, 0.25, 0.1);
        let x: Vec<f32> = sine(440.0, 0.5, 0.1)
            .iter()
            .zip(high)
            .map(|(a, b)| a + b)
            .collect();
        let mut peaks = spectral_peaks(Stft::new(4096).forward(&x), SR, 4096, 100);
        peaks.retain(|p| p.amp > 0.01);
        let found: Vec<f32> = peaks.iter().map(|p| p.freq_hz.round()).collect();
        assert_eq!(found, [440.0, 660.0]);
        assert!((peaks[1].amp - 0.25).abs() < 0.0025);
    }

    #[test]
    fn keeps_the_strongest_in_order() {
        let mut x = vec![0.0; 4096];
        for (freq, amp) in [(500.0, 0.1), (1_000.0, 0.4), (2_000.0, 0.2), (4_000.0, 0.3)] {
            for (sum, s) in x.iter_mut().zip(cosine(freq, amp, 0.0, 4096)) {
                *sum += s;
            }
        }
        let found = |max| -> Vec<f32> {
            let peaks = peaks_of(&x, 4096, 4096, max);
            peaks.iter().map(|p| p.freq_hz.round()).collect()
        };
        assert_eq!(found(3), [1_000.0, 4_000.0, 2_000.0]);
        assert_eq!(found(1), [1_000.0]);
        assert!(found(0).is_empty());
    }

    #[test]
    fn order_follows_the_refined_amplitude() {
        // Bins 100.5 and 300: the first is stronger but reads 1.4 dB low.
        let bin = f64::from(SR) / 4096.0;
        let quiet = cosine(300.0 * bin, 0.45, 0.0, 4096);
        let loud = cosine(100.5 * bin, 0.5, 0.0, 4096);
        let x: Vec<f32> = loud.iter().zip(quiet).map(|(a, b)| a + b).collect();
        let peaks = peaks_of(&x, 4096, 4096, 2);
        assert!((peaks[0].amp - 0.5).abs() < 1e-3, "{peaks:?}");
        assert!((peaks[1].amp - 0.45).abs() < 1e-3, "{peaks:?}");
    }

    /// However many are asked for, the same ones come first.
    #[test]
    fn peaks_of_the_same_height_are_in_order_of_frequency() {
        // A peak in every fourth bin, with one of three heights.
        let mut spectrum = vec![Complex::default(); 1_025];
        for i in 1..256 {
            spectrum[4 * i].re = [1.0, 3.0, 2.0, 2.0, 1.0][i * i % 5];
        }
        let all = spectral_peaks(&spectrum, SR, 2_048, usize::MAX);
        assert_eq!(all.len(), 255);
        let is_before =
            |a: &Partial, b: &Partial| a.amp > b.amp || (a.amp == b.amp && a.freq_hz < b.freq_hz);
        assert!(all.is_sorted_by(is_before), "{all:?}");
        for max in [1, 10, 60, 150] {
            assert_eq!(spectral_peaks(&spectrum, SR, 2_048, max), all[..max]);
        }
    }

    #[test]
    fn window_response_matches_the_window() {
        for x in [0.0, 0.3, 0.5, 1.0, 1.4, 2.0, 2.5] {
            let direct: Complex<f64> = (0u32..)
                .zip(hann(1024))
                .map(|(i, w)| Complex::from_polar(f64::from(w), TAU * x * f64::from(i) / 1024.0))
                .sum();
            assert!(
                (window_response(x).abs() - direct.norm() / 512.0).abs() < 1e-5,
                "{x}"
            );
            assert_eq!(window_response(-x), window_response(x));
        }
    }

    #[test]
    fn flat_tops_count_once_and_zeros_are_harmless() {
        let spectrum = |mags: &[f32]| -> Vec<Complex<f32>> {
            mags.iter().map(|m| Complex::new(*m, 0.0)).collect()
        };
        let bins = |mags: &[f32]| -> Vec<Partial> { spectral_peaks(&spectrum(mags), 8, 8, 9) };
        let flat = bins(&[0.0, 1.0, 1.0, 0.5, 0.0]);
        assert_eq!(flat.len(), 1);
        assert!((flat[0].freq_hz - 1.5).abs() < 0.01, "{flat:?}");
        let lone = bins(&[0.0, 0.0, 1.0, 0.0, 0.0]);
        assert_eq!(lone.len(), 1);
        assert_eq!((lone[0].freq_hz, lone[0].amp), (2.0, 0.5));
        // The outermost bins have no neighbour to compare with.
        assert!(bins(&[1.0, 0.5, 0.2, 0.5, 1.0]).is_empty());
    }

    #[test]
    fn nothing_to_find() {
        assert!(peaks_of(&[0.0; 512], 512, 512, 8).is_empty());
        assert!(peaks_of(&[f32::NAN; 512], 512, 512, 8).is_empty());
        assert!(spectral_peaks(&[], SR, 512, 8).is_empty());
        assert!(spectral_peaks(&[], SR, 0, 8).is_empty());

        let x = cosine(5_000.0, 1.0, 0.0, 64);
        let mut plan = Stft::new(64);
        let spectrum = plan.forward(&x);
        assert!(!spectral_peaks(spectrum, SR, 64, 8).is_empty());
        assert!(spectral_peaks(&spectrum[..32], SR, 64, 8).is_empty());
        for window_len in [0, 65] {
            let mut out = vec![Partial {
                freq_hz: 1.0,
                amp: 1.0,
                phase: 0.0,
            }];
            spectral_peaks_into(spectrum, SR, 64, window_len, 8, &mut out);
            assert!(out.is_empty(), "{window_len}");
        }
    }

    proptest! {
        #[test]
        fn any_sine_is_recovered(
            freq in 100.0f64..20_000.0,
            amp in 0.01f64..1.0,
            phase in -PI..PI,
            window_len in 2_000usize..4_096,
            padded in any::<bool>(),
        ) {
            let n_fft = if padded { 8_192 } else { window_len };
            let peaks = peaks_of(&cosine(freq, amp, phase, window_len), window_len, n_fft, 1);
            prop_assert_eq!(peaks.len(), 1);
            prop_assert!((f64::from(peaks[0].freq_hz) - freq).abs() < 0.05, "{:?}", peaks);
            prop_assert!((f64::from(peaks[0].amp) / amp - 1.0).abs() < 0.002, "{:?}", peaks);
            prop_assert!(phase_error(f64::from(peaks[0].phase), phase) < 0.01, "{:?}", peaks);
            prop_assert!(f64::from(peaks[0].phase).abs() <= PI + 1e-6);
        }

        #[test]
        fn any_signal_gives_sane_peaks(
            x in prop::collection::vec(-1.0f32..1.0, 1..600),
            max in 0usize..20,
        ) {
            let peaks = peaks_of(&x, x.len(), x.len(), max);
            prop_assert!(peaks.len() <= max);
            prop_assert!(peaks.iter().all(|p| (0.0..=22_050.0).contains(&p.freq_hz)));
            prop_assert!(peaks.iter().all(|p| p.amp.is_finite() && p.phase.is_finite()));
            prop_assert!(peaks.is_sorted_by(|a, b| a.amp >= b.amp));
        }
    }

    #[test]
    #[ignore = "performance; run in release"]
    fn picking_is_fast() {
        let mut plan = Stft::new(4096);
        let spectrum = plan.forward(&white_noise(1, 1.0, 0.1)).to_vec();
        let mut out = Vec::new();
        let started = std::time::Instant::now();
        for _ in 0..1_000 {
            spectral_peaks_into(&spectrum, SR, 4096, 4096, 64, &mut out);
        }
        let elapsed = started.elapsed();
        println!("64 peaks of 4096-point noise, 1000 times: {elapsed:?}");
        assert_eq!(out.len(), 64);
        assert!(elapsed.as_millis() < 1_000);
    }
}
