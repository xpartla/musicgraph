//! Tempo, beats and bars (step 11).

use mg_core::BeatGrid;

/// Finds the tempo and beat times. Returns an empty grid with tempo zero when
/// there is no beat.
///
/// Not implemented yet: always returns an empty grid.
pub fn track(mono: &[f32], sr: u32) -> BeatGrid {
    let _ = (mono, sr);
    BeatGrid::default()
}
