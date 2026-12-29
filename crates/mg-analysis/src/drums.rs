//! Kick, snare and hi-hat events.
//!
//! Onsets in three bands and in all frequencies say *when* something was hit. The
//! spectrum just before, at and after that moment says *what*. Each kind is judged
//! on its own, so one moment can be a kick and a hi-hat.

use std::ops::Range;

use mg_core::{DrumEvent, DrumKind, Seconds};
use mg_dsp::onset::{OnsetEnvelope, PeakConfig, onset_envelope, pick_peaks};
use mg_dsp::stft::{Stft, hann};

/// The bands whose onsets are looked for, in hertz: where kicks, snares and
/// hi-hats are strongest.
const ONSET_BANDS: [(f32, f32); 3] = [(0.0, 150.0), (150.0, 2_500.0), (6_000.0, 20_000.0)];

/// Samples per spectrum (23 ms), short enough to tell a hit from what comes after.
const WINDOW: usize = 1024;

/// When the spectra of a hit are taken, in seconds from its onset to the middle of
/// the window. The one before ends just in time not to hear the hit.
const BEFORE: Seconds = -0.015;
const ATTACK: [Seconds; 3] = [0.0, 0.006, 0.012];
/// A hit has faded at some point of this stretch. A fast bass drum hits again within
/// 90 ms, so waiting for one fixed moment would find the next hit.
const LATER: Seconds = 0.06;
const LATER_SPECTRA: usize = 19;

/// The window holds less than one period of a very deep note, so the level of a steady
/// one goes up and down. Its true level is the highest of this many spectra, this
/// far apart in seconds. Together they hear 39 ms, more than a period of the lowest
/// string of a bass (31 Hz).
const RIPPLE_SPECTRA: usize = 3;
const RIPPLE_STEP: Seconds = 0.008;

/// Length of the fade at the start of the signal, in seconds. Short enough to leave
/// a hit on the first sample as it is, long enough to have next to nothing in the
/// bands of snares and hi-hats.
const FADE_IN: Seconds = 0.001;

/// How far from an onset its height is looked for, in frames of the envelope. A
/// deep kick is highest up to 12 ms after its click.
const HEIGHT_REACH: usize = 3;

/// The power (−120 dB) that counts as silence, so that no level is infinite.
const FLOOR: f32 = 1e-12;

/// What counts as which drum.
///
/// The limits in decibels compare levels of the same stem with each other, so its
/// loudness does not matter. The level of a band is that of everything in it: noise
/// that is the same at all frequencies is louder in a wider band. A value at its
/// limit is as likely as not to belong to the drum. Where a limit is negative, the
/// first band can be quieter than the second by that much.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DrumConfig {
    /// How onsets are picked, in each band and in all frequencies.
    pub peaks: PeakConfig,
    /// Onsets closer together than this are one hit.
    pub merge_s: Seconds,
    /// A stem whose highest sample is below this is silent: what the separation
    /// leaves of a song without drums.
    pub min_peak: f32,
    /// How far beyond its limit a value must be to leave no doubt.
    pub margin_db: f32,
    /// By how much the band of a drum must get louder at a hit. For an unknown
    /// drum, this is everything together.
    pub min_rise_db: f32,
    /// By how much a kick, or an unknown drum, must fade within 0.2 s. A bass note
    /// that bleeds into the stem goes on.
    pub min_fall_db: f32,
    /// How far below the loud hits of the stem a kick can be, below 120 Hz.
    pub kick_range_db: f32,
    /// The least level of a kick below 120 Hz compared with 120 to 300 Hz, where
    /// snares and toms have their tone.
    pub kick_depth_db: f32,
    /// How far below the loud hits of the stem a snare can be, in all bands.
    pub snare_range_db: f32,
    /// The least level of a snare above 300 Hz, where it buzzes, compared with
    /// everything below. Kicks and toms have only the click of the beater.
    pub snare_noise_db: f32,
    /// The least level of a snare from 120 to 300 Hz compared with 2.5 to 6 kHz. A
    /// hi-hat has next to nothing down there.
    pub snare_body_db: f32,
    /// The least spectral flatness of a snare from 1 to 6 kHz. Noise has about 0.5,
    /// a tone nearly 0.
    pub snare_flatness: f32,
    /// How far below the loud hits of the stem a hi-hat can be, above 10 kHz.
    pub hat_range_db: f32,
    /// The least level of a hi-hat above 10 kHz compared with 2.5 to 6 kHz. The
    /// click of a kick is much duller.
    pub hat_brightness_db: f32,
    /// The same for a hi-hat together with a snare. Even with noise as strong at the
    /// top as further down, a snare alone reaches only 3.6 dB.
    pub hat_over_snare_db: f32,
    /// How far below the loud hits of the stem an unknown drum can be.
    pub other_range_db: f32,
}

impl Default for DrumConfig {
    fn default() -> Self {
        Self {
            peaks: PeakConfig::default(),
            merge_s: 0.03,
            min_peak: 0.003,
            margin_db: 6.0,
            min_rise_db: 5.0,
            min_fall_db: 5.0,
            kick_range_db: 12.0,
            kick_depth_db: -9.0,
            snare_range_db: 20.0,
            snare_noise_db: -5.0,
            snare_body_db: -5.0,
            snare_flatness: 0.2,
            hat_range_db: 16.0,
            hat_brightness_db: -14.5,
            hat_over_snare_db: 4.6,
            other_range_db: 14.0,
        }
    }
}

/// Finds drum hits in a drum stem, sorted by time, with the default
/// [`DrumConfig`].
///
/// See [`detect_with`].
pub fn detect(mono: &[f32], sr: u32) -> Vec<DrumEvent> {
    detect_with(mono, sr, &DrumConfig::default())
}

