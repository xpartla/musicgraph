//! Time ruler with beat and bar ticks.

use mg_core::{BeatGrid, Seconds};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Style};
use ratatui::widgets::Widget;

use crate::axis::TimeAxis;
use crate::text::width;
use crate::theme::Theme;

/// Distances between time ticks, in seconds.
const STEPS: [Seconds; 22] = [
    0.001, 0.002, 0.005, 0.01, 0.02, 0.05, 0.1, 0.2, 0.5, 1.0, 2.0, 5.0, 10.0, 15.0, 30.0, 60.0,
    120.0, 300.0, 600.0, 900.0, 1800.0, 3600.0,
];
/// Empty columns between two labels.
const LABEL_GAP: usize = 2;

/// Time labels, and below them beat and bar ticks when a beat grid is given.
///
/// The first row holds the time labels, each starting with a tick at its exact
/// time. The second row holds the beats (`╵`) and the bars (`│` and the number
/// of the bar, counted from 1). When they are too close together, beats are
/// left out and only every second, fourth, ... bar is shown.
#[derive(Debug, Clone, Copy)]
pub struct TimeRuler<'a> {
    axis: TimeAxis,
    theme: Theme,
    beats: Option<&'a BeatGrid>,
}

impl<'a> TimeRuler<'a> {
    /// A ruler for a time range.
    pub fn new(axis: TimeAxis, theme: &Theme) -> Self {
        Self {
            axis,
            theme: *theme,
            beats: None,
        }
    }

    /// Adds beat and bar ticks in a second row.
    #[must_use]
    pub fn beats(mut self, grid: &'a BeatGrid) -> Self {
        self.beats = Some(grid);
        self
    }

    fn draw_times(&self, area: Rect, buf: &mut Buffer) {
        let span = self.axis.span();
        let longest = |step| {
            let [start, end] = [self.axis.t0, self.axis.t1].map(|t| width(&format_time(t, step)));
            start.max(end)
        };
        // The tick takes one more column than the label.
        let fits = |step: &Seconds| {
            step / span * f64::from(area.width) >= (longest(*step) + 1 + LABEL_GAP) as f64
        };
        let hours = std::iter::successors(Some(7200.0), |step| Some(step * 2.0));
        let Some(step) = STEPS.into_iter().chain(hours.take(64)).find(fits) else {
            return self.draw_label(self.axis.t0, STEPS[21], area, buf);
        };
        let first = (self.axis.t0 / step - 1e-6).ceil();
        for i in 0..=area.width {
            self.draw_label((first + f64::from(i)) * step, step, area, buf);
        }
    }

    /// Draws a tick and its label, or only the tick when the label is cut off
    /// by the right edge.
    fn draw_label(&self, t: Seconds, step: Seconds, area: Rect, buf: &mut Buffer) {
        // `max` moves a tick that rounding put just before the edge back in.
        let Some(column) = self.axis.column(t.max(self.axis.t0), area.width) else {
            return;
        };
        put_tick(
            "│",
            &format_time(t, step),
            self.theme.dim,
            column,
            area,
            buf,
        );
    }

    fn draw_beats(&self, grid: &BeatGrid, area: Rect, buf: &mut Buffer) {
        let column = |t: Seconds| self.axis.column(t, area.width);
        let beats: Vec<u16> = grid.beats.iter().filter_map(|&t| column(t)).collect();
        // Beats need an empty column between them.
        if beats.len() * 2 <= usize::from(area.width) {
            for &x in &beats {
                buf[(area.x + x, area.y)]
                    .set_symbol("╵")
                    .set_fg(self.theme.dim);
            }
        }
        let bars: Vec<(usize, u16)> = grid
            .downbeats
            .iter()
            .enumerate()
            .filter_map(|(i, &beat)| Some((i, column(*grid.beats.get(beat as usize)?)?)))
            .collect();
        let Some(&(last, _)) = bars.last() else {
            return;
        };
        let room = width(&(last + 1).to_string()) + 1 + LABEL_GAP;
        let mut stride = 1;
        while bars.len().div_ceil(stride) * room > usize::from(area.width) && stride < bars.len() {
            stride *= 2;
        }
        for (i, x) in bars.into_iter().filter(|(i, _)| i % stride == 0) {
            put_tick("│", &(i + 1).to_string(), self.theme.bar, x, area, buf);
        }
    }
}

