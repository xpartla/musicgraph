//! What is shared by all lanes and tied to the time grid (step 17): the ruler
//! with beats and bars, bar lines, the chord strip, and the tempo.

use mg_core::{BeatGrid, ChordSegment, Seconds};
use mg_tui::theme::blend;
use mg_tui::{TimeAxis, TimeRuler};
use ratatui::Frame;
use ratatui::buffer::Cell;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};

use super::{Caption, Placed, TOLERANCE, ViewCtx, Zoom};
use crate::lanes::LaneData;

/// Chords with a confidence below this are dimmed. Even clear chords of real songs
/// hardly reach 0.08, see "Decisions" in the file of step 17.
const DIM_CHORD_BELOW: f32 = 0.02;

/// The label of a stretch without a chord.
const NO_CHORD: &str = "N";

/// Beats closer together than this many columns have no tick.
const BEAT_COLUMNS: f64 = 3.0;

/// Empty columns between the number of a bar and the next bar.
const BAR_GAP: usize = 2;

/// How the time of a beat follows from the tempo.
pub(crate) const FORMULA: &str = "tₙ = t₀ + 60n/BPM";

/// The beats to show, if any were found and the zoom level has a use for them.
pub(super) fn grid<'a>(ctx: &ViewCtx<'a>) -> Option<&'a BeatGrid> {
    let shown = ctx.zoom != Zoom::Cycle;
    ctx.beats.filter(|grid| shown && has_beats(grid))
}

fn has_beats(grid: &BeatGrid) -> bool {
    grid.bpm > 0.0 && !grid.beats.is_empty()
}

/// Length of a column in seconds.
pub(super) fn column_length(ctx: &ViewCtx<'_>) -> Seconds {
    ctx.axis().span() / f64::from(ctx.columns.max(1))
}

/// Length of a beat in columns, by the tempo of the whole song. What is thinned
/// out goes by this and not by what is in view, or it would flicker.
pub(super) fn beat_columns(ctx: &ViewCtx<'_>, grid: &BeatGrid) -> f64 {
    60.0 / f64::from(grid.bpm) / column_length(ctx)
}

/// The number of whole columns that a stretch of time always covers, wherever it
/// is on the screen.
fn whole_columns(ctx: &ViewCtx<'_>, length: Seconds) -> usize {
    // Casts turn negative numbers into zero.
    (length / column_length(ctx) + TOLERANCE) as usize
}

/// Distance from the left edge of the plots in columns.
fn position(ctx: &ViewCtx<'_>, t: Seconds) -> f64 {
    (t - ctx.window.0) / column_length(ctx) + TOLERANCE
}

/// The column that shows time `t`, if it is in view and in the song. A time
/// exactly at the right edge is not.
pub(super) fn column(ctx: &ViewCtx<'_>, t: Seconds) -> Option<u16> {
    let position = position(ctx, t).floor();
    let inside = (0.0..f64::from(ctx.columns)).contains(&position);
    let column = position as u16;
    (inside && ctx.song_columns.contains(&column)).then_some(column)
}

/// Height of the ruler above the lanes. The beats have a row of their own.
pub(super) fn ruler_rows(ctx: &ViewCtx<'_>) -> u16 {
    1 + u16::from(grid(ctx).is_some())
}

/// The chords to show with a lane, if it has any.
fn chords<'a>(ctx: &ViewCtx<'_>, lane: &'a LaneData) -> Option<&'a [ChordSegment]> {
    let chords = lane.chords.as_deref()?;
    let any = chords.iter().any(|chord| chord.label != NO_CHORD);
    (any && ctx.zoom != Zoom::Cycle).then_some(chords)
}

/// Rows to keep free between the title of a lane and its plot, for
/// [`render`] to draw in.
pub(super) fn rows_above(ctx: &ViewCtx<'_>, lane: &LaneData) -> u16 {
    u16::from(chords(ctx, lane).is_some())
}

/// Puts the chord at the cursor in front of what the view of the lane says.
pub(super) fn add_chord(ctx: &ViewCtx<'_>, lane: &LaneData, caption: &mut Caption) {
    let current = chords(ctx, lane).and_then(|chords| chords.get(chord_at(chords, ctx.cursor)?));
    let Some(chord) = current else {
        return;
    };
    let mut readout = if chord.label == NO_CHORD {
        "no chord".to_owned()
    } else {
        format!("{} · confidence {:.2}", chord.label, chord.confidence)
    };
    if !caption.readout.is_empty() {
        readout = format!("{readout} · {}", caption.readout);
    }
    caption.readout = readout;
}

/// Index of the chord at time `t`. The end of the last one belongs to it.
fn chord_at(chords: &[ChordSegment], t: Seconds) -> Option<usize> {
    chords
        .iter()
        .rposition(|chord| (chord.start..=chord.end).contains(&t))
}

/// Tempo, bar and beat at time `t`, for the whole screen. `None` without beats.
/// Before the first beat and after the last one there is only the tempo.
pub(crate) fn tempo(grid: Option<&BeatGrid>, t: Seconds) -> Option<String> {
    let grid = grid.filter(|grid| has_beats(grid))?;
    let mut text = format!("{:.1} BPM", grid.bpm);
    if let Some((bar, beat)) = bar_and_beat(grid, t) {
        text += &format!(" · bar {bar} beat {beat}");
    }
    Some(text)
}

/// Number of the bar and of the beat in it, both counted from 1. Beats before the
/// first full bar are the last ones of bar 0.
fn bar_and_beat(grid: &BeatGrid, t: Seconds) -> Option<(usize, usize)> {
    let index = grid
        .beats
        .partition_point(|&beat| beat <= t)
        .checked_sub(1)?;
    if index + 1 == grid.beats.len() && t - grid.beats[index] >= 60.0 / f64::from(grid.bpm) {
        return None;
    }
    let starts = || grid.downbeats.iter().map(|&start| start as usize);
    let bar = starts().filter(|&start| start <= index).count();
    let beat = match starts().filter(|&start| start <= index).max() {
        Some(start) => index - start + 1,
        None => (usize::from(grid.beats_per_bar) + index + 1)
            .checked_sub(starts().min()?)
            .filter(|&beat| beat > 0)?,
    };
    Some((bar, beat))
}

