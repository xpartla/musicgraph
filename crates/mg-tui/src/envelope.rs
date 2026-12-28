//! Mirrored min/max waveform envelope.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Color;
use ratatui::widgets::Widget;

use crate::axis::source_range;
use crate::marker::{Canvas, Marker};

/// Waveform envelope around a centre line: maxima above it, minima below.
///
/// Silence is drawn as a thin centre line, and columns without a number as
/// gaps. Any number of columns works; two per cell give full Braille detail.
#[derive(Debug, Clone, Copy)]
pub struct EnvelopeWidget<'a> {
    columns: &'a [(f32, f32)],
    color: Color,
    full_scale: f32,
    marker: Marker,
}

impl<'a> EnvelopeWidget<'a> {
    /// Draws `(min, max)` pairs, spread evenly over the width.
    pub fn new(columns: &'a [(f32, f32)], color: Color) -> Self {
        Self {
            columns,
            color,
            full_scale: 1.0,
            marker: Marker::default(),
        }
    }

    /// Amplitude that reaches the top and bottom edge. The default is 1.
    /// Louder values are cut off at the edge.
    #[must_use]
    pub fn full_scale(mut self, amplitude: f32) -> Self {
        self.full_scale = amplitude;
        self
    }

    /// Chooses the symbols.
    #[must_use]
    pub fn marker(mut self, marker: Marker) -> Self {
        self.marker = marker;
        self
    }
}

impl Widget for EnvelopeWidget<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        let mut canvas = Canvas::new(self.marker, area.intersection(buf.area));
        let (width, height) = canvas.size();
        // From dot row 0 at +1 to the last dot row at -1.
        let row = |value: f32| {
            let level = f64::from((value / self.full_scale).clamp(-1.0, 1.0));
            (1.0 - level) / 2.0 * (height as f64 - 1.0)
        };
        for x in 0..width {
            let (low, high) = self.columns[source_range(x, width, self.columns.len())]
                .iter()
                .fold((f32::NAN, f32::NAN), |(low, high), &(a, b)| {
                    (low.min(a).min(b), high.max(a).max(b))
                });
            let (top, bottom) = (row(high), row(low));
            if self.full_scale > 0.0 && top.is_finite() && bottom.is_finite() {
                // Rounding outwards keeps silence symmetric about the centre.
                canvas.vertical(x, top.floor() as i64, bottom.ceil() as i64);
            }
        }
        canvas.draw(self.color, buf);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(widget: EnvelopeWidget<'_>, width: u16, height: u16) -> Vec<String> {
        let mut buf = Buffer::empty(Rect::new(0, 0, width, height));
        widget.render(buf.area, &mut buf);
        buf.content
            .chunks(usize::from(width))
            .map(|row| row.iter().map(|cell| cell.symbol()).collect())
            .collect()
    }

    #[test]
    fn full_scale_fills_the_height_and_silence_is_a_line() {
        let columns = [(-1.0, 1.0), (-1.0, 1.0), (0.0, 0.0), (0.0, 0.0)];
        let widget = EnvelopeWidget::new(&columns, Color::Red);
        assert_eq!(rows(widget, 2, 2), ["⣿⣀", "⣿⠉"]);
    }

    #[test]
    fn maxima_go_up_and_minima_down() {
        let up = [(0.0, 1.0)];
        assert_eq!(rows(EnvelopeWidget::new(&up, Color::Red), 1, 2), ["⣿", "⠉"]);
        let down = [(-1.0, 0.0)];
        assert_eq!(
            rows(EnvelopeWidget::new(&down, Color::Red), 1, 2),
            ["⣀", "⣿"]
        );
    }

    #[test]
    fn scale_enlarges_and_cuts_off() {
        let columns = [(-0.5, 0.5), (-9.0, f32::INFINITY)];
        let widget = EnvelopeWidget::new(&columns, Color::Red).full_scale(0.5);
        assert_eq!(rows(widget, 1, 1), ["⣿"]);
        for scale in [0.0, -1.0, f32::NAN] {
            assert_eq!(rows(widget.full_scale(scale), 1, 1), [" "]);
        }
    }

    #[test]
    fn many_columns_keep_the_extremes_and_nan_leaves_a_gap() {
        let nan = (f32::NAN, f32::NAN);
        let columns = [(0.0, 0.0), (-1.0, 1.0), nan, (0.0, 0.0), nan, nan];
        // Three source columns per dot column.
        let widget = EnvelopeWidget::new(&columns, Color::Red);
        assert_eq!(rows(widget, 1, 1), ["⡷"]);
        assert_eq!(rows(EnvelopeWidget::new(&[nan], Color::Red), 1, 1), [" "]);
    }

    #[test]
    fn half_blocks_are_available() {
        let widget = EnvelopeWidget::new(&[(0.0, 1.0)], Color::Red).marker(Marker::HalfBlock);
        assert_eq!(rows(widget, 1, 2), ["▀", "▀"]);
    }
}
