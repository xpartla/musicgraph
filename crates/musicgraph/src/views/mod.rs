//! Drawing of lanes at each zoom level (step 14).
//!
//! [`render`] places the ruler and the lanes and calls, for each lane, the view
//! for its zoom level and kind. The views draw into the plot area they are given
//! and nowhere else; frames, titles and the cursor are drawn here, and what
//! belongs to several lanes in [`overlays`].

mod cycle;
mod overlays;
pub(crate) mod overview;
mod phrase_drums;
mod phrase_pitched;
mod song;

pub(crate) use cycle::{Settings, Window};
pub(crate) use overlays::{FORMULA, tempo};

use std::cell::RefCell;
use std::ops::Range;

use cycle::Size;
use mg_core::{BeatGrid, SAMPLE_RATE, Seconds, StemId};
use mg_tui::{CursorOverlay, EnvelopeWidget, LaneFrame, Theme, TimeAxis};
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::widgets::Clear;

use crate::lanes::LaneData;
use crate::resynth::TERMS;

/// Symbols for a loudness, from the lowest to the highest. The full block is left
/// out, because it would hide the background.
const LEVELS: [&str; 7] = ["▁", "▂", "▃", "▄", "▅", "▆", "▇"];

/// Rounding errors in a time may move it by this much of a column, as in
/// [`TimeAxis::column`].
const TOLERANCE: f64 = 1e-6;

/// How much of the song is on the screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Zoom {
    /// The whole loaded range, as a still picture.
    Song,
    /// A few seconds that scroll past the cursor.
    Phrase,
    /// A few hundredths of a second from the cursor on.
    Cycle,
}

/// The zoom level, and the window length chosen for each.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Scale {
    pub(crate) zoom: Zoom,
    /// Index into [`Scale::PHRASE_S`].
    phrase: usize,
    /// Index into [`Scale::CYCLE`].
    cycle: usize,
    /// Index into [`TERMS`].
    terms: usize,
}

impl Default for Scale {
    fn default() -> Self {
        Self {
            zoom: Zoom::Phrase,
            phrase: 3,
            cycle: 1,
            terms: 3,
        }
    }
}

impl Scale {
    const PHRASE_S: [u16; 7] = [2, 3, 4, 6, 10, 15, 20];
    /// Not less than three periods: with two, the harmonics are not told apart.
    const CYCLE: [Size; 5] = [
        Size { ms: 10, periods: 3 },
        Size { ms: 20, periods: 4 },
        Size { ms: 30, periods: 5 },
        Size { ms: 40, periods: 6 },
        Size { ms: 50, periods: 8 },
    ];

    /// Makes the window one step longer or shorter, as far as that goes.
    pub(crate) fn resize(&mut self, longer: bool) {
        let (index, count) = match self.zoom {
            Zoom::Song => return,
            Zoom::Phrase => (&mut self.phrase, Self::PHRASE_S.len()),
            Zoom::Cycle => (&mut self.cycle, Self::CYCLE.len()),
        };
        *index = if longer {
            (*index + 1).min(count - 1)
        } else {
            index.saturating_sub(1)
        };
    }

    /// Length of the window at Cycle zoom.
    pub(crate) fn size(self) -> Size {
        Self::CYCLE[self.cycle]
    }

    /// Number of terms of the equation.
    pub(crate) fn terms(self) -> usize {
        TERMS[self.terms]
    }

    /// Takes one step to more or fewer terms, as far as that goes.
    pub(crate) fn change_terms(&mut self, more: bool) {
        self.terms = if more {
            (self.terms + 1).min(TERMS.len() - 1)
        } else {
            self.terms.saturating_sub(1)
        };
    }

    /// How far one press of an arrow key moves. At Cycle zoom a sound with a pitch
    /// has a window of its own, see [`Window`].
    pub(crate) fn seek_step(self) -> Seconds {
        match self.zoom {
            Zoom::Song => 5.0,
            Zoom::Phrase => f64::from(Self::PHRASE_S[self.phrase]) / 2.0,
            Zoom::Cycle => f64::from(self.size().ms) / 1_000.0,
        }
    }

