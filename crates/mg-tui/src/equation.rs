//! One line of equation text, shortened to fit.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Style};
use ratatui::widgets::Widget;

use crate::text::{take, truncate, width};

/// One line of equation text.
///
/// When it is too long, whole terms are dropped from the end and counted, as
/// in `x(t) ≈ 0.31·cos(2π·440.2t + 0.40) … +7 more`.
#[derive(Debug, Clone, Copy)]
pub struct EquationLine<'a> {
    text: &'a str,
    color: Color,
}

impl<'a> EquationLine<'a> {
    /// Shows `text`, whose terms are separated by ` + `, ` - ` or ` − `
    /// outside parentheses.
    pub fn new(text: &'a str, color: Color) -> Self {
        Self { text, color }
    }
}

impl Widget for EquationLine<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        let area = area.intersection(buf.area);
        if !area.is_empty() {
            let max = usize::from(area.width);
            let style = Style::new().fg(self.color);
            buf.set_stringn(area.x, area.y, fit(self.text, max), max, style);
        }
    }
}

/// Shortens an equation to at most `max` display columns.
///
/// A text that already ends in `… +n more` keeps its count: newly dropped
/// terms are added to it. When not even the first term fits, that term is cut.
fn fit(text: &str, max: usize) -> String {
    if width(text) <= max {
        return take(text, max);
    }
    let (body, hidden) = split_count(text);
    let ends = term_ends(body);
    let marker = |dropped: usize| format!(" … +{dropped} more");
    for kept in (1..ends.len()).rev() {
        let shortened = body[..ends[kept - 1]].to_owned() + &marker(ends.len() - kept + hidden);
        if width(&shortened) <= max {
            return shortened;
        }
    }
    let dropped = ends.len() - 1 + hidden;
    let marker = marker(dropped);
    match max.checked_sub(width(&marker)) {
        Some(room) if room > 0 && dropped > 0 => take(body, room) + &marker,
        _ => truncate(text, max),
    }
}

/// Separates a trailing `… +n more` from the text before it.
fn split_count(text: &str) -> (&str, usize) {
    text.rsplit_once('…')
        .and_then(|(body, rest)| {
            let count = rest.trim().strip_prefix('+')?.strip_suffix("more")?;
            // Not more than any real count, so that adding to it is safe.
            let count = count.trim().parse::<u32>().ok()?;
            Some((body.trim_end(), count as usize))
        })
        .unwrap_or((text, 0))
}

/// Byte offsets where the terms of a sum end.
fn term_ends(text: &str) -> Vec<usize> {
    let mut ends = Vec::new();
    let mut depth = 0u32;
    for (i, c) in text.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            ' ' if depth == 0
                && [" + ", " - ", " − "]
                    .iter()
                    .any(|s| text[i..].starts_with(s)) =>
            {
                ends.push(i);
            }
            _ => {}
        }
    }
    ends.push(text.len());
    ends
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    const EQUATION: &str = "x(t) ≈ 0.31·cos(2π·440.2t + 0.40) + 0.12·cos(2π·880.4t - 1.10) − 0.05·cos(2π·1320.6t + 2.00)";

    #[test]
    fn a_fitting_equation_is_unchanged() {
        assert_eq!(width(EQUATION), 92);
        assert_eq!(fit(EQUATION, 92), EQUATION);
    }

    #[test]
    fn whole_terms_are_dropped_and_counted() {
        let two = "x(t) ≈ 0.31·cos(2π·440.2t + 0.40) + 0.12·cos(2π·880.4t - 1.10) … +1 more";
        let one = "x(t) ≈ 0.31·cos(2π·440.2t + 0.40) … +2 more";
        assert_eq!(fit(EQUATION, 91), two);
        assert_eq!(fit(EQUATION, width(two)), two);
        assert_eq!(fit(EQUATION, width(two) - 1), one);
        assert_eq!(fit(EQUATION, width(one)), one);
    }

    #[test]
    fn a_long_first_term_is_cut() {
        assert_eq!(fit(EQUATION, 20), "x(t) ≈ 0.3 … +2 more");
        assert_eq!(fit(EQUATION, 11), "x … +2 more");
        assert_eq!(fit(EQUATION, 10), "x(t) ≈ 0.…");
        assert_eq!(fit("x(t) ≈ 0.31·cos(2π·440.2t)", 12), "x(t) ≈ 0.31…");
    }

    #[test]
    fn an_existing_count_is_carried_on() {
        let text = "x(t) ≈ aaaaaaaaaa + bbbbbbbbbb … +6 more";
        assert_eq!(fit(text, 28), "x(t) ≈ aaaaaaaaaa … +7 more");
        assert_eq!(
            fit("x(t) ≈ aaaaaaaaaaaaaaa … +6 more", 15),
            "x(t)  … +6 more"
        );
        // Not a count: treated as ordinary text.
        assert_eq!(fit("a … +x more", 5), "a … …");
    }

    #[test]
    fn draws_one_coloured_line() {
        let mut buf = Buffer::empty(Rect::new(0, 0, 6, 2));
        let area = Rect::new(1, 0, 4, 2);
        EquationLine::new("x(t) ≈ 0", Color::Red).render(area, &mut buf);
        let text: String = buf.content.iter().map(|cell| cell.symbol()).collect();
        assert_eq!(text, " x(t…       ");
        assert_eq!(buf[(1, 0)].fg, Color::Red);
    }

    proptest! {
        #[test]
        fn never_wider_than_allowed(text in "[a-z0-9()π日 +…-]{0,80}|\\PC{0,60}", max in 0usize..70) {
            prop_assert!(width(&fit(&text, max)) <= max);
        }
    }
}