/// Finds drum hits in a drum stem, sorted by time.
///
/// Drums hit together give one event each, at the same time. A hit that is no
/// kick, snare or hi-hat is reported as [`DrumKind::Other`] when it is loud.
///
/// `strength` is the height of the onset in the band of the drum, compared with the
/// highest of all events. `confidence` is 0 when "it is this drum" and "it is not"
/// fit equally well, and 1 when there is no doubt.
pub fn detect_with(mono: &[f32], sr: u32, cfg: &DrumConfig) -> Vec<DrumEvent> {
    let peak = mono.iter().fold(
        0.0_f32,
        |max, x| {
            if x.is_finite() { max.max(x.abs()) } else { max }
        },
    );
    if peak < cfg.min_peak {
        return Vec::new();
    }
    // Broken samples are silent. The rest is scaled to a highest sample of 1,
    // because the onset envelope hardly hears what is below 0.001.
    let clean = |x: &f32| if x.is_finite() { x / peak } else { 0.0 };
    let mut mono: Vec<f32> = mono.iter().map(clean).collect();
    fade_in(&mut mono, sr);

    let bands = ONSET_BANDS.map(|band| onset_envelope(&mono, sr, Some(band)));
    let all = onset_envelope(&mono, sr, None);
    let onsets = hit_times(&all, &bands, cfg);

    let mut meter = Meter::new(&mono, sr);
    let hits: Vec<Hit> = onsets.iter().map(|t| meter.hit(*t)).collect();
    let loud = Loud::of(&hits);
    let [low, mid, high] = &bands;
    let mut events = Vec::new();
    for (t, hit) in onsets.iter().zip(&hits) {
        for (kind, score) in kinds(hit, &loud, cfg) {
            let envelope = match kind {
                DrumKind::Kick => low,
                DrumKind::Snare => mid,
                DrumKind::HiHat => high,
                DrumKind::Other => &all,
            };
            events.push(DrumEvent {
                t: *t,
                kind,
                strength: height(envelope, *t),
                confidence: 2.0 * score - 1.0,
            });
        }
    }
    let highest = events.iter().fold(0.0_f32, |max, e| max.max(e.strength));
    for event in &mut events {
        event.strength /= highest.max(f32::MIN_POSITIVE);
    }
    events
}

/// Fades in the start of a signal, which can be in the middle of a sound. The step
/// from silence up to that sound would be a click, and so a hit.
fn fade_in(mono: &mut [f32], sr: u32) {
    let len = (FADE_IN * f64::from(sr)).round() as usize;
    // Rises like the first half of a Hann window.
    for (x, gain) in mono.iter_mut().zip(hann(2 * len)).take(len) {
        *x *= gain;
    }
}

/// The times of all hits: the onsets in all frequencies, and those in single
/// bands that are too weak to show there.
fn hit_times(all: &OnsetEnvelope, bands: &[OnsetEnvelope], cfg: &DrumConfig) -> Vec<Seconds> {
    let mut times = pick_peaks(all, &cfg.peaks);
    let picked = bands.iter().flat_map(|band| pick_peaks(band, &cfg.peaks));
    let mut others: Vec<Seconds> = picked.collect();
    others.sort_by(f64::total_cmp);
    for t in others {
        let next = times.partition_point(|other| other.total_cmp(&t).is_lt());
        let near = &times[next.saturating_sub(1)..(next + 1).min(times.len())];
        if near.iter().all(|other| (t - other).abs() >= cfg.merge_s) {
            times.insert(next, t);
        }
    }
    times
}

/// The highest value of an envelope around `t`.
fn height(env: &OnsetEnvelope, t: Seconds) -> f32 {
    let i = (t / env.hop_s).round() as usize;
    let until = env.values.iter().take(i + HEIGHT_REACH + 1);
    let around = until.skip(i.saturating_sub(HEIGHT_REACH));
    around.copied().fold(0.0, f32::max)
}

/// The bands that tell drums apart, in hertz.
const BANDS: [(f32, f32); 5] = [
    (30.0, 120.0),
    (120.0, 300.0),
    (300.0, 18_000.0),
    (2_500.0, 6_000.0),
    (10_000.0, 18_000.0),
];

/// One value for each of the [`BANDS`], in the same order.
#[derive(Debug, Clone, Copy)]
struct Bands {
    /// The boom of a kick.
    low: f32,
    /// The tone of a snare or a tom.
    body: f32,
    /// The buzz of a snare, and all of a hi-hat.
    noise: f32,
    /// The click of a beater, and the lower part of a hi-hat.
    presence: f32,
    /// The top of a hi-hat.
    air: f32,
}

const SILENT: Bands = Bands {
    low: 0.0,
    body: 0.0,
    noise: 0.0,
    presence: 0.0,
    air: 0.0,
};

impl Bands {
    fn zip(self, other: Self, f: impl Fn(f32, f32) -> f32) -> Self {
        Self {
            low: f(self.low, other.low),
            body: f(self.body, other.body),
            noise: f(self.noise, other.noise),
            presence: f(self.presence, other.presence),
            air: f(self.air, other.air),
        }
    }

    /// The power of everything. Two of the bands are parts of `noise`.
    fn total(self) -> f32 {
        self.low + self.body + self.noise
    }
}

/// What is known about one moment. Powers, unless they are in decibels.
#[derive(Debug, Clone, Copy)]
struct Hit {
    /// The highest during the attack.
    attack: Bands,
    /// By how much each band got louder, in decibels.
    rise_db: Bands,
    total_rise_db: f32,
    /// By how much it faded, in decibels.
    low_fall_db: f32,
    total_fall_db: f32,
    /// Spectral flatness from 1 to 6 kHz at the onset.
    flatness: f32,
}

fn db(power: f32) -> f32 {
    10.0 * power.max(FLOOR).log10()
}

/// By how many decibels `a` is above `b`.
fn above(a: f32, b: f32) -> f32 {
    db(a) - db(b)
}

/// Measures spectra of one signal.
struct Meter<'a> {
    mono: &'a [f32],
    rate: f64,
    plan: Stft,
    window: Vec<f32>,
    /// The bins of each band, and those for the flatness.
    bins: [Range<usize>; 5],
    flatness_bins: Range<usize>,
}

impl<'a> Meter<'a> {
    fn new(mono: &'a [f32], sr: u32) -> Self {
        let rate = f64::from(sr.max(1));
        let bin = |hz: f32| (f64::from(hz) * WINDOW as f64 / rate).round() as usize;
        Self {
            mono,
            rate,
            plan: Stft::new(WINDOW),
            window: vec![0.0; WINDOW],
            bins: BANDS.map(|(lo, hi)| bin(lo)..bin(hi)),
            flatness_bins: bin(1_000.0)..bin(6_000.0),
        }
    }

