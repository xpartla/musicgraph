//! Lane title, badges, focus highlight and readout.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::widgets::Widget;

use crate::text::{truncate, width};
use crate::theme::Theme;

/// The frame around one lane: a title row on top and a coloured bar down the
/// left side. The rest, [`LaneFrame::inner`], is for the plot.
///
/// The focused lane has a `▸` before its title and a highlighted title row.
/// When room is short the readout is shortened first, then the title.
#[derive(Debug, Clone, Copy)]
pub struct LaneFrame<'a> {
    title: &'a str,
    color: Color,
    theme: Theme,
    readout: &'a str,
    badge: &'a str,
    muted: bool,
    soloed: bool,
    focused: bool,
}

impl<'a> LaneFrame<'a> {
    /// A frame in the lane's own colour.
    pub fn new(title: &'a str, color: Color, theme: &Theme) -> Self {
        Self {
            title,
            color,
            theme: *theme,
            readout: "",
            badge: "",
            muted: false,
            soloed: false,
            focused: false,
        }
    }

    /// Shows the mute badge.
    #[must_use]
    pub fn muted(mut self, on: bool) -> Self {
        self.muted = on;
        self
    }

    /// Shows the solo badge.
    #[must_use]
    pub fn soloed(mut self, on: bool) -> Self {
        self.soloed = on;
        self
    }

    /// Highlights the lane.
    #[must_use]
    pub fn focused(mut self, on: bool) -> Self {
        self.focused = on;
        self
    }

    /// Shows an extra badge with this text. Empty for none.
    #[must_use]
    pub fn badge(mut self, text: &'a str) -> Self {
        self.badge = text;
        self
    }

    /// One line of text at the right end of the title row.
    #[must_use]
    pub fn readout(mut self, text: &'a str) -> Self {
        self.readout = text;
        self
    }

    /// The area left for the plot. The same for every lane of the same width,
    /// so their time axes line up.
    pub fn inner(area: Rect) -> Rect {
        let (left, top) = (area.width.min(1), area.height.min(1));
        Rect {
            x: area.x + left,
            y: area.y + top,
            width: area.width - left,
            height: area.height - top,
        }
    }
}

impl Widget for LaneFrame<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        let area = area.intersection(buf.area);
        if area.is_empty() {
            return;
        }
        for y in area.top()..area.bottom() {
            buf[(area.x, y)].set_symbol("▌").set_fg(self.color);
        }

        let mut title_style = Style::new().fg(self.color);
        if self.focused {
            let row = Rect { height: 1, ..area };
            buf.set_style(row, Style::new().bg(self.theme.focus));
            title_style = title_style.add_modifier(Modifier::BOLD);
        }
        if self.muted {
            title_style = title_style.fg(self.theme.dim);
        }

        let extra = format!("[{}]", self.badge);
        let badges: Vec<(&str, Color)> = [
            (self.muted, "[M]", self.theme.muted),
            (self.soloed, "[S]", self.theme.soloed),
            (!self.badge.is_empty(), extra.as_str(), self.theme.text),
        ]
        .into_iter()
        .filter_map(|(on, text, color)| on.then_some((text, color)))
        .collect();

        let end = area.right();
        let mut x = area.x + 1;
        let mut put = |x: &mut u16, text: &str, style: Style| {
            if *x < end {
                *x = buf
                    .set_stringn(*x, area.y, text, usize::from(end - *x), style)
                    .0;
            }
        };
        put(&mut x, if self.focused { "▸" } else { " " }, title_style);
        let badge_width: usize = badges.iter().map(|(text, _)| 1 + width(text)).sum();
        let room = usize::from(end.saturating_sub(x)).saturating_sub(badge_width);
        put(&mut x, &truncate(self.title, room), title_style);
        for (text, color) in badges {
            put(&mut x, " ", title_style);
            put(
                &mut x,
                text,
                Style::new().fg(color).add_modifier(Modifier::BOLD),
            );
        }

        // Two columns of space before the readout.
        let room = usize::from(end.saturating_sub(x)).saturating_sub(2);
        let readout = truncate(self.readout, room);
        let mut start = end - width(&readout) as u16;
        put(&mut start, &readout, Style::new().fg(self.theme.text));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RED: Color = Color::Rgb(255, 0, 0);

    fn frame(title: &str) -> LaneFrame<'_> {
        LaneFrame::new(title, RED, &Theme::default())
    }

    fn draw(widget: LaneFrame<'_>, width: u16) -> (String, Buffer) {
        let mut buf = Buffer::empty(Rect::new(0, 0, width, 2));
        widget.render(buf.area, &mut buf);
        let top = buf.content[..usize::from(width)]
            .iter()
            .map(|cell| cell.symbol())
            .collect();
        (top, buf)
    }

    #[test]
    fn shows_title_badges_and_readout() {
        let plain = frame("bass").readout("A2 +3¢");
        assert_eq!(draw(plain, 24).0, "▌ bass            A2 +3¢");
        let all = plain.muted(true).soloed(true).focused(true).badge("♪ eq");
        assert_eq!(draw(all, 30).0, "▌▸bass [M] [S] [♪ eq]   A2 +3¢");
    }

    #[test]
    fn short_of_room_the_readout_goes_first() {
        let lane = frame("vocals").readout("A4 440 Hz").muted(true);
        assert_eq!(draw(lane, 23).0, "▌ vocals [M]  A4 440 Hz");
        assert_eq!(draw(lane, 18).0, "▌ vocals [M]  A4 …");
        assert_eq!(draw(lane, 14).0, "▌ vocals [M]  ");
        assert_eq!(draw(lane, 10).0, "▌ voc… [M]");
        assert_eq!(draw(lane, 5).0, "▌  [M");
        assert_eq!(draw(lane, 1).0, "▌");
    }

    #[test]
    fn focus_and_mute_change_the_style() {
        let theme = Theme::default();
        let (_, buf) = draw(frame("bass"), 10);
        assert_eq!((buf[(2, 0)].fg, buf[(2, 0)].bg), (RED, Color::Reset));
        assert_eq!(buf[(2, 0)].modifier, Modifier::empty());
        let (_, buf) = draw(frame("bass").focused(true), 10);
        assert_eq!((buf[(2, 0)].fg, buf[(9, 0)].bg), (RED, theme.focus));
        assert_eq!(buf[(2, 0)].modifier, Modifier::BOLD);
        assert_eq!(buf[(9, 1)].bg, Color::Reset);
        let (_, buf) = draw(frame("bass").muted(true).soloed(true), 16);
        assert_eq!(buf[(2, 0)].fg, theme.dim);
        assert_eq!(buf[(7, 0)].fg, theme.muted);
        assert_eq!(buf[(11, 0)].fg, theme.soloed);
    }

    #[test]
    fn inner_is_right_of_and_below_the_frame() {
        let inner = LaneFrame::inner(Rect::new(3, 4, 10, 5));
        assert_eq!(inner, Rect::new(4, 5, 9, 4));
        assert_eq!(
            LaneFrame::inner(Rect::new(3, 4, 0, 0)),
            Rect::new(3, 4, 0, 0)
        );
        let (_, buf) = draw(frame(""), 3);
        assert_eq!((buf[(0, 1)].symbol(), buf[(0, 1)].fg), ("▌", RED));
        assert_eq!(buf[(1, 1)].symbol(), " ");
    }
}
