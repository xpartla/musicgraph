//! Cycle zoom: scope, harmonics and equation (step 18).

use ratatui::Frame;
use ratatui::layout::Rect;

use super::{Caption, ViewCtx, render_envelope};
use crate::lanes::LaneData;

/// What this view keeps for a lane from one frame to the next.
#[derive(Default)]
pub(super) struct State;

/// Draws the focused lane at Cycle zoom.
pub(super) fn render_lane(
    frame: &mut Frame<'_>,
    plot: Rect,
    ctx: &ViewCtx<'_>,
    lane: &LaneData,
    _state: &mut State,
) -> Caption {
    render_envelope(frame, plot, ctx, lane);
    Caption {
        readout: "cycle view not implemented yet".into(),
        ..Caption::default()
    }
}
