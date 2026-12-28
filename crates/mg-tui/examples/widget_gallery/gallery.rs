//! The gallery screen: every widget with synthetic data, as a function of time.

use mg_core::{BeatGrid, Seconds, StemId};
use mg_tui::{
    BarsWidget, CursorOverlay, EnvelopeWidget, EquationLine, EventLaneWidget, EventRow,
    HeatmapWidget, LaneFrame, LineWidget, Theme, TimeAxis, TimeRuler,
};
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::Style;

/// Length of the page that the time-based lanes show.
const PAGE: Seconds = 8.0;
/// Semitones in the heatmap, and columns of data per page.
const BINS: usize = 24;
const COLUMNS: usize = 240;
const TAU: f32 = std::f32::consts::TAU;

/// Draws the screen `t` seconds after the start.
pub(crate) fn draw(frame: &mut Frame<'_>, t: Seconds) {
    let theme = Theme::default();
    let [
        header,
        ruler,
        envelope,
        heatmap,
        events,
        line,
        bottom,
        equation,
    ] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(3),
        Constraint::Fill(1),
        Constraint::Fill(1),
        Constraint::Length(5),
        Constraint::Fill(1),
        Constraint::Fill(1),
        Constraint::Length(2),
    ])
    .areas(frame.area());

    let page = (t / PAGE).floor() * PAGE;
    let axis = TimeAxis::new(page, page + PAGE);
    let cursor = CursorOverlay::new(axis, t, &theme);
    let beats = beat_grid(page);

    let title = format!("widget gallery · {t:7.2} s · q quits");
    frame.buffer_mut().set_stringn(
        header.x,
        header.y,
        title,
        usize::from(header.width),
        Style::new().fg(theme.text),
    );

    let inner = lane(
        frame,
        ruler,
        LaneFrame::new("TimeRuler", theme.text, &theme).readout("120 BPM"),
    );
    frame.render_widget(TimeRuler::new(axis, &theme).beats(&beats), inner);
    frame.render_widget(cursor, inner);

    let color = theme.stem(StemId::Vocals);
    let title = LaneFrame::new("EnvelopeWidget + CursorOverlay", color, &theme)
        .focused(true)
        .soloed(true)
        .readout("LaneFrame: focused, solo");
    let inner = lane(frame, envelope, title);
    frame.render_widget(EnvelopeWidget::new(&envelope_columns(page), color), inner);
    frame.render_widget(cursor, inner);

    let pitch = pitch_contour(page);
    let color = theme.stem(StemId::Bass);
    let title = LaneFrame::new("HeatmapWidget + LineWidget", color, &theme)
        .muted(true)
        .readout("LaneFrame: muted");
    let inner = lane(frame, heatmap, title);
    let grid = spectrogram(&pitch);
    frame.render_widget(HeatmapWidget::new(&grid, BINS, (-60.0, 0.0)), inner);
    frame.render_widget(
        LineWidget::new(&pitch, (0.0, BINS as f32), theme.contour),
        inner,
    );
    frame.render_widget(cursor, inner);

    let color = theme.stem(StemId::Drums);
    let inner = lane(
        frame,
        events,
        LaneFrame::new("EventLaneWidget", color, &theme),
    );
    let [kick, snare, hat] = drum_events(&beats);
    let rows =
        [("Kick", &kick), ("Snare", &snare), ("Hi-hat", &hat)].map(|(name, events)| EventRow {
            name,
            color,
            events,
        });
    let widget = EventLaneWidget::new(&rows, axis, &theme).grid(&beats.beats);
    frame.render_widget(widget, inner);
    frame.render_widget(cursor, widget.plot_area(inner));

    let color = theme.stem(StemId::Guitar);
    let title = LaneFrame::new("LineWidget, two curves and a gap", color, &theme);
    let inner = lane(frame, line, title);
    let [wave, model] = standing_wave(t);
    frame.render_widget(
        LineWidget::new(&wave, (-1.1, 1.1), color).secondary(&model),
        inner,
    );

    let color = theme.stem(StemId::Piano);
    let inner = lane(
        frame,
        bottom,
        LaneFrame::new("BarsWidget", color, &theme).readout("harmonics in dB"),
    );
    let labels: Vec<String> = (1..=16)
        .map(|n| match n {
            1 => "f₀".to_owned(),
            n => format!("{n}f₀"),
        })
        .collect();
    let bars: Vec<(&str, f32)> = labels
        .iter()
        .zip(1u8..)
        .map(|(label, n)| (label.as_str(), harmonic_db(f32::from(n), t as f32)))
        .collect();
    frame.render_widget(BarsWidget::new(&bars, (-60.0, 0.0), color, &theme), inner);

    let color = theme.stem(StemId::Other);
    let inner = lane(
        frame,
        equation,
        LaneFrame::new("EquationLine", color, &theme),
    );
    frame.render_widget(
        EquationLine::new(&equation_text(t as f32), theme.text),
        inner,
    );
}

