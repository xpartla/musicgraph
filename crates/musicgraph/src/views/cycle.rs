//! Cycle zoom: a few periods of the wave itself, its harmonics, and the equation
//! that describes them (step 18).

use std::f64::consts::{FRAC_PI_2, TAU};
use std::ops::Range;

use mg_analysis::sinusoid;
use mg_core::{AudioBuffer, Partial, PitchTrack, Seconds, hz_to_midi, midi_to_name};
use mg_dsp::filters::find_trigger;
use mg_dsp::stft::{Stft, hann};
use mg_tui::{BarsWidget, EquationLine, LineWidget};
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::Style;

use super::{Caption, ViewCtx};
use crate::lanes::{HEADROOM, LaneData};

/// Below this confidence there is no pitch.
const VOICED: f32 = 0.5;

/// Harmonics with a bar.
const HARMONICS: usize = 16;

/// Levels from this far below the loudest sample of the lane up to it have a bar.
const RANGE_DB: f32 = 60.0;

/// The loudest sample counts as at least this, so that a lane with nothing but
/// faint noise has no bars.
const LOWEST_PEAK: f32 = 0.001;

/// The lowest and the highest frequency of the spectrum.
const SPECTRUM_HZ: (f64, f64) = (40.0, 20_000.0);

/// While the song plays, the text changes after this much of it, so that it can be
/// read.
const TEXT_S: Seconds = 0.1;

/// Residuals below this say nothing more.
const LOWEST_RESIDUAL_DB: f32 = -120.0;

/// How often the partials are fitted to the samples, and how many of the strongest.
/// More would take too long for a picture.
const REFINEMENTS: usize = 2;
const REFINED: usize = 8;

/// The keys of this view, which have no room in the status row.
const KEYS: &str = "k/K terms · e hear it ";

/// How long the window is: so many periods of a sound that has a pitch, and so many
/// milliseconds of any other.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Size {
    pub(crate) ms: u16,
    pub(crate) periods: u16,
}

/// The stretch of a stem that is shown.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Window {
    /// The left edge in samples from the start of the song. It can lie between two.
    start: f64,
    /// Length in samples.
    len: usize,
    /// The pitch in hertz, and the number of its periods in the window.
    pitch: Option<(f32, u16)>,
    sample_rate: u32,
}

impl Window {
    /// The window for a lane at time `cursor`. For a sound with a pitch it starts
    /// where the fundamental rises through zero, at most about half a period away,
    /// so that the wave stands still while it plays. Otherwise it starts at the
    /// cursor.
    pub(crate) fn new(lane: &LaneData, size: Size, cursor: Seconds) -> Self {
        let audio = &lane.audio;
        let sample_rate = audio.sample_rate.max(1);
        let rate = f64::from(sample_rate);
        // Casts turn negative numbers and NaN into zero.
        let around = (cursor * rate).round() as usize;
        let pitch = lane.pitch.as_ref().and_then(|track| f0_at(track, cursor));
        let pitch = pitch.filter(|&f0| f0 < sample_rate as f32 / 4.0);
        if let Some(f0) = pitch.filter(|_| around < audio.frames()) {
            let period = rate / f64::from(f0);
            let len = (f64::from(size.periods) * period).round() as usize;
            return Self {
                start: rising(audio, around, period, len),
                len,
                pitch: Some((f0, size.periods)),
                sample_rate,
            };
        }
        Self::fixed(size, cursor, sample_rate)
    }

    /// The window for a sound without a pitch.
    pub(super) fn fixed(size: Size, cursor: Seconds, sample_rate: u32) -> Self {
        let rate = f64::from(sample_rate);
        Self {
            start: (cursor * rate).round().max(0.0),
            len: (f64::from(size.ms) / 1_000.0 * rate).round() as usize,
            pitch: None,
            sample_rate,
        }
    }

    /// Length in seconds.
    pub(crate) fn length(&self) -> Seconds {
        self.len as f64 / f64::from(self.sample_rate)
    }

    /// The times at the left and the right edge.
    pub(super) fn times(&self) -> (Seconds, Seconds) {
        let start = self.start / f64::from(self.sample_rate);
        (start, start + self.length())
    }

    /// The first whole sample, where the analysis starts.
    fn first(&self) -> usize {
        self.start.round() as usize
    }
}

/// What this view needs to know besides the lane.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Settings {
    pub(crate) window: Window,
    /// Number of terms of the equation.
    pub(crate) terms: usize,
    pub(crate) playing: bool,
    /// Text for the badge, about hearing the equation.
    pub(crate) badge: &'static str,
}

/// The pitch at time `t` in hertz, if there is one.
fn f0_at(track: &PitchTrack, t: Seconds) -> Option<f32> {
    let index = (t / track.hop_s).round();
    // A cast would turn negative numbers and NaN into the first frame.
    let frame = (index >= 0.0).then(|| track.frames.get(index as usize))??;
    // Lower ones are no sound, and their windows would be very long.
    let is_pitch = frame.f0_hz >= 20.0 && frame.f0_hz.is_finite();
    (frame.confidence >= VOICED && is_pitch).then_some(frame.f0_hz)
}

/// These samples as one channel, as far as the stem has them.
fn mono(audio: &AudioBuffer, frames: Range<usize>) -> Vec<f32> {
    let channels = usize::from(audio.channels.max(1));
    let sample = |frame: usize| frame.min(audio.frames()) * channels;
    audio.samples[sample(frames.start)..sample(frames.end.max(frames.start))]
        .chunks_exact(channels)
        .map(|frame| {
            let mean = frame.iter().sum::<f32>() / channels as f32;
            if mean.is_finite() { mean } else { 0.0 }
        })
        .collect()
}

