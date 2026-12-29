//! Multi-resolution min/max envelopes and levels.

use mg_core::Seconds;

/// Samples per block at the finest level.
const BASE_BLOCK: usize = 256;

/// Blocks of one level that make up a block of the next.
const FAN_OUT: usize = 4;

/// Tolerance, in blocks, for column edges meant to lie exactly on a block edge.
const EDGE_TOLERANCE: f64 = 1e-6;

/// The lowest and highest sample of a stretch of signal. "Lowest above highest"
/// stands for a stretch without samples.
type Range = (f32, f32);

const NO_SAMPLES: Range = (f32::INFINITY, f32::NEG_INFINITY);

fn join(a: Range, b: Range) -> Range {
    // `min` and `max` skip NaN samples.
    (a.0.min(b.0), a.1.max(b.1))
}

/// Sum of the squares of a stretch of signal. NaN samples count as silence.
///
/// Four sums side by side let the compiler use vector instructions, which it may
/// not do for a single one.
fn energy(samples: &[f32]) -> f64 {
    let square = |x: f32| {
        if x.is_nan() {
            0.0
        } else {
            f64::from(x).powi(2)
        }
    };
    let (fours, rest) = samples.as_chunks::<4>();
    let mut sums = [0.0; 4];
    for four in fours {
        for (sum, &x) in sums.iter_mut().zip(four) {
            *sum += square(x);
        }
    }
    sums.iter().sum::<f64>() + rest.iter().map(|&x| square(x)).sum::<f64>()
}

/// Minimum, maximum and energy of a signal per block, at several resolutions, so
/// that a whole song can be drawn at any width without reading its samples again.
///
/// The finest blocks hold 256 samples (5.8 ms), and each level is four times
/// coarser. Memory use is about 2 % of a mono signal's.
#[derive(Debug, Clone, PartialEq)]
pub struct EnvelopePyramid {
    sample_rate: f64,
    channels: usize,
    frames: usize,
    levels: Vec<Vec<Range>>,
    /// Sum of the squares of the samples in each block of `levels`.
    energies: Vec<Vec<f64>>,
}

impl EnvelopePyramid {
    /// Reads a mono signal once.
    pub fn new(mono: &[f32], sr: u32) -> Self {
        Self::from_interleaved(mono, 1, sr)
    }

    /// Reads an interleaved signal once and keeps the lowest and highest sample
    /// of any channel, so channels cannot cancel each other as they do in a mono
    /// mix. Without channels the signal is empty.
    pub fn from_interleaved(samples: &[f32], channels: u16, sr: u32) -> Self {
        let channels = usize::from(channels);
        let frames = samples.len().checked_div(channels).unwrap_or(0);
        // At least one, because `chunks` does not accept zero.
        let block = BASE_BLOCK * channels.max(1);
        let (level, energy) = samples[..frames * channels]
            .chunks(block)
            .map(|block| {
                let range = block.iter().fold(NO_SAMPLES, |r, &x| join(r, (x, x)));
                (range, energy(block))
            })
            .unzip();
        Self {
            sample_rate: f64::from(sr),
            channels,
            frames,
            levels: coarser_levels(level, |blocks| {
                blocks.iter().copied().fold(NO_SAMPLES, join)
            }),
            energies: coarser_levels(energy, |blocks| blocks.iter().sum()),
        }
    }

    /// Minimum and maximum in each of `columns` equal parts of `t0..t1`.
    ///
    /// Each column is widened to the 256-sample blocks it touches, so a peak is
    /// never missed, and at most drawn 5.8 ms early or late. Columns outside the
    /// signal are `(0.0, 0.0)`.
    ///
    /// Empty when the signal is empty, `columns` is zero, or `t0..t1` is empty,
    /// reversed or not finite.
    pub fn query(&self, t0: Seconds, t1: Seconds, columns: usize) -> Vec<(f32, f32)> {
        let mut out = Vec::new();
        self.query_into(t0, t1, columns, &mut out);
        out
    }

    /// The same as [`query`](Self::query), replacing the contents of `out`, so
    /// that drawing every frame need not allocate.
    pub fn query_into(&self, t0: Seconds, t1: Seconds, columns: usize, out: &mut Vec<(f32, f32)>) {
        self.columns_into(t0, t1, columns, out, |first, end| {
            match fold_blocks(&self.levels, first, end, NO_SAMPLES, join) {
                (lo, hi) if lo <= hi => (lo, hi),
                _ => (0.0, 0.0),
            }
        });
    }

