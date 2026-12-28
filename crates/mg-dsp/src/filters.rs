//! Biquad filters and the scope trigger.

use std::f64::consts::{FRAC_1_SQRT_2, TAU};

/// The `q` that makes a low-pass or high-pass filter maximally flat.
pub const BUTTERWORTH_Q: f64 = FRAC_1_SQRT_2;

/// Periods of signal the trigger's filter hears before the first position that
/// is considered, so that its start-up error has died away.
const WARM_UP_PERIODS: f32 = 6.0;

/// How much signal to read, starting with the warm-up. The filter is half a period
/// late, so finding a crossing up to half a period after the wanted position takes
/// one more period. The rest allows for rounding.
const SEARCH_PERIODS: f32 = 7.5;

/// A second-order filter that keeps its state between calls, so a signal can be
/// fed in pieces. Processing does not allocate.
///
/// Frequencies are limited to just inside 0 Hz and half the sample rate, and
/// `q` to positive values, so every filter is stable.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Biquad {
    b: [f64; 3],
    a: [f64; 2],
    state: [f64; 2],
}

impl Biquad {
    /// Passes what is below `cutoff_hz`; falls by 12 dB per octave above it.
    /// The gain at the cutoff is `q`.
    pub fn low_pass(sr: u32, cutoff_hz: f64, q: f64) -> Self {
        Self::design(sr, cutoff_hz, q, |cos, _| {
            let b = (1.0 - cos) / 2.0;
            [b, 2.0 * b, b]
        })
    }

    /// Passes what is above `cutoff_hz`; falls by 12 dB per octave below it.
    /// The gain at the cutoff is `q`.
    pub fn high_pass(sr: u32, cutoff_hz: f64, q: f64) -> Self {
        Self::design(sr, cutoff_hz, q, |cos, _| {
            let b = (1.0 + cos) / 2.0;
            [b, -2.0 * b, b]
        })
    }

    /// Passes what is near `centre_hz`, with a gain of one there. The band
    /// between the −3 dB points is about `centre_hz / q` wide.
    pub fn band_pass(sr: u32, centre_hz: f64, q: f64) -> Self {
        Self::design(sr, centre_hz, q, |_, alpha| [alpha, 0.0, -alpha])
    }

    /// The well-known "Audio EQ Cookbook" designs by Robert Bristow-Johnson.
    /// They share their denominator; `numerator` gets cos ω and α.
    fn design(sr: u32, hz: f64, q: f64, numerator: impl Fn(f64, f64) -> [f64; 3]) -> Self {
        let omega = TAU * (hz / f64::from(sr.max(1))).clamp(1e-6, 0.499);
        let alpha = omega.sin() / (2.0 * q.max(1e-3));
        let a0 = 1.0 + alpha;
        Self {
            b: numerator(omega.cos(), alpha).map(|b| b / a0),
            a: [-2.0 * omega.cos() / a0, (1.0 - alpha) / a0],
            state: [0.0; 2],
        }
    }

    /// Filters one sample.
    pub fn process(&mut self, x: f32) -> f32 {
        self.step(f64::from(x)) as f32
    }

    /// Filters a block of samples in place.
    pub fn process_in_place(&mut self, samples: &mut [f32]) {
        for sample in samples {
            *sample = self.process(*sample);
        }
    }

    /// Forgets the past, as if newly created.
    pub fn reset(&mut self) {
        self.state = [0.0; 2];
    }

    fn step(&mut self, x: f64) -> f64 {
        let y = self.b[0] * x + self.state[0];
        self.state[0] = self.b[1] * x - self.a[0] * y + self.state[1];
        self.state[1] = self.b[2] * x - self.a[1] * y;
        y
    }
}