/// The place near `around` where the fundamental rises through zero, in samples.
///
/// The trigger finds a whole sample. The phase of the fundamental in the window that
/// starts there gives the rest, without which steep parts of the curve would flicker.
fn rising(audio: &AudioBuffer, around: usize, period: f64, len: usize) -> f64 {
    // All that the trigger reads.
    let before = around.min((7.0 * period) as usize);
    let part = mono(audio, around - before..around + (2.0 * period) as usize + 2);
    let first = around - before + find_trigger(&part, before, period as f32);

    let samples = mono(audio, first..first + len);
    let weighted = samples.iter().zip(hann(samples.len()));
    let weighted: Vec<f64> = weighted.map(|(x, w)| f64::from(x * w)).collect();
    let (re, im, _) = turned_back(&weighted, TAU / period, 0.0, 0.0);
    if re == 0.0 && im == 0.0 {
        return first as f64;
    }
    // cos(step · offset + phase) rises through zero at −π/2.
    let turns = (-FRAC_PI_2 - im.atan2(re)) / TAU;
    let start = first as f64 + (turns - turns.round()) * period;
    if start < 0.0 { start + period } else { start }
}

/// What this view keeps for a lane from one frame to the next.
#[derive(Default)]
pub(super) struct State(Option<Text>);

/// The two lines of text, and what they were made for.
struct Text {
    cursor: Seconds,
    settings: (usize, u16),
    readout: String,
    equation: String,
}

/// Draws the focused lane at Cycle zoom.
pub(super) fn render_lane(
    frame: &mut Frame<'_>,
    plot: Rect,
    ctx: &ViewCtx<'_>,
    lane: &LaneData,
    state: &mut State,
) -> Caption {
    let Settings {
        window,
        terms,
        playing,
        badge,
    } = ctx.cycle;
    let first = window.first();
    let samples = mono(&lane.audio, first..first + window.len);
    let partials = match samples.len() {
        // Too short for a spectrum.
        0..4 => Vec::new(),
        _ => refine(
            sinusoid::analyze_frame(&samples, window.sample_rate, terms),
            &samples,
            window.sample_rate,
        ),
    };

    let texts = plot.height.saturating_sub(2).min(2);
    let bars = if plot.height < 10 { 0 } else { plot.height / 3 };
    let [scope, text, bars] = Layout::vertical([
        Constraint::Fill(1),
        Constraint::Length(texts),
        Constraint::Length(bars),
    ])
    .areas(plot);
    render_scope(frame, scope, ctx, lane, &partials);
    // One free column on the left, as in a title.
    let text = Rect {
        x: text.x + text.width.min(1),
        width: text.width.saturating_sub(1),
        ..text
    };
    if !text.is_empty() {
        let settings = (terms, text.width);
        let is_current = |shown: &Text| {
            playing && shown.settings == settings && (ctx.cursor - shown.cursor).abs() < TEXT_S
        };
        let shown = match state.0.take().filter(is_current) {
            Some(shown) => shown,
            None => Text {
                cursor: ctx.cursor,
                settings,
                readout: readout(&window, &samples, terms),
                equation: equation(&window, &partials, usize::from(text.width)),
            },
        };
        let theme = ctx.theme;
        let [equation, readout] =
            Layout::vertical([Constraint::Length(1), Constraint::Fill(1)]).areas(text);
        frame.render_widget(EquationLine::new(&shown.equation, theme.text), equation);
        frame.buffer_mut().set_stringn(
            readout.x,
            readout.y,
            if readout.is_empty() {
                ""
            } else {
                &shown.readout
            },
            usize::from(readout.width),
            Style::new().fg(theme.bar),
        );
        state.0 = Some(shown);
    }
    if !bars.is_empty() {
        match window.pitch {
            Some((f0, _)) => render_harmonics(frame, bars, ctx, lane, &samples, f0),
            None => render_spectrum(frame, bars, ctx, lane, &samples),
        }
    }
    Caption {
        readout: KEYS.into(),
        badge: badge.into(),
    }
}

/// Fits the partials to the samples more closely, by least squares under a Hann
/// window.
///
/// In a window of a few periods, a partial is disturbed by its own mirror image below
/// 0 Hz: a sine of 440.0 Hz is found at 440.1 Hz. What the partials miss shows by how
/// much each one is off.
fn refine(mut partials: Vec<Partial>, samples: &[f32], rate: u32) -> Vec<Partial> {
    let weights = hann(samples.len());
    let weak = partials.split_off(partials.len().min(REFINED));
    let others = sum(&weak, rate, 0.0, samples.len());
    let missed = |partials: &[Partial]| -> Vec<f64> {
        let model = sum(partials, rate, 0.0, samples.len());
        let model = model.iter().zip(&others).map(|(x, y)| x + y);
        let missed = samples.iter().zip(model);
        missed.map(|(x, y)| f64::from(*x) - y).collect()
    };
    let weighted = |rest: &[f64]| -> Vec<f64> {
        let rest = rest.iter().zip(&weights);
        rest.map(|(x, w)| x * f64::from(*w)).collect()
    };
    let energy = |rest: &[f64], weighted: &[f64]| -> f64 {
        rest.iter().zip(weighted).map(|(x, y)| x * y).sum()
    };
    let middle = samples.len() as f64 / 2.0;
    let moments = weights.iter().enumerate().map(|(i, w)| {
        let w = f64::from(*w);
        (w, w * (i as f64 - middle).powi(2))
    });
    let (total, spread) = moments.fold((0.0, 0.0), |(a, b), (x, y)| (a + x, b + y));

    let mut rest = missed(&partials);
    let mut part = weighted(&rest);
    let mut error = energy(&rest, &part);
    for _ in 0..REFINEMENTS {
        let mut next = partials.clone();
        for p in &mut next {
            // The rest, turned back by the partial. Its real part is due to the
            // amplitude, its imaginary part to the phase in the middle, and the slope
            // of that to the frequency.
            let step = TAU * f64::from(p.freq_hz) / f64::from(rate);
            let (along, across, slope) = turned_back(&part, step, f64::from(p.phase), middle);
            let amp = f64::from(p.amp);
            let turn = 2.0 * slope / (spread * amp);
            let phase = f64::from(p.phase) + 2.0 * across / (total * amp) - turn * middle;
            p.amp = (amp + 2.0 * along / total) as f32;
            p.freq_hz = ((step + turn) / TAU * f64::from(rate)) as f32;
            p.phase = (phase - TAU * (phase / TAU).round()) as f32;
        }
        rest = missed(&next);
        part = weighted(&rest);
        let better = energy(&rest, &part);
        // Partials that overlap can make each other worse. This is false for NaN.
        let is_better = better < error && next.iter().all(|p| p.amp > 0.0 && p.freq_hz > 0.0);
        if !is_better {
            break;
        }
        (partials, error) = (next, better);
    }
    partials.extend(weak);
    partials.sort_by(|a, b| b.amp.total_cmp(&a.amp));
    partials
}