    /// Average loudness (root mean square) in each of the columns that
    /// [`query`](Self::query) gives for the same arguments, over the same blocks.
    /// It is never larger than the larger side of the peaks there.
    ///
    /// With several channels it is the mean over all samples of all channels, so
    /// channels cannot cancel each other. Columns outside the signal are 0.
    pub fn query_rms(&self, t0: Seconds, t1: Seconds, columns: usize) -> Vec<f32> {
        let mut out = Vec::new();
        self.query_rms_into(t0, t1, columns, &mut out);
        out
    }

    /// The same as [`query_rms`](Self::query_rms), replacing the contents of `out`.
    pub fn query_rms_into(&self, t0: Seconds, t1: Seconds, columns: usize, out: &mut Vec<f32>) {
        self.columns_into(t0, t1, columns, out, |first, end| {
            let energy = fold_blocks(&self.energies, first, end, 0.0, |a, b| a + b);
            // The last block can be shorter than the others.
            let frames = (end * BASE_BLOCK)
                .min(self.frames)
                .saturating_sub(first * BASE_BLOCK);
            (energy / (frames * self.channels).max(1) as f64).sqrt() as f32
        });
    }

    /// Replaces the contents of `out` by the value of each column, computed from
    /// the base blocks it touches, `first..end`. That range is empty or reversed
    /// for a column outside the signal.
    fn columns_into<T>(
        &self,
        t0: Seconds,
        t1: Seconds,
        columns: usize,
        out: &mut Vec<T>,
        value: impl Fn(usize, usize) -> T,
    ) {
        out.clear();
        let blocks = self.levels[0].len();
        let length = t1 - t0;
        // Also false when either end is NaN or infinite.
        if blocks == 0 || !(f64::MIN_POSITIVE..=f64::MAX).contains(&length) {
            return;
        }
        let blocks_per_second = self.sample_rate / BASE_BLOCK as f64;
        let edge =
            |column: usize| (t0 + length * (column as f64 / columns as f64)) * blocks_per_second;
        out.extend((0..columns).map(|column| {
            // Casts turn negative numbers into zero.
            let first = (edge(column) + EDGE_TOLERANCE).floor() as usize;
            let end = (edge(column + 1) - EDGE_TOLERANCE).ceil() as usize;
            value(first.min(blocks), end.min(blocks))
        }));
    }
}

/// Adds coarser levels to the finest one, until a single block is left.
fn coarser_levels<T>(mut level: Vec<T>, merge: impl Fn(&[T]) -> T) -> Vec<Vec<T>> {
    let mut levels = Vec::new();
    while level.len() > 1 {
        let coarser = level.chunks(FAN_OUT).map(&merge).collect();
        levels.push(std::mem::replace(&mut level, coarser));
    }
    levels.push(level);
    levels
}

/// Merges the base blocks `first..end` into `start`, taking as many as possible
/// from coarse levels: at each level only the blocks that do not fill a whole
/// block of the next one are read.
fn fold_blocks<T: Copy>(
    levels: &[Vec<T>],
    mut first: usize,
    mut end: usize,
    start: T,
    merge: impl Fn(T, T) -> T,
) -> T {
    let mut merged = start;
    for level in levels {
        while first < end && !first.is_multiple_of(FAN_OUT) {
            merged = merge(merged, level[first]);
            first += 1;
        }
        while first < end && !end.is_multiple_of(FAN_OUT) {
            end -= 1;
            merged = merge(merged, level[end]);
        }
        first /= FAN_OUT;
        end /= FAN_OUT;
    }
    merged
}

/// Root mean square level in dB, where a constant 1.0 is 0 dB and a full-scale
/// sine is −3 dB. Minus infinity for silence and for no samples.
pub fn rms_db(samples: &[f32]) -> f32 {
    let sum: f64 = samples.iter().map(|x| f64::from(*x).powi(2)).sum();
    (10.0 * (sum / samples.len().max(1) as f64).log10()) as f32
}

#[cfg(test)]
mod tests {
    use mg_core::testsignal::{sine, white_noise};
    use proptest::prelude::*;

    use super::*;

