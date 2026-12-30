//! Phrase zoom for pitched lanes: a spectrogram with one row per semitone, the
//! pitch contour over it, and the pitch at the cursor (step 16).

use std::ops::Range;
use std::sync::Arc;

use mg_analysis::pitch;
use mg_core::{
    AudioBuffer, PitchFrame, PitchTrack, Seconds, StemId, VibratoEstimate, hz_to_midi, midi_to_name,
};
use mg_dsp::semitone::{self, FLOOR_DB, HOP, SemitoneConfig};
use mg_tui::theme::blend;
use mg_tui::{ColorMap, HeatmapWidget, LineWidget};
use ratatui::Frame;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Style};
use ratatui::widgets::Widget;

use super::{Caption, TOLERANCE, ViewCtx, overlays, render_envelope};
use crate::lanes::{LaneData, Tiles};

/// Frames of the spectrogram in a tile, which are about 3 s.
const TILE_FRAMES: usize = 128;

/// Tiles kept for a lane: three minutes, which are at most 3 MB.
const TILES: usize = 64;

/// Frames around a tile whose samples have a part in it. The longest window
/// reaches 8192 samples to each side, and the filter in front of it 30 more.
const MARGIN_FRAMES: usize = 9;

/// Time around a tile in which the pitch has a part in its vibrato. The window for
/// that reaches 0.25 s to each side.
const VIBRATO_MARGIN_S: Seconds = 0.3;

/// Levels from this far below the loudest sample of the lane up to it get the
/// colours from dark to bright.
const RANGE_DB: f32 = 60.0;

/// The loudest sample counts as at least this. A lane with nothing but faint
/// noise stays dark.
const LOWEST_PEAK_DB: f32 = -60.0;

/// Below this confidence there is no pitch.
const VOICED: f32 = 0.5;

/// Semitones shown below and above the usual notes of a lane.
const PADDING: i32 = 3;

/// The least distance in semitones from the lowest to the highest row. So there is
/// always a C among them, which has a label.
const LEAST_SPAN: i32 = 12;

/// Columns between the title with its badges and the readout.
const GAP: usize = 2;

/// What this view keeps for a lane from one frame to the next.
#[derive(Default)]
pub(super) struct State(Option<Ready>);

struct Ready {
    notes: Notes,
    tiles: Tiles<Tile>,
}

impl State {
    /// Whether everything that was in view when the lane was last drawn is
    /// computed, and what scrolls into view next too.
    #[cfg(test)]
    pub(super) fn is_idle(&self) -> bool {
        self.0.as_ref().is_none_or(|ready| ready.tiles.is_idle())
    }
}

/// Draws one lane other than the drums at Phrase zoom.
pub(super) fn render_lane(
    frame: &mut Frame<'_>,
    plot: Rect,
    ctx: &ViewCtx<'_>,
    lane: &LaneData,
    state: &mut State,
) -> Caption {
    let hop_s = hop_s(&lane.audio);
    let Ready { notes, tiles } = state.0.get_or_insert_with(|| {
        let notes = Notes::of(lane);
        let (audio, track) = (Arc::clone(&lane.audio), lane.pitch.clone());
        let compute = move |t0, t1| Tile::compute(&audio, track.as_ref(), notes, t0, t1);
        Ready {
            notes,
            tiles: Tiles::new(TILE_FRAMES as f64 * hop_s, TILES, compute),
        }
    });
    // The first and the last column can show a frame just outside the window.
    let window = (ctx.window.0 - hop_s, ctx.window.1 + hop_s);
    let tiles = InView {
        tiles: tiles.view(window, ctx.duration),
        hop_s,
    };
    let columns = Columns::new(ctx);
    render_spectrogram(frame, plot, ctx, lane, *notes, &tiles, &columns);
    render_note_names(frame, plot, ctx, *notes);

    let readout = lane.pitch.as_ref().map(|track| {
        let vibrato = tiles
            .at(ctx.cursor)
            .and_then(|tile| tile.vibrato_at(ctx.cursor, track.hop_s));
        readout(frame_at(track, ctx.cursor), vibrato, room(ctx, lane))
    });
    Caption {
        readout: readout.unwrap_or_default(),
        ..Caption::default()
    }
}

/// Time between two frames of the spectrogram.
fn hop_s(audio: &AudioBuffer) -> Seconds {
    HOP as f64 / f64::from(audio.sample_rate.max(1))
}

/// The lowest and the highest note of a lane, as MIDI numbers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Notes {
    lowest: u8,
    highest: u8,
}

impl Notes {
    /// The notes that the lane has most of the time, with some around them. It
    /// depends on the whole song, so the rows stay where they are.
    fn of(lane: &LaneData) -> Self {
        let frames = lane.pitch.iter().flat_map(|track| &track.frames);
        let mut pitches: Vec<f32> = frames.filter_map(voiced).collect();
        let Some(last) = pitches.len().checked_sub(1) else {
            return Self::usual(lane.id);
        };
        // This takes a fraction of the time of sorting, for up to 50 000 frames.
        let mut percentile = |percent: usize| {
            let index = last * percent / 100;
            let (_, pitch, _) = pitches.select_nth_unstable_by(index, f32::total_cmp);
            hz_to_midi(*pitch).round() as i32
        };
        let (low, high) = (percentile(5) - PADDING, percentile(95) + PADDING);
        let missing = (LEAST_SPAN - (high - low)).max(0);
        // Notes below C0 are closer together than what the spectrum tells apart.
        let lowest = (low - missing / 2).clamp(12, 127 - LEAST_SPAN);
        let highest = (high + missing - missing / 2).clamp(lowest + LEAST_SPAN, 127);
        Self {
            lowest: lowest as u8,
            highest: highest as u8,
        }
    }

    /// For a lane whose pitch is not known.
    fn usual(id: StemId) -> Self {
        let (lowest, highest) = match id {
            StemId::Bass => (28, 55),                  // E1 to G3
            StemId::Vocals => (40, 84),                // E2 to C6
            StemId::Guitar => (40, 88),                // E2 to E6
            StemId::Piano | StemId::Other => (36, 84), // C2 to C6
            StemId::Mix | StemId::Drums => (28, 88),   // E1 to E6
        };
        Self { lowest, highest }
    }

    fn count(self) -> usize {
        usize::from(self.highest - self.lowest) + 1
    }

    /// The lower edge of the lowest row and the upper edge of the highest one.
    fn edges(self) -> (f32, f32) {
        let [low, high] = [self.lowest, self.highest].map(f32::from);
        (low - 0.5, high + 0.5)
    }

