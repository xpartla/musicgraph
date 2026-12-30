//! Song zoom: envelopes, and the hits below that of the drums (step 17).

use mg_core::DrumEvent;
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};

use super::{Caption, ViewCtx, overlays, phrase_drums, render_envelope};
use crate::lanes::LaneData;

/// Draws one lane at Song zoom.
pub(super) fn render_lane(
    frame: &mut Frame<'_>,
    plot: Rect,
    ctx: &ViewCtx<'_>,
    lane: &LaneData,
) -> Caption {
    let hits = lane.drums.as_deref().unwrap_or_default();
    let rows = u16::from(!hits.is_empty() && plot.height > 1);
    let [envelope, dots] =
        Layout::vertical([Constraint::Fill(1), Constraint::Length(rows)]).areas(plot);
    render_envelope(frame, envelope, ctx, lane);
    if !dots.is_empty() {
        render_hits(frame, dots, ctx, hits);
        phrase_drums::highlight(frame, dots, ctx);
    }
    Caption {
        readout: phrase_drums::readout(ctx, hits),
        ..Caption::default()
    }
}

/// Draws one row of dots. Where hits share a column, the strongest is shown.
fn render_hits(frame: &mut Frame<'_>, row: Rect, ctx: &ViewCtx<'_>, hits: &[DrumEvent]) {
    let mut strongest: Vec<Option<&DrumEvent>> = vec![None; usize::from(row.width)];
    for hit in hits {
        if let Some(column) = overlays::column(ctx, hit.t) {
            let shown = &mut strongest[usize::from(column)];
            if shown.is_none_or(|shown| hit.strength > shown.strength) {
                *shown = Some(hit);
            }
        }
    }
    for (x, hit) in (row.x..).zip(strongest) {
        if let Some(hit) = hit {
            frame.buffer_mut()[(x, row.y)]
                .set_symbol(phrase_drums::DOT)
                .set_fg(phrase_drums::color(ctx.theme, hit.kind));
        }
    }
}

#[cfg(test)]
mod tests {
    use mg_core::{DrumKind, StemId};

    use super::super::Zoom;
    use super::super::overlays::tests::{Picture, THEME, columns_of, hit, row};

    #[test]
    fn hits_are_below_the_envelope_in_the_colour_of_the_drum() {
        let mut picture = Picture::new(Zoom::Song, 10.0, &[StemId::Drums, StemId::Bass]);
        picture.beats = None;
        picture.cursor = 5.05;
        let hits = vec![
            // Together, and within one column: the strongest is shown.
            hit(1.0, DrumKind::HiHat, 0.2),
            hit(1.0, DrumKind::Snare, 0.7),
            hit(1.05, DrumKind::Kick, 0.3),
            hit(5.0, DrumKind::Kick, 1.0),
            hit(7.0, DrumKind::HiHat, 0.1),
            hit(8.0, DrumKind::Other, 0.4),
        ];
        picture.lanes[0].data.drums = Some(hits);
        // One row of the ruler, then six for each lane: a title and the plot.
        let buffer = picture.draw(100, 13);
        assert_eq!(columns_of(&buffer, 6, "●"), [10, 50, 70, 80]);
        let colors = [11, 51, 71, 81].map(|x| buffer[(x, 6)].fg);
        // The one at the cursor stands out.
        assert_eq!(colors, [THEME.vocals, THEME.cursor, THEME.other, THEME.dim]);
        for y in (1..6).chain(7..13) {
            assert_eq!(columns_of(&buffer, y, "●"), [0; 0]);
        }

        // Without hits the envelope has the whole plot, as in the other lane.
        let plot = |buffer: &ratatui::buffer::Buffer, y: u16| -> Vec<String> {
            (y..y + 5).map(|y| row(buffer, y)).collect()
        };
        assert_ne!(plot(&buffer, 2), plot(&buffer, 8));
        picture.lanes[0].data.drums = Some(Vec::new());
        let buffer = picture.draw(100, 13);
        assert_eq!(plot(&buffer, 2), plot(&buffer, 8));
    }

    #[test]
    fn a_plot_of_one_row_has_no_dots() {
        let mut picture = Picture::new(Zoom::Song, 10.0, &[StemId::Drums]);
        picture.beats = None;
        picture.lanes[0].data.drums = Some(vec![hit(1.0, DrumKind::Kick, 1.0)]);
        assert_eq!(columns_of(&picture.draw(50, 3), 2, "●"), [0; 0]);
        assert_eq!(columns_of(&picture.draw(50, 4), 3, "●"), [5]);
    }
}
