//! Rows of time-stamped dots.

use mg_core::Seconds;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Style};
use ratatui::widgets::Widget;

use crate::axis::TimeAxis;
use crate::text::{truncate, width};
use crate::theme::{Theme, blend};

/// Brightness of the weakest event; the strongest has 1.
const FAINTEST: f32 = 0.3;

/// One named row of an [`EventLaneWidget`].
#[derive(Debug, Clone, Copy)]
pub struct EventRow<'a> {
    /// Name, shown to the left of the plot.
    pub name: &'a str,
    /// Colour of the strongest events.
    pub color: Color,
    /// Time and strength (0 to 1) of each event, in any order.
    pub events: &'a [(Seconds, f32)],
}

/// Rows of dots at the times of events, brighter for stronger ones.
///
/// When events share a column the strongest is shown. Rows that do not fit the
/// height are left out from the end.
#[derive(Debug, Clone, Copy)]
pub struct EventLaneWidget<'a> {
    rows: &'a [EventRow<'a>],
    axis: TimeAxis,
    theme: Theme,
    grid: &'a [Seconds],
    label_width: Option<u16>,
}

impl<'a> EventLaneWidget<'a> {
    /// Draws `rows` from top to bottom.
    pub fn new(rows: &'a [EventRow<'a>], axis: TimeAxis, theme: &Theme) -> Self {
        Self {
            rows,
            axis,
            theme: *theme,
            grid: &[],
            label_width: None,
        }
    }

    /// Draws a vertical line at each of these times.
    #[must_use]
    pub fn grid(mut self, times: &'a [Seconds]) -> Self {
        self.grid = times;
        self
    }

    /// Sets the width of the name column, which otherwise fits the longest
    /// name plus a space. Zero leaves the names out, so that the plot covers
    /// the same columns as other lanes.
    #[must_use]
    pub fn label_width(mut self, columns: u16) -> Self {
        self.label_width = Some(columns);
        self
    }

    /// The part of `area` that the time axis covers. Use it to place a
    /// [`crate::CursorOverlay`] or a [`crate::TimeRuler`].
    pub fn plot_area(&self, area: Rect) -> Rect {
        let longest = || self.rows.iter().map(|row| width(row.name) + 1).max();
        let labels = self
            .label_width
            .unwrap_or_else(|| longest().unwrap_or(0).try_into().unwrap_or(u16::MAX))
            .min(area.width);
        Rect {
            x: area.x + labels,
            width: area.width - labels,
            ..area
        }
    }
}

impl Widget for EventLaneWidget<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        let area = area.intersection(buf.area);
        let plot = self.plot_area(area);
        for column in self
            .grid
            .iter()
            .filter_map(|&t| self.axis.column(t, plot.width))
        {
            for y in plot.top()..plot.bottom() {
                buf[(plot.x + column, y)]
                    .set_symbol("│")
                    .set_fg(self.theme.grid);
            }
        }
        let shown = self.rows.len().min(usize::from(area.height));
        for (i, row) in self.rows[..shown].iter().enumerate() {
            // The middle of the i-th of `shown` equal bands.
            let y = area.y + ((2 * i + 1) * usize::from(area.height) / (2 * shown)) as u16;
            let labels = usize::from(plot.x - area.x);
            let name = truncate(row.name, labels.saturating_sub(1));
            buf.set_stringn(area.x, y, name, labels, Style::new().fg(self.theme.text));

            let mut strongest = vec![None; usize::from(plot.width)];
            for &(t, strength) in row.events {
                if let Some(column) = self.axis.column(t, plot.width) {
                    let slot: &mut Option<f32> = &mut strongest[usize::from(column)];
                    // `max` ignores NaN.
                    *slot = Some(slot.unwrap_or(0.0).max(strength).min(1.0));
                }
            }
            for (x, strength) in (plot.x..).zip(strongest) {
                if let Some(strength) = strength {
                    let brightness = FAINTEST + (1.0 - FAINTEST) * strength;
                    buf[(x, y)].set_symbol("●").set_fg(blend(
                        Color::Rgb(0, 0, 0),
                        row.color,
                        brightness,
                    ));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WHITE: Color = Color::Rgb(200, 200, 200);

    fn row<'a>(name: &'a str, events: &'a [(Seconds, f32)]) -> EventRow<'a> {
        EventRow {
            name,
            color: WHITE,
            events,
        }
    }

    fn lane<'a>(rows: &'a [EventRow<'a>]) -> EventLaneWidget<'a> {
        EventLaneWidget::new(rows, TimeAxis::new(0.0, 1.0), &Theme::default())
    }

    fn draw(widget: EventLaneWidget<'_>, width: u16, height: u16) -> (Vec<String>, Buffer) {
        let mut buf = Buffer::empty(Rect::new(0, 0, width, height));
        widget.render(buf.area, &mut buf);
        let rows = buf
            .content
            .chunks(usize::from(width))
            .map(|row| row.iter().map(|cell| cell.symbol()).collect())
            .collect();
        (rows, buf)
    }

    #[test]
    fn dots_are_in_their_row_and_column() {
        let rows = [
            row("Kick", &[(0.0, 1.0), (0.5, 1.0), (1.5, 1.0)]),
            row("Hat", &[(0.25, 1.0)]),
        ];
        let widget = lane(&rows).grid(&[0.25, 0.75]);
        assert_eq!(draw(widget, 13, 2).0, ["Kick ● │ ● │ ", "Hat    ●   │ "]);
        assert_eq!(
            widget.plot_area(Rect::new(3, 1, 13, 2)),
            Rect::new(8, 1, 8, 2)
        );
    }

    #[test]
    fn rows_spread_over_the_height_or_are_left_out() {
        let rows = [row("a", &[]), row("b", &[]), row("c", &[])];
        assert_eq!(
            draw(lane(&rows), 1, 6).0.join("|"),
            " | | | | | " // one column has no room for a name and a space
        );
        assert_eq!(draw(lane(&rows), 2, 6).0.join("|"), "  |a |  |b |  |c ");
        assert_eq!(draw(lane(&rows), 2, 2).0, ["a ", "b "]);
    }

    #[test]
    fn name_column_can_be_set() {
        let rows = [row("Snare", &[(0.0, 1.0)])];
        assert_eq!(draw(lane(&rows).label_width(4), 6, 1).0, ["Sn… ● "]);
        assert_eq!(draw(lane(&rows).label_width(0), 6, 1).0, ["●     "]);
        assert_eq!(draw(lane(&rows).label_width(99), 6, 1).0, ["Snare "]);
    }

    #[test]
    fn strength_is_brightness_and_the_strongest_wins() {
        let events = [
            (0.0, 0.0),
            (0.25, 0.5),
            (0.26, 1.0),
            (0.27, 0.1),
            (0.5, f32::NAN),
            (0.75, 9.0),
        ];
        let rows = [row("", &events)];
        let (_, buf) = draw(lane(&rows).label_width(0), 4, 1);
        let colours: Vec<_> = buf.content.iter().map(|cell| cell.fg).collect();
        let faint = Color::Rgb(60, 60, 60);
        assert_eq!(colours, [faint, WHITE, faint, WHITE]);
        let half = [row("", &[(0.0, 0.5)])];
        let (_, buf) = draw(lane(&half).label_width(0), 4, 1);
        assert_eq!(buf[(0, 0)].fg, Color::Rgb(130, 130, 130));
    }
}