    /// How far above the bottom edge a note is, in `parts` equal parts of the
    /// height. This is where [`LineWidget`] puts it.
    fn height(self, index: usize, parts: usize) -> f64 {
        (index as f64 + 0.5) * parts as f64 / self.count() as f64
    }

    /// The notes that each of `pixels` rows of pixels shows, counted from the lowest
    /// of both: those whose middle is in it, or else the one it is a part of.
    fn in_pixels(self, pixels: usize) -> Vec<Range<usize>> {
        let count = self.count();
        let first_above = |pixel: usize| {
            let edge = pixel as f64 * count as f64 / pixels as f64;
            ((edge - 0.5).ceil() as usize).min(count)
        };
        (0..pixels)
            .map(|pixel| {
                let notes = first_above(pixel)..first_above(pixel + 1);
                if notes.is_empty() {
                    let middle = (2 * pixel + 1) * count / (2 * pixels);
                    middle..middle + 1
                } else {
                    notes
                }
            })
            .collect()
    }
}

/// The pitch of a frame in hertz, if it has one.
fn voiced(frame: &PitchFrame) -> Option<f32> {
    let is_pitch = frame.f0_hz > 0.0 && frame.f0_hz.is_finite();
    (frame.confidence >= VOICED && is_pitch).then_some(frame.f0_hz)
}

/// The MIDI number of a frame's pitch, with its fraction. `None` if it has none.
fn note(frame: &PitchFrame) -> Option<f32> {
    voiced(frame).map(hz_to_midi)
}

/// The frame of the contour nearest to time `t`.
fn frame_at(track: &PitchTrack, t: Seconds) -> Option<&PitchFrame> {
    let index = (t / track.hop_s).round();
    // A cast would turn negative numbers and NaN into the first frame.
    (index >= 0.0).then(|| track.frames.get(index as usize))?
}

/// The numbers for a fixed stretch of a song.
struct Tile {
    /// Levels in dB, frame after frame, lowest note first.
    levels: Vec<f32>,
    vibrato: Vec<VibratoEstimate>,
}

impl Tile {
    /// The tile from `t0` to `t1`. Both are times of frames.
    fn compute(
        audio: &AudioBuffer,
        track: Option<&PitchTrack>,
        notes: Notes,
        t0: Seconds,
        t1: Seconds,
    ) -> Self {
        let hop_s = hop_s(audio);
        let frames = (t0 / hop_s).round() as usize..(t1 / hop_s).round() as usize;
        Self {
            levels: levels(audio, notes, frames),
            vibrato: track.map_or_else(Vec::new, |track| vibrato(track, t0, t1)),
        }
    }

    /// The vibrato at time `t`, if there is one. The estimates are `hop_s` apart.
    fn vibrato_at(&self, t: Seconds, hop_s: Seconds) -> Option<VibratoEstimate> {
        let distance = |estimate: &VibratoEstimate| (estimate.t - t).abs();
        let nearest = self
            .vibrato
            .iter()
            .min_by(|a, b| distance(a).total_cmp(&distance(b)))?;
        (distance(nearest) <= hop_s).then_some(*nearest)
    }
}

/// Levels of these frames of the spectrogram. The power is the average of all
/// channels, so channels that would cancel each other in a mono mix are seen.
fn levels(audio: &AudioBuffer, notes: Notes, frames: Range<usize>) -> Vec<f32> {
    let config = SemitoneConfig {
        midi_lo: notes.lowest,
        midi_hi: notes.highest,
    };
    // Only the samples that matter. Their first one is at a frame, so the levels are
    // those that the whole song has here.
    let before = frames.start.min(MARGIN_FRAMES);
    let channels = usize::from(audio.channels.max(1));
    let sample = |frame: usize| (frame * HOP).min(audio.frames()) * channels;
    let samples = &audio.samples[sample(frames.start - before)..sample(frames.end + MARGIN_FRAMES)];
    let time = |frame: usize| frame as f64 * hop_s(audio);
    let mut grams = (0..channels).map(|channel| {
        let mono: Vec<f32> = samples
            .iter()
            .skip(channel)
            .step_by(channels)
            .copied()
            .collect();
        let (t0, t1) = (time(before), time(before + frames.len()));
        semitone::compute_range(&mono, audio.sample_rate, t0, t1, &config).data
    });
    let mut levels = grams.next().unwrap_or_default();
    if channels > 1 {
        let power = |level: f32| 10.0_f32.powf(level / 10.0);
        levels.iter_mut().for_each(|level| *level = power(*level));
        for gram in grams {
            for (sum, level) in levels.iter_mut().zip(gram) {
                *sum += power(level);
            }
        }
        for level in &mut levels {
            *level = 10.0 * (*level / channels as f32).log10();
        }
    }
    levels
}

/// The estimates of [`pitch::vibrato`] for the whole contour that are in `t0..t1`.
fn vibrato(track: &PitchTrack, t0: Seconds, t1: Seconds) -> Vec<VibratoEstimate> {
    // Casts turn negative numbers into zero.
    let index = |t: Seconds| ((t / track.hop_s) as usize).min(track.frames.len());
    let frames = index(t0 - VIBRATO_MARGIN_S)..index(t1 + VIBRATO_MARGIN_S);
    let start = frames.start as f64 * track.hop_s;
    let part = PitchTrack {
        hop_s: track.hop_s,
        frames: track.frames.get(frames).unwrap_or_default().to_vec(),
    };
    pitch::vibrato(&part)
        .into_iter()
        .map(|estimate| VibratoEstimate {
            t: start + estimate.t,
            ..estimate
        })
        .filter(|estimate| (t0..t1).contains(&estimate.t))
        .collect()
}

/// The tiles of a window, one after the other.
struct InView {
    tiles: Vec<(Seconds, Option<Arc<Tile>>)>,
    hop_s: Seconds,
}

impl InView {
    /// The tile with this frame of the spectrogram and the frame's place in it.
    /// `None` while it is being computed.
    fn find(&self, frame: usize) -> Option<(&Tile, usize)> {
        let first = (self.tiles.first()?.0 / self.hop_s).round() as usize;
        let place = frame.checked_sub(first)?;
        let (_, tile) = self.tiles.get(place / TILE_FRAMES)?;
        Some((tile.as_deref()?, place % TILE_FRAMES))
    }

    /// The tile that covers time `t`.
    fn at(&self, t: Seconds) -> Option<&Tile> {
        self.find((t / self.hop_s) as usize).map(|(tile, _)| tile)
    }

