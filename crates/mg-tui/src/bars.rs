//! Labelled vertical bars.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Style};
use ratatui::widgets::Widget;

use crate::text::width;
use crate::theme::Theme;

/// Columns per bar, including the gap, when there is plenty of room.
const WIDEST: usize = 8;
const EIGHTHS: [&str; 9] = [" ", "▁", "▂", "▃", "▄", "▅", "▆", "▇", "█"];

/// Vertical bars, each with a label below it.
///
/// A label is left out when it is wider than its bar, and the label row when
/// the area is only one row high. Bars that do not fit the width are left out
/// from the end.
#[derive(Debug, Clone, Copy)]
pub struct BarsWidget<'a> {
    bars: &'a [(&'a str, f32)],
    range: (f32, f32),
    color: Color,
    label_color: Color,
}

impl<'a> BarsWidget<'a> {
    /// Draws one bar per label and value. A value of `range.0` gives an empty
    /// bar and `range.1` a full one.
    pub fn new(bars: &'a [(&'a str, f32)], range: (f32, f32), color: Color, theme: &Theme) -> Self {
        Self {
            bars,
            range,
            color,
            label_color: theme.dim,
        }
    }
}

impl Widget for BarsWidget<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        let area = area.intersection(buf.area);
        if area.is_empty() || self.bars.is_empty() {
            return;
        }
        let slot = (usize::from(area.width) / self.bars.len()).clamp(1, WIDEST);
        let bar_width = if slot > 1 { slot - 1 } else { 1 };
        let rows = if area.height > 1 {
            area.height - 1
        } else {
            area.height
        };
        let (low, high) = self.range;
        for (left, &(label, value)) in (area.left()..area.right()).step_by(slot).zip(self.bars) {
            let level = ((value - low) / (high - low)).clamp(0.0, 1.0);
            // NaN becomes zero.
            let filled = (level * f32::from(rows) * 8.0).round() as usize;
            for row in 0..rows {
                let eighths = filled.saturating_sub(usize::from(row) * 8).min(8);
                if eighths == 0 {
                    break;
                }
                for x in left..left + bar_width as u16 {
                    buf[(x, area.y + rows - 1 - row)]
                        .set_symbol(EIGHTHS[eighths])
                        .set_fg(self.color);
                }
            }
            let label_width = width(label);
            if area.height > 1 && label_width <= bar_width {
                buf.set_stringn(
                    left + ((bar_width - label_width) / 2) as u16,
                    area.bottom() - 1,
                    label,
                    bar_width,
                    Style::new().fg(self.label_color),
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RED: Color = Color::Rgb(255, 0, 0);

    fn rows(bars: &[(&str, f32)], range: (f32, f32), width: u16, height: u16) -> Vec<String> {
        let mut buf = Buffer::empty(Rect::new(0, 0, width, height));
        BarsWidget::new(bars, range, RED, &Theme::default()).render(buf.area, &mut buf);
        buf.content
            .chunks(usize::from(width))
            .map(|row| row.iter().map(|cell| cell.symbol()).collect())
            .collect()
    }

    #[test]
    fn heights_follow_the_values() {
        let bars = [("a", 1.0), ("b", 0.5), ("c", 0.0), ("d", 0.3125)];
        assert_eq!(
            rows(&bars, (0.0, 1.0), 8, 3),
            ["█       ", "█ █   ▅ ", "a b c d "]
        );
    }

    #[test]
    fn range_can_be_decibels() {
        assert_eq!(rows(&[("a", -30.0)], (-60.0, 0.0), 2, 3)[..2], ["  ", "█ "]);
    }

    #[test]
    fn bars_grow_with_the_width_up_to_a_limit() {
        let bars = [("f₀", 1.0), ("2f₀", 1.0)];
        assert_eq!(rows(&bars, (0.0, 1.0), 8, 2), ["███ ███ ", "f₀  2f₀ "]);
        assert_eq!(
            rows(&bars, (0.0, 1.0), 20, 2),
            ["███████ ███████     ", "  f₀      2f₀       "]
        );
    }

    #[test]
    fn labels_and_bars_without_room_are_left_out() {
        let bars = [("a", 1.0), ("10", 1.0), ("c", 1.0)];
        assert_eq!(rows(&bars, (0.0, 1.0), 6, 2), ["█ █ █ ", "a   c "]);
        assert_eq!(rows(&bars, (0.0, 1.0), 2, 1), ["██"]);
    }

    #[test]
    fn strange_values_are_limited() {
        let bars = [("", f32::NAN), ("", 9.0), ("", -9.0), ("", f32::INFINITY)];
        assert_eq!(rows(&bars, (0.0, 1.0), 4, 1), [" █ █"]);
    }

    #[test]
    fn bars_and_labels_are_coloured() {
        let mut buf = Buffer::empty(Rect::new(0, 0, 1, 2));
        let theme = Theme::default();
        BarsWidget::new(&[("a", 1.0)], (0.0, 1.0), RED, &theme).render(buf.area, &mut buf);
        assert_eq!((buf[(0, 0)].fg, buf[(0, 1)].fg), (RED, theme.dim));
    }
}
