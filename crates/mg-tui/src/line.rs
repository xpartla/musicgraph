//! Polyline with gaps.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Color;
use ratatui::widgets::Widget;

use crate::marker::{Canvas, Marker};
use crate::theme::blend;

/// The values in one column of dots.
struct Column {
    x: usize,
    /// Index of the first value in a later column.
    end: usize,
    low: f64,
    high: f64,
    last: f64,
}

/// A curve through evenly spaced values.
///
/// Value `i` of `n` sits in the middle of the `i`-th of `n` equal parts of the
/// width, so a curve lines up with a heatmap or a [`crate::TimeAxis`] over the
/// same time range. The vertical range fills the area the same way. A value
/// that is not finite breaks the line. Parts outside the range are not drawn.
#[derive(Debug, Clone, Copy)]
pub struct LineWidget<'a> {
    values: &'a [f32],
    secondary: &'a [f32],
    range: (f32, f32),
    color: Color,
    marker: Marker,
}

impl<'a> LineWidget<'a> {
    /// Draws `values`, with `range.0` at the bottom edge and `range.1` at the
    /// top edge.
    pub fn new(values: &'a [f32], range: (f32, f32), color: Color) -> Self {
        Self {
            values,
            secondary: &[],
            range,
            color,
            marker: Marker::default(),
        }
    }

    /// Adds a second curve behind the first, in a dimmer shade.
    #[must_use]
    pub fn secondary(mut self, values: &'a [f32]) -> Self {
        self.secondary = values;
        self
    }

    /// Chooses the symbols.
    #[must_use]
    pub fn marker(mut self, marker: Marker) -> Self {
        self.marker = marker;
        self
    }

    fn draw(&self, values: &[f32], color: Color, area: Rect, buf: &mut Buffer) {
        let mut canvas = Canvas::new(self.marker, area);
        let (width, height) = canvas.size();
        let (low, high) = (f64::from(self.range.0), f64::from(self.range.1));
        let usable = high > low; // false for NaN
        if !usable {
            return;
        }
        // Dot row, not limited to the canvas.
        let row = |value: f64| {
            let y = (high - value) / (high - low) * height as f64;
            if y == height as f64 {
                height as i64 - 1 // the bottom edge belongs to the last row
            } else {
                y.floor().clamp(-1e9, 1e9) as i64 // differences must not overflow
            }
        };
        // There can be many values in a column of dots. One line from the lowest to the
        // highest of them has the same dots as lines from each to the next.
        let mut column: Option<Column> = None;
        for (i, &value) in values.iter().enumerate() {
            if !value.is_finite() {
                if let Some(done) = column.take() {
                    canvas.vertical(done.x, row(done.high), row(done.low));
                }
                continue;
            }
            let value = f64::from(value);
            if let Some(column) = column.as_mut().filter(|column| i < column.end) {
                column.low = column.low.min(value);
                column.high = column.high.max(value);
                column.last = value;
                continue;
            }
            let x = (2 * i + 1) * width / (2 * values.len());
            if let Some(done) = column {
                canvas.vertical(done.x, row(done.high), row(done.low));
                // Each column reaches up to, but not into, the row where the next one
                // starts, which keeps the line one dot thick.
                let (from, start) = (done.x, done.last);
                let at = |column: usize| {
                    let part = (column - from) as f64 / (x - from) as f64;
                    row(start + (value - start) * part)
                };
                for column in from..x {
                    let (here, next) = (at(column), at(column + 1));
                    canvas.vertical(column, here, next - (next - here).signum());
                }
            }
            column = Some(Column {
                x,
                // The first value with (2 * i + 1) * width >= (x + 1) * 2 * n.
                end: (2 * (x + 1) * values.len()).div_ceil(width.max(1)) / 2,
                low: value,
                high: value,
                last: value,
            });
        }
        if let Some(done) = column {
            canvas.vertical(done.x, row(done.high), row(done.low));
        }
        canvas.draw(color, buf);
    }
}

