//! Rulers and strips shared by all lanes (step 17).

use mg_tui::{TimeAxis, TimeRuler};
use ratatui::Frame;
use ratatui::layout::Rect;

use super::{Placed, ViewCtx, Zoom};
use crate::lanes::LaneData;

/// Height of the ruler above the lanes.
pub(super) const RULER_ROWS: u16 = 1;

/// Rows to keep free between the title of a lane and its plot, for
/// [`render`] to draw in.
pub(super) fn rows_above(_ctx: &ViewCtx<'_>, _lane: &LaneData) -> u16 {
    0
}

/// Draws the ruler, and what else spans several lanes, over the finished plots.
/// Lanes that are collapsed to one row are not in `lanes`.
pub(super) fn render(frame: &mut Frame<'_>, ctx: &ViewCtx<'_>, ruler: Rect, _lanes: &[Placed<'_>]) {
    if ctx.zoom == Zoom::Song {
        frame.render_widget(TimeRuler::new(ctx.axis(), ctx.theme), ruler);
        return;
    }
    // Only over the song, so that no label starts before it or runs beyond it.
    let song = ctx.song_columns.clone();
    let area = Rect {
        x: ruler.x + song.start,
        width: song.end - song.start,
        ..ruler
    };
    let axis = ctx.axis();
    let edge = |column| axis.time_at(column, ctx.columns);
    // A time exactly at the right edge is not in view yet, but the ruler would put
    // it into the last column. This is far less than its tolerance for rounding.
    let margin = axis.span() / f64::from(ctx.columns.max(1)) * 1e-7;
    let axis = TimeAxis::new(edge(song.start), edge(song.end) - margin);
    frame.render_widget(TimeRuler::new(axis, ctx.theme), area);
}