    /// The power in each bin around `t`. A sine of amplitude 1 has a power near 1.
    fn powers(&mut self, t: Seconds) -> Vec<f32> {
        let middle = (t * self.rate).round() as isize;
        let start = middle - (WINDOW / 2) as isize;
        // Silence before the start and after the end.
        for (i, x) in (start..).zip(&mut self.window) {
            let sample = usize::try_from(i).ok().and_then(|i| self.mono.get(i));
            *x = sample.copied().unwrap_or(0.0);
        }
        let scale = 4.0 / WINDOW as f32;
        let spectrum = self.plan.forward(&self.window).iter();
        spectrum.map(|x| x.norm_sqr() * scale * scale).collect()
    }

    fn bands(&self, powers: &[f32]) -> Bands {
        let sum = |bins: &Range<usize>| powers.iter().take(bins.end).skip(bins.start).sum();
        let [low, body, noise, presence, air] = self.bins.each_ref().map(sum);
        Bands {
            low,
            body,
            noise,
            presence,
            air,
        }
    }

    /// What happens around an onset.
    fn hit(&mut self, t: Seconds) -> Hit {
        // The last moment whose window is all inside the signal.
        let end = (self.mono.len() as f64 - (WINDOW / 2) as f64) / self.rate;
        let mut at = |offset: Seconds| {
            let powers = self.powers(t + offset);
            (self.bands(&powers), flatness(&powers, &self.flatness_bins))
        };
        let (mut before, _) = at(BEFORE);
        for i in 1..RIPPLE_SPECTRA {
            let (earlier, _) = at(BEFORE - i as f64 * RIPPLE_STEP);
            before.low = before.low.max(earlier.low);
        }
        let (mut attack, flatness) = at(ATTACK[0]);
        for offset in &ATTACK[1..] {
            attack = attack.zip(at(*offset).0, f32::max);
        }
        let offsets = (0..LATER_SPECTRA).map(|i| LATER + i as f64 * RIPPLE_STEP);
        // The end of the signal is not a sound that fades.
        let inside = offsets.take_while(|offset| (0.0..=end).contains(&(t + offset)));
        let later: Vec<Bands> = inside.map(|offset| at(offset).0).collect();
        let quietest = |levels: &mut dyn Iterator<Item = Bands>| {
            // A hit too close to the end to tell gets the benefit of the doubt.
            let least = levels.reduce(|a, b| a.zip(b, f32::min));
            least.unwrap_or(SILENT)
        };
        let faded = quietest(&mut later.iter().copied());
        // Nobody knows what was before the start of the signal. Whatever goes on after
        // the hit was probably there before it, too.
        if t < -BEFORE {
            let mut steady = later.windows(RIPPLE_SPECTRA).filter_map(|spectra| {
                let spectra = spectra.iter().copied();
                spectra.reduce(|a, b| a.zip(b, f32::max))
            });
            before = before.zip(quietest(&mut steady), f32::max);
        }
        Hit {
            attack,
            rise_db: attack.zip(before, above),
            total_rise_db: above(attack.total(), before.total()),
            low_fall_db: above(attack.low, faded.low),
            total_fall_db: above(attack.total(), faded.total()),
            flatness,
        }
    }
}

/// The geometric mean of some powers divided by their mean: 1 when they are all
/// the same, near 0 when a few hold everything.
fn flatness(powers: &[f32], bins: &Range<usize>) -> f32 {
    let powers = powers.iter().take(bins.end).skip(bins.start);
    let count = powers.len().max(1) as f32;
    let logs: f32 = powers.clone().map(|x| x.max(FLOOR).ln()).sum();
    let sum: f32 = powers.map(|x| x.max(FLOOR)).sum();
    (logs / count).exp() / (sum / count).max(FLOOR)
}

/// The loud hits of one band count as at least this loud, compared with the loud
/// hits in all bands (−30 dB). Without a kick in the stem, the loudest thing down
/// there is the trace that the other drums leave, and that is no kick.
const LEAST_SHARE: f32 = 1e-3;

/// How loud the loud hits of a stem are.
///
/// This is what a tenth of all hits reach, so that one crash does not make everything
/// else look quiet.
struct Loud {
    low: f32,
    air: f32,
    total: f32,
}

impl Loud {
    fn of(hits: &[Hit]) -> Self {
        let level = |of: fn(&Hit) -> f32| {
            let mut levels: Vec<f32> = hits.iter().map(of).collect();
            levels.sort_by(|a, b| b.total_cmp(a));
            levels.get(levels.len() / 10).copied().unwrap_or(0.0)
        };
        let total = level(|hit| hit.attack.total());
        Self {
            low: level(|hit| hit.attack.low).max(total * LEAST_SHARE),
            air: level(|hit| hit.attack.air).max(total * LEAST_SHARE),
            total,
        }
    }
}

/// The drums that a hit fits better than not, with how well: from 0.5 to 1.
fn kinds(hit: &Hit, loud: &Loud, cfg: &DrumConfig) -> Vec<(DrumKind, f32)> {
    let Bands {
        low,
        body,
        noise,
        presence,
        air,
    } = hit.attack;
    // 0.5 at the limit, 0 and 1 at `margin` to both sides of it.
    let beyond = |value: f32, limit: f32, margin: f32| {
        (0.5 + 0.5 * (value - limit) / margin.max(f32::MIN_POSITIVE)).clamp(0.0, 1.0)
    };
    let fits = |value: f32, limit_db: f32| beyond(value, limit_db, cfg.margin_db);
    // A drum has to pass every one of its conditions.
    let worst = |conditions: &[f32]| conditions.iter().copied().fold(1.0, f32::min);

    let level = above(hit.attack.total(), loud.total);

    let kick = worst(&[
        fits(hit.rise_db.low, cfg.min_rise_db),
        fits(hit.low_fall_db, cfg.min_fall_db),
        fits(above(low, loud.low), -cfg.kick_range_db),
        fits(above(low, body), cfg.kick_depth_db),
    ]);
    let snare = worst(&[
        fits(hit.rise_db.body, cfg.min_rise_db),
        fits(level, -cfg.snare_range_db),
        fits(above(noise, low + body), cfg.snare_noise_db),
        fits(above(body, presence), cfg.snare_body_db),
        beyond(hit.flatness, cfg.snare_flatness, cfg.snare_flatness),
    ]);
    let brightness = if snare > 0.5 {
        cfg.hat_over_snare_db
    } else {
        cfg.hat_brightness_db
    };
    let hat = worst(&[
        fits(hit.rise_db.air, cfg.min_rise_db),
        fits(above(air, loud.air), -cfg.hat_range_db),
        fits(above(air, presence), brightness),
    ]);
    let other = worst(&[
        1.0 - kick.max(snare).max(hat),
        fits(hit.total_rise_db, cfg.min_rise_db),
        fits(hit.total_fall_db, cfg.min_fall_db),
        fits(level, -cfg.other_range_db),
    ]);
    let scores = [
        (DrumKind::Kick, kick),
        (DrumKind::Snare, snare),
        (DrumKind::HiHat, hat),
        (DrumKind::Other, other),
    ];
    scores
        .into_iter()
        .filter(|(_, score)| *score > 0.5)
        .collect()
}