impl Widget for LineWidget<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        let area = area.intersection(buf.area);
        let dimmer = blend(self.color, Color::Rgb(0, 0, 0), 0.5);
        self.draw(self.secondary, dimmer, area, buf);
        self.draw(self.values, self.color, area, buf);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RED: Color = Color::Rgb(200, 0, 0);

    fn draw(widget: LineWidget<'_>, width: u16, height: u16) -> (Vec<String>, Buffer) {
        let mut buf = Buffer::empty(Rect::new(0, 0, width, height));
        widget.render(buf.area, &mut buf);
        let rows = buf
            .content
            .chunks(usize::from(width))
            .map(|row| row.iter().map(|cell| cell.symbol()).collect())
            .collect();
        (rows, buf)
    }

    fn rows(values: &[f32], range: (f32, f32), width: u16, height: u16) -> Vec<String> {
        draw(LineWidget::new(values, range, RED), width, height).0
    }

    #[test]
    fn range_fills_the_height() {
        assert_eq!(rows(&[1.0; 4], (0.0, 1.0), 2, 1), ["⠉⠉"]);
        assert_eq!(rows(&[0.0; 4], (0.0, 1.0), 2, 1), ["⣀⣀"]);
        assert_eq!(rows(&[0.6; 4], (0.0, 1.0), 2, 1), ["⠒⠒"]);
        assert_eq!(rows(&[-3.0; 2], (-5.0, 3.0), 1, 2), [" ", "⠤"]);
    }

    #[test]
    fn a_diagonal_is_one_dot_thick() {
        assert_eq!(rows(&[0.9, 0.6, 0.4, 0.1], (0.0, 1.0), 2, 1), ["⠑⢄"]);
    }

    #[test]
    fn distant_points_are_joined() {
        // Dot columns 1 and 3 hold the points; column 2 is interpolated.
        assert_eq!(rows(&[0.9, 0.1], (0.0, 1.0), 2, 1), ["⠘⢄"]);
        assert_eq!(rows(&[0.1, 0.9], (0.0, 1.0), 2, 1), ["⢀⠎"]);
        // Two points in one column.
        assert_eq!(rows(&[0.9, 0.4, 0.4, 0.4], (0.0, 1.0), 1, 1), ["⠧"]);
    }

    #[test]
    fn nan_breaks_the_line() {
        let nan = f32::NAN;
        assert_eq!(
            rows(&[0.9, 0.9, nan, nan, 0.1, 0.1], (0.0, 1.0), 3, 1),
            ["⠉ ⣀"]
        );
        // A single voiced value is still visible.
        assert_eq!(rows(&[nan, 0.9, nan, nan], (0.0, 1.0), 2, 1), ["⠈ "]);
        assert_eq!(rows(&[nan, f32::INFINITY], (0.0, 1.0), 1, 1), [" "]);
    }

    #[test]
    fn values_outside_the_range_are_not_drawn() {
        assert_eq!(rows(&[1.5, 1.5, -0.5, -0.5], (0.0, 1.0), 2, 1), ["⢸ "]);
        assert_eq!(rows(&[f32::MAX, f32::MAX], (0.0, 1.0), 1, 1), [" "]);
    }

    #[test]
    fn unusable_ranges_draw_nothing() {
        for range in [(1.0, 1.0), (1.0, 0.0), (f32::NAN, 1.0)] {
            assert_eq!(rows(&[0.5, 1.0], range, 1, 1), [" "]);
        }
    }

    /// A line from each value to the next, dot by dot.
    #[test]
    fn many_values_in_a_column_give_the_same_dots() {
        for (n, columns) in [
            (1, 3),
            (5, 3),
            (12, 3),
            (13, 3),
            (100, 7),
            (999, 7),
            (50, 40),
        ] {
            let wave = |i: usize| (i as f32 * 0.7).sin() + 0.4 * (i as f32 * 2.9).cos();
            let values: Vec<f32> = (0..n)
                .map(|i| if i % 37 == 20 { f32::NAN } else { wave(i) })
                .collect();
            let area = Rect::new(0, 0, columns, 5);
            let mut expected = Canvas::new(Marker::default(), area);
            let (width, height) = expected.size();
            let row = |y: f32| ((1.0 - f64::from(y)) / 2.0 * height as f64).floor() as i64;
            let x = |i: usize| (2 * i + 1) * width / (2 * n);
            for i in (0..n).filter(|&i| values[i].is_finite()) {
                expected.vertical(x(i), row(values[i]), row(values[i]));
                let Some(&next) = values.get(i + 1).filter(|y| y.is_finite()) else {
                    continue;
                };
                let (from, to) = (x(i), x(i + 1));
                if from == to {
                    expected.vertical(from, row(values[i]), row(next));
                }
                for column in from..to {
                    let [a, b] = [column, column + 1].map(|column| {
                        let part = (column - from) as f64 / (to - from) as f64;
                        let y = f64::from(values[i]) + f64::from(next - values[i]) * part;
                        row(y as f32)
                    });
                    expected.vertical(column, a, b - (b - a).signum());
                }
            }
            let mut buffer = Buffer::empty(area);
            expected.draw(RED, &mut buffer);
            let widget = LineWidget::new(&values, (-1.0, 1.0), RED);
            assert_eq!(draw(widget, columns, 5).1, buffer, "{n} values");
        }
    }

    #[test]
    fn second_curve_is_dimmer_and_behind() {
        let widget = LineWidget::new(&[0.9, 0.9, f32::NAN, f32::NAN], (0.0, 1.0), RED);
        let (rows, buf) = draw(widget.secondary(&[0.1; 4]), 2, 1);
        assert_eq!(rows, ["⣉⣀"]);
        assert_eq!(buf[(0, 0)].fg, RED);
        assert_eq!(buf[(1, 0)].fg, Color::Rgb(100, 0, 0));
    }

    #[test]
    fn half_blocks_are_available() {
        let widget = LineWidget::new(&[0.9], (0.0, 1.0), RED).marker(Marker::HalfBlock);
        assert_eq!(draw(widget, 1, 1).0, ["▀"]);
    }
}
