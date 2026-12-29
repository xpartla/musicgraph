//! Phrase zoom for pitched lanes (step 16).

use ratatui::Frame;
use ratatui::layout::Rect;

use super::{Caption, ViewCtx, render_envelope};
use crate::lanes::LaneData;

/// What this view keeps for a lane from one frame to the next, such as its
/// [`Tiles`](crate::lanes::Tiles).
#[derive(Default)]
pub(super) struct State;

/// Draws one lane other than the drums at Phrase zoom.
pub(super) fn render_lane(
    frame: &mut Frame<'_>,
    plot: Rect,
    ctx: &ViewCtx<'_>,
    lane: &LaneData,
    _state: &mut State,
) -> Caption {
    render_envelope(frame, plot, ctx, lane);
    Caption {
        readout: "pitch view not implemented yet".into(),
        ..Caption::default()
    }
}