    /// The levels of a frame, or `None` while they are being computed. After the
    /// end of the stem they are empty.
    fn levels(&self, frame: usize, notes: usize) -> Option<&[f32]> {
        let (tile, place) = self.find(frame)?;
        let levels = tile.levels.get(place * notes..(place + 1) * notes);
        Some(levels.unwrap_or_default())
    }
}

/// The columns of the plot, counted from the start of the song. What a column shows
/// follows from this number and the length of the window alone, so nothing changes
/// while it scrolls.
struct Columns {
    /// Number of the leftmost one, negative before the song.
    first: i64,
    /// Length of one in seconds.
    length: Seconds,
    duration: Seconds,
}

impl Columns {
    fn new(ctx: &ViewCtx<'_>) -> Self {
        let length = overlays::column_length(ctx);
        Self {
            first: (ctx.window.0 / length).round() as i64,
            length,
            duration: ctx.duration,
        }
    }

    /// The frames of the spectrogram in a column of the plot, or the nearest one if
    /// there are none.
    fn frames(&self, column: u16, hop_s: Seconds) -> Range<usize> {
        let start = (self.first + i64::from(column)) as f64;
        // Casts turn negative numbers into zero.
        let next = |t: Seconds| (t / hop_s - TOLERANCE).ceil() as usize;
        // The last column can reach beyond the song, where there are no tiles.
        let end = next(self.duration);
        let frames = next(start * self.length)..next((start + 1.0) * self.length).min(end);
        if !frames.is_empty() {
            return frames;
        }
        let last = end.saturating_sub(1);
        let nearest = ((start + 0.5) * self.length / hop_s).round() as usize;
        nearest.min(last)..nearest.min(last) + 1
    }

    /// The contour in the first `count` columns of dots, two in a column of the
    /// plot. Not a number where there is no pitch.
    fn contour(&self, track: &PitchTrack, count: usize) -> Vec<f32> {
        (0..count)
            .map(|dot| {
                let t = (self.first as f64 + (dot as f64 + 0.5) / 2.0) * self.length;
                frame_at(track, t).and_then(note).unwrap_or(f32::NAN)
            })
            .collect()
    }
}

/// Draws the spectrogram and the contour where the tiles are finished, and the
/// envelope elsewhere.
fn render_spectrogram(
    frame: &mut Frame<'_>,
    plot: Rect,
    ctx: &ViewCtx<'_>,
    lane: &LaneData,
    notes: Notes,
    tiles: &InView,
    columns: &Columns,
) {
    let pixels = notes.in_pixels(usize::from(plot.height) * 2);
    let finished: Vec<(u16, Vec<f32>)> = ctx
        .song_columns
        .clone()
        .filter_map(|column| {
            let frames = columns.frames(column, tiles.hop_s);
            let frames: Option<Vec<_>> = frames
                .map(|frame| tiles.levels(frame, notes.count()))
                .collect();
            Some((column, loudest(&frames?, &pixels)))
        })
        .collect();
    if finished.len() < ctx.song_columns.len() {
        render_envelope(frame, plot, ctx, lane);
    }

    let range = level_range(lane.peak);
    let contour = lane
        .pitch
        .as_ref()
        .map(|track| draw_contour(plot, ctx, notes, columns, track));
    for (column, levels) in finished {
        let area = Rect {
            x: plot.x + column,
            width: 1,
            ..plot
        };
        frame.render_widget(HeatmapWidget::new(&levels, pixels.len(), range), area);
        let Some(contour) = &contour else {
            continue;
        };
        for row in 0..plot.height {
            let dots = &contour[(column, row)];
            if dots.symbol() != " " {
                // One of the two pixels in the cell has to go. The brighter one is
                // the note.
                let bottom = pixels.len() - 2 * (usize::from(row) + 1);
                let level = levels[bottom].max(levels[bottom + 1]);
                let level = (level - range.0) / (range.1 - range.0);
                frame.buffer_mut()[(plot.x + column, plot.y + row)]
                    .set_symbol(dots.symbol())
                    .set_fg(dots.fg)
                    .set_bg(ColorMap::default().color(level));
            }
        }
    }
}

/// The highest level in each row of pixels, from the lowest row up. Each row shows
/// some of the notes of all frames.
fn loudest(frames: &[&[f32]], pixels: &[Range<usize>]) -> Vec<f32> {
    let level = |notes: &Range<usize>| {
        let levels = frames
            .iter()
            .filter_map(|levels| levels.get(notes.clone()))
            .flatten();
        levels.copied().fold(FLOOR_DB, f32::max)
    };
    pixels.iter().map(level).collect()
}

/// The levels with the darkest and the brightest colour, for a lane whose largest
/// sample is `peak`.
fn level_range(peak: f32) -> (f32, f32) {
    let highest = (20.0 * peak.log10()).max(LOWEST_PEAK_DB);
    (highest - RANGE_DB, highest)
}

/// The contour as a picture of its own, with the top left corner of the plot at
/// zero.
fn draw_contour(
    plot: Rect,
    ctx: &ViewCtx<'_>,
    notes: Notes,
    columns: &Columns,
    track: &PitchTrack,
) -> Buffer {
    // The line from the last visible value to the next one belongs to the last
    // column, so there is one more column than fits.
    let area = Rect::new(0, 0, plot.width.saturating_add(1), plot.height);
    let values = columns.contour(track, usize::from(area.width) * 2);
    let mut picture = Buffer::empty(area);
    LineWidget::new(&values, notes.edges(), ctx.theme.contour).render(area, &mut picture);
    picture
}

/// Writes the name of every C over the left end of its row.
fn render_note_names(frame: &mut Frame<'_>, plot: Rect, ctx: &ViewCtx<'_>, notes: Notes) {
    if plot.is_empty() {
        return;
    }
    let mut free = plot.bottom();
    let octaves = (notes.lowest..=notes.highest).filter(|note| note % 12 == 0);
    for note in octaves {
        let index = usize::from(note - notes.lowest);
        let up = notes.height(index, usize::from(plot.height)) as u16;
        let y = plot.bottom() - 1 - up;
        // In a very low lane two of them can share a row.
        if y >= free {
            continue;
        }
        free = y;
        let name = midi_to_name(i32::from(note));
        for (x, letter) in (plot.x..plot.right()).zip(name.chars()) {
            let cell = &mut frame.buffer_mut()[(x, y)];
            cell.set_char(letter)
                .set_style(Style::new().fg(ctx.theme.text));
            if cell.bg != Color::Reset {
                cell.set_bg(blend(cell.bg, Color::Rgb(0, 0, 0), 0.7));
            }
        }
    }
}