/// Finds where to start drawing a periodic wave so that it stands still.
///
/// Returns the position nearest to `around_frame` where the fundamental, whose
/// period is `period_frames` (sample rate ÷ frequency), rises through zero. The
/// other harmonics are filtered out first, and the filter's delay is taken
/// off, so for a pure tone this is the zero crossing of the tone itself.
///
/// Reads six periods before `around_frame` and one and a half after. Crossings in
/// the first half period of the signal and in about the last half period are not
/// found, because of the delay; the next or the previous one is returned instead.
/// Without a crossing (silence, or a period that is not at least two frames) this
/// is `around_frame`, limited to the last sample.
///
/// Almost exactly halfway between two crossings, rounding decides which one is
/// nearer. To follow a wave without jumping, ask for one period after the previous
/// result.
pub fn find_trigger(samples: &[f32], around_frame: usize, period_frames: f32) -> usize {
    let fallback = around_frame.min(samples.len().saturating_sub(1));
    if !(2.0..f32::MAX).contains(&period_frames) {
        return fallback;
    }
    // Two filters in a row at the fundamental itself: each delays it by exactly
    // a quarter of a period, and together they push the second harmonic down by
    // 19 dB relative to it.
    let filter = Biquad::low_pass(
        1_000_000,
        1_000_000.0 / f64::from(period_frames),
        BUTTERWORTH_Q,
    );
    let mut filters = [filter; 2];
    let delay = f64::from(period_frames) / 2.0;

    let warm_up = (WARM_UP_PERIODS * period_frames) as usize;
    let mut previous = 0.0_f64;
    samples
        .iter()
        .enumerate()
        .skip(fallback.saturating_sub(warm_up))
        .take((SEARCH_PERIODS * period_frames) as usize)
        .filter_map(|(frame, x)| {
            let y = filters.iter_mut().fold(f64::from(*x), |x, f| f.step(x));
            let before = std::mem::replace(&mut previous, y);
            (before.is_sign_negative() && y.is_sign_positive())
                .then_some(frame as f64 - y / (y - before) - delay)
        })
        .filter(|crossing| (0.0..samples.len() as f64).contains(crossing))
        .min_by(|a, b| {
            let distance = |crossing: &f64| (crossing - fallback as f64).abs();
            distance(a).total_cmp(&distance(b))
        })
        .map_or(fallback, |crossing| crossing.round() as usize)
}

#[cfg(test)]
mod tests {
    use mg_core::testsignal::{HarmonicTone, sine, white_noise};
    use proptest::prelude::*;

    use super::*;

    const SR: u32 = 44_100;

    /// Gain at `hz`, from the filter's response to a single impulse.
    fn gain(mut filter: Biquad, hz: f64) -> f64 {
        let (mut re, mut im) = (0.0, 0.0);
        for i in 0..20_000 {
            let y = f64::from(filter.process(if i == 0 { 1.0 } else { 0.0 }));
            let angle = TAU * hz * f64::from(i) / f64::from(SR);
            re += y * angle.cos();
            im += y * angle.sin();
        }
        re.hypot(im)
    }

    /// Gains must equal those of the analogue filters, whose frequency axis the
    /// design bends by a tangent.
    #[test]
    fn gains_match_the_analogue_filters() {
        for (centre, q) in [(1_000.0, BUTTERWORTH_Q), (1_000.0, 3.0), (8_000.0, 0.5)] {
            for hz in [
                0.0, 100.0, 500.0, 1_000.0, 2_000.0, 8_000.0, 15_000.0, 22_000.0,
            ] {
                let bend = |hz: f64| (TAU / 2.0 * hz / f64::from(SR)).tan();
                let s = bend(hz) / bend(centre);
                let bottom = (1.0 - s * s).hypot(s / q);
                for (filter, expected) in [
                    (Biquad::low_pass(SR, centre, q), 1.0 / bottom),
                    (Biquad::high_pass(SR, centre, q), s * s / bottom),
                    (Biquad::band_pass(SR, centre, q), s / q / bottom),
                ] {
                    let actual = gain(filter, hz);
                    assert!(
                        (actual - expected).abs() < 1e-4,
                        "{hz} {q}: {actual} {expected}"
                    );
                }
            }
        }
    }

    #[test]
    fn blocks_continue_and_reset_starts_over() {
        let x = white_noise(1, 1.0, 0.01);
        let mut filter = Biquad::low_pass(SR, 500.0, 1.0);
        let whole: Vec<f32> = x.iter().map(|x| filter.process(*x)).collect();
        filter.reset();
        assert_eq!(filter, Biquad::low_pass(SR, 500.0, 1.0));
        let mut pieces = x;
        let (first, second) = pieces.split_at_mut(100);
        filter.process_in_place(first);
        filter.process_in_place(second);
        assert_eq!(pieces, whole);
        assert_ne!(whole[100], 0.0);
    }