    /// Name and window length for the screen.
    pub(crate) fn label(self) -> String {
        match self.zoom {
            Zoom::Song => "Song".to_owned(),
            Zoom::Phrase => format!("Phrase {} s", Self::PHRASE_S[self.phrase]),
            Zoom::Cycle => format!("Cycle {} ms", self.size().ms),
        }
    }

    /// The times at the left and right edge of a plot of `columns` columns.
    ///
    /// Phrase zoom moves by whole columns: they are counted from the start of the
    /// song, and the one that holds the position is always at `columns / 3`.
    fn window(self, cursor: Seconds, duration: Seconds, columns: u16) -> (Seconds, Seconds) {
        match self.zoom {
            Zoom::Song => (0.0, duration),
            Zoom::Phrase => {
                let length = f64::from(Self::PHRASE_S[self.phrase]);
                let columns = columns.max(1);
                let column = length / f64::from(columns);
                let current = (cursor / column + TOLERANCE).floor();
                let first = current - f64::from(columns / 3);
                (first * column, (first + f64::from(columns)) * column)
            }
            Zoom::Cycle => {
                let length = f64::from(self.size().ms) / 1_000.0;
                (cursor, cursor + length)
            }
        }
    }
}

/// What all lanes of one frame have in common.
#[derive(Debug, Clone)]
pub(crate) struct ViewCtx<'a> {
    pub(crate) zoom: Zoom,
    /// Times at the left and right edge of every plot. In Phrase zoom they can
    /// lie outside the song.
    pub(crate) window: (Seconds, Seconds),
    /// Number of columns of every plot.
    pub(crate) columns: u16,
    /// The columns that hold any part of the song. The others stay empty.
    pub(crate) song_columns: Range<u16>,
    /// The displayed position. For its column use [`ViewCtx::cursor_column`].
    pub(crate) cursor: Seconds,
    /// The lane that lane keys act on, if any is shown.
    pub(crate) focus: Option<StemId>,
    pub(crate) theme: &'a Theme,
    /// Length of the song.
    pub(crate) duration: Seconds,
    /// Amplitude at the top and bottom edge of every envelope.
    pub(crate) full_scale: f32,
    pub(crate) beats: Option<&'a BeatGrid>,
    /// For the focused lane at Cycle zoom.
    pub(crate) cycle: Settings,
}

/// The parts of a [`ViewCtx`] that do not depend on the size of the screen.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Scene<'a> {
    pub(crate) scale: Scale,
    pub(crate) cursor: Seconds,
    pub(crate) duration: Seconds,
    pub(crate) focus: Option<StemId>,
    pub(crate) full_scale: f32,
    pub(crate) theme: &'a Theme,
    pub(crate) beats: Option<&'a BeatGrid>,
}

impl<'a> ViewCtx<'a> {
    /// The context for plots of `columns` columns.
    pub(crate) fn new(scene: &Scene<'a>, columns: u16) -> Self {
        let window = scene.scale.window(scene.cursor, scene.duration, columns);
        let mut ctx = Self {
            zoom: scene.scale.zoom,
            window,
            columns,
            song_columns: 0..0,
            cursor: scene.cursor,
            focus: scene.focus,
            theme: scene.theme,
            duration: scene.duration,
            full_scale: scene.full_scale,
            beats: scene.beats,
            cycle: Settings {
                window: Window::fixed(scene.scale.size(), scene.cursor, SAMPLE_RATE),
                terms: scene.scale.terms(),
                playing: false,
                badge: "",
            },
        };
        ctx.find_song();
        ctx
    }

    fn find_song(&mut self) {
        let song = self.parts_with_song(usize::from(self.columns));
        self.song_columns = song.start as u16..song.end as u16;
    }

    /// Shows this window at Cycle zoom, in all lanes. `playing` says whether the
    /// position moves, and `badge` is for the focused lane.
    pub(crate) fn show_cycle(&mut self, window: Window, playing: bool, badge: &'static str) {
        self.cycle = Settings {
            window,
            playing,
            badge,
            ..self.cycle
        };
        self.window = window.times();
        self.find_song();
    }