    /// Reads the samples of every block that overlaps the column by more than the
    /// tolerance that `query` allows for rounding.
    fn brute_force(x: &[f32], sr: u32, t0: f64, t1: f64, columns: usize) -> Vec<Range> {
        let edge = |c: usize| (t0 + (t1 - t0) * c as f64 / columns as f64) * f64::from(sr);
        let tolerance = EDGE_TOLERANCE * BASE_BLOCK as f64;
        (0..columns)
            .map(|c| {
                let (from, to) = (edge(c), edge(c + 1));
                let mut found: Option<Range> = None;
                for (i, &s) in x.iter().enumerate() {
                    let block = (i / 256 * 256) as f64;
                    if block < to - tolerance && block + 256.0 > from + tolerance {
                        let (lo, hi) = found.unwrap_or((s, s));
                        found = Some((lo.min(s), hi.max(s)));
                    }
                }
                found.unwrap_or((0.0, 0.0))
            })
            .collect()
    }

    /// Root mean square of the samples of every block that `brute_force` reads.
    fn brute_force_rms(
        x: &[f32],
        channels: usize,
        sr: u32,
        t0: f64,
        t1: f64,
        columns: usize,
    ) -> Vec<f64> {
        let edge = |c: usize| (t0 + (t1 - t0) * c as f64 / columns as f64) * f64::from(sr);
        let tolerance = EDGE_TOLERANCE * BASE_BLOCK as f64;
        (0..columns)
            .map(|c| {
                let (from, to) = (edge(c), edge(c + 1));
                let (mut sum, mut count) = (0.0, 0);
                for (i, &s) in x.iter().enumerate() {
                    let block = (i / channels / 256 * 256) as f64;
                    if block < to - tolerance && block + 256.0 > from + tolerance {
                        sum += f64::from(s) * f64::from(s);
                        count += 1;
                    }
                }
                if count == 0 {
                    0.0
                } else {
                    (sum / f64::from(count)).sqrt()
                }
            })
            .collect()
    }

    #[test]
    fn rms_is_the_mean_over_all_samples_of_all_channels() {
        // Both channels alone have an RMS of 0.3 and 0.4, and their mono mix 0.05.
        let samples: Vec<f32> = (0..1_000).flat_map(|_| [0.3, -0.4]).collect();
        let pyramid = EnvelopePyramid::from_interleaved(&samples, 2, 1_000);
        for rms in pyramid.query_rms(0.0, 1.0, 7) {
            assert!((rms - 0.125_f32.sqrt()).abs() < 1e-6, "{rms}");
        }
    }

    #[test]
    fn a_short_last_block_counts_by_its_own_length() {
        // One full block of silence and four samples of 0.5.
        let samples = [vec![0.0; 256], vec![0.5; 4]].concat();
        let pyramid = EnvelopePyramid::new(&samples, 256);
        assert_eq!(pyramid.query_rms(1.0, 2.0, 1), [0.5]);
        let both = pyramid.query_rms(0.0, 2.0, 1)[0];
        assert!((both - (1.0_f32 / 260.0).sqrt()).abs() < 1e-7, "{both}");
    }

    #[test]
    fn rms_columns_match_those_of_the_peaks_at_the_edges() {
        let pyramid = EnvelopePyramid::new(&[0.25; 1_024], 1_024);
        assert_eq!(pyramid.query_rms(-1.0, 3.0, 4), [0.0, 0.25, 0.0, 0.0]);
        assert!(pyramid.query_rms(0.5, 0.5, 4).is_empty());
        assert!(pyramid.query_rms(0.0, 1.0, 0).is_empty());
        let nothing = EnvelopePyramid::from_interleaved(&[0.5], 0, 44_100);
        assert!(nothing.query_rms(0.0, 1.0, 4).is_empty());
        // Whatever was in the output is replaced.
        let mut out = vec![9.0; 3];
        pyramid.query_rms_into(0.0, 1.0, 2, &mut out);
        assert_eq!(out, [0.25, 0.25]);
    }