#[cfg(test)]
mod tests {
    use mg_core::testsignal::{HarmonicTone, hat, kick, sine, snare, white_noise};
    use proptest::prelude::*;

    use super::*;

    const SR: u32 = 44_100;
    const KINDS: [DrumKind; 3] = [DrumKind::Kick, DrumKind::Snare, DrumKind::HiHat];

    /// Adds `sound` at `t`, as far as the signal reaches.
    fn add(out: &mut [f32], t: f64, sound: &[f32]) {
        let start = (t * f64::from(SR)).round() as usize;
        for (y, x) in out[start..].iter_mut().zip(sound) {
            *y += x;
        }
    }

    fn silence(seconds: f64) -> Vec<f32> {
        vec![0.0; (seconds * f64::from(SR)) as usize]
    }

    fn scaled(x: &[f32], gain: f32) -> Vec<f32> {
        x.iter().map(|x| gain * x).collect()
    }

    /// Two bars at 120 BPM: kick on 1 and 3, snare on 2 and 4, hats on eighths.
    /// Also returns when each of the [`KINDS`] is played.
    fn rock() -> (Vec<f32>, [Vec<f64>; 3]) {
        let mut x = silence(4.2);
        let beats = |first: u32, step: usize| -> Vec<f64> {
            (first..16)
                .step_by(step)
                .map(|n| f64::from(n) * 0.25)
                .collect()
        };
        let times = [beats(0, 4), beats(2, 4), beats(0, 1)];
        for (sound, times) in [kick(), snare(), hat()].iter().zip(&times) {
            for t in times {
                add(&mut x, *t, sound);
            }
        }
        (x, times)
    }

    fn times_of(events: &[DrumEvent], kind: DrumKind) -> Vec<f64> {
        let events = events.iter().filter(|e| e.kind == kind);
        events.map(|e| e.t).collect()
    }

    fn found(events: &[DrumEvent]) -> Vec<DrumKind> {
        events.iter().map(|e| e.kind).collect()
    }

    /// Harmonic mean of precision and recall. Each true hit counts once.
    fn f_measure(found: &[f64], truth: &[f64], tolerance: f64) -> f64 {
        let mut left = found.to_vec();
        let mut hits = 0;
        for t in truth {
            if let Some(i) = left.iter().position(|x| (x - t).abs() <= tolerance) {
                left.remove(i);
                hits += 1;
            }
        }
        2.0 * f64::from(hits) / (found.len() + truth.len()) as f64
    }

    fn assert_pattern(x: &[f32], least: f64) {
        let (_, times) = rock();
        let events = detect(x, SR);
        for (kind, truth) in KINDS.iter().zip(&times) {
            let found = times_of(&events, *kind);
            let f = f_measure(&found, truth, 0.03);
            assert!(f >= least, "{kind:?}: {f}, {found:?}");
        }
    }

    #[test]
    fn a_rock_pattern_is_recognised() {
        assert_pattern(&rock().0, 0.9);
    }

    #[test]
    fn the_level_of_the_stem_does_not_matter() {
        let (x, _) = rock();
        let events = detect(&x, SR);
        for gain in [0.02, 0.25, 8.0] {
            let other = detect(&scaled(&x, gain), SR);
            assert_eq!(found(&events), found(&other), "{gain}");
        }
    }

    #[test]
    fn noise_30_db_down_does_not_hide_the_pattern() {
        let (x, _) = rock();
        for seed in 0..5 {
            // By peak level, and by RMS level, which is louder.
            for amp in [0.0316, 0.0316 * 3.0_f32.sqrt()] {
                let noise = white_noise(seed, amp, 4.2);
                let noisy: Vec<f32> = x.iter().zip(noise).map(|(a, b)| a + b).collect();
                assert_pattern(&noisy, 0.8);
            }
        }
    }

    #[test]
    fn single_drums_are_told_apart() {
        let mut x = silence(4.0);
        add(&mut x, 0.5, &kick());
        add(&mut x, 1.5, &snare());
        add(&mut x, 2.5, &hat());
        let events = detect(&x, SR);
        assert_eq!(found(&events), KINDS);
        for (event, t) in events.iter().zip([0.5, 1.5, 2.5]) {
            assert!((event.t - t).abs() < 0.006, "{event:?}");
            assert!(event.confidence > 0.5, "{event:?}");
        }
        let strengths: Vec<f32> = events.iter().map(|e| e.strength).collect();
        assert_eq!(strengths[0], 1.0);
        assert!(strengths[1..].iter().all(|s| (0.2..0.9).contains(s)));
    }

    #[test]
    fn drums_at_the_same_time_are_all_reported() {
        for (other, kind) in [(kick(), DrumKind::Kick), (snare(), DrumKind::Snare)] {
            let mut x = silence(1.5);
            add(&mut x, 0.7, &other);
            add(&mut x, 0.7, &hat());
            let events = detect(&x, SR);
            assert_eq!(found(&events), [kind, DrumKind::HiHat]);
            assert_eq!(events[0].t, events[1].t);
            assert!((events[0].t - 0.7).abs() < 0.006);
        }
    }

    #[test]
    fn fast_hats_are_found_one_by_one_and_nothing_else() {
        // A hat every 60 ms, as fast as anyone plays.
        let mut x = silence(1.0);
        let times: Vec<f64> = (1..15).map(|n| 0.06 * f64::from(n)).collect();
        for t in &times {
            add(&mut x, *t, &hat());
        }
        let events = detect(&x, SR);
        assert_eq!(found(&events), [DrumKind::HiHat; 14]);
        assert_eq!(
            f_measure(&times_of(&events, DrumKind::HiHat), &times, 0.01),
            1.0
        );
    }

