//! Chord labels over time (step 13).

use mg_core::{BeatGrid, ChordSegment};

/// Labels the chords, changing them on beats when a grid is given.
///
/// Not implemented yet: always returns no segments.
pub fn detect(mono: &[f32], sr: u32, beats: Option<&BeatGrid>) -> Vec<ChordSegment> {
    let _ = (mono, sr, beats);
    Vec::new()
}