    #[test]
    fn nan_samples_count_as_silence_for_the_rms() {
        let mut x = vec![f32::NAN; 256];
        // One in a group of four and one after the last group.
        x[3] = 0.8;
        assert_eq!(EnvelopePyramid::new(&x, 256).query_rms(0.0, 1.0, 1), [0.05]);
        let odd = [f32::NAN, 0.0, 0.0, 0.0, f32::NAN, 1.0];
        let rms = EnvelopePyramid::new(&odd, 256).query_rms(0.0, 1.0, 1)[0];
        assert!((rms - (1.0_f32 / 6.0).sqrt()).abs() < 1e-7, "{rms}");
    }

    #[test]
    fn levels_shrink_by_four_down_to_one_block() {
        let sizes = |samples: usize| -> Vec<usize> {
            let pyramid = EnvelopePyramid::new(&vec![0.5; samples], 44_100);
            pyramid.levels.iter().map(Vec::len).collect()
        };
        assert_eq!(sizes(256 * 64), [64, 16, 4, 1]);
        assert_eq!(sizes(256 * 64 + 1), [65, 17, 5, 2, 1]);
        assert_eq!(sizes(257), [2, 1]);
        assert_eq!(sizes(256), [1]);
        assert_eq!(sizes(0), [0]);
    }

    #[test]
    fn columns_on_block_edges_are_exact() {
        // 256 samples at 44.1 kHz is not a round number of seconds, so the edges
        // only fall on blocks up to rounding.
        let x = white_noise(1, 1.0, 1.0);
        let pyramid = EnvelopePyramid::new(&x, 44_100);
        for (first, blocks, columns) in [(0, 160, 160), (3, 160, 32), (7, 99, 9), (100, 7, 1)] {
            let t = |block: usize| (block * 256) as f64 / 44_100.0;
            let expected: Vec<Range> = x[first * 256..(first + blocks) * 256]
                .chunks(blocks / columns * 256)
                .map(|part| {
                    let lo = part.iter().copied().fold(f32::INFINITY, f32::min);
                    (lo, part.iter().copied().fold(f32::NEG_INFINITY, f32::max))
                })
                .collect();
            assert_eq!(
                pyramid.query(t(first), t(first + blocks), columns),
                expected
            );
        }
    }

    #[test]
    fn interleaved_channels_are_joined_and_not_averaged() {
        let channels = [1, 2, 3].map(|seed| white_noise(seed, 0.5, 0.1));
        // Two samples of an incomplete frame at the end are ignored.
        let samples: Vec<f32> = (0..channels[0].len())
            .flat_map(|i| channels.each_ref().map(|c| c[i]))
            .chain([9.0, -9.0])
            .collect();
        let pyramid = EnvelopePyramid::from_interleaved(&samples, 3, 44_100);
        let alone = channels.map(|c| EnvelopePyramid::new(&c, 44_100).query(0.0, 0.1, 9));
        let expected: Vec<Range> = (0..9)
            .map(|i| alone.iter().map(|c| c[i]).fold(NO_SAMPLES, join))
            .collect();
        assert_eq!(pyramid.query(0.0, 0.1, 9), expected);
    }

    #[test]
    fn interleaved_signals_without_a_whole_frame_are_empty() {
        for (samples, channels) in [(&[0.5][..], 0), (&[0.5][..], 2), (&[][..], 2)] {
            let pyramid = EnvelopePyramid::from_interleaved(samples, channels, 44_100);
            assert!(pyramid.query(0.0, 1.0, 5).is_empty(), "{channels}");
        }
    }

    #[test]
    fn columns_outside_the_signal_are_silent() {
        let pyramid = EnvelopePyramid::new(&[0.25; 1_024], 1_024);
        let (none, some) = ((0.0, 0.0), (0.25, 0.25));
        assert_eq!(pyramid.query(-1.0, 3.0, 4), [none, some, none, none]);
        assert_eq!(pyramid.query(-9.0, -8.0, 2), [none, none]);
    }

    #[test]
    fn a_window_shorter_than_a_block_still_shows_it() {
        let pyramid = EnvelopePyramid::new(&[-0.5; 1_000], 44_100);
        assert_eq!(pyramid.query(0.001, 0.002, 3), [(-0.5, -0.5); 3]);
    }