    #[test]
    fn extreme_settings_stay_stable() {
        for (sr, hz, q) in [
            (SR, 0.0, 1.0),
            (SR, -5.0, 1.0),
            (SR, 1e9, 1.0),
            (SR, 1_000.0, 0.0),
            (SR, 1_000.0, -1.0),
            (0, 1_000.0, 1.0),
        ] {
            for design in [Biquad::low_pass, Biquad::high_pass, Biquad::band_pass] {
                let mut x = white_noise(2, 1.0, 0.5);
                design(sr, hz, q).process_in_place(&mut x);
                assert!(x.iter().all(|y| y.abs() < 10.0), "{sr} {hz} {q}");
            }
        }
    }

    #[test]
    fn trigger_finds_the_crossing_of_a_sine() {
        for hz in [55.0, 110.0, 441.3, 2_000.0] {
            let x = sine(hz, 0.5, 1.0);
            let period = f64::from(SR) / hz;
            for around in (20_000..21_000).step_by(37) {
                let nearest = (around as f64 / period).round() * period;
                let found = find_trigger(&x, around, period as f32) as f64;
                // Halfway between two crossings either one is right.
                let halfway = ((around as f64 / period).fract() - 0.5).abs() < 0.01;
                let error = (found - nearest).abs();
                assert!(error < 0.6 || halfway, "{hz} {around}: {found} {nearest}");
            }
        }
    }

    #[test]
    fn trigger_moves_by_one_period_per_period() {
        // The second harmonic dominates, so the wave crosses zero more than once
        // per period.
        for amps in [&[0.5, 0.3, 0.2][..], &[0.1, 0.5, 0.3, 0.3]] {
            let x = HarmonicTone::new(110.0, amps).render(2.0);
            let period = 44_100.0 / 110.0;
            for start in [5_000.0, 5_100.0, 5_250.0] {
                let found: Vec<usize> = (0..100)
                    .map(|i| {
                        let around = start + f64::from(i) * period;
                        find_trigger(&x, around.round() as usize, period as f32)
                    })
                    .collect();
                for pair in found.windows(2) {
                    let step = (pair[1] - pair[0]) as f64;
                    assert!((step - period).abs() <= 1.0, "{start}: {pair:?}");
                }
            }
        }
    }

    #[test]
    fn trigger_works_near_both_ends() {
        let x = sine(110.0, 0.5, 0.1);
        let period = 44_100.0 / 110.0_f32;
        // Whole periods end at 0, 400.9, 801.8 ... 4409.
        assert!(find_trigger(&x, 850, period).abs_diff(802) <= 2);
        assert!(find_trigger(&x, 4_100, period).abs_diff(4_009) <= 1);
        assert!(find_trigger(&x, usize::MAX, period).abs_diff(4_009) <= 1);
    }

    #[test]
    fn trigger_without_a_crossing_stays_put() {
        assert_eq!(find_trigger(&[], 7, 100.0), 0);
        assert_eq!(find_trigger(&[0.0; 1_000], 500, 100.0), 500);
        assert_eq!(find_trigger(&[0.0; 1_000], 5_000, 100.0), 999);
        let x = sine(441.0, 0.5, 0.1);
        for period in [0.0, -100.0, 1.0, f32::NAN, f32::INFINITY] {
            assert_eq!(find_trigger(&x, 1_234, period), 1_234, "{period}");
        }
    }

    proptest! {
        #[test]
        fn trigger_stays_inside_the_signal(
            x in prop::collection::vec(-1.0f32..1.0, 1..2_000),
            around in 0usize..3_000,
            period in 0.0f32..3_000.0,
        ) {
            let found = find_trigger(&x, around, period);
            prop_assert!(found < x.len());
            prop_assert!(found.abs_diff(around.min(x.len() - 1)) as f32 <= SEARCH_PERIODS * period);
        }
    }

    #[test]
    #[ignore = "performance; run in release"]
    fn trigger_is_fast() {
        let x = sine(41.2, 0.5, 2.0);
        let started = std::time::Instant::now();
        let mut total = 0;
        for around in 10_000..11_000 {
            total += find_trigger(&x, around, 44_100.0 / 41.2);
        }
        let elapsed = started.elapsed();
        println!("1000 triggers at 41.2 Hz: {elapsed:?} ({total})");
        assert!(elapsed.as_millis() < 1_000);
    }
}
