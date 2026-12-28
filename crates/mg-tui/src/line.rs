//! Polyline with gaps.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Color;
use ratatui::widgets::Widget;

use crate::marker::{Canvas, Marker};
use crate::theme::blend;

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
        if !usable || width == 0 || height == 0 {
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
        let mut previous: Option<(usize, f64)> = None;
        for (i, &value) in values.iter().enumerate() {
            if !value.is_finite() {
                previous = None;
                continue;
            }
            let (x, value) = ((2 * i + 1) * width / (2 * values.len()), f64::from(value));
            let y = row(value);
            match previous {
                Some((from, start)) if from < x => {
                    // Each column reaches up to, but not into, the row where
                    // the next one starts, which keeps the line one dot thick.
                    let at = |column: usize| {
                        let part = (column - from) as f64 / (x - from) as f64;
                        row(start + (value - start) * part)
                    };
                    for column in from..x {
                        let (here, next) = (at(column), at(column + 1));
                        canvas.vertical(column, here, next - (next - here).signum());
                    }
                    canvas.vertical(x, y, y);
                }
                Some((_, start)) => canvas.vertical(x, row(start), y),
                None => canvas.vertical(x, y, y),
            }
            previous = Some((x, value));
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
