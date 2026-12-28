//! Choice of drawing symbols, and the dot canvas behind the curve widgets.

use ratatui::buffer::{Buffer, Cell};
use ratatui::layout::Rect;
use ratatui::style::Color;

/// Symbols used to draw a curve.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Marker {
    /// 2×4 dots per cell. The finest, best for curves.
    #[default]
    Braille,
    /// 1×2 solid pixels per cell, for fonts without Braille.
    HalfBlock,
}

impl Marker {
    /// Dots per cell, across and down.
    pub fn resolution(self) -> (u16, u16) {
        match self {
            Self::Braille => (2, 4),
            Self::HalfBlock => (1, 2),
        }
    }
}

const BRAILLE_BASE: u32 = 0x2800;
/// Bit of each Braille dot, by row and then column.
const BRAILLE_BITS: [[u8; 2]; 4] = [[0x01, 0x08], [0x02, 0x10], [0x04, 0x20], [0x40, 0x80]];

/// A grid of dots in one colour, drawn over whatever the buffer holds.
pub(crate) struct Canvas {
    marker: Marker,
    area: Rect,
    /// One bit per dot, one byte per cell.
    cells: Vec<u8>,
}

impl Canvas {
    /// `area` must lie inside the buffer it is drawn to later.
    pub(crate) fn new(marker: Marker, area: Rect) -> Self {
        let count = usize::from(area.width) * usize::from(area.height);
        Self {
            marker,
            area,
            cells: vec![0; count],
        }
    }

    /// Size in dots.
    pub(crate) fn size(&self) -> (usize, usize) {
        let (across, down) = self.marker.resolution();
        (
            usize::from(self.area.width) * usize::from(across),
            usize::from(self.area.height) * usize::from(down),
        )
    }

    /// Sets the dots of column `x` between two rows, both included, in either
    /// order. Dots outside the canvas are ignored.
    pub(crate) fn vertical(&mut self, x: usize, a: i64, b: i64) {
        let (width, height) = self.size();
        if x >= width || a.max(b) < 0 {
            return;
        }
        let first = a.min(b).max(0) as usize;
        let last = a.max(b) as usize;
        let (across, down) = self.marker.resolution();
        let (across, down) = (usize::from(across), usize::from(down));
        for y in first..height.min(last.saturating_add(1)) {
            let cell = y / down * usize::from(self.area.width) + x / across;
            self.cells[cell] |= BRAILLE_BITS[y % down][x % across];
        }
    }

    /// Draws the dots. Braille dots join those already in a cell and keep the
    /// background; half blocks replace the pixels they cover and keep the
    /// others.
    pub(crate) fn draw(&self, color: Color, buf: &mut Buffer) {
        for (position, &bits) in self.area.positions().zip(&self.cells) {
            if bits == 0 {
                continue;
            }
            let cell = &mut buf[position];
            match self.marker {
                Marker::Braille => draw_braille(cell, bits, color),
                Marker::HalfBlock => draw_half_blocks(cell, bits, color),
            }
        }
    }
}

fn draw_braille(cell: &mut Cell, bits: u8, color: Color) {
    let present = cell
        .symbol()
        .chars()
        .next()
        .and_then(|c| u8::try_from(u32::from(c).checked_sub(BRAILLE_BASE)?).ok())
        .unwrap_or(0);
    let symbol = char::from_u32(BRAILLE_BASE + u32::from(bits | present));
    cell.set_char(symbol.unwrap_or(' ')).set_fg(color);
}

