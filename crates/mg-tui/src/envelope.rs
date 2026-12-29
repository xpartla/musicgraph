//! Mirrored min/max waveform envelope.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Color;
use ratatui::widgets::Widget;

use crate::axis::source_range;
use crate::marker::{Canvas, Marker};
use crate::theme::blend;

/// How much of their colour the peaks keep behind a body.
const PEAK_STRENGTH: f32 = 0.45;

/// Waveform envelope around a centre line: maxima above it, minima below.
///
/// Silence is drawn as a thin centre line, and columns without a number as
/// gaps. Any number of columns works; two per cell give full Braille detail.
///
/// With a [`body`](Self::body) the average loudness stands in front of the peaks.
#[derive(Debug, Clone, Copy)]
pub struct EnvelopeWidget<'a> {
    columns: &'a [(f32, f32)],
    body: Option<&'a [f32]>,
    color: Color,
    full_scale: f32,
    marker: Marker,
}

impl<'a> EnvelopeWidget<'a> {
    /// Draws `(min, max)` pairs, spread evenly over the width.
    pub fn new(columns: &'a [(f32, f32)], color: Color) -> Self {
        Self {
            columns,
            body: None,
            color,
            full_scale: 1.0,
            marker: Marker::default(),
        }
    }

    /// Adds a solid body of this height, for the average loudness (RMS), in front
    /// of the peaks, which are then drawn fainter. The values are spread over the
    /// same width as the peaks and need not be as many.
    ///
    /// The body reaches equally far up and down from the centre and is rounded to
    /// the nearest dot, so silence has none. It is not cut off where a lopsided
    /// wave has lower peaks on one side, because its height is what counts. A cell
    /// that holds the edge of the body and peaks has the colour of the body.
    #[must_use]
    pub fn body(mut self, rms: &'a [f32]) -> Self {
        self.body = Some(rms);
        self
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
        let Some(rms) = self.body else {
            return canvas.draw(self.color, buf);
        };
        canvas.draw(blend(Color::Reset, self.color, PEAK_STRENGTH), buf);

        let mut canvas = Canvas::new(self.marker, area.intersection(buf.area));
        // The centre lies between two rows of dots, since a cell has an even number.
        let centre = (height / 2) as i64;
        for x in 0..width {
            let values = &rms[source_range(x, width, rms.len())];
            let squares = values.iter().map(|&x| f64::from(x).powi(2)).sum::<f64>();
            let level = (squares / values.len() as f64).sqrt() / f64::from(self.full_scale);
            // Not a number, and with it a gap, for no or unusable values.
            let dots = (level.clamp(0.0, 1.0) * (height as f64 - 1.0) / 2.0).round();
            if self.full_scale > 0.0 && dots >= 1.0 {
                let dots = dots as i64;
                canvas.vertical(x, centre - dots, centre + dots - 1);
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

    /// The symbols and colours of a widget one cell wide, from the top.
    fn cells(widget: EnvelopeWidget<'_>, height: u16) -> Vec<(String, Color)> {
        let mut buf = Buffer::empty(Rect::new(0, 0, 1, height));
        widget.render(buf.area, &mut buf);
        let cells = buf.content.iter();
        cells.map(|c| (c.symbol().to_owned(), c.fg)).collect()
    }

    #[test]
    fn the_body_stands_in_front_of_fainter_peaks() {
        let peaks = [(-1.0, 1.0)];
        // 16 dots; the outer ones are 7.5 from the centre, so 0.4 reaches 3 up.
        let widget = EnvelopeWidget::new(&peaks, Color::Rgb(200, 100, 0));
        let (solid, faint) = (Color::Rgb(200, 100, 0), Color::Rgb(90, 45, 0));
        let expected = [faint, solid, solid, faint].map(|color| ("⣿".to_owned(), color));
        assert_eq!(cells(widget.body(&[0.4]), 4), expected);
        // Without a body the peaks have the full colour.
        assert!(cells(widget, 4).iter().all(|(_, color)| *color == solid));
        // An empty or silent body still leaves the peaks fainter.
        for rms in [&[][..], &[0.0], &[f32::NAN]] {
            let drawn = cells(widget.body(rms), 4);
            assert!(drawn.iter().all(|(s, color)| s == "⣿" && *color == faint));
        }
    }

    #[test]
    fn the_body_is_symmetric_and_rounded_to_the_nearest_dot() {
        let gap = [(f32::NAN, f32::NAN)];
        let body = |rms: &[f32], scale| {
            let widget = EnvelopeWidget::new(&gap, Color::Red).full_scale(scale);
            rows(widget.body(rms), 1, 2).concat()
        };
        // Eight dots; the outer ones are 3.5 from the centre.
        for (rms, shown) in [
            (0.0, "  "),
            (0.14, "  "),
            (0.15, "⣀⠉"),
            (0.42, "⣀⠉"),
            (0.43, "⣤⠛"),
            (0.7, "⣤⠛"),
            (0.72, "⣶⠿"),
            (1.0, "⣿⣿"),
            (7.0, "⣿⣿"),
            (f32::NAN, "  "),
        ] {
            assert_eq!(body(&[rms], 1.0), shown, "{rms}");
            assert_eq!(body(&[rms / 2.0], 0.5), shown, "{rms} at half scale");
        }
        for scale in [0.0, -1.0, f32::NAN] {
            assert_eq!(body(&[0.5], scale), "  ");
        }
        // Several values per dot column count by their energy: 0.5 and 0.1 give
        // 0.36, which is one dot, and not two as the larger one would.
        assert_eq!(body(&[0.5, 0.1, 0.0, 0.0], 1.0), "⡀⠁");
    }

    #[test]
    fn half_blocks_are_available() {
        let widget = EnvelopeWidget::new(&[(0.0, 1.0)], Color::Red).marker(Marker::HalfBlock);
        assert_eq!(rows(widget, 1, 2), ["▀", "▀"]);
    }
}