/// Draws the wave, and behind it the sum of the partials.
fn render_scope(
    frame: &mut Frame<'_>,
    area: Rect,
    ctx: &ViewCtx<'_>,
    lane: &LaneData,
    partials: &[Partial],
) {
    let window = &ctx.cycle.window;
    let wave = wave(&lane.audio, window);
    let mut model = model(partials, window);
    for (y, x) in model.iter_mut().zip(&wave) {
        if x.is_nan() {
            *y = f32::NAN;
        }
    }
    let scale = lane.peak.max(LOWEST_PEAK) / HEADROOM;
    let curves = LineWidget::new(&wave, (-scale, scale), ctx.theme.stem(lane.id)).secondary(&model);
    frame.render_widget(curves, area);
}

/// The samples of the window. When it starts between two samples, so do these, on a
/// cubic curve through the four around each. Not a number where there is no sound.
fn wave(audio: &AudioBuffer, window: &Window) -> Vec<f32> {
    let whole = window.start.floor();
    let part = window.start - whole;
    let whole = whole as usize;
    // One more before the window and two after it.
    let before = whole.min(1);
    let samples = mono(audio, whole - before..whole + window.len + 2);
    let last = samples.len().saturating_sub(1);
    let at = |i: usize| f64::from(samples[i.min(last)]);
    (before..before + window.len)
        .map(|i| {
            if i >= samples.len() {
                return f32::NAN;
            }
            let [a, b, c, d] = [at(i.saturating_sub(1)), at(i), at(i + 1), at(i + 2)];
            let (x, y) = (part, 1.0 - part);
            // Lagrange's formula for the points -1, 0, 1 and 2.
            let value = -a * x * y * (1.0 + y) / 6.0
                + b * (1.0 + x) * y * (1.0 + y) / 2.0
                + c * (1.0 + x) * x * (1.0 + y) / 2.0
                - d * (1.0 + x) * x * y / 6.0;
            value as f32
        })
        .collect()
}

/// The sum of the partials at the times of [`wave`]. Their time counts from the
/// first whole sample of the window.
fn model(partials: &[Partial], window: &Window) -> Vec<f32> {
    let offset = window.start - window.first() as f64;
    let sum = sum(partials, window.sample_rate, offset, window.len);
    sum.into_iter().map(|x| x as f32).collect()
}

/// `len` samples of the sum of the partials, from `offset` samples after their time
/// zero on.
fn sum(partials: &[Partial], rate: u32, offset: f64, len: usize) -> Vec<f64> {
    // Full blocks, so that each can be computed at once.
    let mut sum = vec![0.0; len.next_multiple_of(BLOCK)];
    for p in partials {
        let step = TAU * f64::from(p.freq_hz) / f64::from(rate);
        let amp = f64::from(p.amp);
        // Each block follows from the two before it:
        // cos(x + d) = 2·cos(d)·cos(x) − cos(x − d).
        let block = |first: f64| -> [f64; BLOCK] {
            let angle = |i: usize| step * (offset + first + i as f64) + f64::from(p.phase);
            std::array::from_fn(|i| amp * angle(i).cos())
        };
        let (mut before, mut now) = (block(-(BLOCK as f64)), block(0.0));
        let twice = 2.0 * (step * BLOCK as f64).cos();
        for sum in sum.as_chunks_mut::<BLOCK>().0 {
            for i in 0..BLOCK {
                sum[i] += now[i];
                let next = twice * now[i] - before[i];
                (before[i], now[i]) = (now[i], next);
            }
        }
    }
    sum.truncate(len);
    sum
}

/// The sums of `samples` times the cosine and minus the sine of a wave, and the
/// latter also weighted with the distance from `middle`.
fn turned_back(samples: &[f64], step: f64, phase: f64, middle: f64) -> (f64, f64, f64) {
    let mut wave = Turning::new(step, phase);
    let mut sums = [[0.0; 3]; BLOCK];
    for (n, block) in samples.chunks(BLOCK).enumerate() {
        for (i, x) in block.iter().enumerate() {
            let across = -x * wave.im[i];
            sums[i][0] += x * wave.re[i];
            sums[i][1] += across;
            sums[i][2] += across * ((n * BLOCK + i) as f64 - middle);
        }
        wave.advance();
    }
    let total = |which: usize| sums.iter().map(|sums| sums[which]).sum();
    (total(0), total(1), total(2))
}

/// Samples of a wave that are computed at once.
const BLOCK: usize = 8;

/// Cosine and sine of a phase that grows by the same step from sample to sample.
/// Turning by one block at a time is many times faster than calling `cos`.
struct Turning {
    re: [f64; BLOCK],
    im: [f64; BLOCK],
    /// Sine and cosine of the step from block to block.
    block: (f64, f64),
}

impl Turning {
    fn new(step: f64, phase: f64) -> Self {
        let at = |i: usize| step * i as f64 + phase;
        Self {
            re: std::array::from_fn(|i| at(i).cos()),
            im: std::array::from_fn(|i| at(i).sin()),
            block: (step * BLOCK as f64).sin_cos(),
        }
    }

    fn advance(&mut self) {
        let (sin, cos) = self.block;
        for (re, im) in self.re.iter_mut().zip(&mut self.im) {
            (*re, *im) = (*re * cos - *im * sin, *re * sin + *im * cos);
        }
    }
}

/// `x`, with the minus sign that equations have, and without one for zero.
fn number(x: f32) -> String {
    let text = format!("{x:.1}");
    match text.strip_prefix('-') {
        Some("0.0") => "0.0".into(),
        Some(digits) => format!("−{digits}"),
        None => text,
    }
}

