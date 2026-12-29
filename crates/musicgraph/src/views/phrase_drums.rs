//! Phrase zoom for the drums lane (step 17).

use ratatui::Frame;
use ratatui::layout::Rect;

use super::{Caption, ViewCtx, render_envelope};
use crate::lanes::LaneData;

/// Draws the drums lane at Phrase zoom.
pub(super) fn render_lane(
    frame: &mut Frame<'_>,
    plot: Rect,
    ctx: &ViewCtx<'_>,
    lane: &LaneData,
) -> Caption {
    render_envelope(frame, plot, ctx, lane);
    Caption {
        readout: "drum grid not implemented yet".into(),
        ..Caption::default()
    }
}