/// Draws a lane's frame and returns the area for its contents.
fn lane(frame: &mut Frame<'_>, area: Rect, widget: LaneFrame<'_>) -> Rect {
    frame.render_widget(widget, area);
    LaneFrame::inner(area)
}

/// Two beats per second in bars of four, over one page.
fn beat_grid(page: Seconds) -> BeatGrid {
    BeatGrid {
        bpm: 120.0,
        beats: (0..16).map(|i| page + f64::from(i) * 0.5).collect(),
        downbeats: (0..16).step_by(4).collect(),
        beats_per_bar: 4,
    }
}

/// Decaying notes, one per beat, with a silent stretch.
fn envelope_columns(page: Seconds) -> Vec<(f32, f32)> {
    (0..COLUMNS * 2)
        .map(|i| {
            let t = i as f32 / (COLUMNS * 2) as f32 * PAGE as f32;
            if (3.0..3.5).contains(&t) {
                return (0.0, 0.0);
            }
            let decay = (-3.0 * (t % 0.5)).exp();
            let ripple = 0.75 + 0.25 * (t * 37.0 + page as f32).sin();
            (-0.8 * decay * ripple, decay * ripple)
        })
        .collect()
}

/// A melody in semitones above the lowest bin, with vibrato and gaps.
fn pitch_contour(page: Seconds) -> Vec<f32> {
    (0..COLUMNS)
        .map(|i| {
            let t = i as f32 / COLUMNS as f32 * PAGE as f32;
            if t % 2.0 > 1.8 {
                return f32::NAN;
            }
            let step = (t / 2.0).floor() + page as f32 / PAGE as f32;
            let note = 6.5 + 4.0 * (step % 4.0);
            note + 0.6 * (t * TAU * 2.0).sin()
        })
        .collect()
}

/// Levels in dB with a ridge along the contour and one an octave above it.
fn spectrogram(pitch: &[f32]) -> Vec<f32> {
    pitch
        .iter()
        .flat_map(|&note| {
            (0..BINS).map(move |bin| {
                if note.is_nan() {
                    return -60.0;
                }
                let centre = bin as f32 + 0.5;
                let ridge = |at: f32, peak: f32| peak - 9.0 * (centre - at).abs();
                ridge(note, -3.0).max(ridge(note + 12.0, -15.0)).max(-55.0)
            })
        })
        .collect()
}

/// Kick, snare and hi-hat hits of a simple beat.
fn drum_events(grid: &BeatGrid) -> [Vec<(Seconds, f32)>; 3] {
    let every = |start: usize, strength: f32| -> Vec<(Seconds, f32)> {
        let beats = grid.beats.iter().skip(start).step_by(2);
        beats.map(|&t| (t, strength)).collect()
    };
    let hats = grid.beats.iter().flat_map(|&t| [(t, 0.9), (t + 0.25, 0.2)]);
    [every(0, 1.0), every(1, 0.8), hats.collect()]
}

/// Two periods of a wave whose overtone moves, with a gap, and its fundamental.
fn standing_wave(t: Seconds) -> [Vec<f32>; 2] {
    let phase = t as f32;
    let wave = |x: f32| 0.7 * (TAU * 2.0 * x).sin() + 0.3 * (TAU * 6.0 * x + phase).sin();
    let points = (0..800).map(|i| i as f32 / 800.0);
    [
        points
            .clone()
            .map(|x| {
                if (0.7..0.75).contains(&x) {
                    f32::NAN
                } else {
                    wave(x)
                }
            })
            .collect(),
        points.map(|x| 0.7 * (TAU * 2.0 * x).sin()).collect(),
    ]
}

fn harmonic_db(n: f32, t: f32) -> f32 {
    -3.2 * (n - 1.0) + 4.0 * (t * 2.0 + n).sin() - 4.0
}

fn equation_text(t: f32) -> String {
    let terms: Vec<String> = (1u8..=8)
        .map(|n| {
            let n = f32::from(n);
            let amplitude = 0.8 / n;
            let phase = (t + n) % TAU;
            format!("{amplitude:.2}·cos(2π·{:.1}t + {phase:.2})", 110.0 * n)
        })
        .collect();
    format!("x(t) ≈ {}", terms.join(" + "))
}