/// Start of a bar that has a line and a number.
struct Bar {
    number: usize,
    start: Seconds,
    /// Where the next one starts, or the song ends.
    end: Seconds,
}

/// The bars that are shown: all, or every second, fourth, ... one, so that their
/// numbers have room.
fn bars(ctx: &ViewCtx<'_>, grid: &BeatGrid) -> Vec<Bar> {
    let count = grid.downbeats.len();
    let width = beat_columns(ctx, grid) * f64::from(grid.beats_per_bar.max(1));
    let room = 1 + count.to_string().len() + BAR_GAP;
    let mut stride = 1;
    while stride < count && (stride as f64) * width < room as f64 {
        stride *= 2;
    }
    let start = |index: usize| {
        grid.beats
            .get(*grid.downbeats.get(index)? as usize)
            .copied()
    };
    (0..count)
        .step_by(stride)
        .filter_map(|index| {
            Some(Bar {
                number: index + 1,
                start: start(index)?,
                end: start(index + stride).unwrap_or(ctx.duration),
            })
        })
        .collect()
}

/// Draws the ruler, and what else spans several lanes, over the finished plots.
/// Lanes that are collapsed to one row are not in `lanes`.
pub(super) fn render(frame: &mut Frame<'_>, ctx: &ViewCtx<'_>, ruler: Rect, lanes: &[Placed<'_>]) {
    let [times, beats] = [0, 1].map(|row| Rect {
        y: ruler.y + row,
        height: ruler.height.saturating_sub(row).min(1),
        ..ruler
    });
    render_times(frame, ctx, times);
    if let Some(grid) = grid(ctx) {
        let bars = bars(ctx, grid);
        render_beats(frame, ctx, beats, grid, &bars);
        for lane in lanes {
            render_bar_lines(frame, ctx, lane.plot, &bars);
        }
    }
    for lane in lanes {
        if let Some(chords) = chords(ctx, lane.lane) {
            render_chords(frame, ctx, lane.above, chords);
        }
    }
}

fn render_times(frame: &mut Frame<'_>, ctx: &ViewCtx<'_>, ruler: Rect) {
    if ctx.zoom == Zoom::Song {
        frame.render_widget(TimeRuler::new(ctx.axis(), ctx.theme), ruler);
        return;
    }
    // Only over the song, so that no label starts before it or runs beyond it.
    let song = ctx.song_columns.clone();
    let area = Rect {
        x: ruler.x + song.start,
        width: song.end - song.start,
        ..ruler
    };
    let axis = ctx.axis();
    let edge = |column| axis.time_at(column, ctx.columns);
    // A time exactly at the right edge is not in view yet, but the ruler would put
    // it into the last column. This is far less than its tolerance for rounding.
    let margin = axis.span() / f64::from(ctx.columns.max(1)) * 1e-7;
    let axis = TimeAxis::new(edge(song.start), edge(song.end) - margin);
    frame.render_widget(TimeRuler::new(axis, ctx.theme), area);
}

/// Ticks for the beats, unless they are too close, and for the bars, with numbers.
fn render_beats(
    frame: &mut Frame<'_>,
    ctx: &ViewCtx<'_>,
    row: Rect,
    grid: &BeatGrid,
    bars: &[Bar],
) {
    if row.is_empty() {
        return;
    }
    let buffer = frame.buffer_mut();
    if beat_columns(ctx, grid) >= BEAT_COLUMNS {
        for x in grid.beats.iter().filter_map(|&beat| column(ctx, beat)) {
            buffer[(row.x + x, row.y)]
                .set_symbol("╵")
                .set_fg(ctx.theme.dim);
        }
    }
    for bar in bars {
        let Some(x) = column(ctx, bar.start) else {
            continue;
        };
        let mut label = "│".to_owned();
        let number = bar.number.to_string();
        let width = 1 + number.len();
        // A bar can be much shorter than the tempo says.
        if width <= whole_columns(ctx, bar.end - bar.start)
            && usize::from(x) + width <= usize::from(row.width)
        {
            label += &number;
        }
        buffer.set_string(row.x + x, row.y, label, Style::new().fg(ctx.theme.bar));
    }
}

fn render_bar_lines(frame: &mut Frame<'_>, ctx: &ViewCtx<'_>, plot: Rect, bars: &[Bar]) {
    for x in bars.iter().filter_map(|bar| column(ctx, bar.start)) {
        for y in plot.top()..plot.bottom() {
            tint(&mut frame.buffer_mut()[(plot.x + x, y)], ctx);
        }
    }
}

/// Draws a piece of a bar line behind what the cell shows: free cells get the
/// line, and others a touch of its colour. Text and dots stay as they are, and so
/// does an empty background, which belongs to the cursor.
fn tint(cell: &mut Cell, ctx: &ViewCtx<'_>) {
    let mix = |color| blend(color, ctx.theme.bar, 0.3);
    let has_background = cell.bg != Color::Reset;
    if has_background {
        cell.set_bg(mix(cell.bg));
    }
    match cell.symbol().chars().next() {
        Some(' ' | '│') => {
            cell.set_symbol("│").set_fg(mix(ctx.theme.grid));
        }
        Some('▀' | '▄' | '█') => {
            cell.set_fg(mix(cell.fg));
        }
        // The dots of an envelope. Over a background they are a curve.
        Some('\u{2800}'..='\u{28ff}') if !has_background => {
            cell.set_fg(mix(cell.fg));
        }
        _ => {}
    }
}

/// Draws the labels of the chords, each where its chord starts. One that does not
/// fit into its chord with a blank after it is left out, so labels never touch.
fn render_chords(frame: &mut Frame<'_>, ctx: &ViewCtx<'_>, row: Rect, chords: &[ChordSegment]) {
    if row.is_empty() {
        return;
    }
    let buffer = frame.buffer_mut();
    let current = chord_at(chords, ctx.cursor);
    for (index, chord) in chords.iter().enumerate() {
        let is_current = current == Some(index);
        if is_current {
            let song = &ctx.song_columns;
            // Casts turn negative numbers into zero.
            let edge = |t| (position(ctx, t) as u16).clamp(song.start, song.end);
            let start = edge(chord.start);
            let end = edge(chord.end).max(start + 1).min(song.end);
            let highlight = blend(ctx.theme.focus, ctx.theme.text, 0.15);
            for x in start..end {
                buffer[(row.x + x, row.y)].set_bg(highlight);
            }
        }
        let width = chord.label.chars().count();
        if chord.label == NO_CHORD || width >= whole_columns(ctx, chord.end - chord.start) {
            continue;
        }
        let Some(x) = column(ctx, chord.start) else {
            continue;
        };
        if usize::from(x) + width > usize::from(row.width) {
            continue;
        }
        let color = if chord.confidence < DIM_CHORD_BELOW {
            ctx.theme.dim
        } else {
            ctx.theme.text
        };
        let mut style = Style::new().fg(color);
        if is_current {
            style = style.add_modifier(Modifier::BOLD);
        }
        buffer.set_string(row.x + x, row.y, &chord.label, style);
    }
}

#[cfg(test)]
pub(super) mod tests {
    use std::sync::{Arc, LazyLock};
    use std::time::Instant;

    use mg_core::testsignal::white_noise;
    use mg_core::{AudioBuffer, DrumEvent, DrumKind, SAMPLE_RATE, StemId};
    use mg_project::{Cache, FakeSeparator, Request, StemSource};
    use mg_tui::{ColorDepth, Theme};
    use proptest::prelude::*;
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use ratatui::buffer::Buffer;

    use super::*;
    use crate::lanes;
    use crate::views::{self, Lane, Scale, Scene, Strip, plot_columns};

    pub(in crate::views) static THEME: LazyLock<Theme> = LazyLock::new(Theme::default);

    /// Everything a picture depends on.
    pub(in crate::views) struct Picture {
        pub(in crate::views) scale: Scale,
        pub(in crate::views) cursor: Seconds,
        pub(in crate::views) duration: Seconds,
        pub(in crate::views) beats: Option<BeatGrid>,
        pub(in crate::views) lanes: Vec<Lane>,
    }

    impl Picture {
        /// Silent lanes at 120 beats a minute from time zero, for a song this long.
        pub(in crate::views) fn new(zoom: Zoom, duration: Seconds, lanes: &[StemId]) -> Self {
            let samples = vec![0.0; (duration * f64::from(SAMPLE_RATE)) as usize];
            let audio = Arc::new(AudioBuffer::new(SAMPLE_RATE, 1, samples));
            Self {
                scale: Scale {
                    zoom,
                    ..Scale::default()
                },
                cursor: 0.0,
                duration,
                beats: Some(regular(120.0, duration)),
                lanes: lanes
                    .iter()
                    .map(|&id| Lane::new(LaneData::new(id, audio.clone(), 0.0)))
                    .collect(),
            }
        }

        fn scene(&self) -> Scene<'_> {
            Scene {
                scale: self.scale,
                cursor: self.cursor,
                duration: self.duration,
                focus: None,
                full_scale: 1.0,
                theme: &THEME,
                beats: self.beats.as_ref(),
            }
        }

        pub(in crate::views) fn ctx(&self, columns: u16) -> ViewCtx<'_> {
            ViewCtx::new(&self.scene(), columns)
        }

        /// The ruler and the lanes, with plots of `columns` columns.
        pub(in crate::views) fn draw(&self, columns: u16, height: u16) -> Buffer {
            let mut terminal =
                Terminal::new(TestBackend::new(columns.saturating_add(1), height)).unwrap();
            self.draw_on(&mut terminal);
            terminal.backend().buffer().clone()
        }

        fn draw_on(&self, terminal: &mut Terminal<TestBackend>) {
            let strips: Vec<_> = self
                .lanes
                .iter()
                .map(|lane| Strip {
                    lane,
                    muted: false,
                    soloed: false,
                })
                .collect();
            let draw = |frame: &mut Frame<'_>| {
                let ctx = self.ctx(plot_columns(frame.area()).width);
                views::render(frame, frame.area(), &ctx, &strips);
                ColorDepth::TrueColor.quantize(frame.buffer_mut());
            };
            terminal.draw(draw).unwrap();
        }
    }

    /// Beats from time zero to the end, four to the bar.
    pub(in crate::views) fn regular(bpm: f32, duration: Seconds) -> BeatGrid {
        let beat = 60.0 / f64::from(bpm);
        let beats: Vec<_> = (0..)
            .map(|i| f64::from(i) * beat)
            .take_while(|&t| t < duration)
            .collect();
        BeatGrid {
            bpm,
            downbeats: (0..beats.len() as u32).step_by(4).collect(),
            beats,
            beats_per_bar: 4,
        }
    }

    pub(in crate::views) fn hit(t: Seconds, kind: DrumKind, strength: f32) -> DrumEvent {
        DrumEvent {
            t,
            kind,
            strength,
            confidence: 1.0,
        }
    }

    fn chord(start: Seconds, end: Seconds, label: &str, confidence: f32) -> ChordSegment {
        ChordSegment {
            start,
            end,
            label: label.to_owned(),
            confidence,
        }
    }

    /// The picture once everything is computed in the background.
    pub(in crate::views) fn finished(picture: &Picture, columns: u16, height: u16) -> Buffer {
        let start = Instant::now();
        loop {
            let buffer = picture.draw(columns, height);
            if picture.lanes.iter().all(Lane::is_idle) {
                return buffer;
            }
            assert!(start.elapsed().as_secs() < 60, "still computing");
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }

    /// The plot columns of a row as text.
    pub(in crate::views) fn row(buffer: &Buffer, y: u16) -> String {
        (1..buffer.area.width)
            .map(|x| buffer[(x, y)].symbol())
            .collect()
    }

    /// The plot columns of a row that show `symbol`.
    pub(in crate::views) fn columns_of(buffer: &Buffer, y: u16, symbol: &str) -> Vec<u16> {
        (1..buffer.area.width)
            .filter(|&x| buffer[(x, y)].symbol() == symbol)
            .map(|x| x - 1)
            .collect()
    }

    #[test]
    fn bar_lines_and_numbers_are_at_the_downbeats_of_the_song() {
        // A bar takes 2 s, which are 10 of the 100 columns.
        let picture = Picture::new(Zoom::Song, 20.0, &[StemId::Vocals, StemId::Bass]);
        let buffer = picture.draw(100, 14);
        insta::assert_snapshot!("song_bars", TestBackend::with_lines(lines(&buffer)));
        let bars: Vec<u16> = (0..10).map(|bar| bar * 10).collect();
        // Rows 2 and 8 are titles.
        for y in [1, 3, 4, 6, 7, 9, 10, 12, 13] {
            assert_eq!(columns_of(&buffer, y, "│"), bars, "row {y}");
        }
        assert_eq!(
            row(&buffer, 1).split_whitespace().collect::<String>(),
            "│1│2│3│4│5│6│7│8│9│10"
        );
        // The line is fainter than the tick.
        assert_eq!(buffer[(11, 1)].fg, THEME.bar);
        assert_eq!(buffer[(11, 3)].fg, blend(THEME.grid, THEME.bar, 0.3));
    }

    fn lines(buffer: &Buffer) -> Vec<String> {
        (0..buffer.area.height)
            .map(|y| buffer[(0, y)].symbol().to_owned() + &row(buffer, y))
            .collect()
    }

    #[test]
    fn beats_have_ticks_when_they_are_three_columns_apart() {
        let mut picture = Picture::new(Zoom::Song, 20.0, &[]);
        // Half a second is 3 of 120 columns, and less than that of 119.
        let buffer = picture.draw(120, 3);
        assert_eq!(columns_of(&buffer, 1, "╵").len(), 30);
        assert_eq!(columns_of(&buffer, 1, "╵")[..4], [3, 6, 9, 15]);
        assert_eq!(buffer[(4, 1)].fg, THEME.dim);
        let buffer = picture.draw(119, 3);
        assert_eq!(columns_of(&buffer, 1, "╵").len(), 0);
        assert_eq!(columns_of(&buffer, 1, "│").len(), 10);

        // The number of a bar covers the ticks behind it.
        picture.beats = Some(regular(120.0, 20.0));
        assert!(row(&picture.draw(120, 3), 1).ends_with("│10╵  ╵  ╵  "));
    }

    #[test]
    fn crowded_bars_are_thinned_out() {
        // 50 bars. "│50" and two blanks need 5 columns.
        let picture = Picture::new(Zoom::Song, 100.0, &[StemId::Bass]);
        for (columns, stride) in [(250, 1), (249, 2), (125, 2), (124, 4)] {
            let buffer = picture.draw(columns, 7);
            let expected: Vec<_> = (1..=50).step_by(stride).map(|n| format!("│{n}")).collect();
            let shown: Vec<_> = row(&buffer, 1)
                .split_whitespace()
                .map(str::to_owned)
                .collect();
            assert_eq!(shown, expected, "{columns}");
            assert_eq!(columns_of(&buffer, 3, "│").len(), expected.len());
        }
    }

    #[test]
    fn a_number_without_room_before_the_next_bar_is_left_out() {
        let mut picture = Picture::new(Zoom::Song, 10.0, &[]);
        // The second bar has one column, the third three.
        picture.beats = Some(BeatGrid {
            bpm: 120.0,
            beats: vec![0.0, 2.0, 2.1, 9.8],
            downbeats: vec![0, 1, 2, 3],
            beats_per_bar: 4,
        });
        let text = row(&picture.draw(100, 2), 1);
        assert_eq!(
            text.trim_end(),
            format!("│1{}││3{}│4", " ".repeat(18), " ".repeat(75))
        );
        // Two columns are left for the last one, then only one.
        let text = row(&picture.draw(50, 2), 1);
        assert!(text.ends_with(" │"), "{text}");
    }

    #[test]
    fn nothing_is_drawn_at_or_beyond_the_right_edge() {
        // 60 columns of 0.1 s, the position in column 20: the window ends at 4 s.
        let mut picture = Picture::new(Zoom::Phrase, 20.0, &[]);
        assert_eq!(picture.ctx(60).window.1, 4.0);
        assert_eq!(column(&picture.ctx(60), 4.0), None);
        assert_eq!(column(&picture.ctx(60), 3.95), Some(59));
        assert_eq!(column(&picture.ctx(60), 0.0), Some(20));
        assert_eq!(column(&picture.ctx(60), -0.05), None);
        assert_eq!(column(&picture.ctx(60), f64::NAN), None);
        assert_eq!(columns_of(&picture.draw(60, 2), 1, "│"), [20, 40]);
        // One column further on it comes into view, without its number.
        picture.cursor = 0.1;
        assert_eq!(columns_of(&picture.draw(60, 2), 1, "│"), [19, 39, 59]);
        assert!(row(&picture.draw(60, 2), 1).ends_with("╵    │"));
        picture.cursor = 0.2;
        assert!(row(&picture.draw(60, 2), 1).ends_with("╵    │3"));

        // Beyond the end of the song, whatever the grid says.
        picture.duration = 2.0;
        assert_eq!(column(&picture.ctx(60), 2.0), None);
        assert_eq!(columns_of(&picture.draw(60, 2), 1, "│"), [18]);
    }

    #[test]
    fn without_beats_there_are_only_seconds() {
        for beats in [None, Some(BeatGrid::default())] {
            for zoom in [Zoom::Song, Zoom::Phrase] {
                let mut picture = Picture::new(zoom, 20.0, &[StemId::Bass, StemId::Drums]);
                picture.beats = beats.clone();
                picture.cursor = 3.0;
                picture.lanes[1].data.drums = Some(vec![hit(2.02, DrumKind::Snare, 0.8)]);
                let buffer = picture.draw(100, 13);
                // The title comes right after the seconds.
                assert!(row(&buffer, 1).starts_with(" Bass"));
                for y in 2..13 {
                    assert_eq!(columns_of(&buffer, y, "│"), [0; 0], "row {y}");
                }
                let title = row(&buffer, 7);
                assert!(title.ends_with(" snare · strength 0.8"), "{title}");
            }
            assert_eq!(tempo(beats.as_ref(), 1.0), None);
        }
    }

    #[test]
    fn cycle_zoom_has_no_bars_and_no_chords() {
        let mut picture = Picture::new(Zoom::Cycle, 20.0, &[StemId::Guitar]);
        picture.lanes[0].data.chords = Some(vec![chord(0.0, 20.0, "Am", 0.2)]);
        let ctx = picture.ctx(100);
        assert!(grid(&ctx).is_none());
        assert_eq!(
            (ruler_rows(&ctx), rows_above(&ctx, &picture.lanes[0].data)),
            (1, 0)
        );
        let mut caption = Caption::default();
        add_chord(&ctx, &picture.lanes[0].data, &mut caption);
        assert_eq!(caption.readout, "");
    }

    #[test]
    fn the_tempo_names_bar_and_beat() {
        let mut grid = regular(118.4, 60.0);
        let beat = 60.0 / 118.4_f32 as f64;
        let at = |grid: &BeatGrid, beats: f64| tempo(Some(grid), beats * beat).unwrap();
        assert_eq!(at(&grid, 0.0), "118.4 BPM · bar 1 beat 1");
        assert_eq!(at(&grid, 3.99), "118.4 BPM · bar 1 beat 4");
        assert_eq!(at(&grid, 4.01), "118.4 BPM · bar 2 beat 1");
        assert_eq!(at(&grid, 46.5), "118.4 BPM · bar 12 beat 3");

        // A pick-up of two beats, and an end after ten.
        grid.beats.truncate(10);
        grid.downbeats = vec![2, 6];
        assert_eq!(at(&grid, 0.5), "118.4 BPM · bar 0 beat 3");
        assert_eq!(at(&grid, 1.5), "118.4 BPM · bar 0 beat 4");
        assert_eq!(at(&grid, 2.5), "118.4 BPM · bar 1 beat 1");
        assert_eq!(at(&grid, 9.9), "118.4 BPM · bar 2 beat 4");
        assert_eq!(at(&grid, 10.1), "118.4 BPM");
        assert_eq!(at(&grid, -0.1), "118.4 BPM");
        grid.downbeats.clear();
        assert_eq!(at(&grid, 1.0), "118.4 BPM");
    }

    #[test]
    fn a_bar_line_lies_behind_what_is_drawn() {
        let picture = Picture::new(Zoom::Song, 20.0, &[]);
        let ctx = picture.ctx(100);
        let (red, blue) = (Color::Rgb(200, 0, 0), Color::Rgb(0, 0, 200));
        let faint = |color| blend(color, THEME.bar, 0.3);
        let line = faint(THEME.grid);
        for (symbol, bg, expected) in [
            (" ", Color::Reset, ("│", line, Color::Reset)),
            ("│", Color::Reset, ("│", line, Color::Reset)),
            ("⣿", Color::Reset, ("⣿", faint(red), Color::Reset)),
            // A curve over a heatmap, and the heatmap itself.
            ("⣿", blue, ("⣿", red, faint(blue))),
            ("▀", blue, ("▀", faint(red), faint(blue))),
            ("●", Color::Reset, ("●", red, Color::Reset)),
            ("K", Color::Reset, ("K", red, Color::Reset)),
        ] {
            let mut cell = Cell::default();
            cell.set_symbol(symbol).set_fg(red).set_bg(bg);
            tint(&mut cell, &ctx);
            assert_eq!((cell.symbol(), cell.fg, cell.bg), expected, "{symbol}");
        }
    }

    /// A guitar with these chords in 20 s.
    fn guitar(zoom: Zoom, chords: Vec<ChordSegment>) -> Picture {
        let mut picture = Picture::new(zoom, 20.0, &[StemId::Guitar]);
        picture.lanes[0].data.chords = Some(chords);
        picture
    }

    #[test]
    fn chords_are_named_where_they_start() {
        let mut picture = guitar(
            Zoom::Song,
            vec![
                chord(0.0, 4.0, "C", 0.03),
                chord(4.0, 8.0, "G#m", 0.019),
                chord(8.0, 12.0, "N", 0.01),
                chord(12.0, 20.0, "F", 0.02),
            ],
        );
        picture.cursor = 5.0;
        // Row 0 and 1 are the ruler, 2 the title.
        let buffer = picture.draw(100, 10);
        let gaps = [19, 37, 39].map(|n| " ".repeat(n));
        assert_eq!(
            row(&buffer, 3),
            format!("C{}G#m{}F{}", gaps[0], gaps[1], gaps[2])
        );
        let colors = [1, 21, 61].map(|x| buffer[(x, 3)].fg);
        assert_eq!(colors, [THEME.text, THEME.dim, THEME.text]);
        // The one at the cursor is marked from its start to its end.
        let marked: Vec<_> = (0..101)
            .filter(|&x| buffer[(x, 3)].bg != Color::Reset)
            .collect();
        assert_eq!(marked, (21..41).collect::<Vec<_>>());
        assert!(buffer[(22, 3)].modifier.contains(Modifier::BOLD));
        assert!(!buffer[(1, 3)].modifier.contains(Modifier::BOLD));
        assert!(row(&buffer, 2).ends_with(" G#m · confidence 0.02"));

        for (cursor, text) in [
            (3.999, " C · confidence 0.03"),
            (4.0, " G#m · confidence 0.02"),
            (9.0, " no chord"),
            (20.0, " F · confidence 0.02"),
        ] {
            picture.cursor = cursor;
            assert!(row(&picture.draw(100, 10), 2).ends_with(text), "{text}");
        }
    }

    #[test]
    fn the_chord_comes_before_the_readout_of_the_view() {
        let picture = guitar(Zoom::Phrase, vec![chord(0.0, 20.0, "Am", 0.07)]);
        let mut caption = Caption {
            readout: "A4".into(),
            badge: "x".into(),
        };
        add_chord(&picture.ctx(99), &picture.lanes[0].data, &mut caption);
        assert_eq!(caption.readout, "Am · confidence 0.07 · A4");
        assert_eq!(caption.badge, "x");
    }

    #[test]
    fn a_lane_without_any_chord_has_no_strip() {
        for chords in [vec![], vec![chord(0.0, 20.0, "N", 1.0)]] {
            let picture = guitar(Zoom::Song, chords);
            assert_eq!(rows_above(&picture.ctx(99), &picture.lanes[0].data), 0);
            assert_eq!(row(&picture.draw(99, 10), 2).trim(), "Guitar");
        }
    }

    #[test]
    fn a_chord_that_is_too_short_has_no_label() {
        // 100 columns of 0.2 s: the first has three columns, the second four.
        let chords = vec![
            chord(0.0, 0.6, "C#m", 0.5),
            chord(0.6, 1.4, "D#m", 0.5),
            chord(1.4, 1.6, "E", 0.5),
            chord(1.6, 20.0, "F", 0.5),
        ];
        let mut picture = guitar(Zoom::Song, chords);
        assert_eq!(row(&picture.draw(100, 10), 3).trim_end(), "   D#m  F");
        // It is marked all the same.
        picture.cursor = 1.5;
        let buffer = picture.draw(100, 10);
        assert_ne!(buffer[(8, 3)].bg, Color::Reset);
        assert_eq!(buffer[(9, 3)].bg, Color::Reset);
        assert_eq!(buffer[(7, 3)].bg, Color::Reset);
    }

    #[test]
    fn chords_that_reach_out_of_view_are_marked_up_to_the_edge() {
        let chords = vec![chord(0.0, 1.0, "C", 0.5), chord(1.0, 20.0, "Am", 0.5)];
        let mut picture = guitar(Zoom::Phrase, chords);
        let marked = |picture: &Picture| -> Vec<u16> {
            let buffer = picture.draw(60, 10);
            (0..60)
                .filter(|&x| buffer[(x + 1, 3)].bg != Color::Reset)
                .collect()
        };
        // The song starts in column 20 and a chord takes ten.
        assert_eq!(marked(&picture), (20..30).collect::<Vec<_>>());
        assert_eq!(row(&picture.draw(60, 10), 3).trim(), "C         Am");
        picture.cursor = 10.0;
        assert_eq!(marked(&picture), (0..60).collect::<Vec<_>>());
        assert_eq!(row(&picture.draw(60, 10), 3).trim(), "");
        // Up to the end of the song.
        picture.cursor = 19.0;
        assert_eq!(marked(&picture), (0..30).collect::<Vec<_>>());
        // A label that would be cut off waits: "Am" starts in the last column.
        picture.cursor = 0.0;
        picture.lanes[0].data.chords.as_mut().unwrap()[1].start = 3.9;
        assert_eq!(row(&picture.draw(60, 10), 3).trim(), "C");
        picture.cursor = 0.1;
        assert!(row(&picture.draw(60, 10), 3).ends_with("Am"));
    }

    /// The labels in a chord strip: their first plot column, text and colour.
    fn labels(buffer: &Buffer, y: u16) -> Vec<(u16, String, Color)> {
        let mut labels: Vec<(u16, String, Color)> = Vec::new();
        let mut before = " ";
        for x in 1..buffer.area.width {
            let cell = &buffer[(x, y)];
            if cell.symbol() != " " {
                if before == " " {
                    labels.push((x - 1, String::new(), cell.fg));
                }
                labels.last_mut().unwrap().1 += cell.symbol();
            }
            before = cell.symbol();
        }
        labels
    }

    /// Hits, chords and beats that do not fit any grid of columns.
    fn busy(zoom: Zoom, duration: Seconds, seed: u64) -> Picture {
        let ids = [
            StemId::Vocals,
            StemId::Guitar,
            StemId::Bass,
            StemId::Drums,
            StemId::Other,
            StemId::Piano,
        ];
        let mut picture = Picture::new(zoom, duration, &ids);
        let noise = |salt: u64| white_noise(seed ^ salt, 1.0, duration);
        let audio = Arc::new(AudioBuffer::new(SAMPLE_RATE, 1, noise(0)));
        picture.lanes = ids
            .iter()
            .map(|&id| Lane::new(LaneData::new(id, audio.clone(), 0.0)))
            .collect();
        let random = noise(1);
        let mut grid = regular(131.7, duration);
        for (beat, x) in grid.beats.iter_mut().zip(&random) {
            *beat = (*beat + f64::from(*x) * 0.1).max(0.0);
        }
        grid.downbeats.iter_mut().for_each(|beat| *beat += 1);
        picture.beats = Some(grid);
        let kinds = [
            DrumKind::Kick,
            DrumKind::Snare,
            DrumKind::HiHat,
            DrumKind::Other,
        ];
        let hits = random.iter().take((duration * 6.0) as usize).enumerate();
        let hits = hits.map(|(i, x)| hit(i as f64 / 6.0, kinds[i % 4], x.abs()));
        picture.lanes[3].data.drums = Some(hits.collect());
        let chords = (0..(duration / 0.7) as u32).map(|i| {
            let start = f64::from(i) * 0.7;
            let label = ["C#m", "G", "N", "A#m"][i as usize % 4];
            let confidence = if i % 3 == 0 { 0.01 } else { 0.1 };
            chord(start, (start + 0.7).min(duration), label, confidence)
        });
        picture.lanes[1].data.chords = Some(chords.collect());
        picture
    }

    #[test]
    fn labels_of_chords_never_touch() {
        // The smallest terminal has 99 columns; at 3 s a chord has 23.
        let mut picture = busy(Zoom::Phrase, 10.0, 1);
        for phrase in 0..7 {
            for step in 0..40 {
                picture.scale.phrase = phrase;
                picture.cursor = f64::from(step) * 0.237;
                let text = row(&picture.draw(99, 26), 7);
                for label in text.split_whitespace() {
                    assert!(["C#m", "G", "A#m"].contains(&label), "{text}");
                }
            }
        }
        let song = busy(Zoom::Song, 30.0, 1);
        let shown = row(&song.draw(99, 26), 7);
        // A chord has 2.3 columns, enough for one letter and a blank.
        assert_eq!(shown.split_whitespace().collect::<Vec<_>>(), ["G"; 11]);
    }

    #[test]
    fn six_lanes_fit_the_smallest_terminal() {
        // 26 rows are what is left of 30; each lane has four of the 24 below the
        // ruler.
        let mut picture = busy(Zoom::Phrase, 10.0, 1);
        picture.cursor = 4.0;
        for zoom in [Zoom::Phrase, Zoom::Song] {
            picture.scale.zoom = zoom;
            let buffer = picture.draw(99, 26);
            for (y, title) in [
                (2, "Vocals"),
                (6, "Guitar"),
                (10, "Bass"),
                (14, "Drums"),
                (18, "Other"),
                (22, "Piano"),
            ] {
                assert_eq!(row(&buffer, y).split_whitespace().next(), Some(title));
            }
            assert!(row(&buffer, 7).contains('G'));
        }
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(48))]
        #[test]
        fn one_column_further_on_the_picture_is_the_same_but_moved(
            position in 0.0f64..6.0,
            phrase in 0usize..7,
            columns in 30u16..200,
            seed in any::<u64>(),
        ) {
            let mut picture = busy(Zoom::Phrase, 5.0, seed);
            // Three lanes are enough: one with chords, one without, and the drums.
            picture.lanes.truncate(4);
            picture.lanes.remove(0);
            picture.scale.phrase = phrase;
            picture.cursor = position;
            let now = finished(&picture, columns, 26);
            let bars_of_song = std::mem::take(&mut picture.beats.as_mut().unwrap().downbeats);
            let without_bars = finished(&picture, columns, 26);
            picture.beats.as_mut().unwrap().downbeats = bars_of_song;
            let chords = picture.lanes[0].data.chords.clone().unwrap();
            let chord = chord_at(&chords, position);
            let width = picture.ctx(columns).window;
            picture.cursor += (width.1 - width.0) / f64::from(columns);
            let next = finished(&picture, columns, 26);
            // Two rows of the ruler, then 8 for each lane, with the chord strip in row
            // 3. The names of notes and drums are fixed, and the cursor changes colours.
            let cursor = columns / 3;
            let plots = [(4..10, 2), (11..18, 2), (19..26, 8)];
            for (y, names) in plots.clone().into_iter().flat_map(|(rows, names)| rows.map(move |y| (y, names))) {
                for x in names..columns - 1 {
                    if x != cursor && x + 1 != cursor {
                        let (old, new) = (&now[(x + 2, y)], &next[(x + 1, y)]);
                        prop_assert_eq!((old.symbol(), old.fg), (new.symbol(), new.fg), "{} {}", x, y);
                    }
                }
            }
            let bars = |buffer, by: u16| -> Vec<u16> {
                let bars = columns_of(buffer, 1, "│").into_iter();
                bars.filter(|x| (1..columns - 1).contains(x)).map(|x| x + by).collect()
            };
            let (old, new) = (bars(&now, 0), bars(&next, 1));
            let common = |bars: Vec<u16>| -> Vec<u16> {
                bars.into_iter().filter(|x| (2..columns - 1).contains(x)).collect()
            };
            prop_assert_eq!(common(old), common(new));

            // The bar lines go through the whole height of the lanes, below the ticks.
            for y in plots.into_iter().take(2).flat_map(|(rows, _)| rows) {
                let lines = (0..columns).filter(|x| now[(x + 1, y)] != without_bars[(x + 1, y)]);
                prop_assert_eq!(lines.collect::<Vec<_>>(), columns_of(&now, 1, "│"), "{}", y);
            }

            // A label is shown while the whole of it is in view.
            let old = labels(&now, 3).into_iter().filter(|(x, ..)| *x > 0);
            let new = labels(&next, 3).into_iter().map(|(x, text, color)| (x + 1, text, color));
            let new = new.filter(|(x, text, _)| usize::from(*x) + text.len() <= usize::from(columns));
            prop_assert_eq!(old.collect::<Vec<_>>(), new.collect::<Vec<_>>());
            // The mark moves with its chord until the next one begins.
            if chord == chord_at(&chords, picture.cursor) {
                for x in (0..columns - 1).filter(|&x| x != cursor && x + 1 != cursor) {
                    prop_assert_eq!(now[(x + 2, 3)].bg, next[(x + 1, 3)].bg, "{}", x);
                }
            }
        }

        #[test]
        fn anything_can_be_drawn(
            position in 0.0f64..4.0,
            duration in prop_oneof![Just(0.0), 0.0f64..4.0],
            zoom in prop_oneof![Just(Zoom::Song), Just(Zoom::Phrase), Just(Zoom::Cycle)],
            phrase in 0usize..7,
            columns in 0u16..130,
            height in 0u16..40,
            missing in any::<u8>(),
            downbeats in prop::collection::vec(0u32..20, 0..5),
            bpm in prop_oneof![Just(0.0f32), Just(f32::NAN), 1.0f32..500.0],
            beats_per_bar in 0u8..5,
        ) {
            let mut picture = busy(zoom, duration, 7);
            picture.cursor = position;
            picture.scale.phrase = phrase;
            let grid = picture.beats.as_mut().unwrap();
            (grid.bpm, grid.downbeats, grid.beats_per_bar) = (bpm, downbeats, beats_per_bar);
            if missing & 1 != 0 {
                picture.beats = None;
            }
            if missing & 2 != 0 {
                picture.lanes[3].data.drums = None;
            }
            if missing & 4 != 0 {
                picture.lanes[1].data.chords = None;
            }
            picture.draw(columns, height);
            tempo(picture.beats.as_ref(), position);
        }
    }

    #[test]
    #[ignore = "performance; run in release"]
    fn a_frame_with_beats_hits_and_chords_takes_under_8_ms() {
        for zoom in [Zoom::Phrase, Zoom::Song] {
            let mut picture = busy(zoom, 600.0, 1);
            let mut terminal = Terminal::new(TestBackend::new(200, 48)).unwrap();
            let frames = 200;
            let start = Instant::now();
            for frame in 0..frames {
                picture.cursor = 100.0 + f64::from(frame) / 30.0;
                picture.draw_on(&mut terminal);
            }
            let per_frame = start.elapsed() / frames;
            println!("{zoom:?}: {per_frame:?} per frame");
            assert!(per_frame.as_micros() < 8_000, "{per_frame:?} per frame");
        }
    }

    /// The title row of a lane has the chord at the cursor, and the strip below it has
    /// the chords that start in view, each in its place.
    fn check_chords(picture: &Picture, buffer: &Buffer, title: u16) {
        let lane = picture
            .lanes
            .iter()
            .find(|lane| lane.data.id == StemId::Guitar);
        let chords = lane.unwrap().data.chords.as_ref().unwrap();
        let cursor = picture.cursor;
        let current = chords.iter().rfind(|chord| chord.start <= cursor).unwrap();
        let readout = match current.label.as_str() {
            "N" => " no chord".to_owned(),
            label => format!(" {label} · confidence {:.2}", current.confidence),
        };
        assert!(row(buffer, title).contains(&readout), "{cursor}: {readout}");

        let columns = buffer.area.width - 1;
        let (t0, t1) = picture.ctx(columns).window;
        let column = (t1 - t0) / f64::from(columns);
        let place = |chord: &ChordSegment| (chord.start - t0) / column;
        let shown = labels(buffer, title + 1);
        for (x, text, _) in &shown {
            let is_here = |chord: &&ChordSegment| {
                let after = place(chord) - f64::from(*x);
                chord.label == *text && (-1e-3..1.0 + 1e-3).contains(&after)
            };
            assert!(
                chords.iter().any(|chord| is_here(&chord)),
                "{cursor}: {text} at {x}"
            );
        }
        // The longest labels have three letters. A chord with room for them has its label.
        let has_label = |chord: &&ChordSegment| {
            let in_view = (0.0..f64::from(columns) - 3.0).contains(&place(chord));
            chord.label != "N" && in_view && chord.end - chord.start > 4.1 * column
        };
        let expected = chords.iter().filter(has_label).count();
        assert!(shown.len() >= expected, "{cursor}: {shown:?}");
        // All of the song is in view at Song zoom.
        assert!(expected > 0 || picture.scale.zoom == Zoom::Phrase);
    }

    /// The first minute of each recording, with the band filters in place of the
    /// model.
    #[test]
    #[ignore = "needs MUSICGRAPH_ASSETS"]
    fn real_recordings_have_bars_hits_and_chords_everywhere() {
        let recordings = mg_core::testing::real_recordings();
        assert!(!recordings.is_empty());
        for path in recordings {
            let mix = Arc::new(mg_io::decode::load(&path, Some((0.0, 60.0))).unwrap());
            let dir = tempfile::tempdir().unwrap();
            let request = Request {
                source: &path,
                range: Some((0.0, 60.0)),
                stems: StemSource::Model {
                    separator: &FakeSeparator,
                    id: FakeSeparator::MODEL_ID,
                },
                mix: Some(mix.clone()),
            };
            let outcome = Cache::at(dir.path()).run(&request, &mut |_| {}).unwrap();
            assert!(outcome.failed.is_empty(), "{:?}", outcome.failed);
            let mut project = mg_project::load(&outcome.dir).unwrap();
            let lanes = lanes::lanes(&mut project, &mix);
            let mut picture = Picture {
                scale: Scale::default(),
                cursor: 0.0,
                duration: mix.duration(),
                beats: project.beats,
                lanes: lanes.into_iter().map(Lane::new).collect(),
            };
            assert!(picture.beats.as_ref().is_some_and(has_beats));
            for zoom in [Zoom::Phrase, Zoom::Song] {
                picture.scale.zoom = zoom;
                for x in white_noise(1, 0.5, 0.001).into_iter().take(10) {
                    picture.cursor = f64::from(x + 0.5) * picture.duration;
                    let buffer = picture.draw(159, 43);
                    // Bars are regular, so a window of 6 s has at least one.
                    let bars = columns_of(&buffer, 1, "│");
                    assert!(!bars.is_empty(), "{}: {}", path.display(), picture.cursor);
                    let drums = (2..43).find(|&y| row(&buffer, y).starts_with(" Drums"));
                    let hits: usize = (drums.unwrap()..43)
                        .map(|y| columns_of(&buffer, y, "●").len())
                        .sum();
                    assert!(hits > 0, "{}: {}", path.display(), picture.cursor);

                    let guitar = (2..43).find(|&y| row(&buffer, y).starts_with(" Guitar"));
                    check_chords(&picture, &buffer, guitar.unwrap());
                }
            }
        }
    }
}