fn draw_half_blocks(cell: &mut Cell, bits: u8, color: Color) {
    let (mut upper, mut lower) = match cell.symbol() {
        "▀" => (cell.fg, cell.bg),
        "▄" => (cell.bg, cell.fg),
        "█" => (cell.fg, cell.fg),
        _ => (cell.bg, cell.bg),
    };
    if bits & BRAILLE_BITS[0][0] != 0 {
        upper = color;
    }
    if bits & BRAILLE_BITS[1][0] != 0 {
        lower = color;
    }
    // The default colour is a different one for text than for the background,
    // so an empty pixel has to be the background.
    if upper == Color::Reset {
        cell.set_symbol("▄").set_fg(lower).set_bg(upper);
    } else {
        cell.set_symbol("▀").set_fg(upper).set_bg(lower);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RED: Color = Color::Rgb(255, 0, 0);
    const BLUE: Color = Color::Rgb(0, 0, 255);

    fn draw(marker: Marker, dots: &[(usize, i64, i64)], buf: &mut Buffer, color: Color) {
        let mut canvas = Canvas::new(marker, buf.area);
        for &(x, a, b) in dots {
            canvas.vertical(x, a, b);
        }
        canvas.draw(color, buf);
    }

    #[test]
    fn every_braille_dot_has_its_place() {
        for (x, y, symbol) in [
            (0, 0, "⠁"),
            (0, 1, "⠂"),
            (0, 2, "⠄"),
            (0, 3, "⡀"),
            (1, 0, "⠈"),
            (1, 1, "⠐"),
            (1, 2, "⠠"),
            (1, 3, "⢀"),
        ] {
            let mut buf = Buffer::empty(Rect::new(0, 0, 2, 2));
            draw(Marker::Braille, &[(x + 2, y + 4, y + 4)], &mut buf, RED);
            assert_eq!(buf[(1, 1)].symbol(), symbol);
            assert_eq!(buf[(1, 1)].fg, RED);
            assert_eq!(buf[(0, 0)], Cell::EMPTY);
        }
    }

    #[test]
    fn runs_are_clipped_and_work_in_both_directions() {
        for (a, b) in [(-9, 1), (1, -9)] {
            let mut buf = Buffer::empty(Rect::new(0, 0, 1, 1));
            draw(Marker::Braille, &[(0, a, b), (2, 0, 3)], &mut buf, RED);
            assert_eq!(buf[(0, 0)].symbol(), "⠃");
        }
        let mut buf = Buffer::empty(Rect::new(0, 0, 1, 1));
        draw(
            Marker::Braille,
            &[(0, -9, -1), (0, 4, i64::MAX)],
            &mut buf,
            RED,
        );
        assert_eq!(buf[(0, 0)], Cell::EMPTY);
        draw(Marker::Braille, &[(0, i64::MIN, i64::MAX)], &mut buf, RED);
        assert_eq!(buf[(0, 0)].symbol(), "⡇");
    }

    #[test]
    fn braille_joins_dots_and_keeps_the_background() {
        let mut buf = Buffer::empty(Rect::new(0, 0, 1, 1));
        buf[(0, 0)].set_symbol("▀").set_fg(BLUE).set_bg(BLUE);
        draw(Marker::Braille, &[(0, 0, 0)], &mut buf, RED);
        assert_eq!(buf[(0, 0)].symbol(), "⠁");
        draw(Marker::Braille, &[(1, 0, 0), (0, 0, 0)], &mut buf, BLUE);
        assert_eq!(buf[(0, 0)].symbol(), "⠉");
        assert_eq!((buf[(0, 0)].fg, buf[(0, 0)].bg), (BLUE, BLUE));
    }

    #[test]
    fn half_blocks_are_two_pixels() {
        let cases = [
            (" ", Color::Reset, Color::Reset, 0, "▀", RED, Color::Reset),
            (" ", Color::Reset, Color::Reset, 1, "▄", RED, Color::Reset),
            ("▀", BLUE, Color::Reset, 1, "▀", BLUE, RED),
            ("▄", BLUE, Color::Reset, 0, "▀", RED, BLUE),
            ("█", BLUE, Color::Reset, 0, "▀", RED, BLUE),
            ("x", RED, BLUE, 1, "▀", BLUE, RED),
        ];
        for (symbol, fg, bg, row, expected, expected_fg, expected_bg) in cases {
            let mut buf = Buffer::empty(Rect::new(0, 0, 1, 1));
            buf[(0, 0)].set_symbol(symbol).set_fg(fg).set_bg(bg);
            draw(Marker::HalfBlock, &[(0, row, row)], &mut buf, RED);
            let cell = &buf[(0, 0)];
            assert_eq!(
                (cell.symbol(), cell.fg, cell.bg),
                (expected, expected_fg, expected_bg)
            );
        }
    }

    #[test]
    fn half_block_canvas_has_one_dot_across() {
        let mut buf = Buffer::empty(Rect::new(0, 0, 2, 2));
        draw(Marker::HalfBlock, &[(1, 2, 3)], &mut buf, RED);
        assert_eq!((buf[(1, 1)].symbol(), buf[(1, 1)].bg), ("▀", RED));
        assert_eq!(buf[(0, 1)], Cell::EMPTY);
    }
}