/// Columns that the title row has for the readout of this view, whether or not
/// there are badges for mute and solo.
fn room(ctx: &ViewCtx<'_>, lane: &LaneData) -> usize {
    let mut chord = Caption::default();
    overlays::add_chord(ctx, lane, &mut chord);
    let chord = match chord.readout.chars().count() {
        0 => 0,
        width => width + SEPARATOR.chars().count(),
    };
    let title = 1 + lane.title.len() + " [M] [S]".len();
    usize::from(ctx.columns).saturating_sub(title + GAP + chord)
}

const SEPARATOR: &str = " · ";

/// The pitch and the vibrato at the cursor in at most `room` columns. The formulas
/// are left out first. Without a pitch it is a dash.
fn readout(frame: Option<&PitchFrame>, vibrato: Option<VibratoEstimate>, room: usize) -> String {
    let Some((frame, n)) = frame.and_then(|frame| Some((frame, note(frame)?))) else {
        return "—".to_owned();
    };
    // Rounded once, so that the note with its cents and the number agree.
    let hundredths = (n * 100.0).round() as i32;
    let nearest = (hundredths + 50).div_euclid(100);
    let short = format!(
        "{} {:+}¢ · {:.1} Hz",
        midi_to_name(nearest),
        hundredths - nearest * 100,
        frame.f0_hz
    );
    let n = f64::from(hundredths) / 100.0;
    let confidence = format!("conf {:.2}", frame.confidence);
    let plain = format!("{short} · n = {n:.2} · {confidence}");
    let full = format!("{short} · n = 69 + 12·log₂(f/440) = {n:.2} · {confidence}");

    let candidates = match vibrato {
        None => vec![full, plain, short],
        Some(VibratoEstimate {
            rate_hz: rate,
            depth_cents: depth,
            ..
        }) => {
            let vibrato = format!("vibrato {rate:.1} Hz ±{depth:.0}¢");
            let formula = format!("{vibrato} · f(t) = f₀ + Δf·sin(2π·{rate:.1}t)");
            vec![
                format!("{full} · {formula}"),
                format!("{plain} · {formula}"),
                format!("{full} · {vibrato}"),
                format!("{plain} · {vibrato}"),
                format!("{short} · {vibrato}"),
            ]
        }
    };
    let fits = |text: &&String| text.chars().count() <= room;
    let chosen = candidates.iter().find(fits).or(candidates.last());
    chosen.cloned().unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use mg_analysis::pitch::PitchConfig;
    use mg_core::testsignal::{HarmonicTone, Vibrato, sine, white_noise};
    use mg_core::{ChordSegment, SAMPLE_RATE, cents_between, midi_to_hz};
    use mg_project::{Cache, FakeSeparator, Request, StemSource};
    use mg_tui::ColorDepth;
    use proptest::prelude::*;
    use ratatui::backend::TestBackend;

    use super::super::overlays::tests::{Picture, THEME, finished, row};
    use super::super::{Lane, Scale, Zoom};
    use super::*;
    use crate::lanes;

    /// The hop of the pitch tracker.
    const PITCH_HOP_S: Seconds = 512.0 / SAMPLE_RATE as f64;

    /// A song with one lane that has these samples, without beats.
    fn song(id: StemId, samples: Vec<f32>, channels: u16) -> Picture {
        let audio = Arc::new(AudioBuffer::new(SAMPLE_RATE, channels, samples));
        let mut picture = Picture::new(Zoom::Phrase, audio.duration(), &[]);
        picture.beats = None;
        picture.lanes = vec![Lane::new(LaneData::new(id, audio, 0.0))];
        picture
    }

    /// Tracks the pitch of the only lane.
    fn tracked(mut picture: Picture) -> Picture {
        let lane = &mut picture.lanes[0].data;
        let config = PitchConfig::for_range(70.0, 1_100.0);
        lane.pitch = Some(pitch::track(&lane.audio.to_mono(), SAMPLE_RATE, &config));
        picture
    }

    /// A contour with this pitch at each time. Zero is no pitch.
    fn contour(duration: Seconds, f0: impl Fn(Seconds) -> f32) -> PitchTrack {
        let frames = (0..(duration / PITCH_HOP_S).ceil() as usize).map(|i| {
            let f0_hz = f0(i as f64 * PITCH_HOP_S);
            PitchFrame {
                f0_hz,
                confidence: if f0_hz > 0.0 { 0.9 } else { -0.0 },
            }
        });
        PitchTrack {
            hop_s: PITCH_HOP_S,
            frames: frames.collect(),
        }
    }

    /// A3 for two seconds and then C4 for two seconds.
    fn two_notes() -> Picture {
        a3_and_then(261.63)
    }

    /// A3 for two seconds and then this pitch for two seconds.
    fn a3_and_then(f0: f64) -> Picture {
        let tone = |f0| HarmonicTone::new(f0, &[0.4, 0.2, 0.1]).render(2.0);
        let samples = [tone(220.0), tone(f0)].concat();
        tracked(song(StemId::Vocals, samples, 1))
    }

    fn is_dots(symbol: &str) -> bool {
        symbol.starts_with(|c| ('\u{2801}'..='\u{28ff}').contains(&c))
    }

    /// The rows of a plot column in which the contour is.
    fn contour_rows(buffer: &Buffer, column: u16) -> Vec<u16> {
        (2..buffer.area.height)
            .filter(|&y| {
                let cell = &buffer[(column + 1, y)];
                is_dots(cell.symbol()) && cell.fg == THEME.contour
            })
            .collect()
    }

    fn brightness(color: Color) -> u32 {
        match color {
            Color::Rgb(r, g, b) => [r, g, b].into_iter().map(u32::from).sum(),
            other => panic!("{other:?}"),
        }
    }

    /// The readout in the title row.
    fn title(buffer: &Buffer) -> String {
        row(buffer, 1).trim().to_owned()
    }

    #[test]
    fn two_notes_are_in_their_rows() {
        let mut picture = two_notes();
        picture.cursor = 1.0;
        let notes = Notes::of(&picture.lanes[0].data);
        let columns = 120;
        let height = 2 + notes.count() as u16;
        let buffer = finished(&picture, columns, height);
        let lines: Vec<_> = (0..height)
            .map(|y| buffer[(0, y)].symbol().to_owned() + &row(&buffer, y))
            .collect();
        insta::assert_snapshot!("two_notes", TestBackend::with_lines(lines));

        // One row for each semitone.
        let row_of = |note: u8| height - 1 - u16::from(note - notes.lowest);
        // 0.05 s a column, and the song starts in column 20.
        for (column, note) in [(30, 57), (50, 57), (70, 60), (90, 60)] {
            assert_eq!(contour_rows(&buffer, column), [row_of(note)], "{column}");
            // It lies on the brightest row.
            let brightest = (2..height).max_by_key(|&y| brightness(buffer[(column + 1, y)].bg));
            assert_eq!(brightest, Some(row_of(note)), "{column}");
        }
        assert!(
            title(&buffer).contains("  A3 +0¢ · 220.0 Hz · n = 69 + 12·log₂(f/440) = 57.00 · ")
        );
        assert!(row(&buffer, row_of(60)).starts_with("C4"));
        // Nothing but the names outside the song.
        for y in 2..height {
            assert_eq!(
                row(&buffer, y)
                    .chars()
                    .skip(2)
                    .take(18)
                    .collect::<String>()
                    .trim(),
                ""
            );
            assert_eq!(buffer[(20, y)].bg, Color::Reset);
        }

        picture.cursor = 3.0;
        assert!(title(&finished(&picture, columns, height)).contains("  C4 +0¢ · 261.6 Hz"));
    }

    #[test]
    fn the_brighter_pixel_is_behind_the_contour() {
        let mut picture = a3_and_then(329.63);
        picture.cursor = 1.0;
        let notes = Notes::of(&picture.lanes[0].data);
        // Two semitones in each cell. A3 and E4 are seven apart, so one of them is an
        // upper pixel and the other a lower one.
        assert_eq!(notes.count() % 2, 0);
        let height = 2 + notes.count() as u16 / 2;
        let with_contour = finished(&picture, 120, height);
        // The same without the contour around the two columns, to see both pixels.
        // 0.05 s a column, and the song starts in column 20.
        let columns = [(50, 1.5), (90, 3.5)];
        let mut picture = a3_and_then(329.63);
        picture.cursor = 1.0;
        let track = picture.lanes[0].data.pitch.as_mut().unwrap();
        for (i, frame) in track.frames.iter_mut().enumerate() {
            let t = i as f64 * track.hop_s;
            if columns.iter().any(|(_, middle)| (t - middle).abs() < 0.2) {
                frame.f0_hz = 0.0;
            }
        }
        assert_eq!(Notes::of(&picture.lanes[0].data), notes);
        let without = finished(&picture, 120, height);

        let upper_is_brighter = columns.map(|(column, _)| {
            let rows = contour_rows(&with_contour, column);
            assert_eq!(rows.len(), 1, "{column}");
            let pixels = &without[(column + 1, rows[0])];
            assert_eq!(pixels.symbol(), "▀", "{column}");
            let (upper, lower) = (brightness(pixels.fg), brightness(pixels.bg));
            assert_ne!(upper, lower, "{column}");
            let brighter = if upper > lower { pixels.fg } else { pixels.bg };
            assert_eq!(with_contour[(column + 1, rows[0])].bg, brighter, "{column}");
            upper > lower
        });
        assert_ne!(upper_is_brighter[0], upper_is_brighter[1]);
    }

    #[test]
    fn a_pitch_that_is_missing_is_a_gap_and_a_dash() {
        let mut samples = sine(220.0, 0.4, 6.0);
        samples[88_200..176_400].fill(0.0);
        let mut picture = tracked(song(StemId::Vocals, samples, 1));
        picture.cursor = 3.0;
        // 0.05 s a column; the window starts at 1 s and the gap at column 20.
        let buffer = finished(&picture, 120, 20);
        assert_eq!(title(&buffer), "Vocals".to_owned() + &" ".repeat(112) + "—");
        for column in 0..100 {
            let voiced = contour_rows(&buffer, column).len() == 1;
            match column {
                0..19 | 62..100 => assert!(voiced, "{column}"),
                22..58 => assert!(!voiced, "{column}"),
                _ => {}
            }
        }
        // After the end there is no pitch either.
        picture.cursor = 6.0;
        assert!(title(&finished(&picture, 120, 20)).ends_with(" —"));
    }

    #[test]
    fn unsure_frames_count_as_unvoiced() {
        let mut picture = two_notes();
        picture.cursor = 1.0;
        for (confidence, shown) in [(0.5, true), (0.49, false)] {
            let track = picture.lanes[0].data.pitch.as_mut().unwrap();
            track
                .frames
                .iter_mut()
                .for_each(|f| f.confidence = confidence);
            let buffer = finished(&picture, 120, 20);
            assert_eq!(contour_rows(&buffer, 50).len(), usize::from(shown));
            assert_eq!(title(&buffer).ends_with(" conf 0.50"), shown);
            assert_eq!(title(&buffer).ends_with(" —"), !shown);
        }
    }

    #[test]
    fn vibrato_is_reported_where_it_is() {
        let steady = HarmonicTone::new(440.0, &[0.4, 0.2]);
        let moving = HarmonicTone {
            vibrato: Some(Vibrato {
                rate_hz: 5.8,
                depth_cents: 35.0,
            }),
            ..steady.clone()
        };
        // The second note lies across the end of the first tile, at 2.97 s.
        let samples = [steady.render(2.0), moving.render(2.0)].concat();
        let mut picture = tracked(song(StemId::Vocals, samples, 1));
        for (cursor, vibrato) in [
            (1.0, false),
            (2.5, true),
            (2.95, true),
            (3.0, true),
            (3.5, true),
        ] {
            picture.cursor = cursor;
            let title = title(&finished(&picture, 200, 20));
            assert_eq!(title.contains("vibrato"), vibrato, "{cursor}: {title}");
            if vibrato {
                let (_, text) = title.split_once(" · vibrato ").unwrap();
                let (rate, text) = text.split_once(" Hz ±").unwrap();
                let (depth, formula) = text.split_once("¢ · ").unwrap();
                assert!((rate.parse::<f64>().unwrap() - 5.8).abs() < 0.3, "{title}");
                assert!(
                    (depth.parse::<f64>().unwrap() - 35.0).abs() < 5.0,
                    "{title}"
                );
                assert_eq!(formula, format!("f(t) = f₀ + Δf·sin(2π·{rate}t)"));
            }
        }
    }

    #[test]
    fn tiles_have_the_vibrato_of_the_whole_contour() {
        let f0 = |t: Seconds| 220.0 * (0.03 * (std::f64::consts::TAU * 6.0 * t).sin()).exp2();
        let track = contour(10.0, |t| if t % 4.0 < 3.0 { f0(t) as f32 } else { 0.0 });
        let whole = pitch::vibrato(&track);
        let length = TILE_FRAMES as f64 * HOP as f64 / f64::from(SAMPLE_RATE);
        let parts: Vec<_> = (0..4)
            .flat_map(|i| vibrato(&track, f64::from(i) * length, f64::from(i + 1) * length))
            .collect();
        assert!(whole.len() > 400);
        assert_eq!(whole.len(), parts.len());
        for (a, b) in whole.iter().zip(&parts) {
            assert!((a.t - b.t).abs() < 1e-9);
            assert_eq!((a.rate_hz, a.depth_cents), (b.rate_hz, b.depth_cents));
        }
    }

    #[test]
    fn tiles_join_without_a_seam() {
        let samples = white_noise(3, 0.5, 8.0);
        let config = SemitoneConfig {
            midi_lo: 28,
            midi_hi: 90,
        };
        let notes = Notes {
            lowest: 28,
            highest: 90,
        };
        let whole = semitone::compute(&samples, SAMPLE_RATE, &config);
        let audio = AudioBuffer::new(SAMPLE_RATE, 1, samples);
        let parts: Vec<f32> = (0..4)
            .flat_map(|i| levels(&audio, notes, i * TILE_FRAMES..(i + 1) * TILE_FRAMES))
            .collect();
        // Every bit is the same.
        assert!(whole.data == parts);
        assert!(levels(&audio, notes, 900..1_028).is_empty());
    }

    #[test]
    fn channels_are_added_by_their_power() {
        let notes = Notes {
            lowest: 60,
            highest: 80,
        };
        let tone = sine(440.0, 0.5, 1.0);
        let level = |right: f32| {
            let samples = tone.iter().flat_map(|&x| [x, x * right]).collect();
            let audio = AudioBuffer::new(SAMPLE_RATE, 2, samples);
            levels(&audio, notes, 20..21)[9]
        };
        assert!((level(1.0) - -6.02).abs() < 0.1, "{}", level(1.0));
        assert_eq!(level(-1.0), level(1.0));
        assert!((level(0.0) - level(1.0) + 3.01).abs() < 0.01);
    }

    #[test]
    fn rows_fit_the_notes_of_the_lane() {
        let notes = |id, track| {
            let mut picture = song(id, vec![0.0; 100], 1);
            picture.lanes[0].data.pitch = track;
            let notes = Notes::of(&picture.lanes[0].data);
            (notes.lowest, notes.highest)
        };
        let hz = |note: f32| midi_to_hz(note);
        // A scale of two octaves; a few frames far away do not count.
        let scale = contour(10.0, |t| match t {
            t if t < 0.2 => hz(30.0),
            t if t > 9.8 => hz(100.0),
            t => hz(50.0 + ((t - 0.2) / 9.6 * 25.0).floor() as f32),
        });
        let (lowest, highest) = notes(StemId::Vocals, Some(scale));
        assert!((47..=48).contains(&lowest), "{lowest}");
        assert!((76..=77).contains(&highest), "{highest}");
        // One note has an octave around it.
        assert_eq!(
            notes(StemId::Bass, Some(contour(1.0, |_| hz(40.0)))),
            (34, 46)
        );
        assert_eq!(notes(StemId::Bass, Some(contour(1.0, |_| hz(2.0)))).0, 12);
        assert_eq!(
            notes(StemId::Bass, Some(contour(1.0, |_| hz(126.0)))).1,
            127
        );
        // Without a pitch, the usual notes of the instrument.
        for (id, expected) in [
            (StemId::Bass, ("E1", "G3")),
            (StemId::Vocals, ("E2", "C6")),
            (StemId::Guitar, ("E2", "E6")),
            (StemId::Other, ("C2", "C6")),
            (StemId::Piano, ("C2", "C6")),
        ] {
            for track in [None, Some(contour(1.0, |_| 0.0))] {
                let (lowest, highest) = notes(id, track);
                let names = [lowest, highest].map(|note| midi_to_name(i32::from(note)));
                assert_eq!((names[0].as_str(), names[1].as_str()), expected);
            }
        }
    }

    #[test]
    fn a_lane_without_a_contour_has_the_spectrogram_only() {
        let mut picture = song(StemId::Other, sine(440.0, 0.5, 6.0), 1);
        picture.cursor = 3.0;
        let buffer = finished(&picture, 120, 20);
        assert_eq!(title(&buffer), "Other");
        for y in 2..20 {
            for column in 2..100 {
                let cell = &buffer[(column + 1, y)];
                assert_ne!(cell.bg, Color::Reset);
                assert_eq!(cell.symbol(), "▀", "{column} {y}");
            }
        }
        for name in ["C2", "C3", "C4", "C5", "C6"] {
            let shown = (2..20)
                .filter(|&y| row(&buffer, y).starts_with(name))
                .count();
            assert_eq!(shown, 1, "{name}");
        }
    }

    #[test]
    fn the_envelope_fills_in_for_tiles_that_are_not_finished() {
        let mut picture = two_notes();
        picture.cursor = 2.0;
        // Nothing can be finished at the first look.
        let first = picture.draw(120, 20);
        let has_background = |buffer: &Buffer, column: u16| {
            (2..20).all(|y| buffer[(column + 1, y)].bg != Color::Reset)
        };
        let dots = |buffer: &Buffer, column: u16| {
            (2..20).any(|y| is_dots(buffer[(column + 1, y)].symbol()))
        };
        for column in 5..75 {
            assert!(column == 40 || !has_background(&first, column), "{column}");
            assert!(dots(&first, column), "{column}");
            assert_eq!(contour_rows(&first, column), [0; 0]);
        }
        let last = finished(&picture, 120, 20);
        assert!((0..80).all(|column| has_background(&last, column)));
    }

    /// Of two tiles only the first is there: the other half stays an envelope.
    #[test]
    fn each_part_changes_on_its_own() {
        let mut picture = two_notes();
        picture.cursor = 2.0;
        let data = &picture.lanes[0].data;
        let hop_s = hop_s(&data.audio);
        let notes = Notes::of(data);
        let tile = Tile::compute(&data.audio, None, notes, 0.0, 128.0 * hop_s);
        let tiles = InView {
            tiles: vec![(0.0, Some(Arc::new(tile))), (128.0 * hop_s, None)],
            hop_s,
        };
        let ctx = picture.ctx(120);
        let plot = Rect::new(0, 0, 120, 10);
        let mut terminal = ratatui::Terminal::new(TestBackend::new(120, 10)).unwrap();
        let columns = Columns::new(&ctx);
        terminal
            .draw(|frame| render_spectrogram(frame, plot, &ctx, data, notes, &tiles, &columns))
            .unwrap();
        let buffer = terminal.backend().buffer();
        // The tile ends at 2.97 s, and the window starts at 0 s.
        for column in 0..80 {
            assert_eq!(
                buffer[(column, 5)].bg != Color::Reset,
                column < 59,
                "{column}"
            );
        }
    }

    #[test]
    fn scrolling_in_finished_tiles_computes_nothing() {
        let mut picture = song(StemId::Other, white_noise(1, 0.5, 30.0), 1);
        picture.cursor = 12.0;
        finished(&picture, 120, 10);
        // The tiles of 9 to 18 s and the two after them. Any other one would be
        // pending right after the picture that asks for it.
        for step in 0..100 {
            picture.cursor = 11.0 + f64::from(step) * 0.02;
            for phrase in [1, 2, 3] {
                picture.scale.phrase = phrase;
                picture.draw(120, 10);
                assert!(picture.lanes[0].is_idle(), "{} {phrase}", picture.cursor);
            }
        }
        picture.cursor = 25.0;
        picture.draw(120, 10);
        assert!(!picture.lanes[0].is_idle());
    }

    #[test]
    fn the_readout_is_shortened_to_the_room() {
        let frame = PitchFrame {
            f0_hz: 443.06,
            confidence: 0.93,
        };
        let vibrato = VibratoEstimate {
            t: 0.0,
            rate_hz: 5.8,
            depth_cents: 35.2,
        };
        let full = "A4 +12¢ · 443.1 Hz · n = 69 + 12·log₂(f/440) = 69.12 · conf 0.93";
        let plain = "A4 +12¢ · 443.1 Hz · n = 69.12 · conf 0.93";
        let short = "A4 +12¢ · 443.1 Hz";
        let shown = "vibrato 5.8 Hz ±35¢";
        let formula = "vibrato 5.8 Hz ±35¢ · f(t) = f₀ + Δf·sin(2π·5.8t)";
        let steady = [full, plain, short].map(str::to_owned);
        let moving = [
            format!("{full} · {formula}"),
            format!("{plain} · {formula}"),
            format!("{full} · {shown}"),
            format!("{plain} · {shown}"),
            format!("{short} · {shown}"),
        ];
        for (vibrato, texts) in [(None, &steady[..]), (Some(vibrato), &moving)] {
            for (i, text) in texts.iter().enumerate() {
                let width = text.chars().count();
                assert_eq!(&readout(Some(&frame), vibrato, width), text);
                let next = texts.get(i + 1).unwrap_or(text);
                assert_eq!(&readout(Some(&frame), vibrato, width - 1), next);
            }
        }
        assert_eq!(readout(None, Some(vibrato), 99), "—");
    }

    /// The smallest terminal has 99 columns for the plots.
    #[test]
    fn the_readout_fits_next_to_badges_and_a_chord() {
        let f0 = |t: Seconds| 440.0 * (0.03 * (std::f64::consts::TAU * 6.0 * t).sin()).exp2();
        let mut picture = song(StemId::Guitar, sine(440.0, 0.5, 6.0), 1);
        picture.cursor = 3.0;
        let lane = &mut picture.lanes[0].data;
        lane.pitch = Some(contour(6.0, |t| f0(t) as f32));
        lane.chords = Some(vec![ChordSegment {
            start: 0.0,
            end: 6.0,
            label: "A#m".into(),
            confidence: 0.4,
        }]);
        let buffer = finished(&picture, 99, 6);
        let title = title(&buffer);
        assert!(title.starts_with("Guitar"), "{title}");
        assert!(title.contains("  A#m · confidence 0.40 · A4 "), "{title}");
        assert!(title.contains(" · vibrato 6.0 Hz ±"), "{title}");
        assert!(title.ends_with('¢'), "{title}");
        // Room for two badges and a gap.
        let free = title.chars().filter(|&c| c == ' ').count() - title.split_whitespace().count();
        assert!(free + 1 >= " [M] [S]  ".len(), "{title}");
    }

    #[test]
    fn faint_lanes_stay_dark() {
        assert_eq!(level_range(1.0), (-60.0, 0.0));
        assert!((level_range(0.1).1 - -20.0).abs() < 1e-4);
        for peak in [0.0, 1e-6] {
            assert_eq!(level_range(peak), (-120.0, -60.0));
        }
    }

    proptest! {
        #[test]
        fn a_note_is_in_the_pixel_of_its_contour(
            lowest in 12u8..60, span in 12u8..60, pixels in 1usize..80,
        ) {
            let notes = Notes { lowest, highest: lowest + span };
            let rows = notes.in_pixels(pixels);
            prop_assert_eq!(rows.len(), pixels);
            for index in 0..notes.count() {
                let pixel = notes.height(index, pixels) as usize;
                // Rounding can put a note between two pixels into either.
                let near = [pixel, (notes.height(index, pixels) - 1e-9) as usize];
                prop_assert!(near.iter().any(|&p| rows[p].contains(&index)), "{}", index);
            }
            prop_assert!(rows.iter().all(|r| !r.is_empty() && r.end <= notes.count()));
        }

        #[test]
        fn the_number_and_the_note_agree_with_the_pitch(f0_hz in 20.0f32..5_000.0) {
            let frame = PitchFrame { f0_hz, confidence: 0.9 };
            let text = readout(Some(&frame), None, 200);
            let number = text.split(" = ").last().unwrap().split(' ').next().unwrap();
            prop_assert!((number.parse::<f64>().unwrap() - f64::from(hz_to_midi(f0_hz))).abs() < 0.005_01);
            let (name, rest) = text.split_once(' ').unwrap();
            let cents: i32 = rest.split_once('¢').unwrap().0.parse().unwrap();
            prop_assert!((-50..=50).contains(&cents));
            let nearest = number.parse::<f64>().unwrap() - f64::from(cents) / 100.0;
            prop_assert!((nearest - nearest.round()).abs() < 1e-6, "{}", text);
            prop_assert_eq!(name, midi_to_name(nearest.round() as i32));
            prop_assert!((cents_between(midi_to_hz(nearest as f32), f0_hz) - cents as f32).abs() < 0.6);
        }
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(48))]
        #[test]
        fn one_column_further_on_the_plot_is_the_same_but_moved(
            position in 0.0f64..6.0,
            phrase in 0usize..7,
            columns in 30u16..200,
            seed in any::<u64>(),
        ) {
            let mut picture = song(StemId::Bass, white_noise(seed, 0.5, 5.0), 1);
            // A pitch that wanders and often stops.
            let random = white_noise(!seed, 1.0, 0.01);
            picture.lanes[0].data.pitch = Some(contour(5.0, |t| {
                match random[(t * 20.0) as usize] {
                    x if x < -0.4 => 0.0,
                    x => 200.0 + 100.0 * x + 20.0 * (t * 9.0).sin() as f32,
                }
            }));
            picture.scale.phrase = phrase;
            picture.cursor = position;
            let now = finished(&picture, columns, 16);
            let (t0, t1) = picture.ctx(columns).window;
            picture.cursor += (t1 - t0) / f64::from(columns);
            let next = finished(&picture, columns, 16);
            let cursor = columns / 3;
            // The names of the notes cover two columns.
            for y in 2..16 {
                for x in 2..columns - 1 {
                    if x != cursor && x + 1 != cursor {
                        let (old, new) = (&now[(x + 2, y)], &next[(x + 1, y)]);
                        prop_assert_eq!(old, new, "{} {}", x, y);
                    }
                }
            }
        }

        #[test]
        fn anything_can_be_drawn(
            position in 0.0f64..4.0,
            duration in prop_oneof![Just(0.0), 0.0f64..4.0],
            missing in 0.0f64..2.0,
            phrase in 0usize..7,
            columns in 0u16..130,
            height in 0u16..30,
            f0 in prop::collection::vec(prop_oneof![
                Just(0.0f32), Just(f32::NAN), Just(f32::INFINITY), Just(-1.0), 1.0f32..20_000.0,
            ], 0..400),
            confidence in prop_oneof![Just(f32::NAN), 0.0f32..1.0],
            hop_s in prop_oneof![Just(0.0), Just(f64::NAN), Just(PITCH_HOP_S), -1.0f64..1.0],
            channels in 1u16..3,
        ) {
            let samples = white_noise(1, 0.5, duration * f64::from(channels));
            let mut picture = song(StemId::Bass, samples, channels);
            // The stem can be shorter than the song.
            picture.duration += missing;
            picture.cursor = position;
            picture.scale.phrase = phrase;
            let frames = f0.into_iter().map(|f0_hz| PitchFrame { f0_hz, confidence }).collect();
            picture.lanes[0].data.pitch = Some(PitchTrack { hop_s, frames });
            let buffer = finished(&picture, columns, height);
            // All of the song has a colour, also where a stem has ended.
            for x in picture.ctx(columns).song_columns {
                prop_assert!((2..height).all(|y| buffer[(x + 1, y)].bg != Color::Reset));
            }
        }
    }

    #[test]
    fn the_last_column_does_not_wait_for_the_next_one() {
        // A leap from the last visible value to the next one.
        let mut picture = song(StemId::Vocals, sine(220.0, 0.5, 6.0), 1);
        picture.lanes[0].data.pitch = Some(contour(6.0, |t| if t < 4.0 { 220.0 } else { 262.0 }));
        // The window ends at 4 s, and the line up to the next note is there already.
        let buffer = finished(&picture, 60, 20);
        assert_eq!(picture.ctx(60).window, (-2.0, 4.0));
        assert!(contour_rows(&buffer, 59).len() > 2);
        assert_eq!(contour_rows(&buffer, 58).len(), 1);
    }

    #[test]
    #[ignore = "performance; run in release"]
    fn a_scrolling_frame_with_contours_takes_under_8_ms() {
        let ids = [
            StemId::Vocals,
            StemId::Guitar,
            StemId::Bass,
            StemId::Other,
            StemId::Piano,
        ];
        for phrase in [0, 3, 6] {
            let mut picture = Picture::new(Zoom::Phrase, 600.0, &[]);
            let noise = white_noise(1, 0.5, 600.0);
            let audio = Arc::new(AudioBuffer::new(SAMPLE_RATE, 1, noise));
            picture.lanes = ids
                .iter()
                .map(|&id| Lane::new(LaneData::new(id, audio.clone(), 0.0)))
                .collect();
            for lane in &mut picture.lanes {
                let f0 = |t: f64| 150.0 + 50.0 * (t * 7.0).sin() as f32;
                lane.data.pitch = Some(contour(600.0, f0));
            }
            picture.scale.phrase = phrase;
            // Tiles are being computed while these pictures are drawn.
            let frames = 200;
            let mut times = Vec::new();
            let start = Instant::now();
            for frame in 0..frames {
                picture.cursor = 100.0 + f64::from(frame) / 30.0;
                let start = Instant::now();
                let mut buffer = picture.draw(199, 48);
                ColorDepth::Indexed.quantize(&mut buffer);
                times.push(start.elapsed());
            }
            let per_frame = start.elapsed() / frames;
            let first = times.remove(0);
            let slowest = times.iter().max().unwrap();
            println!(
                "{phrase}: {per_frame:?} per frame, first {first:?}, others at most {slowest:?}"
            );
            assert!(per_frame.as_micros() < 8_000, "{per_frame:?} per frame");
        }
    }

    /// The first minute of each recording, with the band filters in place of the
    /// model.
    #[test]
    #[ignore = "needs MUSICGRAPH_ASSETS"]
    fn real_recordings_have_a_pitch_view_everywhere() {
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
                beats: None,
                lanes: lanes
                    .into_iter()
                    .filter(|lane| lane.id != StemId::Drums)
                    .map(Lane::new)
                    .collect(),
            };
            for x in white_noise(1, 0.5, 0.001).into_iter().take(10) {
                picture.cursor = f64::from(x + 0.5) * picture.duration;
                let buffer = finished(&picture, 159, 44);
                let song = picture.ctx(159).song_columns;
                assert!(!song.is_empty());
                let mut colors = std::collections::HashSet::new();
                for (y, x) in (1..44).flat_map(|y| song.clone().map(move |x| (y, x))) {
                    if buffer[(0, y)].symbol() == "▌" {
                        colors.insert(buffer[(x + 1, y)].bg);
                    }
                }
                assert!(colors.len() > 50, "{}: {}", path.display(), picture.cursor);
            }
        }
    }
}