    #[test]
    fn silence_and_short_input_have_no_events() {
        for len in [0, 1, 100, 1_023, 44_100] {
            assert_eq!(detect(&vec![0.0; len], SR), []);
        }
        // What a separation leaves of a song without drums.
        assert_eq!(detect(&scaled(&rock().0, 0.002), SR), []);
        assert_eq!(detect(&[f32::NAN; 5_000], SR), []);
    }

    #[test]
    fn a_stem_is_silent_below_the_least_peak() {
        let peak = hat().iter().fold(0.0, |a: f32, b| a.max(b.abs()));
        let x: Vec<f32> = hat().iter().map(|x| x / peak).collect();
        let mut y = silence(1.0);
        add(&mut y, 0.5, &x);
        let count = |min_peak: f32| {
            let cfg = DrumConfig {
                min_peak,
                ..DrumConfig::default()
            };
            detect_with(&y, SR, &cfg).len()
        };
        assert_eq!((count(1.0), count(1.001)), (1, 0));
    }

    #[test]
    fn a_sustained_bass_tone_has_no_events() {
        for hz in [41.2, 55.0, 61.7, 82.4, 110.0] {
            assert_eq!(detect(&sine(hz, 0.5, 2.0), SR), [], "{hz} Hz");
            let tone = HarmonicTone::new(hz, &[0.4, 0.2, 0.1, 0.05]);
            assert_eq!(detect(&tone.render(2.0), SR), [], "{hz} Hz");
            // Also when it starts later.
            let mut x = silence(3.0);
            add(&mut x, 0.5, &tone.render(2.5));
            assert_eq!(detect(&x, SR), [], "{hz} Hz");
            // Nor is its end one, if it does not break off with a click.
            for (i, x) in x.iter_mut().rev().take(441).enumerate() {
                *x *= i as f32 / 441.0;
            }
            x.extend(silence(1.0));
            assert_eq!(detect(&x, SR), [], "{hz} Hz");
        }
    }

    /// A cymbal that rings when the range starts.
    #[test]
    fn a_hiss_that_already_sounds_at_the_start_has_no_hat() {
        let mut hiss = silence(1.1);
        for i in 0..200_u32 {
            // Overlapping hats 5 ms apart make a steady hiss.
            add(&mut hiss, 0.005 * f64::from(i), &hat());
        }
        let x = &hiss[2_205..];
        let events = detect(x, SR);
        assert!(events.iter().all(|e| e.t > 0.015), "{events:?}");
    }

    /// A selected range usually starts in the middle of a note.
    #[test]
    fn a_tone_that_already_sounds_at_the_start_has_no_events() {
        for hz in [31.0, 41.2, 55.0, 73.4, 98.0, 140.0] {
            for eighth in 0..8 {
                // Eighths of a cycle into the second one of the tone.
                let cut = ((1.0 + f64::from(eighth) / 8.0) / hz * f64::from(SR)) as usize;
                let plain = sine(hz, 0.5, 2.0);
                let rich = HarmonicTone::new(hz, &[0.4, 0.2, 0.1, 0.05]).render(2.0);
                for tone in [plain, rich] {
                    assert_eq!(detect(&tone[cut..], SR), [], "{hz} Hz, {eighth}/8");
                }
            }
        }
    }

    #[test]
    fn hits_on_the_first_sample_are_found() {
        for (sound, kind) in [kick(), snare(), hat()].iter().zip(KINDS) {
            // Alone, and over a note that already sounds.
            for bass in [0.0, 0.05] {
                let mut x = scaled(&sine(55.0, 1.0, 2.0)[200..], bass);
                add(&mut x, 0.0, sound);
                let events = detect(&x, SR);
                assert_eq!(found(&events), [kind], "{bass}");
                assert!(events[0].t < 0.006, "{events:?}");
                assert!(events[0].confidence > 0.5, "{events:?}");
            }
        }
    }

    /// Bleed from the bass, 14 dB below the kick.
    #[test]
    fn a_bass_in_the_background_does_not_hide_the_pattern() {
        let (mut x, _) = rock();
        add(&mut x, 0.0, &sine(55.0, 0.1, 4.2));
        assert_pattern(&x, 0.9);
    }

    #[test]
    fn a_tom_is_another_drum() {
        let tom: Vec<f32> = sine(160.0, 0.8, 0.4)
            .iter()
            .enumerate()
            .map(|(i, x)| x * (-(i as f32) / 4_410.0).exp())
            .collect();
        let mut x = silence(1.5);
        add(&mut x, 0.5, &tom);
        assert_eq!(found(&detect(&x, SR)), [DrumKind::Other]);
    }

