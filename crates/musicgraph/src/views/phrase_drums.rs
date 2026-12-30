//! Phrase zoom for the drums lane: one row of dots for each drum (step 17).

use mg_analysis::beat::subdivision_deviation;
use mg_core::{BeatGrid, DrumEvent, DrumKind, Seconds};
use mg_tui::{EventLaneWidget, EventRow, Theme, TimeAxis};
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier};

use super::{Caption, TOLERANCE, ViewCtx, overlays, render_envelope};
use crate::lanes::LaneData;

/// The rows from top to bottom. The last ones are left out if there is no room.
const KINDS: [DrumKind; 4] = [
    DrumKind::Kick,
    DrumKind::Snare,
    DrumKind::HiHat,
    DrumKind::Other,
];

/// The symbol of a hit, which is that of [`EventLaneWidget`].
pub(super) const DOT: &str = "●";

/// Columns between two grid lines, at least.
const LINE_COLUMNS: f64 = 3.0;

/// A hit is compared with the nearest sixteenth note.
const PARTS_OF_A_BEAT: u32 = 4;

/// Columns that the names of the rows cover, blanks after them included.
const NAME_COLUMNS: u16 = 8;

fn name(kind: DrumKind) -> &'static str {
    match kind {
        DrumKind::Kick => "Kick",
        DrumKind::Snare => "Snare",
        DrumKind::HiHat => "Hi-hat",
        DrumKind::Other => "Other",
    }
}

/// The colour of a drum, at both zoom levels.
pub(super) fn color(theme: &Theme, kind: DrumKind) -> Color {
    match kind {
        DrumKind::Kick => theme.drums,
        DrumKind::Snare => theme.vocals,
        DrumKind::HiHat => theme.other,
        DrumKind::Other => theme.dim,
    }
}

/// Draws the drums lane at Phrase zoom. Without an analysis it is an envelope.
pub(super) fn render_lane(
    frame: &mut Frame<'_>,
    plot: Rect,
    ctx: &ViewCtx<'_>,
    lane: &LaneData,
) -> Caption {
    let Some(hits) = &lane.drums else {
        render_envelope(frame, plot, ctx, lane);
        return Caption::default();
    };
    // Times in columns, each in the middle of its column, so that rounding in the
    // widget cannot move them.
    let axis = TimeAxis::new(0.0, f64::from(ctx.columns));
    let place = |t| overlays::column(ctx, t).map(|column| f64::from(column) + 0.5);
    let events = KINDS.map(|kind| -> Vec<(Seconds, f32)> {
        let of_kind = || hits.iter().filter(move |hit| hit.kind == kind);
        // Hi-hats are far weaker than kicks, so each row has its own scale.
        let strongest = of_kind().map(|hit| hit.strength).fold(0.0, f32::max);
        of_kind()
            .filter_map(|hit| Some((place(hit.t)?, hit.strength / strongest)))
            .collect()
    });
    let rows: Vec<_> = KINDS
        .iter()
        .zip(&events)
        .map(|(&kind, events)| EventRow {
            name: "",
            color: color(ctx.theme, kind),
            events,
        })
        .collect();
    let lines = overlays::grid(ctx).map_or_else(Vec::new, |grid| lines(ctx, grid));
    let lines: Vec<_> = lines.into_iter().filter_map(place).collect();
    let widget = EventLaneWidget::new(&rows, axis, ctx.theme)
        .grid(&lines)
        .label_width(0);
    frame.render_widget(widget, plot);
    highlight(frame, plot, ctx);
    render_names(frame, plot, ctx);
    Caption {
        readout: readout(ctx, hits),
        ..Caption::default()
    }
}

