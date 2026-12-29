//! The loudness of the whole song in one row, with the position and the part of
//! it that is in view (step 14).

use mg_dsp::envelope::EnvelopePyramid;
use mg_tui::TimeAxis;
use mg_tui::theme::blend;
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::Color;

use super::{TOLERANCE, ViewCtx, level_symbol};

/// Draws the strip into `area`, whose columns are those of the plots. `mix` is
/// the envelope of the original recording.
pub(crate) fn render(frame: &mut Frame<'_>, area: Rect, ctx: &ViewCtx<'_>, mix: &EnvelopePyramid) {
    let theme = ctx.theme;
    let levels = mix.query_rms(0.0, ctx.duration, usize::from(area.width));
    let loudest = levels.iter().copied().fold(0.0, f32::max);
    let Some(position) = TimeAxis::new(0.0, ctx.duration).column(ctx.cursor, area.width) else {
        return;
    };

    let column = |t: f64| t / ctx.duration * f64::from(area.width);
    // Casts turn negative numbers into zero.
    let first = ((column(ctx.window.0) + TOLERANCE).floor() as u16).min(area.width - 1);
    let end = ((column(ctx.window.1) - TOLERANCE).ceil() as u16).max(first + 1);

    let outside = blend(Color::Reset, theme.dim, 0.8);
    let highlight = blend(theme.focus, theme.text, 0.15);
    for (x, &rms) in (0..area.width).zip(&levels) {
        let (fg, bg) = if x == position {
            (theme.cursor, theme.cursor)
        } else if (first..end).contains(&x) {
            (theme.text, highlight)
        } else {
            (outside, Color::Reset)
        };
        frame.buffer_mut()[(area.x + x, area.y)]
            .set_symbol(level_symbol(rms, loudest))
            .set_fg(fg)
            .set_bg(bg);
    }
}
