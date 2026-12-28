//! What the terminal shows.

use vt100::Color;

/// One character cell.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cell {
    /// The character, with any combining marks. A blank cell is a space. The
    /// second half of a double-width character is an empty string.
    pub symbol: String,
    /// Foreground colour, before `reversed` is applied.
    pub fg: Color,
    /// Background colour, before `reversed` is applied.
    pub bg: Color,
    /// Bold text.
    pub bold: bool,
    /// Dim text.
    pub dim: bool,
    /// Underlined text.
    pub underlined: bool,
    /// Foreground and background are shown swapped.
    pub reversed: bool,
}

/// A snapshot of the terminal's screen. Rows and columns count from zero.
#[derive(Clone)]
pub struct Screen(vt100::Screen);

impl Screen {
    pub(crate) fn new(screen: vt100::Screen) -> Self {
        Self(screen)
    }

    /// Number of columns and rows.
    pub fn size(&self) -> (u16, u16) {
        let (rows, cols) = self.0.size();
        (cols.get(), rows.get())
    }

    /// The whole screen, one line per row. Blanks at the end of each row and
    /// blank rows at the end are left out, so line `n` is always row `n`.
    pub fn text(&self) -> String {
        let (_, rows) = self.size();
        let lines: Vec<String> = (0..rows).map(|row| self.row_text(row)).collect();
        lines.join("\n").trim_end_matches('\n').to_owned()
    }

    /// One row, without the blanks at its end.
    ///
    /// # Panics
    ///
    /// When the row is outside the screen.
    pub fn row_text(&self, row: u16) -> String {
        self.row_cells(row).0.trim_end_matches(' ').to_owned()
    }

    /// One cell.
    ///
    /// # Panics
    ///
    /// When the position is outside the screen.
    pub fn cell(&self, row: u16, col: u16) -> Cell {
        let cell = self.raw_cell(row, col);
        Cell {
            symbol: symbol(cell).to_owned(),
            fg: cell.fgcolor(),
            bg: cell.bgcolor(),
            bold: cell.bold(),
            dim: cell.dim(),
            underlined: cell.underline(),
            reversed: cell.inverse(),
        }
    }

    /// Row and column of the first cell of `text`, searching from the top. Text
    /// that continues on the next row is not found.
    pub fn find_text(&self, text: &str) -> Option<(u16, u16)> {
        let (_, rows) = self.size();
        (0..rows).find_map(|row| {
            let (line, starts) = self.row_cells(row);
            let at = line.find(text)?;
            let (_, col) = starts.iter().rev().find(|(start, _)| *start <= at)?;
            Some((row, *col))
        })
    }

    /// Whether the program is on the alternate screen, as full-screen programs
    /// are until they restore the terminal.
    pub fn is_alternate(&self) -> bool {
        self.0.alternate_screen()
    }

    /// Whether the program has hidden the cursor.
    pub fn is_cursor_hidden(&self) -> bool {
        self.0.hide_cursor()
    }

    pub(crate) fn application_cursor(&self) -> bool {
        self.0.application_cursor()
    }

    fn raw_cell(&self, row: u16, col: u16) -> &vt100::Cell {
        let Some(cell) = self.0.cell(row, col) else {
            let (cols, rows) = self.size();
            panic!("row {row}, column {col} is outside the {cols}x{rows} screen");
        };
        cell
    }

    /// The full row, and for each cell its first byte in it and its column.
    fn row_cells(&self, row: u16) -> (String, Vec<(usize, u16)>) {
        let (cols, _) = self.size();
        let mut line = String::new();
        let mut starts = Vec::new();
        for col in 0..cols {
            let symbol = symbol(self.raw_cell(row, col));
            if !symbol.is_empty() {
                starts.push((line.len(), col));
                line.push_str(symbol);
            }
        }
        (line, starts)
    }
}

fn symbol(cell: &vt100::Cell) -> &str {
    if cell.is_wide_continuation() {
        ""
    } else if cell.has_contents() {
        cell.contents()
    } else {
        " "
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::num::NonZeroU16;

    fn screen(cols: u16, rows: u16, output: &str) -> Screen {
        let size = |n| NonZeroU16::new(n).unwrap();
        let mut parser = vt100::Parser::new(size(rows), size(cols), 0);
        parser.process(output.as_bytes());
        Screen::new(parser.screen().clone())
    }

    #[test]
    fn text_keeps_row_numbers_and_drops_trailing_blanks() {
        let s = screen(10, 5, "\r\n  a b  \r\n\r\nc");
        assert_eq!(s.text(), "\n  a b\n\nc");
        assert_eq!(s.row_text(1), "  a b");
        assert_eq!(s.row_text(4), "");
        assert_eq!(s.size(), (10, 5));
        assert_eq!(screen(10, 5, "").text(), "");
    }

    #[test]
    fn find_text_counts_columns_not_bytes() {
        let s = screen(20, 3, "\r\n♪ 音 e\u{301}x end");
        // The note is 1 column, the ideograph 2, the accented letter 1.
        assert_eq!(s.find_text("♪"), Some((1, 0)));
        assert_eq!(s.find_text("音"), Some((1, 2)));
        assert_eq!(s.find_text("x"), Some((1, 6)));
        assert_eq!(s.find_text("end"), Some((1, 8)));
        assert_eq!(s.find_text("absent"), None);
        assert_eq!(s.cell(1, 2).symbol, "音");
        assert_eq!(s.cell(1, 3).symbol, "");
        assert_eq!(s.cell(1, 5).symbol, "e\u{301}");
    }

    #[test]
    fn find_text_does_not_join_rows() {
        let s = screen(4, 2, "abcdef");
        assert_eq!(s.text(), "abcd\nef");
        assert_eq!(s.find_text("de"), None);
        assert_eq!(s.find_text("ef"), Some((1, 0)));
    }

    #[test]
    fn cells_carry_colours_and_attributes() {
        let s = screen(10, 1, "\x1b[38;2;1;2;3;48;5;200;1;4;7mA\x1b[0;2mB\x1b[0m");
        let a = s.cell(0, 0);
        assert_eq!((a.fg, a.bg), (Color::Rgb(1, 2, 3), Color::Idx(200)));
        assert!(a.bold && a.underlined && a.reversed && !a.dim);
        let b = s.cell(0, 1);
        assert_eq!((b.fg, b.bg), (Color::Default, Color::Default));
        assert!(b.dim && !b.bold && !b.underlined && !b.reversed);
        assert_eq!(s.cell(0, 5).symbol, " ");
    }

    #[test]
    #[should_panic(expected = "row 1, column 0 is outside the 10x1 screen")]
    fn a_cell_outside_the_screen_is_a_clear_failure() {
        screen(10, 1, "").cell(1, 0);
    }
}