/// Writes the name of each row over its left end, in the colour of its dots.
fn render_names(frame: &mut Frame<'_>, plot: Rect, ctx: &ViewCtx<'_>) {
    let width = usize::from(NAME_COLUMNS) - 1;
    let area = Rect {
        width: plot.width.min(NAME_COLUMNS),
        ..plot
    };
    for shown in KINDS {
        let theme = Theme {
            text: color(ctx.theme, shown),
            ..*ctx.theme
        };
        let names = KINDS.map(|kind| match kind == shown {
            true => format!("{:width$}", name(kind)),
            false => String::new(),
        });
        let rows = names.each_ref().map(|name| EventRow {
            name,
            color: theme.text,
            events: &[],
        });
        let names = EventLaneWidget::new(&rows, ctx.axis(), &theme).label_width(NAME_COLUMNS);
        frame.render_widget(names, area);
    }
}

/// The times of the grid lines: beats, and between them eighths or sixteenths if
/// there is room. They depend only on the length of the window.
fn lines(ctx: &ViewCtx<'_>, grid: &BeatGrid) -> Vec<Seconds> {
    let beat = overlays::beat_columns(ctx, grid);
    let fits = |parts: &u32| beat / f64::from(*parts) >= LINE_COLUMNS;
    let Some(parts) = [4, 2, 1].into_iter().find(fits) else {
        return Vec::new();
    };
    let distance = (LINE_COLUMNS - TOLERANCE) * overlays::column_length(ctx);
    let mut lines: Vec<Seconds> = Vec::new();
    for (index, &beat) in grid.beats.iter().enumerate() {
        // Beats can be closer together than the tempo says.
        if lines.last().is_some_and(|last| beat - last < distance) {
            continue;
        }
        lines.push(beat);
        let Some(next) = grid.beats.get(index + 1) else {
            break;
        };
        let part = (next - beat) / f64::from(parts);
        if part >= distance {
            lines.extend((1..parts).map(|i| beat + f64::from(i) * part));
        }
    }
    lines
}

/// Makes the hits in the column of the cursor stand out.
pub(super) fn highlight(frame: &mut Frame<'_>, area: Rect, ctx: &ViewCtx<'_>) {
    let Some(column) = ctx.cursor_column() else {
        return;
    };
    for y in area.top()..area.bottom() {
        let cell = &mut frame.buffer_mut()[(area.x + column, y)];
        if cell.symbol() == DOT {
            cell.set_fg(ctx.theme.cursor);
            cell.modifier |= Modifier::BOLD;
        }
    }
}

/// The last hit before the cursor: which drums, how far from the grid, and how
/// strong. Empty before the first one.
pub(super) fn readout(ctx: &ViewCtx<'_>, hits: &[DrumEvent]) -> String {
    let past = hits.iter().map(|hit| hit.t).filter(|&t| t <= ctx.cursor);
    let Some(last) = past.max_by(f64::total_cmp) else {
        return String::new();
    };
    // Drums that are hit together have exactly the same time.
    let together = || hits.iter().filter(|hit| hit.t == last);
    let names: Vec<_> = KINDS
        .into_iter()
        .filter(|&kind| together().any(|hit| hit.kind == kind))
        .map(|kind| name(kind).to_lowercase())
        .collect();
    let strength = together().map(|hit| hit.strength).fold(0.0, f32::max);
    let deviation = overlays::grid(ctx)
        .and_then(|grid| subdivision_deviation(grid, last, PARTS_OF_A_BEAT))
        .filter(|deviation| deviation.is_finite())
        .map_or_else(String::new, |deviation| {
            format!(" · {}", format_deviation(deviation))
        });
    format!("{}{deviation} · strength {strength:.1}", names.join(" + "))
}

fn format_deviation(deviation: Seconds) -> String {
    match (deviation * 1_000.0).round() as i64 {
        0 => "on the grid".to_owned(),
        ms if ms > 0 => format!("+{ms} ms late"),
        ms => format!("{ms} ms early"),
    }
}

#[cfg(test)]
mod tests {
    use mg_core::StemId;
    use ratatui::backend::TestBackend;

    use super::super::Zoom;
    use super::super::overlays::tests::{Picture, THEME, columns_of, hit, regular, row};
    use super::*;

