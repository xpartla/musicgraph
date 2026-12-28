//! The playback cursor, drawn over other widgets.

use mg_core::Seconds;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Color;
use ratatui::widgets::Widget;

use crate::axis::TimeAxis;
use crate::theme::{Theme, blend};

/// How far colours move towards the cursor colour.
const STRENGTH: f32 = 0.5;

/// A vertical line at a time position.
///
/// It only changes colours, so the symbols below stay readable: backgrounds
/// are lightened, and so are the pixels of half-block graphics. Draw it last.
/// Nothing is drawn when the time is out of view.
#[derive(Debug, Clone, Copy)]
pub struct CursorOverlay {
    axis: TimeAxis,
    t: Seconds,
    color: Color,
}

impl CursorOverlay {
    /// A cursor at time `t`.
    pub fn new(axis: TimeAxis, t: Seconds, theme: &Theme) -> Self {
        Self {
            axis,
            t,
            color: theme.cursor,
        }
    }
}

impl Widget for CursorOverlay {
    fn render(self, area: Rect, buf: &mut Buffer) {
        let area = area.intersection(buf.area);
        let Some(column) = self.axis.column(self.t, area.width) else {
            return;
        };
        for y in area.top()..area.bottom() {
            let cell = &mut buf[(area.x + column, y)];
            if matches!(cell.symbol(), "▀" | "▄" | "█") {
                cell.set_fg(blend(cell.fg, self.color, STRENGTH));
            }
            cell.set_bg(blend(cell.bg, self.color, STRENGTH));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::heatmap::HeatmapWidget;

    const GREY: Color = Color::Rgb(128, 128, 128);

    fn cursor(t: Seconds) -> CursorOverlay {
        CursorOverlay::new(TimeAxis::new(0.0, 4.0), t, &Theme::default())
    }

    #[test]
    fn marks_one_column_from_top_to_bottom() {
        let mut buf = Buffer::empty(Rect::new(0, 0, 6, 4));
        cursor(2.0).render(Rect::new(1, 1, 4, 2), &mut buf);
        let marked: Vec<_> = buf
            .area
            .positions()
            .filter(|&p| buf[p].bg != Color::Reset)
            .map(|p| (p.x, p.y))
            .collect();
        assert_eq!(marked, [(3, 1), (3, 2)]);
        assert_eq!(buf[(3, 1)].bg, GREY);
    }

    #[test]
    fn out_of_view_draws_nothing() {
        for t in [-0.1, 4.1, f64::NAN] {
            let mut buf = Buffer::empty(Rect::new(0, 0, 4, 1));
            cursor(t).render(buf.area, &mut buf);
            assert_eq!(buf, Buffer::empty(buf.area));
        }
    }

    #[test]
    fn text_keeps_its_colour() {
        let mut buf = Buffer::with_lines(["abcd"]);
        buf[(1, 0)].set_fg(Color::Rgb(9, 8, 7));
        cursor(1.0).render(buf.area, &mut buf);
        assert_eq!(buf[(1, 0)].symbol(), "b");
        assert_eq!(buf[(1, 0)].fg, Color::Rgb(9, 8, 7));
        assert_eq!(buf[(1, 0)].bg, GREY);
    }

    #[test]
    fn heatmap_symbols_survive_and_both_pixels_lighten() {
        let values: Vec<f32> = (0..32).map(|i| i as f32 / 31.0).collect();
        let mut before = Buffer::empty(Rect::new(0, 0, 8, 2));
        HeatmapWidget::new(&values, 4, (0.0, 1.0)).render(before.area, &mut before);
        let mut after = before.clone();
        cursor(1.5).render(after.area, &mut after);
        let white = Theme::default().cursor;
        for position in before.area.positions() {
            let (old, new) = (&before[position], &after[position]);
            assert_eq!(new.symbol(), "▀");
            if position.x == 3 {
                assert_eq!(new.fg, blend(old.fg, white, 0.5));
                assert_eq!(new.bg, blend(old.bg, white, 0.5));
            } else {
                assert_eq!(new, old);
            }
        }
    }
}