    /// The window as an axis for the widgets.
    pub(crate) fn axis(&self) -> TimeAxis {
        TimeAxis::new(self.window.0, self.window.1)
    }

    /// The plot column that shows the position.
    pub(crate) fn cursor_column(&self) -> Option<u16> {
        match self.zoom {
            Zoom::Phrase => (self.columns > 0).then_some(self.columns / 3),
            Zoom::Song => self.axis().column(self.cursor, self.columns),
            // The window starts at the position, or where the wave rises next to it.
            // Showing that distance would make the cursor jump about.
            Zoom::Cycle => (self.columns > 0).then_some(0),
        }
    }

    /// Which of `parts` equal parts of the window hold any part of the song.
    pub(crate) fn parts_with_song(&self, parts: usize) -> Range<usize> {
        let span = self.axis().span();
        if span == 0.0 {
            return 0..0;
        }
        let part = |t: Seconds| (t - self.window.0) / span * parts as f64;
        // Casts turn negative numbers into zero.
        let start = (part(0.0) + TOLERANCE).floor() as usize;
        let end = (part(self.duration) - TOLERANCE).ceil() as usize;
        start.min(parts)..end.clamp(start.min(parts), parts)
    }
}

/// What a view says in the title row of its lane.
#[derive(Debug, Default)]
pub(crate) struct Caption {
    /// Text at the right end, cut off if there is no room.
    pub(crate) readout: String,
    /// A badge next to those for mute and solo. Empty for none.
    pub(crate) badge: String,
}

/// A stem on the screen, with what its views keep from one frame to the next.
pub(crate) struct Lane {
    pub(crate) data: LaneData,
    pitched: RefCell<phrase_pitched::State>,
    cycle: RefCell<cycle::State>,
}

impl Lane {
    pub(crate) fn new(data: LaneData) -> Self {
        Self {
            data,
            pitched: RefCell::default(),
            cycle: RefCell::default(),
        }
    }

    /// Whether everything that the last picture asked for is computed.
    #[cfg(test)]
    pub(crate) fn is_idle(&self) -> bool {
        self.pitched.borrow().is_idle()
    }
}

/// A lane and the state of its badges.
#[derive(Clone, Copy)]
pub(crate) struct Strip<'a> {
    pub(crate) lane: &'a Lane,
    pub(crate) muted: bool,
    pub(crate) soloed: bool,
}

/// Where a lane that shows its plot was drawn.
struct Placed<'a> {
    lane: &'a LaneData,
    /// Rows between the title and the plot; see [`overlays::rows_above`].
    above: Rect,
    plot: Rect,
}

/// The columns of `area` that every plot, the ruler and the overview use.
pub(crate) fn plot_columns(area: Rect) -> Rect {
    let plot = LaneFrame::inner(area);
    Rect {
        x: plot.x,
        width: plot.width,
        ..area
    }
}