    #[test]
    fn impossible_queries_give_nothing() {
        let pyramid = EnvelopePyramid::new(&[0.5; 1_000], 1_000);
        let mut out = vec![(1.0, 1.0)];
        for (t0, t1) in [
            (0.5, 0.5),
            (0.8, 0.2),
            (f64::NAN, 1.0),
            (0.0, f64::NAN),
            (0.0, f64::INFINITY),
            (f64::NEG_INFINITY, 1.0),
        ] {
            pyramid.query_into(t0, t1, 5, &mut out);
            assert!(out.is_empty(), "{t0} {t1}");
        }
        assert!(pyramid.query(0.0, 1.0, 0).is_empty());
        assert!(
            EnvelopePyramid::new(&[], 44_100)
                .query(0.0, 1.0, 5)
                .is_empty()
        );
        // No sample rate, no time scale, but no panic either.
        assert_eq!(
            EnvelopePyramid::new(&[0.5], 0).query(0.0, 1.0, 1),
            [(0.0, 0.0)]
        );
    }

    #[test]
    fn nan_samples_are_skipped() {
        let mut x = vec![f32::NAN; 512];
        x[3] = 0.5;
        x[4] = -0.5;
        let pyramid = EnvelopePyramid::new(&x, 512);
        assert_eq!(pyramid.query(0.0, 1.0, 2), [(-0.5, 0.5), (0.0, 0.0)]);
    }

    #[test]
    fn rms_levels() {
        assert_eq!(rms_db(&[1.0, -1.0]), 0.0);
        assert!((rms_db(&[0.1; 50]) + 20.0).abs() < 1e-4);
        assert!((rms_db(&sine(441.0, 1.0, 1.0)) + 3.0103).abs() < 1e-3);
        assert_eq!(rms_db(&[0.0; 10]), f32::NEG_INFINITY);
        assert_eq!(rms_db(&[]), f32::NEG_INFINITY);
    }

    /// Column 5 starts 0.0005 samples before a block edge: too far to be rounding,
    /// so the column includes the block that ends there.
    #[test]
    fn a_column_starting_just_before_a_block_edge_includes_that_block() {
        let mut x = white_noise(1_412_538_821_697_841_092, 1.0, 1.4);
        x.truncate(22_529);
        let (t0, t1) = (0.4762557023227553, 0.4762557023227553 + 0.29887324894104156);
        let columns = EnvelopePyramid::new(&x, 44_100).query(t0, t1, 37);
        // That block is the last one and holds a single sample.
        assert_eq!(columns[5], (x[22_528], x[22_528]));
        assert_eq!(columns[6], (0.0, 0.0));
        assert_eq!(columns, brute_force(&x, 44_100, t0, t1, 37));
    }

    proptest! {
        #[test]
        fn query_equals_brute_force(
            seed in any::<u64>(),
            len in 1usize..60_000,
            t0 in -0.2f64..1.0,
            length in 0.0001f64..1.5,
            columns in 1usize..40,
        ) {
            let mut x = white_noise(seed, 1.0, 1.4);
            x.truncate(len);
            let pyramid = EnvelopePyramid::new(&x, 44_100);
            prop_assert_eq!(
                pyramid.query(t0, t0 + length, columns),
                brute_force(&x, 44_100, t0, t0 + length, columns)
            );
        }
    }

    proptest! {
        #[test]
        fn rms_equals_brute_force_and_never_exceeds_the_peaks(
            seed in any::<u64>(),
            len in 1usize..60_000,
            channels in 1u16..4,
            constant in any::<bool>(),
            t0 in -0.2f64..1.0,
            length in 0.0001f64..1.5,
            columns in 1usize..40,
        ) {
            let mut x = white_noise(seed, 1.0, 1.4);
            x.truncate(len);
            if constant {
                // The hardest case for the comparison with the peaks.
                let value = x[0];
                x.fill(value);
            }
            let pyramid = EnvelopePyramid::from_interleaved(&x, channels, 44_100);
            let channels = usize::from(channels);
            let rms = pyramid.query_rms(t0, t0 + length, columns);
            let whole = &x[..x.len() / channels * channels];
            if whole.is_empty() {
                prop_assert!(rms.is_empty());
                return Ok(());
            }
            let expected = brute_force_rms(whole, channels, 44_100, t0, t0 + length, columns);
            prop_assert_eq!(rms.len(), expected.len());
            let peaks = pyramid.query(t0, t0 + length, columns);
            for ((rms, expected), (low, high)) in rms.into_iter().zip(expected).zip(peaks) {
                prop_assert!((f64::from(rms) - expected).abs() < 1e-6, "{} {}", rms, expected);
                prop_assert!(rms <= high.max(-low), "{} {} {}", rms, low, high);
            }
        }
    }