    /// Eight seconds of drums at 120 beats per minute.
    fn drums(hits: Vec<DrumEvent>) -> Picture {
        let mut picture = Picture::new(Zoom::Phrase, 8.0, &[StemId::Drums]);
        picture.lanes[0].data.drums = Some(hits);
        picture
    }

    /// 60 columns of 0.1 s. The plot has rows 3 to 10, and the drums rows 4, 6, 8
    /// and 10.
    const SIZE: (u16, u16) = (60, 11);

    fn draw(picture: &Picture) -> ratatui::buffer::Buffer {
        picture.draw(SIZE.0, SIZE.1)
    }

    fn title(picture: &Picture) -> String {
        row(&draw(picture), 2).trim().to_owned()
    }

    #[test]
    fn hits_are_in_the_row_of_their_drum_and_the_column_of_their_time() {
        let mut hits = Vec::new();
        for beat in 0..16 {
            let t = f64::from(beat) * 0.5;
            let kind = [DrumKind::Kick, DrumKind::Snare][beat as usize % 2];
            hits.push(hit(t, kind, 0.8));
            hits.push(hit(t, DrumKind::HiHat, 0.1));
            hits.push(hit(t + 0.25, DrumKind::HiHat, 0.1));
        }
        hits.push(hit(2.35, DrumKind::Other, 0.4));
        let mut picture = drums(hits);
        picture.cursor = 2.3;
        // The window starts at 0.3 s.
        let buffer = draw(&picture);
        let screen: Vec<_> = (0..SIZE.1)
            .map(|y| buffer[(0, y)].symbol().to_owned() + &row(&buffer, y))
            .collect();
        insta::assert_snapshot!("drum_rows", TestBackend::with_lines(screen));
        assert_eq!(columns_of(&buffer, 4, "●"), [7, 17, 27, 37, 47, 57]);
        assert_eq!(columns_of(&buffer, 6, "●"), [12, 22, 32, 42, 52]);
        // The snare at 0.5 s, in column 2, and the hats before 1 s are under the names.
        assert_eq!(columns_of(&buffer, 8, "●")[..5], [7, 9, 12, 14, 17]);
        assert_eq!(columns_of(&buffer, 10, "●"), [20]);
        // The names have the colours of the dots.
        for (y, name, kind) in [
            (4, "Kick   ", DrumKind::Kick),
            (6, "Snare  ", DrumKind::Snare),
            (8, "Hi-hat ", DrumKind::HiHat),
            (10, "Other  ", DrumKind::Other),
        ] {
            assert!(row(&buffer, y).starts_with(name), "{}", row(&buffer, y));
            assert_eq!(buffer[(1, y)].fg, color(&THEME, kind));
        }
        // The strongest of each row has its full colour, however weak it is.
        assert_eq!(buffer[(10, 8)].fg, color(&THEME, DrumKind::HiHat));
        // At the cursor a hit stands out.
        assert_eq!(buffer[(21, 10)].fg, THEME.cursor);
        assert!(buffer[(21, 10)].modifier.contains(Modifier::BOLD));
        assert!(!buffer[(8, 4)].modifier.contains(Modifier::BOLD));
    }

    #[test]
    fn grid_lines_are_as_fine_as_there_is_room() {
        // Six seconds at 120 beats per minute, so twelve beats.
        let mut picture = drums(Vec::new());
        let starts = |picture: &Picture, columns| {
            let ctx = picture.ctx(columns);
            let lines = lines(&ctx, picture.beats.as_ref().unwrap());
            [lines.len() as f64, lines.get(1).copied().unwrap_or(0.0)]
        };
        assert_eq!(starts(&picture, 144), [61.0, 0.125]);
        assert_eq!(starts(&picture, 143), [31.0, 0.25]);
        assert_eq!(starts(&picture, 72), [31.0, 0.25]);
        assert_eq!(starts(&picture, 71), [16.0, 0.5]);
        assert_eq!(starts(&picture, 36), [16.0, 0.5]);
        assert_eq!(starts(&picture, 35), [0.0, 0.0]);

        // Drawn: beats every 5 columns, and every fourth is a bar.
        let buffer = draw(&picture);
        assert_eq!(
            columns_of(&buffer, 3, "│"),
            [20, 25, 30, 35, 40, 45, 50, 55]
        );
        assert_eq!(buffer[(26, 3)].fg, THEME.grid);
        assert_ne!(buffer[(21, 3)].fg, THEME.grid);
        assert_ne!(buffer[(41, 3)].fg, THEME.grid);
        picture.beats = None;
        assert_eq!(columns_of(&draw(&picture), 3, "│"), [0; 0]);
    }