/// Draws the ruler and below it the lanes.
pub(crate) fn render(frame: &mut Frame<'_>, area: Rect, ctx: &ViewCtx<'_>, lanes: &[Strip<'_>]) {
    let [ruler, area] = Layout::vertical([
        Constraint::Length(overlays::ruler_rows(ctx)),
        Constraint::Fill(1),
    ])
    .areas(area);
    let is_strip = |lane: &LaneData| ctx.zoom == Zoom::Cycle && ctx.focus != Some(lane.id);
    let heights = lanes.iter().map(|strip| match is_strip(&strip.lane.data) {
        true => Constraint::Length(1),
        false => Constraint::Fill(1),
    });
    let areas = Layout::vertical(heights).split(area);

    let mut placed = Vec::with_capacity(lanes.len());
    for (strip, &area) in lanes.iter().zip(areas.iter()) {
        let lane = &strip.lane.data;
        let mut caption = Caption::default();
        if is_strip(lane) {
            render_strip(frame, area, ctx, strip);
        } else {
            let inner = LaneFrame::inner(area);
            let [above, plot] = Layout::vertical([
                Constraint::Length(overlays::rows_above(ctx, lane)),
                Constraint::Fill(1),
            ])
            .areas(inner);
            caption = render_lane(frame, plot, ctx, strip.lane);
            overlays::add_chord(ctx, lane, &mut caption);
            placed.push(Placed { lane, above, plot });
        }
        let title = LaneFrame::new(lane.title, ctx.theme.stem(lane.id), ctx.theme)
            .muted(strip.muted)
            .soloed(strip.soloed)
            .focused(ctx.focus == Some(lane.id))
            .badge(&caption.badge)
            .readout(&caption.readout);
        frame.render_widget(title, area);
    }
    let ruler = plot_columns(ruler);
    overlays::render(frame, ctx, ruler, &placed);

    if let Some(column) = ctx.cursor_column() {
        // The middle of its column, so that rounding cannot move it.
        let axis = TimeAxis::new(0.0, f64::from(ctx.columns));
        let cursor = CursorOverlay::new(axis, f64::from(column) + 0.5, ctx.theme);
        frame.render_widget(cursor, ruler);
        // At Cycle zoom it is the left edge, and not all of the plot is about time.
        for lane in placed.iter().filter(|_| ctx.zoom != Zoom::Cycle) {
            frame.render_widget(cursor, lane.plot);
        }
    }
}

/// Draws the plot of one lane with the view for its zoom level and kind.
fn render_lane(frame: &mut Frame<'_>, plot: Rect, ctx: &ViewCtx<'_>, lane: &Lane) -> Caption {
    let data = &lane.data;
    match (ctx.zoom, data.id) {
        (Zoom::Song, _) => song::render_lane(frame, plot, ctx, data),
        (Zoom::Phrase, StemId::Drums) => phrase_drums::render_lane(frame, plot, ctx, data),
        (Zoom::Phrase, _) => {
            phrase_pitched::render_lane(frame, plot, ctx, data, &mut lane.pitched.borrow_mut())
        }
        (Zoom::Cycle, _) => {
            cycle::render_lane(frame, plot, ctx, data, &mut lane.cycle.borrow_mut())
        }
    }
}

/// Draws a lane as one row: its loudness in the window, relative to the loudest
/// block of the lane. The name and the badges come over the left end.
fn render_strip(frame: &mut Frame<'_>, area: Rect, ctx: &ViewCtx<'_>, strip: &Strip<'_>) {
    if area.is_empty() {
        return;
    }
    let lane = &strip.lane.data;
    let plot = plot_columns(area);
    let (t0, t1) = ctx.window;
    let levels = lane.envelope.query_rms(t0, t1, usize::from(plot.width));
    let color = ctx.theme.stem(lane.id);
    for column in ctx.song_columns.clone() {
        let rms = levels.get(usize::from(column)).copied().unwrap_or(0.0);
        frame.buffer_mut()[(plot.x + column, plot.y)]
            .set_symbol(level_symbol(rms, lane.loudest))
            .set_fg(color);
    }
    // A blank, the name, " [M]" and " [S]", and another blank.
    let badges = u16::from(strip.muted) + u16::from(strip.soloed);
    let label = Rect {
        width: (lane.title.len() as u16 + 2 + 4 * badges).min(plot.width),
        ..plot
    };
    frame.render_widget(Clear, label);
}

/// The symbol for a loudness, linear and relative to `loudest`. Only digital
/// silence is empty.
fn level_symbol(rms: f32, loudest: f32) -> &'static str {
    if rms <= 0.0 {
        return " ";
    }
    let steps = (rms / loudest * LEVELS.len() as f32).round() as usize;
    LEVELS[steps.clamp(1, LEVELS.len()) - 1]
}

/// Draws the peaks and the average loudness of a lane in the window. Outside the
/// song there is nothing, not even the line that stands for silence.
fn render_envelope(frame: &mut Frame<'_>, plot: Rect, ctx: &ViewCtx<'_>, lane: &LaneData) {
    // Two columns of dots fit in a cell.
    let (peaks, rms) = envelope(ctx, lane, usize::from(plot.width) * 2);
    let envelope = EnvelopeWidget::new(&peaks, ctx.theme.stem(lane.id))
        .full_scale(ctx.full_scale)
        .body(&rms);
    frame.render_widget(envelope, plot);
}