    #[test]
    fn broken_samples_do_no_harm() {
        let (clean, _) = rock();
        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            let mut x = clean.clone();
            x[30_000] = bad;
            let events = detect(&x, SR);
            assert_valid(&events, 4.2);
            assert!(events.len() > 15, "{events:?}");
        }
        assert_valid(&detect(&clean, 0), 4.2 * 44_100.0);
        assert_valid(&detect(&clean, 8_000), 4.2 * 5.6);
    }

    fn assert_valid(events: &[DrumEvent], seconds: f64) {
        assert!(events.windows(2).all(|e| e[0].t <= e[1].t));
        for (i, e) in events.iter().enumerate() {
            assert!((0.0..seconds).contains(&e.t), "{e:?}");
            assert!((0.0..=1.0).contains(&e.strength), "{e:?}");
            assert!((0.0..=1.0).contains(&e.confidence), "{e:?}");
            let twice = |o: &DrumEvent| o.kind == e.kind && (o.t - e.t).abs() < 0.03 - 1e-9;
            assert!(!events[i + 1..].iter().any(twice), "{e:?}");
        }
    }

    fn sound() -> impl Strategy<Value = (f64, usize, f32)> {
        (0.0..1.0_f64, 0..5_usize, 0.0..1.5_f32)
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(48))]
        #[test]
        fn events_are_sorted_inside_and_in_range(
            sounds in prop::collection::vec(sound(), 0..12),
            len in 0..44_100_usize,
        ) {
            let all = [kick(), snare(), hat(), sine(70.0, 0.5, 0.3), white_noise(1, 0.4, 0.1)];
            let mut x = silence(1.0);
            for (t, which, gain) in sounds {
                add(&mut x, t, &scaled(&all[which], gain));
            }
            x.truncate(len);
            let events = detect(&x, SR);
            assert_valid(&events, len as f64 / f64::from(SR));
            prop_assert_eq!(&events, &detect(&x, SR));
        }
    }

    // The parts.

    #[test]
    fn the_first_millisecond_fades_in() {
        let mut x = [1.0; 50];
        fade_in(&mut x, SR);
        assert_eq!(x[0], 0.0);
        close(x[22], 0.5, 1e-6);
        assert!((0.99..1.0).contains(&x[43]), "{}", x[43]);
        assert_eq!(x[44..], [1.0; 6]);
        let mut short = [1.0; 3];
        fade_in(&mut short, SR);
        assert!(short[0] == 0.0 && short[2] > 0.0);
    }

    fn envelope(values: &[f32]) -> OnsetEnvelope {
        OnsetEnvelope {
            hop_s: 0.01,
            values: values.to_vec(),
        }
    }

    /// An envelope of 0.6 s with peaks at these frames.
    fn peaks_at(frames: &[usize]) -> OnsetEnvelope {
        let mut values = [0.0; 60];
        for i in frames {
            values[*i] = 1.0;
        }
        envelope(&values)
    }

    #[test]
    fn onsets_close_to_one_in_all_frequencies_are_the_same_hit() {
        let cfg = DrumConfig {
            merge_s: 0.025,
            ..DrumConfig::default()
        };
        let times = |all: &[usize], bands: &[&[usize]]| -> Vec<usize> {
            let bands: Vec<_> = bands.iter().map(|b| peaks_at(b)).collect();
            let times = hit_times(&peaks_at(all), &bands, &cfg);
            times.iter().map(|t| (t * 100.0).round() as usize).collect()
        };
        assert_eq!(times(&[10, 30], &[&[8, 28], &[12, 32], &[10]]), [10, 30]);
        assert_eq!(
            times(&[10, 30], &[&[7, 33], &[13], &[50]]),
            [7, 10, 13, 30, 33, 50]
        );
        // Without one in all frequencies, the first counts.
        assert_eq!(times(&[], &[&[22, 41], &[20], &[43, 5]]), [5, 20, 41]);
    }

    #[test]
    fn a_height_is_the_highest_value_close_by() {
        let mut values = [0.0; 30];
        (values[6], values[7], values[13], values[14]) = (9.0, 2.0, 3.0, 8.0);
        let env = envelope(&values);
        assert_eq!(height(&env, 0.101), 3.0);
        assert_eq!(height(&env, 0.099), 3.0);
        assert_eq!(height(&env, 0.09), 9.0);
        assert_eq!(height(&env, 0.11), 8.0);
        assert_eq!(height(&env, 0.02), 0.0);
        assert_eq!(height(&env, 9.0), 0.0);
    }

    fn close(a: f32, b: f32, tolerance: f32) {
        assert!((a - b).abs() <= tolerance, "{a} instead of {b}");
    }

    #[test]
    fn a_sine_has_the_square_of_its_amplitude() {
        let hz = |bin: f64| bin * f64::from(SR) / 1024.0;
        let x = sine(hz(70.0), 0.5, 1.0);
        let powers = Meter::new(&x, SR).powers(0.5);
        assert_eq!(powers.len(), 513);
        close(powers[70], 0.25, 1e-3);
        close(powers[72], 0.0, 1e-6);
    }

    #[test]
    fn spectra_are_centred_on_their_time() {
        let mut x = silence(1.0);
        x[22_050] = 1.0;
        let mut meter = Meter::new(&x, SR);
        let mut power = |t: f64| meter.powers(t)[100] * 256.0 * 256.0;
        // The middle of the window counts in full, its ends not at all, and a
        // quarter of the way a half: 0.25 of the power.
        close(power(0.5), 1.0, 1e-3);
        close(power(0.5 + 256.0 / 44_100.0), 0.25, 1e-3);
        close(power(0.5 - 256.0 / 44_100.0), 0.25, 1e-3);
        close(power(0.5 - 512.0 / 44_100.0), 0.0, 1e-3);
        // The signal is silent outside.
        close(power(0.0), 0.0, 0.0);
        close(power(1.0), 0.0, 0.0);
    }

    #[test]
    fn every_band_hears_its_own_tones() {
        let bands = |hz: f64| {
            let x = sine(hz, 1.0, 0.2);
            let mut meter = Meter::new(&x, SR);
            let powers = meter.powers(0.1);
            let b = meter.bands(&powers);
            [b.low, b.body, b.noise, b.presence, b.air].map(|power| power > 0.5)
        };
        for (hz, expected) in [
            (60.0, [true, false, false, false, false]),
            (200.0, [false, true, false, false, false]),
            (1_000.0, [false, false, true, false, false]),
            (4_000.0, [false, false, true, true, false]),
            (8_000.0, [false, false, true, false, false]),
            (14_000.0, [false, false, true, false, true]),
            (20_000.0, [false; 5]),
        ] {
            assert_eq!(bands(hz), expected, "{hz} Hz");
        }
        let b = Bands {
            low: 1.0,
            body: 2.0,
            noise: 4.0,
            presence: 8.0,
            air: 16.0,
        };
        assert_eq!(b.total(), 7.0);
    }

    #[test]
    fn a_hit_is_compared_with_what_was_before_and_after() {
        // Amplitude 0.01, then 0.5 from 0.3 s on, then 0.05 from 0.4 to 0.45 s.
        let mut x: Vec<f32> = sine(4_000.0, 0.01, 1.0);
        for (i, x) in x.iter_mut().enumerate() {
            let t = i as f64 / f64::from(SR);
            if (0.4..0.45).contains(&t) {
                *x *= 5.0;
            } else if t >= 0.3 {
                *x *= 50.0;
            }
        }
        let hit = Meter::new(&x, SR).hit(0.3);
        close(hit.rise_db.presence, 34.0, 0.3);
        close(hit.total_rise_db, 34.0, 0.3);
        close(hit.total_fall_db, 20.0, 0.3);
        close(db(hit.attack.presence), db(1.5 * 0.25), 0.3);
        assert!(hit.flatness < 0.05, "{}", hit.flatness);

        let low: Vec<f32> = sine(64.6, 0.5, 0.42).iter().map(|x| x * 0.5).collect();
        let mut y = silence(1.0);
        add(&mut y, 0.3, &low);
        let hit = Meter::new(&y, SR).hit(0.3);
        close(hit.low_fall_db, 0.0, 1.0);
        let hit = Meter::new(&y, SR).hit(0.6);
        assert!(hit.low_fall_db > 40.0);
    }

    #[test]
    fn at_the_start_a_hit_is_compared_with_what_goes_on() {
        let x = sine(4_000.0, 0.5, 1.0);
        let rise = |t: f64| Meter::new(&x, SR).hit(t);
        for t in [0.0, 0.01] {
            close(rise(t).rise_db.presence, 0.0, 0.1);
            close(rise(t).total_rise_db, 0.0, 0.1);
        }
        // From here on the spectrum before counts. Half of its window is silent.
        close(rise(-BEFORE).rise_db.presence, 3.0, 0.2);
    }

    #[test]
    fn a_deep_tone_does_not_seem_to_rise() {
        let x = HarmonicTone::new(31.0, &[0.4, 0.2, 0.1, 0.05]).render(2.0);
        let mut meter = Meter::new(&x, SR);
        for i in 0..32 {
            let hit = meter.hit(0.5 + 0.001 * f64::from(i));
            assert!(hit.rise_db.low < 3.0, "{}", hit.rise_db.low);
        }
    }

    #[test]
    fn the_end_of_the_signal_is_no_fading() {
        let x = sine(4_000.0, 0.5, 1.0);
        let mut meter = Meter::new(&x, SR);
        // Only the first few spectra after the hit are inside the signal, or only one,
        // whose window ends 8 ms before the end.
        for t in [0.89, 0.92] {
            close(meter.hit(t).total_fall_db, 0.0, 0.1);
        }
        // None is, so it may have faded.
        assert!(meter.hit(0.95).total_fall_db > 40.0);
    }

    #[test]
    fn a_hit_just_before_the_end_is_found() {
        for (sound, kind) in [kick(), snare(), hat()].iter().zip(KINDS) {
            let mut x = silence(1.0);
            add(&mut x, 0.95, sound);
            assert_eq!(found(&detect(&x, SR)), [kind]);
        }
    }

    #[test]
    fn flatness_is_the_geometric_over_the_arithmetic_mean() {
        // √(1 · 4) = 2, and the mean is 2.5.
        close(flatness(&[9.0, 1.0, 4.0, 9.0], &(1..3)), 0.8, 1e-6);
        close(flatness(&[3.0; 8], &(0..8)), 1.0, 1e-6);
        assert!(flatness(&[0.0, 0.0, 1.0, 0.0], &(0..4)) < 0.01);
        assert!(flatness(&[], &(0..4)).is_finite());
    }

    fn level(db: f32) -> f32 {
        10.0_f32.powf(db / 10.0)
    }

    /// Levels of the five bands in decibels. Everything else fits any drum.
    fn hit(levels: [f32; 5]) -> Hit {
        let [low, body, noise, presence, air] = levels.map(level);
        let bands = |x| Bands {
            low: x,
            body: x,
            noise: x,
            presence: x,
            air: x,
        };
        Hit {
            attack: Bands {
                low,
                body,
                noise,
                presence,
                air,
            },
            rise_db: bands(30.0),
            total_rise_db: 30.0,
            low_fall_db: 30.0,
            total_fall_db: 30.0,
            flatness: 0.5,
        }
    }

    const LOUD: Loud = Loud {
        low: 1.0,
        air: 0.001,
        total: 1.0,
    };
    const KICK: [f32; 5] = [0.0, -10.0, -20.0, -30.0, -80.0];
    const SNARE: [f32; 5] = [-30.0, 0.0, 10.0, -5.0, -20.0];
    const HAT: [f32; 5] = [-60.0, -60.0, -25.0, -40.0, -30.0];
    const TOM: [f32; 5] = [-30.0, 0.0, -30.0, -40.0, -80.0];

    fn scores(hit: &Hit) -> Vec<(DrumKind, f32)> {
        kinds(hit, &LOUD, &DrumConfig::default())
    }

    #[test]
    fn typical_hits_have_one_kind() {
        for (levels, kind) in KINDS.iter().zip([KICK, SNARE, HAT]).map(|(k, l)| (l, *k)) {
            assert_eq!(scores(&hit(levels)), [(kind, 1.0)], "{levels:?}");
        }
        assert_eq!(scores(&hit(TOM)), [(DrumKind::Other, 1.0)]);
    }

    /// Changes one thing about a hit so that it is `beyond` decibels past the limit
    /// of one condition, and checks the score, which is 0.5 at the limit.
    fn assert_limit(kind: DrumKind, change: impl Fn(f32) -> Hit) {
        let score = |beyond: f32| {
            let scores = scores(&change(beyond));
            let score = scores.iter().find(|(k, _)| *k == kind);
            score.map(|(_, score)| *score)
        };
        // The margin is 6 dB.
        close(score(3.0).unwrap(), 0.75, 1e-3);
        close(score(0.6).unwrap(), 0.55, 1e-3);
        assert_eq!(score(-0.6), None);
        assert_eq!(score(-20.0), None);
    }

    #[test]
    fn a_kick_must_pass_every_condition() {
        let cfg = DrumConfig::default();
        let kick = |change: &dyn Fn(&mut Hit)| {
            let mut hit = hit(KICK);
            change(&mut hit);
            hit
        };
        assert_limit(DrumKind::Kick, |x| {
            kick(&|h| h.rise_db.low = cfg.min_rise_db + x)
        });
        assert_limit(DrumKind::Kick, |x| {
            kick(&|h| h.low_fall_db = cfg.min_fall_db + x)
        });
        assert_limit(DrumKind::Kick, |x| {
            kick(&|h| {
                h.attack.low = level(x - cfg.kick_range_db);
                h.attack.body = level(-60.0);
            })
        });
        assert_limit(DrumKind::Kick, |x| {
            kick(&|h| h.attack.body = level(-cfg.kick_depth_db - x))
        });
    }

    #[test]
    fn a_snare_must_pass_every_condition() {
        let cfg = DrumConfig::default();
        let snare = |change: &dyn Fn(&mut Hit)| {
            let mut hit = hit(SNARE);
            change(&mut hit);
            hit
        };
        assert_limit(DrumKind::Snare, |x| {
            snare(&|h| h.rise_db.body = cfg.min_rise_db + x)
        });
        assert_limit(DrumKind::Snare, |x| {
            snare(&|h| {
                // Together 0 dB.
                (h.attack.low, h.attack.body) = (0.5, 0.5);
                h.attack.presence = level(-30.0);
                h.attack.noise = level(cfg.snare_noise_db + x);
            })
        });
        assert_limit(DrumKind::Snare, |x| {
            snare(&|h| h.attack.presence = level(-cfg.snare_body_db - x))
        });
        assert_limit(DrumKind::Snare, |x| {
            snare(&|h| {
                let half = 0.5 * level(x - cfg.snare_range_db);
                (h.attack.low, h.attack.body, h.attack.noise) = (0.0, half, half);
                h.attack.presence = level(-60.0);
            })
        });
        // Its margin is the limit itself.
        assert_limit(DrumKind::Snare, |x| {
            snare(&|h| h.flatness = cfg.snare_flatness * (1.0 + x / cfg.margin_db))
        });
    }

    #[test]
    fn a_hat_must_pass_every_condition() {
        let cfg = DrumConfig::default();
        let hat = |levels: [f32; 5], change: &dyn Fn(&mut Hit)| {
            let mut hit = hit(levels);
            change(&mut hit);
            hit
        };
        assert_limit(DrumKind::HiHat, |x| {
            hat(HAT, &|h| h.rise_db.air = cfg.min_rise_db + x)
        });
        assert_limit(DrumKind::HiHat, |x| {
            hat(HAT, &|h| {
                h.attack.air = level(x - 30.0 - cfg.hat_range_db);
                h.attack.presence = level(-60.0);
            })
        });
        assert_limit(DrumKind::HiHat, |x| {
            hat(HAT, &|h| {
                h.attack.presence = level(-30.0 - cfg.hat_brightness_db - x)
            })
        });
        // The noise of a snare needs more on top.
        assert_limit(DrumKind::HiHat, |x| {
            hat(SNARE, &|h| {
                h.attack.air = level(-5.0 + cfg.hat_over_snare_db + x)
            })
        });
    }

    #[test]
    fn another_drum_must_be_loud_fade_and_fit_nothing_else() {
        let cfg = DrumConfig::default();
        let tom = |change: &dyn Fn(&mut Hit)| {
            let mut hit = hit(TOM);
            change(&mut hit);
            hit
        };
        assert_limit(DrumKind::Other, |x| {
            tom(&|h| h.total_rise_db = cfg.min_rise_db + x)
        });
        assert_limit(DrumKind::Other, |x| {
            tom(&|h| h.total_fall_db = cfg.min_fall_db + x)
        });
        assert_limit(DrumKind::Other, |x| {
            tom(&|h| {
                let total = level(x - cfg.other_range_db);
                (h.attack.low, h.attack.body, h.attack.noise) = (0.0, total, 0.0);
            })
        });
        // The better it fits as a kick, the less it does here.
        assert_limit(DrumKind::Other, |x| {
            tom(&|h| h.attack.low = level(cfg.kick_depth_db - x))
        });
    }

    #[test]
    fn a_hit_exactly_at_a_limit_does_not_count() {
        let mut kick = hit(KICK);
        kick.rise_db.low = DrumConfig::default().min_rise_db;
        assert_eq!(scores(&kick), []);
        // This is no snare either, so the hi-hat need not be brighter than one.
        let mut snare = hit(SNARE);
        snare.rise_db.body = DrumConfig::default().min_rise_db;
        snare.attack.air = level(-5.0);
        assert_eq!(scores(&snare), [(DrumKind::HiHat, 1.0)]);
    }

    #[test]
    fn loud_is_what_a_tenth_of_the_hits_reach() {
        let hits: Vec<Hit> = (0..20_u8)
            .map(|i| {
                let i = f32::from(i);
                let mut hit = hit(KICK);
                (hit.attack.low, hit.attack.body, hit.attack.noise) = (i, 0.0, 100.0);
                hit.attack.air = 2.0 * i;
                hit
            })
            .collect();
        let loud = Loud::of(&hits);
        assert_eq!((loud.low, loud.air, loud.total), (17.0, 34.0, 117.0));
        assert_eq!(Loud::of(&hits[5..6]).air, 10.0);
        // Bands with next to nothing in them.
        let faint = Loud::of(&hits[..1]);
        assert_eq!((faint.low, faint.air), (0.1, 0.1));
        assert_eq!(Loud::of(&[]).low, 0.0);
    }

    #[test]
    #[ignore = "performance; run in release"]
    fn ten_minutes_are_fast() {
        let (bars, _) = rock();
        let mut x = white_noise(1, 0.03, 600.0);
        for start in 0..142 {
            add(&mut x, f64::from(start) * 4.2, &bars);
        }
        for signal in [x, white_noise(2, 0.5, 600.0)] {
            let started = std::time::Instant::now();
            let events = detect(&signal, SR).len();
            let elapsed = started.elapsed();
            println!("{events} events in {elapsed:?}");
            assert!(elapsed.as_secs_f64() < 5.0);
        }
    }

    #[test]
    #[ignore = "needs MUSICGRAPH_ASSETS and the separation model"]
    fn real_drum_stems_have_a_plausible_number_of_hits() {
        use mg_core::{Separator, StemId};

        let files = mg_core::testing::real_recordings();
        assert!(!files.is_empty(), "no recordings");
        for file in files {
            let mix = mg_io::decode::load(&file, Some((60.0, 80.0))).unwrap();
            let stems = mg_separate::OnnxSeparator::new()
                .unwrap()
                .separate(&mix, &mut |_| {})
                .unwrap();
            let (_, drums) = stems.iter().find(|(id, _)| *id == StemId::Drums).unwrap();
            let mono = drums.to_mono();
            let events = detect(&mono, SR);
            assert_valid(&events, drums.duration());
            assert_eq!(events, detect(&mono, SR));
            let rate = events.len() as f64 / drums.duration();
            let count = |kind| times_of(&events, kind).len();
            println!(
                "{}: {rate:.1} events per second; {} kicks, {} snares, {} hats, {} others",
                file.display(),
                count(DrumKind::Kick),
                count(DrumKind::Snare),
                count(DrumKind::HiHat),
                count(DrumKind::Other)
            );
            assert!((0.5..=25.0).contains(&rate), "{rate}");
        }
    }
}