/// How good the equation is, and what the length of the window means.
fn readout(window: &Window, samples: &[f32], terms: usize) -> String {
    let residual = if samples.is_empty() {
        0.0
    } else {
        sinusoid::frame_residual_db(samples, window.sample_rate, terms)
    };
    let mut text = format!(
        "K = {terms} · residual {} dB · window {:.1} ms",
        number(residual.max(LOWEST_RESIDUAL_DB)),
        window.length() * 1_000.0,
    );
    if let Some((_, periods)) = window.pitch {
        text += &format!(" ({periods} periods)");
    }
    text += &format!(" · Δf = {:.1} Hz", 1.0 / window.length());
    if let Some((f0, _)) = window.pitch {
        let name = midi_to_name(hz_to_midi(f0).round() as i32);
        text += &format!(" · f₀ = {f0:.1} Hz ({name})");
    } else {
        text += " · no pitch";
    }
    text
}

/// The partials as one line of at most `width` columns, after the time at which the
/// window starts, because they hold for this window only.
///
/// Amplitudes have two decimals. Those of a quiet sound are multiplied by a power of
/// 100, which is then on the left side too.
fn equation(window: &Window, partials: &[Partial], width: usize) -> String {
    let ms = (window.times().0 * 1_000.0).round() as u64;
    let mut prefix = format!(
        "at {}:{:02}.{:03}  ",
        ms / 60_000,
        ms / 1_000 % 60,
        ms % 1_000
    );
    let strongest = partials.first().map_or(0.0, |partial| partial.amp);
    let mut factor = 1;
    while strongest > 0.0 && strongest * (factor as f32) < 0.05 && factor < 1_000_000 {
        factor *= 100;
    }
    if factor > 1 {
        prefix += &format!("{factor}·");
    }
    let scaled: Vec<Partial> = partials
        .iter()
        .map(|partial| Partial {
            amp: partial.amp * factor as f32,
            ..*partial
        })
        .collect();
    let room = width.saturating_sub(prefix.chars().count());
    prefix + &sinusoid::format_equation(&scaled, room)
}

/// The height of a bar in dB: the amplitude relative to the loudest sample of the
/// lane, so that a note that fades has shorter and shorter bars.
fn level(amplitude: f32, lane: &LaneData) -> f32 {
    20.0 * (amplitude / lane.peak.max(LOWEST_PEAK)).log10()
}

/// Draws a bar for each multiple of the pitch.
fn render_harmonics(
    frame: &mut Frame<'_>,
    area: Rect,
    ctx: &ViewCtx<'_>,
    lane: &LaneData,
    samples: &[f32],
    f0: f32,
) {
    let rate = ctx.cycle.window.sample_rate;
    let levels: Vec<(String, f32)> = sinusoid::harmonic_amplitudes(samples, rate, f0, HARMONICS)
        .into_iter()
        .zip(1..)
        .map(|(amplitude, n)| {
            let name = if n == 1 {
                "f₀".into()
            } else {
                format!("{n}f₀")
            };
            (name, level(amplitude, lane))
        })
        .collect();
    let bars: Vec<(&str, f32)> = levels.iter().map(|(n, db)| (n.as_str(), *db)).collect();
    let color = ctx.theme.stem(lane.id);
    frame.render_widget(
        BarsWidget::new(&bars, (-RANGE_DB, 0.0), color, ctx.theme),
        area,
    );
}