    #[test]
    #[ignore = "performance; run in release"]
    fn ten_minutes_build_in_under_200_ms() {
        let x = white_noise(1, 1.0, 600.0);
        let started = std::time::Instant::now();
        let pyramid = EnvelopePyramid::new(&x, 44_100);
        let build = started.elapsed();
        let started = std::time::Instant::now();
        let columns = pyramid.query(0.0, 600.0, 400);
        println!("build {build:?}, query {:?}", started.elapsed());
        assert_eq!(columns.len(), 400);
        assert!(build.as_millis() < 200, "{build:?}");
    }

    /// Decodes an MP3 to mono, with its sample rate.
    fn decode(path: &std::path::Path) -> (Vec<f32>, u32) {
        use symphonia::core::formats::{TrackType, probe::Hint};

        let file = Box::new(std::fs::File::open(path).unwrap());
        let stream = symphonia::core::io::MediaSourceStream::new(file, Default::default());
        let mut format = symphonia::default::get_probe()
            .probe(&Hint::new(), stream, Default::default(), Default::default())
            .unwrap();
        let track = format.default_track(TrackType::Audio).unwrap();
        let params = track.codec_params.as_ref().unwrap().audio().unwrap();
        let mut decoder = symphonia::default::get_codecs()
            .make_audio_decoder(params, &Default::default())
            .unwrap();
        let track_id = track.id;
        let (mut mono, mut rate, mut packet_samples) = (Vec::new(), 0, Vec::<f32>::new());
        while let Some(packet) = format.next_packet().unwrap() {
            if packet.track_id != track_id {
                continue;
            }
            let audio = decoder.decode(&packet).unwrap();
            rate = audio.spec().rate();
            let channels = audio.spec().channels().count();
            packet_samples.resize(audio.samples_interleaved(), 0.0);
            audio.copy_to_slice_interleaved(&mut packet_samples);
            mono.extend(
                packet_samples
                    .chunks_exact(channels)
                    .map(|frame| frame.iter().sum::<f32>() / channels as f32),
            );
        }
        (mono, rate)
    }

    #[test]
    #[ignore = "needs MUSICGRAPH_ASSETS"]
    fn real_envelopes_are_finite_and_not_flat() {
        let files = mg_core::testing::real_recordings();
        assert!(!files.is_empty(), "no recordings");
        for file in files {
            let (mono, rate) = decode(&file);
            let seconds = mono.len() as f64 / f64::from(rate);
            let pyramid = EnvelopePyramid::new(&mono, rate);
            let columns = pyramid.query(0.0, seconds, 200);
            assert_eq!(columns.len(), 200);
            assert!(
                columns
                    .iter()
                    .all(|(lo, hi)| lo.is_finite() && hi.is_finite())
            );
            assert!(
                columns
                    .iter()
                    .all(|(lo, hi)| lo <= hi && *lo >= -2.0 && *hi <= 2.0)
            );
            let heights: Vec<f32> = columns.iter().map(|(lo, hi)| hi - lo).collect();
            let tallest = heights.iter().copied().fold(0.0, f32::max);
            let shortest = heights.iter().copied().fold(f32::INFINITY, f32::min);
            println!(
                "{}: {seconds:.1} s, column height {shortest:.3} to {tallest:.3}, {:.1} dB",
                file.display(),
                rms_db(&mono)
            );
            assert!(tallest > 0.1 && shortest < 0.8 * tallest);
            assert_eq!(columns, brute_force_columns(&mono, rate, seconds));
        }
    }

    /// [`brute_force`] for whole songs: visits each sample a few times only.
    fn brute_force_columns(x: &[f32], sr: u32, seconds: f64) -> Vec<Range> {
        let width = seconds / 200.0;
        (0..200)
            .flat_map(|c| {
                let t0 = width * f64::from(c);
                let start = ((t0 * f64::from(sr)) as usize / 256).saturating_sub(1) * 256;
                let end = (((t0 + width) * f64::from(sr)) as usize + 512).min(x.len());
                let shift = start as f64 / f64::from(sr);
                brute_force(&x[start..end], sr, t0 - shift, t0 + width - shift, 1)
            })
            .collect()
    }
}