/// Writes a tick at `column` and the label after it, if the label fits.
fn put_tick(tick: &str, label: &str, color: Color, column: u16, area: Rect, buf: &mut Buffer) {
    let style = Style::new().fg(color);
    let x = area.x + column;
    buf.set_stringn(x, area.y, tick, 1, style);
    let room = usize::from(area.right() - x - 1);
    if width(label) <= room {
        buf.set_stringn(x + 1, area.y, label, room, style);
    }
}

impl Widget for TimeRuler<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        let area = area.intersection(buf.area);
        // An axis without a span has no columns, so nothing is drawn for it.
        let mut rows = area.rows();
        if let Some(row) = rows.next() {
            self.draw_times(row, buf);
        }
        if let (Some(grid), Some(row)) = (self.beats, rows.next()) {
            self.draw_beats(grid, row, buf);
        }
    }
}

/// Minutes and seconds, with as many decimals as ticks `step` apart need.
fn format_time(t: Seconds, step: Seconds) -> String {
    let decimals = match step {
        s if s >= 1.0 => 0,
        s if s >= 0.1 => 1,
        s if s >= 0.01 => 2,
        _ => 3,
    };
    let units = 10u64.pow(decimals);
    let total = (t.abs() * units as f64).round() as u64;
    let sign = if t.is_sign_negative() && total > 0 {
        "-"
    } else {
        ""
    };
    let (seconds, fraction) = (total / units, total % units);
    let whole = format!("{sign}{}:{:02}", seconds / 60, seconds % 60);
    match decimals {
        0 => whole,
        _ => format!("{whole}.{fraction:0digits$}", digits = decimals as usize),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draw(ruler: TimeRuler<'_>, width: u16, height: u16) -> (Vec<String>, Buffer) {
        let mut buf = Buffer::empty(Rect::new(0, 0, width, height));
        ruler.render(buf.area, &mut buf);
        let rows = buf
            .content
            .chunks(usize::from(width))
            .map(|row| {
                let row: String = row.iter().map(|cell| cell.symbol()).collect();
                row.trim_end().to_owned()
            })
            .collect();
        (rows, buf)
    }

    fn ruler(t0: Seconds, t1: Seconds) -> TimeRuler<'static> {
        TimeRuler::new(TimeAxis::new(t0, t1), &Theme::default())
    }

    /// A grid of 4/4 bars at 120 beats per minute, from time zero.
    fn grid(beats: u32) -> BeatGrid {
        BeatGrid {
            bpm: 120.0,
            beats: (0..beats).map(|i| f64::from(i) * 0.5).collect(),
            downbeats: (0..beats).step_by(4).collect(),
            beats_per_bar: 4,
        }
    }

    #[test]
    fn times_are_formatted_for_their_step() {
        for (t, step, text) in [
            (0.0, 1.0, "0:00"),
            (65.4, 1.0, "1:05"),
            (59.96, 0.1, "1:00.0"),
            (462.25, 0.05, "7:42.25"),
            (0.0125, 0.001, "0:00.013"),
            (7200.0, 3600.0, "120:00"),
            (-2.0, 1.0, "-0:02"),
            (-0.001, 1.0, "0:00"),
        ] {
            assert_eq!(format_time(t, step), text);
        }
    }

    #[test]
    fn labels_stand_at_round_times() {
        assert_eq!(
            draw(ruler(0.0, 10.0), 40, 1).0,
            ["│0:00   │0:02   │0:04   │0:06   │0:08  │"]
        );
        assert_eq!(draw(ruler(3.0, 13.0), 20, 1).0, ["    │0:05     │0:10"]);
        assert_eq!(
            draw(ruler(1.0, 1.05), 30, 1).0,
            ["│0:01.00    │0:01.02    │"]
        );
    }

    #[test]
    fn labels_that_do_not_fit_are_left_out() {
        // The end of the range, 0:10, is in the last column.
        assert_eq!(draw(ruler(0.0, 10.0), 14, 1).0, ["│0:00  │0:05 │"]);
        assert_eq!(draw(ruler(0.0, 10.0), 4, 1).0, ["│"]);
        assert_eq!(draw(ruler(0.0, 10.0), 1, 1).0, ["│"]);
    }

    #[test]
    fn long_ranges_use_steps_of_hours() {
        assert_eq!(
            draw(ruler(0.0, 40_000.0), 30, 1).0,
            ["│0:00     │240:00    │480:00"]
        );
    }

    #[test]
    fn beats_and_bars_are_in_the_second_row() {
        let grid = grid(9);
        let (rows, buf) = draw(ruler(0.0, 4.0).beats(&grid), 40, 2);
        assert_eq!(rows[1], "│1   ╵    ╵    ╵    │2   ╵    ╵    ╵   │");
        let theme = Theme::default();
        assert_eq!((buf[(0, 1)].fg, buf[(5, 1)].fg), (theme.bar, theme.dim));
        assert_eq!(draw(ruler(0.0, 4.0).beats(&grid), 40, 1).0.len(), 1);
    }

    #[test]
    fn crowded_beats_and_bars_are_thinned_out() {
        let grid = grid(32);
        // Eight bars of four beats.
        let (rows, _) = draw(ruler(0.0, 16.0).beats(&grid), 32, 2);
        assert_eq!(rows[1], "│1  │2  │3  │4  │5  │6  │7  │8");
        let (rows, _) = draw(ruler(0.0, 16.0).beats(&grid), 31, 2);
        assert_eq!(rows[1], "│1     │3      │5      │7");
        let (rows, _) = draw(ruler(0.0, 16.0).beats(&grid), 64, 2);
        assert_eq!(rows[1].matches('╵').count(), 24);
        let (rows, _) = draw(ruler(0.0, 16.0).beats(&grid), 63, 2);
        assert_eq!(rows[1].matches('╵').count(), 0);
        let (rows, _) = draw(ruler(0.0, 16.0).beats(&grid), 3, 2);
        assert_eq!(rows[1], "│1");
    }

    #[test]
    fn room_for_bars_is_measured_on_the_longest_number() {
        // Ten bars. The number 10 needs a column more than the others.
        let grid = grid(40);
        let (rows, _) = draw(ruler(0.0, 20.0).beats(&grid), 50, 2);
        assert_eq!(rows[1], "│1   │2   │3   │4   │5   │6   │7   │8   │9   │10");
        let (rows, _) = draw(ruler(0.0, 20.0).beats(&grid), 49, 2);
        assert_eq!(rows[1], "│1       │3        │5        │7        │9");
    }

    #[test]
    fn a_single_bar_in_view_is_always_shown() {
        // Only bar 6, at 10 s, and less room than a bar normally gets.
        let grid = grid(24);
        let (rows, _) = draw(ruler(9.9, 10.4).beats(&grid), 3, 2);
        assert_eq!(rows[1], "│6");
    }

    #[test]
    fn inconsistent_grids_are_tolerated() {
        let broken = BeatGrid {
            downbeats: vec![7, 0],
            ..grid(2)
        };
        assert_eq!(draw(ruler(0.0, 1.0).beats(&broken), 10, 2).0[1], "│2   ╵");
        let empty = BeatGrid::default();
        assert_eq!(draw(ruler(0.0, 1.0).beats(&empty), 10, 2).0[1], "");
        for (t0, t1) in [
            (1.0, 1.0),
            (2.0, 1.0),
            (f64::NAN, 1.0),
            (0.0, f64::INFINITY),
        ] {
            let ruler = ruler(t0, t1);
            assert_eq!(draw(ruler.beats(&grid(9)), 10, 2).0, ["", ""]);
        }
    }
}