/// Draws the spectrum with a logarithmic axis, one bar in each column.
fn render_spectrum(
    frame: &mut Frame<'_>,
    area: Rect,
    ctx: &ViewCtx<'_>,
    lane: &LaneData,
    samples: &[f32],
) {
    let n_fft = samples.len().saturating_mul(2).next_power_of_two();
    let mut plan = Stft::zero_padded(samples.len(), n_fft);
    let amplitudes: Vec<f32> = plan
        .forward(samples)
        .iter()
        .map(|bin| 4.0 * bin.norm() / samples.len() as f32)
        .collect();
    let bin_hz = f64::from(ctx.cycle.window.sample_rate) / n_fft as f64;
    let (low, high) = SPECTRUM_HZ;
    let octaves = (high / low).ln();
    let columns = f64::from(area.width);
    let bin = |column: usize| {
        let hz = low * (octaves * column as f64 / columns).exp();
        (hz / bin_hz).round() as usize
    };
    let bars: Vec<(&str, f32)> = (0..usize::from(area.width))
        .map(|column| {
            // The loudest one in the column, or the nearest if there is none.
            let bins = bin(column)..bin(column + 1).max(bin(column) + 1);
            let loudest = amplitudes.get(bins).unwrap_or_default().iter().copied();
            ("", level(loudest.fold(0.0, f32::max), lane))
        })
        .collect();
    let color = ctx.theme.stem(lane.id);
    frame.render_widget(
        BarsWidget::new(&bars, (-RANGE_DB, 0.0), color, ctx.theme),
        area,
    );
    if area.height > 1 {
        for (hz, name) in [
            (100.0_f64, "100 Hz"),
            (1_000.0, "1 kHz"),
            (10_000.0, "10 kHz"),
        ] {
            let column = ((hz / low).ln() / octaves * columns) as u16;
            let style = Style::new().fg(ctx.theme.dim);
            let room = usize::from(area.width - column);
            frame
                .buffer_mut()
                .set_stringn(area.x + column, area.bottom() - 1, name, room, style);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;
    use std::sync::Arc;
    use std::time::Instant;

    use mg_core::testsignal::{HarmonicTone, sine, white_noise};
    use mg_core::{PitchFrame, SAMPLE_RATE, StemId};
    use mg_project::{Cache, FakeSeparator, Request, StemSource};
    use proptest::prelude::*;
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use ratatui::buffer::Buffer;
    use ratatui::style::Color;

    use super::super::overlays::tests::{Picture, row};
    use super::super::{Lane, Scale, Strip, Zoom, plot_columns, render};
    use super::*;
    use crate::lanes;

    const HOP_S: f64 = 512.0 / 44_100.0;
    const PARTIALS: [f32; 6] = [0.3, 0.2, 0.1, 0.05, 0.03, 0.02];

    /// A song with one lane and this pitch, 0 for none.
    fn song(id: StemId, samples: Vec<f32>, f0_hz: f32) -> Picture {
        let audio = Arc::new(AudioBuffer::new(SAMPLE_RATE, 1, samples));
        let mut picture = Picture::new(Zoom::Cycle, audio.duration(), &[]);
        let mut data = LaneData::new(id, audio, 0.0);
        let frame = PitchFrame {
            f0_hz,
            confidence: if f0_hz > 0.0 { 0.9 } else { 0.0 },
        };
        let frames = vec![frame; (picture.duration / HOP_S).ceil() as usize];
        data.pitch = Some(PitchTrack {
            hop_s: HOP_S,
            frames,
        });
        picture.lanes.push(Lane::new(data));
        picture
    }

    fn harmonic(f0_hz: f64) -> Picture {
        let samples = HarmonicTone::new(f0_hz, &PARTIALS).render(1.0);
        song(StemId::Bass, samples, f0_hz as f32)
    }

    fn window(picture: &Picture) -> Window {
        Window::new(&picture.lanes[0].data, picture.scale.size(), picture.cursor)
    }

    /// The first lane in focus, below one row of ruler and its title.
    fn draw(picture: &Picture, playing: bool, columns: u16, height: u16) -> Buffer {
        let mut terminal = Terminal::new(TestBackend::new(columns + 1, height)).unwrap();
        let strips: Vec<_> = picture
            .lanes
            .iter()
            .map(|lane| Strip {
                lane,
                muted: false,
                soloed: false,
            })
            .collect();
        let draw = |frame: &mut Frame<'_>| {
            let mut ctx = picture.ctx(plot_columns(frame.area()).width);
            ctx.focus = Some(picture.lanes[0].data.id);
            ctx.show_cycle(window(picture), playing, "♪");
            render(frame, frame.area(), &ctx, &strips);
        };
        terminal.draw(draw).unwrap();
        terminal.backend().buffer().clone()
    }

    /// Of a picture with 32 rows: 30 for the plot, of which 10 are for the bars.
    const SCOPE: Range<u16> = 2..20;
    const EQUATION: u16 = 20;
    const READOUT: u16 = 21;
    const BARS: Range<u16> = 22..31;

    fn paused(picture: &Picture) -> Buffer {
        draw(picture, false, 100, 32)
    }

    fn rows(buffer: &Buffer, rows: Range<u16>) -> Vec<String> {
        rows.map(|y| row(buffer, y)).collect()
    }

    fn residual(buffer: &Buffer) -> f32 {
        let text = row(buffer, READOUT);
        let value = text.split("residual ").nth(1).unwrap();
        let value = value.split(" dB").next().unwrap().replace('−', "-");
        value.parse().unwrap()
    }

    #[test]
    fn four_periods_stand_still_wherever_the_position_is() {
        let mut picture = harmonic(110.0);
        picture.cursor = 0.3;
        let first = paused(&picture);
        let scope = rows(&first, SCOPE);
        // The highest point of each period, a quarter of the width apart.
        let top = scope
            .iter()
            .find(|row| row.contains(|c| c > '\u{2800}'))
            .unwrap();
        let peaks: Vec<_> = (0..4)
            .map(|quarter| {
                let part = top.chars().skip(1 + quarter * 25).take(25);
                part.collect::<String>()
            })
            .collect();
        assert!(peaks.iter().all(|peak| peak.trim() != ""), "{peaks:?}");
        assert!(
            peaks.iter().all(|p| p.contains(' ')) && peaks[0] == peaks[1],
            "{peaks:?}"
        );
        assert!(row(&first, READOUT).contains("window 36.4 ms (4 periods) · Δf = 27.5 Hz"));
        assert!(row(&first, READOUT).contains("f₀ = 110.0 Hz (A2)"));

        // One period further on, and at any other place.
        for step in [1.0, 2.0, 0.1, 0.3, 0.45, 0.6, 0.77, 7.9, 13.13] {
            picture.cursor = 0.3 + step / 110.0;
            let next = paused(&picture);
            assert_eq!(rows(&next, SCOPE), scope, "{step} periods");
        }
    }

    #[test]
    fn a_window_with_a_pitch_starts_where_the_fundamental_rises() {
        for f0 in [41.2, 110.0, 987.77] {
            let mut picture = song(StemId::Bass, sine(f0, 0.5, 1.0), f0 as f32);
            for (cursor, longer, periods) in
                [(0.0, 0, 4.0), (0.2, 0, 4.0), (0.51, 1, 5.0), (0.7, 9, 8.0)]
            {
                picture.cursor = cursor;
                picture.scale = Scale {
                    zoom: Zoom::Cycle,
                    ..Scale::default()
                };
                (0..longer).for_each(|_| picture.scale.resize(true));
                let window = window(&picture);
                let (start, end) = window.times();
                let turns = start * f0;
                assert!((turns - turns.round()).abs() < 0.002, "{f0} {cursor}");
                let distance = (start - cursor) * f0;
                assert!(distance.abs() < if cursor == 0.0 { 1.1 } else { 0.51 });
                // Up to half a sample more or less.
                assert!(((end - start) * f0 - periods).abs() < f0 / 80_000.0);
            }
            // Not two: the harmonics would not be told apart.
            (0..9).for_each(|_| picture.scale.resize(false));
            assert_eq!(window(&picture).pitch, Some((f0 as f32, 3)));
        }
    }

    /// With an offset the trigger finds no crossing and stays at the cursor.
    #[test]
    fn a_window_never_starts_before_the_song() {
        let samples = (0..44_100).map(|i| 0.5 + 0.1 * (TAU * f64::from(i) / 400.0).cos() as f32);
        let picture = song(StemId::Bass, samples.collect(), 110.25);
        // The cosine rises through its middle after three quarters of a period.
        let start = window(&picture).start;
        assert!((start - 300.0).abs() < 1.0, "{start}");
    }

    #[test]
    fn the_cursor_is_on_the_ruler_only() {
        let mut picture = harmonic(110.0);
        for cursor in [0.3, 0.303, 0.307] {
            picture.cursor = cursor;
            let buffer = paused(&picture);
            let marked = |y: u16| -> Vec<u16> {
                (1..101)
                    .filter(|&x| buffer[(x, y)].bg != Color::Reset)
                    .collect()
            };
            assert_eq!(marked(0), [1]);
            assert!((2..32).all(|y| marked(y).is_empty()), "{cursor}");
        }
    }

    #[test]
    fn a_sine_is_one_term() {
        let mut picture = song(StemId::Vocals, sine(440.0, 0.5, 1.0), 440.0);
        picture.cursor = 0.4;
        let buffer = paused(&picture);
        let equation = row(&buffer, EQUATION);
        // It starts where the sine rises: a cosine a quarter of a turn later.
        let expected = " at 0:00.400  x(t) ≈ 0.50·cos(2π·440.0t − 1.5";
        assert!(equation.starts_with(expected), "{equation}");
        assert_eq!(equation.matches("cos").count(), 1, "{equation}");
        assert!(residual(&buffer) < -60.0, "{}", residual(&buffer));
        assert!(row(&buffer, READOUT).contains("(A4)"));
    }

    #[test]
    fn partials_are_right_in_short_windows() {
        for (f0, phase) in [(82.4, 0.3), (440.0, -1.57), (1_000.0, 2.9)] {
            let expected = [(1.0, 0.3, phase), (2.0, 0.15, 1.0), (3.0, 0.05, -2.0)];
            let expected = expected.map(|(n, amp, phase)| Partial {
                freq_hz: n * f0,
                amp,
                phase,
            });
            let len = (4.0 * 44_100.0 / f0).round() as usize;
            let samples: Vec<f32> = sum(&expected, SAMPLE_RATE, 0.0, len)
                .into_iter()
                .map(|x| x as f32)
                .collect();
            let found = sinusoid::analyze_frame(&samples, SAMPLE_RATE, 8);
            let refined = refine(found, &samples, SAMPLE_RATE);
            assert_eq!(refined.len(), 3, "{refined:?}");
            for (a, b) in refined.iter().zip(&expected) {
                assert!((a.freq_hz / b.freq_hz - 1.0).abs() < 1e-4, "{refined:?}");
                assert!((a.amp - b.amp).abs() < 1e-3, "{refined:?}");
                assert!((a.phase - b.phase).abs() < 0.01, "{refined:?}");
            }
        }
    }

    /// Noise has many partials that overlap.
    #[test]
    fn refining_never_makes_the_partials_worse() {
        // Two tones of the same level, at distances from 1.5 to 4 bins.
        let close = (0..100u8).map(|i| {
            let hz = 1_000.0 + 50.0 * (1.5 + 0.1 * f32::from(i % 25));
            let phase = f32::from(i / 25) * 1.57;
            let two = [(1_000.0, 0.0), (hz, phase)].map(|(freq_hz, phase)| Partial {
                freq_hz,
                amp: 0.5,
                phase,
            });
            let two = sum(&two, SAMPLE_RATE, 0.0, 882).into_iter();
            two.map(|x| x as f32).collect()
        });
        let noise = (0..100).map(|seed| white_noise(seed, 0.5, 0.005));
        for (seed, samples) in noise.chain(close).enumerate() {
            let weights = hann(samples.len());
            let error = |partials: &[Partial]| -> f64 {
                let model = sum(partials, SAMPLE_RATE, 0.0, samples.len());
                let missed = samples.iter().zip(model).zip(&weights);
                missed
                    .map(|((x, y), w)| f64::from(*w) * (f64::from(*x) - y).powi(2))
                    .sum()
            };
            let found = sinusoid::analyze_frame(&samples, SAMPLE_RATE, 32);
            let refined = refine(found.clone(), &samples, SAMPLE_RATE);
            assert!(error(&refined) <= error(&found), "{seed}");
            assert!(refined.is_sorted_by(|a, b| a.amp >= b.amp));
        }
    }

    #[test]
    fn more_terms_never_make_the_residual_worse() {
        let mut picture = harmonic(110.0);
        picture.cursor = 0.4;
        (0..9).for_each(|_| picture.scale.change_terms(false));
        let mut shown = Vec::new();
        for terms in [1, 2, 4, 8, 16, 32, 64] {
            let buffer = paused(&picture);
            assert!(row(&buffer, READOUT).starts_with(&format!(" K = {terms} · ")));
            shown.push(residual(&buffer));
            picture.scale.change_terms(true);
        }
        assert!(shown.is_sorted_by(|a, b| a >= b), "{shown:?}");
        assert!(shown[0] > -10.0 && shown[6] < -60.0, "{shown:?}");
        assert_eq!(picture.scale.terms(), 64);
    }

    /// The curve behind the wave is drawn at the right time and in another colour.
    #[test]
    fn the_model_follows_the_wave() {
        let mut picture = harmonic(110.0);
        // A window that starts between two samples.
        picture.cursor = 0.31;
        let window = window(&picture);
        assert!((window.start - window.start.round()).abs() > 0.05);
        let lane = &picture.lanes[0].data;
        let samples = mono(&lane.audio, window.first()..window.first() + window.len);
        let wave = wave(&lane.audio, &window);
        let error = |terms| {
            let partials = sinusoid::analyze_frame(&samples, SAMPLE_RATE, terms);
            let partials = refine(partials, &samples, SAMPLE_RATE);
            sinusoid::residual_db(&wave, &model(&partials, &window))
        };
        assert!(error(6) < -45.0, "{}", error(6));
        assert!(error(1) > -10.0, "{}", error(1));
        // The wave itself is the tone at these times.
        let exact: Vec<f32> = (0..window.len)
            .map(|i| {
                let t = (window.start + i as f64) / 44_100.0;
                let term = |(n, a): (f64, &f32)| f64::from(*a) * (TAU * 110.0 * n * t).sin();
                let sum: f64 = [1.0, 2.0, 3.0, 4.0, 5.0, 6.0]
                    .into_iter()
                    .zip(&PARTIALS)
                    .map(term)
                    .sum();
                sum as f32
            })
            .collect();
        assert!(sinusoid::residual_db(&exact, &wave) < -80.0);

        let colors = |picture: &Picture| -> HashSet<_> {
            let buffer = paused(picture);
            let cells = SCOPE.flat_map(|y| (1..101).map(move |x| (x, y)));
            cells
                .filter(|&cell| buffer[cell].symbol() != " ")
                .map(|cell| buffer[cell].fg)
                .collect()
        };
        (0..9).for_each(|_| picture.scale.change_terms(false));
        assert_eq!(colors(&picture).len(), 2);
    }

    #[test]
    fn harmonics_have_bars_with_names() {
        let mut picture = harmonic(110.0);
        picture.cursor = 0.4;
        let buffer = paused(&picture);
        let names = row(&buffer, 31);
        let names: Vec<_> = names.split_whitespace().collect();
        assert_eq!(names.len(), HARMONICS);
        assert_eq!((names[0], names[1], names[15]), ("f₀", "2f₀", "16f₀"));
        // Eighths of a cell: nine rows for 60 dB. A bar is six columns wide.
        let peak = picture.lanes[0].data.peak;
        for n in 0..HARMONICS {
            let height: usize = BARS
                .map(|y| {
                    let symbol = buffer[(1 + 6 * n as u16, y)].symbol();
                    " ▁▂▃▄▅▆▇█"
                        .chars()
                        .position(|c| symbol.starts_with(c))
                        .unwrap()
                })
                .sum();
            let amplitude = PARTIALS.get(n).copied().unwrap_or(0.0);
            let expected = (20.0 * (amplitude / peak).log10() + 60.0).max(0.0) / 60.0 * 72.0;
            assert!(
                (height as f32 - expected).abs() <= 1.0,
                "{n}: {height} {expected}"
            );
        }
    }

    #[test]
    fn without_a_pitch_there_is_a_fixed_window_and_a_spectrum() {
        for track in [true, false] {
            let mut picture = song(StemId::Drums, sine(1_000.0, 0.5, 1.0), 0.0);
            if !track {
                picture.lanes[0].data.pitch = None;
            }
            picture.cursor = 0.1234;
            assert_eq!(window(&picture).times().0, 5_442.0 / 44_100.0);
            assert_eq!(window(&picture).len, 882);
            let buffer = paused(&picture);
            let readout = row(&buffer, READOUT);
            assert!(
                readout.contains("window 20.0 ms · Δf = 50.0 Hz · no pitch"),
                "{readout}"
            );
            // The highest bar is above its frequency.
            let names = row(&buffer, 31);
            let place = names.chars().position(|c| c == '1').unwrap();
            assert!(
                names
                    .chars()
                    .skip(place)
                    .collect::<String>()
                    .starts_with("100 Hz")
            );
            let kilo = names.split("1 kHz").next().unwrap().chars().count() as u16;
            let top = BARS
                .map(|y| {
                    (1..101)
                        .filter(|&x| buffer[(x, y)].symbol() != " ")
                        .collect()
                })
                .find(|columns: &Vec<u16>| !columns.is_empty())
                .unwrap();
            // The names start one column after the row's bar on the left.
            assert!(
                top.iter().all(|x| x.abs_diff(kilo + 1) <= 2),
                "{top:?} {kilo}"
            );
        }
    }

    #[test]
    fn the_text_can_be_read_while_playing() {
        let samples = mg_core::testsignal::chirp(200.0, 900.0, 0.5, 2.0);
        let mut picture = song(StemId::Other, samples, 0.0);
        let mut shown = |cursor, playing| {
            picture.cursor = cursor;
            rows(&draw(&picture, playing, 100, 32), EQUATION..READOUT + 1)
        };
        let first = shown(0.5, true);
        assert_eq!(shown(0.53, true), first);
        assert_eq!(shown(0.59, true), first);
        let second = shown(0.61, true);
        assert!(second[0].starts_with(" at 0:00.610  x(t)"), "{second:?}");
        // Paused it is always that of the picture, and so after a seek.
        assert!(shown(0.62, false)[0].starts_with(" at 0:00.620  "));
        assert!(shown(0.3, true)[0].starts_with(" at 0:00.300  "));
        // Another number of terms shows at once.
        picture.cursor = 0.31;
        picture.scale.change_terms(true);
        let text = rows(&draw(&picture, true, 100, 32), EQUATION..READOUT + 1);
        assert!(text[0].starts_with(" at 0:00.310  ") && text[1].starts_with(" K = 16 "));
    }

    #[test]
    fn quiet_amplitudes_are_not_written_as_zero() {
        let text = |amp| {
            let window = Window::fixed(Size { ms: 20, periods: 4 }, 61.25, SAMPLE_RATE);
            let partial = Partial {
                freq_hz: 100.0,
                amp,
                phase: 0.5,
            };
            equation(&window, &[partial], 80)
        };
        let term = "·cos(2π·100.0t + 0.50)";
        assert_eq!(text(0.3), format!("at 1:01.250  x(t) ≈ 0.30{term}"));
        assert_eq!(text(0.05), format!("at 1:01.250  x(t) ≈ 0.05{term}"));
        assert_eq!(text(0.012), format!("at 1:01.250  100·x(t) ≈ 1.20{term}"));
        assert_eq!(
            text(0.000_2),
            format!("at 1:01.250  10000·x(t) ≈ 2.00{term}")
        );
        assert_eq!(text(0.0), format!("at 1:01.250  x(t) ≈ 0.00{term}"));
    }

    #[test]
    fn numbers_have_a_true_minus_and_no_negative_zero() {
        assert_eq!(number(-23.44), "−23.4");
        assert_eq!(number(-0.04), "0.0");
        assert_eq!(number(0.0), "0.0");
        assert_eq!(number(f32::NEG_INFINITY.max(LOWEST_RESIDUAL_DB)), "−120.0");
    }

    #[test]
    fn silence_and_the_end_of_the_song_are_empty() {
        let mut picture = song(StemId::Other, vec![0.0; 44_100], 0.0);
        picture.cursor = 0.5;
        let buffer = paused(&picture);
        assert!(row(&buffer, EQUATION).trim_end().ends_with("  x(t) ≈ 0"));
        assert_eq!(residual(&buffer), 0.0);
        assert!(rows(&buffer, BARS).iter().all(|row| row.trim() == ""));

        // Half of the window lies behind the end.
        let mut picture = song(StemId::Other, white_noise(1, 0.5, 1.0), 0.0);
        picture.cursor = 0.99;
        let buffer = paused(&picture);
        let is_drawn = |x: u16| SCOPE.into_iter().any(|y| buffer[(x, y)].symbol() != " ");
        assert!((1..51).all(is_drawn) && !(51..101).any(is_drawn));
        picture.cursor = 1.0;
        let buffer = paused(&picture);
        assert!(rows(&buffer, SCOPE).iter().all(|row| row.trim() == ""));
    }

    #[test]
    fn channels_are_mixed_and_broken_samples_are_silent() {
        let samples = vec![0.5, 0.1, f32::NAN, 1.0, -0.4, 0.0];
        let audio = AudioBuffer::new(SAMPLE_RATE, 2, samples);
        assert_eq!(mono(&audio, 0..9), [0.3, 0.0, -0.2]);
        assert_eq!(mono(&audio, 1..2), [0.0]);
        assert_eq!(mono(&audio, 7..9), [0.0; 0]);
    }

    #[test]
    fn a_doubtful_pitch_is_none() {
        let at = |f0_hz, confidence, t| {
            let track = PitchTrack {
                hop_s: 0.01,
                frames: vec![PitchFrame { f0_hz, confidence }; 3],
            };
            f0_at(&track, t)
        };
        assert_eq!(at(110.0, 0.5, 0.02), Some(110.0));
        assert_eq!(at(110.0, 0.49, 0.02), None);
        assert_eq!(at(0.0, 0.9, 0.0), None);
        assert_eq!(at(f32::NAN, 0.9, 0.0), None);
        assert_eq!(at(110.0, 0.9, 0.03), None);
        assert_eq!(at(110.0, 0.9, -1.0), None);
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(100))]
        #[test]
        fn anything_can_be_drawn(
            position in 0.0f64..0.6,
            duration in prop_oneof![Just(0.0), 0.0f64..0.5],
            missing in 0.0f64..0.2,
            keys in prop::collection::vec(0u8..4, 0..8),
            columns in 0u16..130,
            height in 0u16..40,
            f0 in prop::collection::vec(prop_oneof![
                Just(0.0f32), Just(f32::NAN), Just(f32::INFINITY), Just(-1.0), 1.0f32..22_000.0,
            ], 0..50),
            confidence in prop_oneof![Just(f32::NAN), Just(-0.0), 0.0f32..1.0, Just(1.0)],
            hop_s in prop_oneof![Just(0.0), Just(f64::NAN), Just(HOP_S), -1.0f64..1.0],
            level in prop_oneof![Just(0.5f32), Just(1e-9), Just(f32::NAN), Just(1e30)],
            playing in any::<bool>(),
        ) {
            let samples = white_noise(1, 1.0, duration).iter().map(|x| x * level).collect();
            let mut picture = song(StemId::Bass, samples, 0.0);
            // The stem can be shorter than the song.
            picture.duration += missing;
            picture.cursor = position;
            for key in keys {
                match key {
                    0 => picture.scale.resize(true),
                    1 => picture.scale.resize(false),
                    2 => picture.scale.change_terms(true),
                    _ => picture.scale.change_terms(false),
                }
            }
            let frames = f0.into_iter().map(|f0_hz| PitchFrame { f0_hz, confidence }).collect();
            picture.lanes[0].data.pitch = Some(PitchTrack { hop_s, frames });
            for _ in 0..2 {
                let buffer = draw(&picture, playing, columns, height);
                prop_assert!(!buffer.content.iter().any(|cell| cell.symbol().contains("NaN")));
            }
        }
    }

    /// The longest windows and the most terms. 30 Hz is the lowest pitch that is found.
    #[test]
    #[ignore = "performance; run in release"]
    fn a_frame_at_cycle_zoom_takes_under_8_ms() {
        for f0 in [0.0, 30.0, 41.2, 110.0] {
            let tone = HarmonicTone::new(f64::from(if f0 > 0.0 { f0 } else { 200.0 }), &PARTIALS)
                .render(10.0);
            let noise = white_noise(1, 0.1, 10.0);
            let samples = tone.iter().zip(noise).map(|(x, y)| x + y).collect();
            let mut picture = song(StemId::Bass, samples, f0);
            for _ in 0..9 {
                picture.scale.resize(true);
                picture.scale.change_terms(true);
            }
            let frames = 200;
            let start = Instant::now();
            for frame in 0..frames {
                picture.cursor = 1.0 + f64::from(frame) / 30.0;
                draw(&picture, true, 199, 50);
            }
            let per_frame = start.elapsed() / frames;
            println!("{f0} Hz: {per_frame:?} per frame");
            assert!(per_frame.as_micros() < 8_000, "{per_frame:?} per frame");
        }
    }

    /// The first 30 s of each recording, with the band filters in place of the model.
    #[test]
    #[ignore = "needs MUSICGRAPH_ASSETS"]
    fn real_recordings_have_a_wave_and_an_equation_everywhere() {
        let recordings = mg_core::testing::real_recordings();
        assert!(!recordings.is_empty());
        for path in recordings {
            let range = Some((0.0, 30.0));
            let mix = Arc::new(mg_io::decode::load(&path, range).unwrap());
            let dir = tempfile::tempdir().unwrap();
            let request = Request {
                source: &path,
                range,
                stems: StemSource::Model {
                    separator: &FakeSeparator,
                    id: FakeSeparator::MODEL_ID,
                },
                mix: Some(mix.clone()),
            };
            let outcome = Cache::at(dir.path()).run(&request, &mut |_| {}).unwrap();
            assert!(outcome.failed.is_empty(), "{:?}", outcome.failed);
            let mut project = mg_project::load(&outcome.dir).unwrap();
            for lane in lanes::lanes(&mut project, &mix) {
                let id = lane.id;
                let mut picture = Picture::new(Zoom::Cycle, mix.duration(), &[]);
                picture.lanes.push(Lane::new(lane));
                for x in white_noise(1, 0.49, 0.001).into_iter().take(10) {
                    picture.cursor = f64::from(x + 0.5) * picture.duration;
                    let place = format!("{} {id} {}", path.display(), picture.cursor);
                    let least = residual(&paused(&picture));
                    let buffer = paused(&picture);
                    let drawn = |x: u16| SCOPE.into_iter().any(|y| buffer[(x, y)].symbol() != " ");
                    assert!((1..101).all(drawn), "{place}");
                    assert!(row(&buffer, EQUATION).contains("x(t) ≈ "), "{place}");
                    assert!(
                        (LOWEST_RESIDUAL_DB..=0.0).contains(&least),
                        "{place}: {least}"
                    );
                }
            }
        }
    }
}