/// Peaks and average loudness in `parts` equal parts of the window. Those outside
/// the song are not numbers, which the widget leaves empty.
fn envelope(ctx: &ViewCtx<'_>, lane: &LaneData, parts: usize) -> (Vec<(f32, f32)>, Vec<f32>) {
    let (t0, t1) = ctx.window;
    let mut peaks = lane.envelope.query(t0, t1, parts);
    let mut rms = lane.envelope.query_rms(t0, t1, parts);
    // The last block of the envelope can reach beyond the end of the song.
    let song = ctx.parts_with_song(parts);
    for (part, (peaks, rms)) in peaks.iter_mut().zip(&mut rms).enumerate() {
        if !song.contains(&part) {
            (*peaks, *rms) = ((f32::NAN, f32::NAN), f32::NAN);
        }
    }
    (peaks, rms)
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, LazyLock};
    use std::time::Instant;

    use mg_core::testsignal::white_noise;
    use mg_core::{AudioBuffer, SAMPLE_RATE};
    use mg_tui::ColorDepth;
    use proptest::prelude::*;
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use ratatui::buffer::Buffer;
    use ratatui::style::Color;

    use super::*;

    static THEME: LazyLock<Theme> = LazyLock::new(Theme::default);

    fn lane(id: StemId, samples: Vec<f32>) -> Lane {
        let audio = Arc::new(AudioBuffer::new(SAMPLE_RATE, 1, samples));
        Lane::new(LaneData::new(id, audio, 0.0))
    }

    fn scene(zoom: Zoom, cursor: Seconds, duration: Seconds) -> Scene<'static> {
        Scene {
            scale: Scale {
                zoom,
                ..Scale::default()
            },
            cursor,
            duration,
            focus: Some(StemId::Bass),
            full_scale: 1.0,
            theme: &THEME,
            beats: None,
        }
    }

    fn draw(scene: &Scene<'_>, lanes: &[Lane], width: u16, height: u16) -> Buffer {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        let strips: Vec<_> = lanes
            .iter()
            .map(|lane| Strip {
                lane,
                muted: false,
                soloed: false,
            })
            .collect();
        let frame = |frame: &mut Frame<'_>| {
            let area = frame.area();
            let ctx = ViewCtx::new(scene, plot_columns(area).width);
            render(frame, area, &ctx, &strips);
        };
        terminal.draw(frame).unwrap();
        terminal.backend().buffer().clone()
    }

    /// [`draw`], once everything is computed in the background.
    fn draw_finished(scene: &Scene<'_>, lanes: &[Lane], width: u16, height: u16) -> Buffer {
        let start = Instant::now();
        loop {
            let buffer = draw(scene, lanes, width, height);
            if lanes.iter().all(Lane::is_idle) {
                return buffer;
            }
            assert!(start.elapsed().as_secs() < 60, "still computing");
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }

    #[test]
    fn the_window_steps_through_its_lengths() {
        let mut scale = Scale::default();
        let labels = |scale: &mut Scale, longer| {
            let mut labels = vec![scale.label()];
            loop {
                scale.resize(longer);
                if labels.last() == Some(&scale.label()) {
                    return labels;
                }
                labels.push(scale.label());
            }
        };
        let up = ["Phrase 6 s", "Phrase 10 s", "Phrase 15 s", "Phrase 20 s"];
        assert_eq!(labels(&mut scale, true), up);
        assert_eq!(scale.seek_step(), 10.0);
        assert_eq!(labels(&mut scale, false).last().unwrap(), "Phrase 2 s");
        assert_eq!(labels(&mut scale, true).len(), 7);

        scale.zoom = Zoom::Cycle;
        assert_eq!(
            (scale.label().as_str(), scale.seek_step()),
            ("Cycle 20 ms", 0.02)
        );
        assert_eq!(labels(&mut scale, true).last().unwrap(), "Cycle 50 ms");
        assert_eq!(labels(&mut scale, false).last().unwrap(), "Cycle 10 ms");

        scale.zoom = Zoom::Song;
        assert_eq!(labels(&mut scale, true), ["Song"]);
        assert_eq!(scale.seek_step(), 5.0);
        // Each level keeps its own length.
        scale.zoom = Zoom::Phrase;
        assert_eq!(scale.label(), "Phrase 20 s");
    }

    #[test]
    fn a_column_that_is_partly_song_belongs_to_it() {
        // 60 columns of 0.1 s; the position is in column 20.
        let columns = |cursor, duration| {
            ViewCtx::new(&scene(Zoom::Phrase, cursor, duration), 60).song_columns
        };
        assert_eq!(columns(0.0, 100.0), 20..60);
        assert_eq!(columns(0.0, 1.0), 20..30);
        assert_eq!(columns(0.0, 1.01), 20..31);
        assert_eq!(columns(0.05, 0.05), 20..21);
        assert_eq!(columns(1.0, 1.0), 10..20);
        assert_eq!(columns(50.0, 100.0), 0..60);
        let zoomed = |zoom, cursor| ViewCtx::new(&scene(zoom, cursor, 1.0), 60).song_columns;
        assert_eq!(zoomed(Zoom::Song, 0.5), 0..60);
        // 20 ms, of which half lie behind the end.
        assert_eq!(zoomed(Zoom::Cycle, 0.99), 0..30);
        assert_eq!(zoomed(Zoom::Cycle, 1.0), 0..0);
        let empty = ViewCtx::new(&scene(Zoom::Song, 0.0, 0.0), 60);
        assert_eq!(
            (empty.song_columns.clone(), empty.cursor_column()),
            (0..0, None)
        );
    }

    #[test]
    fn loudness_symbols_are_linear() {
        for (rms, symbol) in [
            (0.0, " "),
            (1e-9, "▁"),
            (0.1, "▁"),
            (0.25, "▂"),
            (0.5, "▄"),
            (0.93, "▇"),
            (1.0, "▇"),
        ] {
            assert_eq!(level_symbol(rms, 1.0), symbol, "{rms}");
            assert_eq!(level_symbol(rms / 4.0, 0.25), symbol, "{rms}");
        }
    }

    #[test]
    fn body_and_peaks_differ_with_256_colours_too() {
        // Noise has peaks far above its average.
        let lanes = [lane(StemId::Bass, white_noise(1, 1.0, 1.0))];
        for id in [StemId::Vocals, StemId::Drums, StemId::Bass, StemId::Other] {
            let audio = lanes[0].data.audio.clone();
            let lanes = [Lane::new(LaneData::new(id, audio, 0.0))];
            for depth in [ColorDepth::TrueColor, ColorDepth::Indexed] {
                let mut buffer = draw(&scene(Zoom::Song, 0.9, 1.0), &lanes, 100, 30);
                depth.quantize(&mut buffer);
                // The middle of the plot, and its second row.
                let (body, peaks) = (&buffer[(50, 15)], &buffer[(50, 3)]);
                assert!(body.symbol() != " " && peaks.symbol() != " ");
                assert_ne!(body.fg, peaks.fg);
                assert!(![body.fg, peaks.fg].contains(&Color::Reset));
            }
        }
    }

    #[test]
    fn unfocused_lanes_are_one_row_at_cycle_zoom() {
        // Quiet, then loud from half a second on.
        let mut samples = vec![0.2; 44_100];
        samples[..22_050].fill(0.05);
        let lanes = [
            lane(StemId::Vocals, samples.clone()),
            lane(StemId::Bass, samples.clone()),
            lane(StemId::Drums, samples),
        ];
        let row =
            |buffer: &Buffer, y| -> String { (0..60).map(|x| buffer[(x, y)].symbol()).collect() };
        let quiet = draw(&scene(Zoom::Cycle, 0.1, 1.0), &lanes, 60, 20);
        assert_eq!(row(&quiet, 1), format!("▌ Vocals {}", "▂".repeat(51)));
        assert!(row(&quiet, 2).starts_with("▌▸Bass"));
        assert_eq!(row(&quiet, 19), format!("▌ Drums {}", "▂".repeat(52)));
        let loud = draw(&scene(Zoom::Cycle, 0.8, 1.0), &lanes, 60, 20);
        assert_eq!(row(&loud, 1), format!("▌ Vocals {}", "▇".repeat(51)));
        assert_eq!(loud[(30, 1)].fg, THEME.stem(StemId::Vocals));
        // Of the last window, three quarters lie behind the end.
        let end = draw(&scene(Zoom::Cycle, 0.995, 1.0), &lanes, 60, 20);
        assert_eq!(
            row(&end, 1).trim_end(),
            format!("▌ Vocals {}", "▇".repeat(7))
        );
        // In the other levels every lane has its plot.
        let phrase = draw(&scene(Zoom::Phrase, 0.1, 1.0), &lanes, 60, 20);
        assert!(row(&phrase, 1).starts_with("▌ Vocals"));
        assert_ne!(phrase[(22, 4)].symbol(), " ");
    }

    #[test]
    fn collapsed_lanes_show_their_badges() {
        let lanes = [lane(StemId::Vocals, vec![0.5; 44_100])];
        let strips = [Strip {
            lane: &lanes[0],
            muted: true,
            soloed: true,
        }];
        let mut terminal = Terminal::new(TestBackend::new(30, 2)).unwrap();
        let ctx = ViewCtx::new(&scene(Zoom::Cycle, 0.0, 1.0), 29);
        terminal
            .draw(|frame| render(frame, frame.area(), &ctx, &strips))
            .unwrap();
        let shown = terminal.backend().to_string();
        assert!(shown.contains("▌ Vocals [M] [S] ▇▇▇▇▇▇▇▇▇▇▇▇▇"), "{shown}");
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(200))]
        /// For any position, window length and width.
        #[test]
        fn one_column_further_on_the_lanes_are_the_same_but_moved(
            position in 0.0f64..6.0,
            phrase in 0usize..7,
            width in 20u16..220,
            seed in any::<u64>(),
        ) {
            let duration = 5.0;
            let samples = |seed| {
                let noise = white_noise(seed, 1.0, duration);
                let fade = |(i, x): (usize, f32)| x * (i as f32 / 3_000.0).sin();
                noise.into_iter().enumerate().map(fade).collect()
            };
            let lanes = [lane(StemId::Bass, samples(seed)), lane(StemId::Drums, samples(!seed))];
            let at = |cursor| {
                let mut scene = scene(Zoom::Phrase, cursor, duration);
                scene.scale.phrase = phrase;
                draw_finished(&scene, &lanes, width, 12)
            };
            let plot = width - 1;
            let column = f64::from(Scale::PHRASE_S[phrase]) / f64::from(plot);
            let (now, next) = (at(position), at(position + column));

            for buffer in [&now, &next] {
                // Row 0 is the ruler, 1 and 7 (or 6) are titles.
                let cursor: Vec<_> = (0..width)
                    .filter(|&x| buffer[(x, 0)].bg != Color::Reset)
                    .collect();
                prop_assert_eq!(cursor, [1 + plot / 3]);
            }
            let cursor = 1 + plot / 3;
            for y in [2, 3, 4, 5, 8, 9, 10, 11] {
                for x in 1..width - 1 {
                    // In the first lane the names of the notes stand still, and the cursor
                    // changes the colours of the spectrogram.
                    if y < 6 && (x < 3 || x == cursor || x + 1 == cursor) {
                        continue;
                    }
                    let (old, new) = (&now[(x + 1, y)], &next[(x, y)]);
                    prop_assert_eq!((old.symbol(), old.fg), (new.symbol(), new.fg), "{} {}", x, y);
                }
            }
        }

        #[test]
        fn any_size_can_be_drawn(
            position in 0.0f64..3.0,
            duration in prop_oneof![Just(0.0), 0.0f64..3.0],
            zoom in prop_oneof![Just(Zoom::Song), Just(Zoom::Phrase), Just(Zoom::Cycle)],
            width in 0u16..40,
            height in 0u16..12,
        ) {
            let samples = white_noise(1, 1.0, duration);
            let lanes = [lane(StemId::Bass, samples.clone()), lane(StemId::Other, samples)];
            draw(&scene(zoom, position, duration), &lanes, width, height);
        }
    }
}
