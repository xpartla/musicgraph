//! Text measured in display columns, the way ratatui draws it.

use ratatui::buffer::CellWidth;
use ratatui::style::Style;
use ratatui::text::Span;

/// Display columns that `text` takes on screen.
pub(crate) fn width(text: &str) -> usize {
    Span::raw(text)
        .styled_graphemes(Style::new())
        .map(|g| usize::from(g.symbol.cell_width()))
        .sum()
}

/// The longest start of `text` that fits `max` columns, without control
/// characters.
pub(crate) fn take(text: &str, max: usize) -> String {
    let mut used = 0;
    Span::raw(text)
        .styled_graphemes(Style::new())
        .map(|g| g.symbol)
        .take_while(|symbol| {
            used += usize::from(symbol.cell_width());
            used <= max
        })
        .collect()
}

/// `text`, or its start followed by `…` when it needs more than `max` columns.
pub(crate) fn truncate(text: &str, max: usize) -> String {
    if width(text) <= max {
        take(text, max)
    } else if max == 0 {
        String::new()
    } else {
        take(text, max - 1) + "…"
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    #[test]
    fn counts_columns_not_bytes() {
        assert_eq!(width("f₀·2π"), 5);
        assert_eq!(width("日本"), 4);
        assert_eq!(width("a\nb"), 2);
    }

    #[test]
    fn truncates_at_whole_characters() {
        assert_eq!(truncate("vocals", 6), "vocals");
        assert_eq!(truncate("vocals", 5), "voca…");
        assert_eq!(truncate("日本語", 5), "日本…");
        assert_eq!(truncate("日本語", 4), "日…");
        assert_eq!(truncate("vocals", 1), "…");
        assert_eq!(truncate("vocals", 0), "");
        assert_eq!(truncate("a\tb", 9), "ab");
    }

    proptest! {
        #[test]
        fn never_exceeds_the_width(text in "\\PC{0,40}", max in 0usize..30) {
            prop_assert!(width(&truncate(&text, max)) <= max);
            prop_assert!(width(&take(&text, max)) <= max);
        }
    }
}