    #[test]
    fn uneven_beats_keep_their_lines_apart() {
        let mut picture = drums(Vec::new());
        let beats = vec![0.0, 0.5, 0.7, 1.2, 1.55, 2.0];
        picture.beats.as_mut().unwrap().beats = beats;
        // Columns of 0.1 s, then of 0.05 s with room for eighths.
        let at = |columns| -> Vec<f64> {
            let lines = lines(&picture.ctx(columns), picture.beats.as_ref().unwrap());
            lines
                .iter()
                .map(|t| (t * 1_000.0).round() / 1_000.0)
                .collect()
        };
        assert_eq!(at(60), [0.0, 0.5, 1.2, 1.55, 2.0]);
        let fine = [0.0, 0.25, 0.5, 0.7, 0.95, 1.2, 1.375, 1.55, 1.775, 2.0];
        assert_eq!(at(120), fine);
    }

    #[test]
    fn the_readout_tells_late_from_early() {
        for (t, text) in [
            (2.02, "snare · +20 ms late · strength 0.8"),
            (1.98, "snare · -20 ms early · strength 0.8"),
            (2.0, "snare · on the grid · strength 0.8"),
            // Close to an eighth and to a sixteenth.
            (2.264, "snare · +14 ms late · strength 0.8"),
            (2.115, "snare · -10 ms early · strength 0.8"),
        ] {
            let mut picture = drums(vec![
                hit(0.0, DrumKind::Kick, 1.0),
                hit(t, DrumKind::Snare, 0.8),
                hit(4.0, DrumKind::Kick, 1.0),
            ]);
            for zoom in [Zoom::Phrase, Zoom::Song] {
                picture.scale.zoom = zoom;
                picture.cursor = 2.5;
                let title = title(&picture);
                assert!(title.ends_with(&format!("  {text}")), "{title}");
            }
        }
    }

    #[test]
    fn the_readout_is_about_the_last_hit() {
        let mut picture = drums(vec![
            hit(1.0, DrumKind::HiHat, 0.1),
            hit(1.0, DrumKind::Kick, 0.9),
            hit(1.5, DrumKind::Other, 0.4),
        ]);
        for (cursor, text) in [
            (0.99, "Drums"),
            (1.0, "kick + hi-hat · on the grid · strength 0.9"),
            (1.6, "other · on the grid · strength 0.4"),
            (8.0, "other · on the grid · strength 0.4"),
        ] {
            picture.cursor = cursor;
            assert!(title(&picture).ends_with(text), "{}", title(&picture));
        }
        // One beat is no grid to compare with.
        picture.beats = Some(regular(120.0, 0.1));
        assert!(title(&picture).ends_with("  other · strength 0.4"));
    }

    #[test]
    fn without_an_analysis_the_envelope_is_shown() {
        let mut picture = drums(Vec::new());
        assert!(!row(&draw(&picture), 7).contains('⠒'));
        assert!(row(&draw(&picture), 4).starts_with("Kick"));
        picture.lanes[0].data.drums = None;
        let buffer = draw(&picture);
        assert_eq!(title(&picture), "Drums");
        assert!((3..11).all(|y| !row(&buffer, y).contains("Kick")));
        // The line that stands for silence.
        assert_ne!(buffer[(30, 6)].symbol(), " ");
    }
}
